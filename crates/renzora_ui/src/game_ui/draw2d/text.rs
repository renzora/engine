//! A drawn box's text, handed to the sprite renderer as bevy_ui laid it out.
//!
//! bevy_ui has already shaped the text, rasterised every glyph into a font
//! atlas and placed it, so nothing is laid out twice: the glyphs are passed to
//! the sprite renderer the way `Text2d` passes its own, as slices of the atlas
//! placed relative to the box. The text is therefore the same glyphs in the
//! same places, wrapping and alignment included.
//!
//! The glyphs are added to the sprite renderer's frame list after `Text2d`
//! has filled it, under the box's hidden text entity, whose visibility is
//! worked out as a sprite's: the draw camera sees it on its layer, and no
//! other camera does.
//!
//! A glyph lying wholly outside its box's clip is left out; one straddling the
//! edge is drawn whole, since a sprite cannot be cut. Underline and
//! strikethrough are not drawn yet.
//!
//! An editable field ([`EditableText`]) is drawn as bevy_ui draws it: its
//! glyphs moved by how far the field has scrolled, its selected glyphs in the
//! selected-text colour when the style names one, and its placeholder when the
//! field is empty. Its selection, caret and IME underline are shapes, drawn by
//! `paint`; the field's clip (its content box) reaches here as the proxy's
//! [`ShapeClip`]. A colour glyph (an emoji) keeps its own colours, as in bevy_ui.
//!
//! On a world canvas in mesh mode the same glyphs, coloured by the same
//! [`glyph_passes`], are a mesh in the 3D scene instead (`sign_text`):
//! sprites draw only in 2D.

use bevy::asset::AssetId;
use bevy::camera::visibility::{add_visibility_class, VisibilityClass};
use bevy::color::LinearRgba;
use bevy::prelude::*;
use bevy::render::sync_world::TemporaryRenderEntity;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::sprite_render::{ExtractedSlice, ExtractedSlices, ExtractedSprite, ExtractedSpriteKind, ExtractedSprites};
use bevy::text::{
    ComputedTextBlock, EditableText, PlaceholderColor, PositionedGlyph, TextColor, TextCursorStyle, TextLayoutInfo,
};
use bevy::ui::widget::TextShadow;
use bevy::ui::ComputedNode;

use renzora_ui_api::shape::{ShapeClip, ShapeIn3d};

use super::paint::UiDrawProxyOf;

/// On a box's hidden text entity. Puts it in the sprites' visibility class,
/// which is what the sprite renderer asks each camera about.
#[derive(Component, Default)]
#[require(VisibilityClass)]
#[component(on_add = add_visibility_class::<Sprite>)]
pub(crate) struct UiTextProxy;

pub(crate) fn register(app: &mut App) {
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    // `extract_text2d_sprite` empties the frame list before filling it, so
    // this has to come after it.
    render_app.add_systems(ExtractSchedule, extract_ui_text.after(bevy::sprite_render::extract_text2d_sprite));
}

/// A text proxy on a sign is a mesh in the 3D scene (`sign_text`), not
/// sprites: left out here, or a 2D camera on its layers would draw its
/// glyphs flat at its 3D place.
type TextProxies<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static UiDrawProxyOf, &'static GlobalTransform, &'static ViewVisibility, Option<&'static ShapeClip>),
    (With<UiTextProxy>, Without<ShapeIn3d>),
>;

pub(super) type TextBoxes<'w, 's> = Query<'w, 's, TextBox>;

/// What a box's glyphs are drawn from.
pub(super) type TextBox = (
    &'static ComputedNode,
    Option<&'static ComputedTextBlock>,
    &'static TextLayoutInfo,
    Option<&'static TextShadow>,
    Option<&'static EditableText>,
    Option<&'static TextCursorStyle>,
    Option<&'static PlaceholderColor>,
);

/// One set of a box's glyphs, drawn in one go: the shadow, the text, a
/// field's placeholder.
pub(super) struct GlyphPass<'a> {
    /// From the glyphs' frame (the content box's top-left, y down, in the
    /// box's own pixels) to the box's top-left: across to the content box,
    /// back by how far a field has scrolled, along by a shadow's offset.
    pub shift: Vec2,
    /// How far in front of the box's text it draws: a shadow sits a hair
    /// behind.
    pub nudge: f32,
    pub glyphs: &'a [PositionedGlyph],
}

