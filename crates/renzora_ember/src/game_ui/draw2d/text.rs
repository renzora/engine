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

use bevy::asset::AssetId;
use bevy::camera::visibility::{add_visibility_class, VisibilityClass};
use bevy::color::LinearRgba;
use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::render::sync_world::TemporaryRenderEntity;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::sprite_render::{ExtractedSlice, ExtractedSlices, ExtractedSprite, ExtractedSpriteKind, ExtractedSprites};
use bevy::text::{
    ComputedTextBlock, EditableText, PlaceholderColor, PositionedGlyph, TextColor, TextCursorStyle, TextLayoutInfo,
};
use bevy::ui::widget::TextShadow;
use bevy::ui::ComputedNode;

use renzora_ui_api::shape::ShapeClip;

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

type TextProxies<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static UiDrawProxyOf, &'static GlobalTransform, &'static ViewVisibility, Option<&'static ShapeClip>),
    With<UiTextProxy>,
>;

type TextBoxes<'w, 's> = Query<
    'w,
    's,
    (
        &'static ComputedNode,
        Option<&'static ComputedTextBlock>,
        &'static TextLayoutInfo,
        Option<&'static TextShadow>,
        Option<&'static EditableText>,
        Option<&'static TextCursorStyle>,
        Option<&'static PlaceholderColor>,
    ),
>;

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
        let Ok((computed, block, layout, shadow, field, cursor_style, placeholder_colour)) = boxes.get(of.0) else {
            continue;
        };
        // From the glyphs' frame (the content box's top-left, y down, in the
        // box's own pixels) to the world: across to the content box, back by
        // how far a field has scrolled, y turned over, then the box's place.
        let scroll = field.map_or(Vec2::ZERO, |f| f.viewport.offset);
        let to_box = Affine2::from_translation(computed.content_box().min - scroll);
        let base = *global * GlobalTransform::from_scale(Vec3::new(1.0, -1.0, 1.0));
        let clip = clip.map(|c| c.0);
        let scale = 1.0 / computed.inverse_scale_factor.max(1e-6);
        let own_colour = colours.get(of.0).map(|c| c.0).unwrap_or(Color::WHITE);

        if let Some(shadow) = shadow.filter(|s| s.color.alpha() > 0.0) {
            // Behind the text, a hair nearer the box than its glyphs.
            let shifted = Affine2::from_translation(shadow.offset * scale) * to_box;
            let colour = LinearRgba::from(shadow.color);
            let at = Placed { proxy, base, to_box: shifted, nudge: -1e-4, clip };
            push_glyphs(&mut commands, &mut sprites, &mut slices, &at, &layout.glyphs, |_| colour);
        }

        let at = Placed { proxy, base, to_box, nudge: 0.0, clip };
        let selected = cursor_style.and_then(|s| s.selected_text_color).map(LinearRgba::from);
        push_glyphs(&mut commands, &mut sprites, &mut slices, &at, &layout.glyphs, |glyph| {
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
                    .and_then(|t| colours.get(t.entity).ok())
                    .map(|c| LinearRgba::from(c.0))
                    .unwrap_or_default(),
                None => LinearRgba::from(own_colour),
            }
        });

        if field.is_some() && !layout.placeholder_glyphs.is_empty() {
            let colour = LinearRgba::from(PlaceholderColor::resolve(placeholder_colour, own_colour));
            // A colour glyph keeps its colours but shares the hint's fade.
            let colour_glyph = LinearRgba::WHITE.with_alpha(colour.alpha);
            push_glyphs(&mut commands, &mut sprites, &mut slices, &at, &layout.placeholder_glyphs, |glyph| {
                if glyph.atlas_info.is_alpha_mask { colour } else { colour_glyph }
            });
        }
    }
}

/// Where one set of a box's glyphs goes in the world.
struct Placed {
    proxy: Entity,
    base: GlobalTransform,
    to_box: Affine2,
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
    colour_of: impl Fn(&PositionedGlyph) -> LinearRgba,
) {
    let t = at.to_box.translation;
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