/// Hand each set of a box's glyphs to `draw`, bottom first, with the colour
/// each glyph is drawn in, as bevy_ui colours it. Shared by the 2D sprites
/// here and the meshes on a sign (`sign_text`), so the two cannot drift.
pub(super) fn glyph_passes(
    item: bevy::ecs::query::QueryItem<'_, '_, TextBox>,
    own_colour: Color,
    colour_of: impl Fn(Entity) -> Option<Color>,
    mut draw: impl FnMut(GlyphPass, &dyn Fn(&PositionedGlyph) -> LinearRgba),
) {
    let (computed, block, layout, shadow, field, cursor_style, placeholder_colour) = item;
    let scroll = field.map_or(Vec2::ZERO, |f| f.viewport.offset);
    let shift = computed.content_box().min - scroll;
    let scale = 1.0 / computed.inverse_scale_factor.max(1e-6);

    if let Some(shadow) = shadow.filter(|s| s.color.alpha() > 0.0) {
        let colour = LinearRgba::from(shadow.color);
        let pass = GlyphPass { shift: shift + shadow.offset * scale, nudge: -1e-4, glyphs: &layout.glyphs };
        draw(pass, &|_| colour);
    }

    let selected = cursor_style.and_then(|s| s.selected_text_color).map(LinearRgba::from);
    let text_colour = |glyph: &PositionedGlyph| {
        if !glyph.atlas_info.is_alpha_mask {
            return LinearRgba::WHITE;
        }
        if let Some(selected) = selected {
            // As bevy_ui decides it: the glyph lies wholly in a selection.
            let r = Rect::from_center_size(glyph.position, glyph.atlas_info.rect.size());
            if layout.selection_rects.iter().any(|s| s.contains(r.min) && s.contains(r.max)) {
                return selected;
            }
        }
        match block {
            Some(block) => block
                .entities()
                .get(glyph.section_index as usize)
                .and_then(|t| colour_of(t.entity))
                .map(LinearRgba::from)
                .unwrap_or_default(),
            None => LinearRgba::from(own_colour),
        }
    };
    draw(GlyphPass { shift, nudge: 0.0, glyphs: &layout.glyphs }, &text_colour);

    if field.is_some() && !layout.placeholder_glyphs.is_empty() {
        let colour = LinearRgba::from(PlaceholderColor::resolve(placeholder_colour, own_colour));
        // A colour glyph keeps its colours but shares the hint's fade.
        let colour_glyph = LinearRgba::WHITE.with_alpha(colour.alpha);
        draw(GlyphPass { shift, nudge: 0.0, glyphs: &layout.placeholder_glyphs }, &|glyph| {
            if glyph.atlas_info.is_alpha_mask { colour } else { colour_glyph }
        });
    }
}

fn extract_ui_text(
    mut commands: Commands,
    mut sprites: ResMut<ExtractedSprites>,
    mut slices: ResMut<ExtractedSlices>,
    proxies: Extract<TextProxies>,
    boxes: Extract<TextBoxes>,
    colours: Extract<Query<&TextColor>>,
) {
    for (proxy, of, global, view_visibility, clip) in proxies.iter() {
        if !view_visibility.get() {
            continue;
        }
        let Ok(item) = boxes.get(of.0) else {
            continue;
        };
        // A box with no size is not drawn, as `paint` decides for its shapes.
        // The proxy's visibility cannot say so in time: it was worked out
        // earlier in the frame, before `paint` hid it, and on the frame a
        // `show` condition hides a box its text is laid out again at zero
        // width at the corner, so that frame drew it one word to a line over
        // whatever was there.
        if item.0.is_empty() {
            continue;
        }
        // y turned over, then the box's place.
        let base = *global * GlobalTransform::from_scale(Vec3::new(1.0, -1.0, 1.0));
        let clip = clip.map(|c| c.0);
        let own_colour = colours.get(of.0).map(|c| c.0).unwrap_or(Color::WHITE);
        glyph_passes(item, own_colour, |e| colours.get(e).ok().map(|c| c.0), |pass, colour_of| {
            let at = Placed { proxy, base, shift: pass.shift, nudge: pass.nudge, clip };
            push_glyphs(&mut commands, &mut sprites, &mut slices, &at, pass.glyphs, colour_of);
        });
    }
}

/// Where one set of a box's glyphs goes in the world.
struct Placed {
    proxy: Entity,
    base: GlobalTransform,
    shift: Vec2,
    nudge: f32,
    clip: Option<Rect>,
}

/// Add a box's glyphs to the frame, one sprite per run of glyphs sharing a
/// colour and an atlas page.
fn push_glyphs(
    commands: &mut Commands,
    sprites: &mut ExtractedSprites,
    slices: &mut ExtractedSlices,
    at: &Placed,
    glyphs: &[PositionedGlyph],
    colour_of: &dyn Fn(&PositionedGlyph) -> LinearRgba,
) {
    let t = at.shift;
    let transform = at.base * GlobalTransform::from_translation(Vec3::new(t.x, t.y, at.nudge));
    let mut start = slices.slices.len();
    let mut run = None;
    let mut flush = |run: Option<(LinearRgba, AssetId<Image>)>, start: usize, end: usize| {
        let Some((color, texture)) = run.filter(|_| end > start) else {
            return;
        };
        let render_entity = commands.spawn(TemporaryRenderEntity::default()).id();
        sprites.sprites.push(ExtractedSprite {
            main_entity: at.proxy,
            render_entity,
            transform,
            color,
            image_handle_id: texture,
            flip_y: true,
            kind: ExtractedSpriteKind::Slices { indices: start..end },
        });
    };
    for glyph in glyphs {
        let key = (colour_of(glyph), glyph.atlas_info.texture);
        if run.is_some_and(|r| r != key) {
            let end = slices.slices.len();
            flush(run, start, end);
            start = end;
        }
        run = Some(key);
        let size = glyph.atlas_info.rect.size();
        let inside = at.clip.is_none_or(|clip| {
            let centre = transform.transform_point(glyph.position.extend(0.0)).truncate();
            let half = size * 0.5 * transform.scale().truncate().abs();
            !clip.intersect(Rect::from_center_half_size(centre, half)).is_empty()
        });
        if inside {
            slices.slices.push(ExtractedSlice { offset: glyph.position, rect: glyph.atlas_info.rect, size });
        }
    }
    flush(run, start, slices.slices.len());
}
