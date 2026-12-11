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

use renzora_ui_api::shape::{ShapeClip, ShapeFilter, ShapeIn3d};

use crate::markup::text_fx::{TextGradient, TextOutline};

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
    (
        Entity,
        &'static UiDrawProxyOf,
        &'static GlobalTransform,
        &'static ViewVisibility,
        Option<&'static ShapeClip>,
        Option<&'static ShapeFilter>,
    ),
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
    Option<&'static TextOutline>,
    Option<&'static TextGradient>,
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
    /// A `text_gradient` across the block of text, and the block's size in
    /// the glyphs' frame. The colour handed with the pass is already the
    /// gradient's at each glyph's centre; a drawer that can colour part of a
    /// glyph (the 2D sprites) reads this to colour it row by row instead.
    pub gradient: Option<(&'a TextGradient, Vec2)>,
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
    let (computed, block, layout, shadow, field, cursor_style, placeholder_colour, outline, gradient) = item;
    let scroll = field.map_or(Vec2::ZERO, |f| f.viewport.offset);
    let shift = computed.content_box().min - scroll;
    let scale = 1.0 / computed.inverse_scale_factor.max(1e-6);

    if let Some(shadow) = shadow.filter(|s| s.color.alpha() > 0.0) {
        let colour = LinearRgba::from(shadow.color);
        let pass =
            GlyphPass { shift: shift + shadow.offset * scale, nudge: -1e-4, glyphs: &layout.glyphs, gradient: None };
        draw(pass, &|_| colour);
    }

    // The outline: the glyphs again in a ring round their place, between
    // the shadow and the text.
    if let Some(outline) = outline.filter(|o| o.color.alpha() > 0.0) {
        let colour = LinearRgba::from(outline.color);
        for offset in outline.offsets() {
            let pass = GlyphPass { shift: shift + offset * scale, nudge: -5e-5, glyphs: &layout.glyphs, gradient: None };
            draw(pass, &|_| colour);
        }
    }

    let selected = cursor_style.and_then(|s| s.selected_text_color).map(LinearRgba::from);
    let text_colour = |glyph: &PositionedGlyph| {
        if !glyph.atlas_info.is_alpha_mask {
            return LinearRgba::WHITE;
        }
        if let Some(g) = gradient {
            return g.color_at(glyph.position, layout.size);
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
    let main = GlyphPass { shift, nudge: 0.0, glyphs: &layout.glyphs, gradient: gradient.map(|g| (g, layout.size)) };
    draw(main, &text_colour);

    if field.is_some() && !layout.placeholder_glyphs.is_empty() {
        let colour = LinearRgba::from(PlaceholderColor::resolve(placeholder_colour, own_colour));
        // A colour glyph keeps its colours but shares the hint's fade.
        let colour_glyph = LinearRgba::WHITE.with_alpha(colour.alpha);
        draw(GlyphPass { shift, nudge: 0.0, glyphs: &layout.placeholder_glyphs, gradient: None }, &|glyph| {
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
    for (proxy, of, global, view_visibility, clip, filter) in proxies.iter() {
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
        // The box's `filter` and its ancestors' (see `paint`), as the shader
        // applies it to the shapes.
        let filter = filter.copied().filter(|f| !f.is_identity());
        glyph_passes(item, own_colour, |e| colours.get(e).ok().map(|c| c.0), |pass, colour_of| {
            let at = Placed { proxy, base, shift: pass.shift, nudge: pass.nudge, clip, gradient: pass.gradient, filter };
            push_glyphs(&mut commands, &mut sprites, &mut slices, &at, pass.glyphs, colour_of);
        });
    }
}

/// Where one set of a box's glyphs goes in the world.
struct Placed<'a> {
    proxy: Entity,
    base: GlobalTransform,
    shift: Vec2,
    nudge: f32,
    clip: Option<Rect>,
    gradient: Option<(&'a TextGradient, Vec2)>,
    filter: Option<ShapeFilter>,
}

/// How tall each row a gradient-filled glyph is cut into, in atlas texels.
/// Whole texels, so no row samples across another's edge and leaves a seam;
/// two, so a large title is a few hundred small sprites rather than a
/// thousand, with no step between rows a gradient's colours can show.
const GRADIENT_ROW: f32 = 2.0;

/// One glyph as the pieces it is drawn in: the whole glyph, or with a
/// gradient its rows, each with the part of the atlas it shows, where its
/// centre goes, its size and its colour.
fn glyph_pieces(
    glyph: &PositionedGlyph,
    colour: LinearRgba,
    gradient: Option<(&TextGradient, Vec2)>,
    mut piece: impl FnMut(Rect, Vec2, Vec2, LinearRgba),
) {
    let rect = glyph.atlas_info.rect;
    let size = rect.size();
    let Some((gradient, block)) = gradient.filter(|_| glyph.atlas_info.is_alpha_mask && size.y > GRADIENT_ROW) else {
        piece(rect, glyph.position, size, colour);
        return;
    };
    let top = glyph.position.y - size.y * 0.5;
    let mut y = 0.0;
    while y < size.y {
        let bottom = (y + GRADIENT_ROW).min(size.y);
        let part = Rect::new(rect.min.x, rect.min.y + y, rect.max.x, rect.min.y + bottom);
        let centre = Vec2::new(glyph.position.x, top + (y + bottom) * 0.5);
        piece(part, centre, Vec2::new(size.x, bottom - y), gradient.color_at(centre, block));
        y = bottom;
    }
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
        glyph_pieces(glyph, colour_of(glyph), at.gradient, |rect, offset, size, colour| {
            let colour = match at.filter {
                Some(f) => {
                    let rgb = f.apply(Vec3::new(colour.red, colour.green, colour.blue));
                    LinearRgba::new(rgb.x, rgb.y, rgb.z, colour.alpha)
                }
                None => colour,
            };
            let key = (colour, glyph.atlas_info.texture);
            if run.is_some_and(|r| r != key) {
                let end = slices.slices.len();
                flush(run, start, end);
                start = end;
            }
            run = Some(key);
            let inside = at.clip.is_none_or(|clip| {
                let centre = transform.transform_point(offset.extend(0.0)).truncate();
                let half = size * 0.5 * transform.scale().truncate().abs();
                !clip.intersect(Rect::from_center_half_size(centre, half)).is_empty()
            });
            if inside {
                slices.slices.push(ExtractedSlice { offset, rect, size });
            }
        });
    }
    flush(run, start, slices.slices.len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::text::GlyphAtlasInfo;

    fn glyph(position: Vec2, size: Vec2) -> PositionedGlyph {
        PositionedGlyph {
            position,
            atlas_info: GlyphAtlasInfo {
                texture: AssetId::default(),
                rect: Rect::from_corners(Vec2::new(10.0, 20.0), Vec2::new(10.0, 20.0) + size),
                offset: Vec2::ZERO,
                is_alpha_mask: true,
            },
            section_index: 0,
            line_index: 0,
        }
    }

    #[test]
    fn a_gradient_cuts_a_glyph_into_rows_coloured_down_the_block() {
        let g = TextGradient::parse("linear 180deg #FFFFFF #000000").unwrap();
        // A 10px-tall glyph filling a 10px-tall block.
        let letter = glyph(Vec2::new(5.0, 5.0), Vec2::new(8.0, 10.0));
        let mut rows = Vec::new();
        glyph_pieces(&letter, LinearRgba::RED, Some((&g, Vec2::new(10.0, 10.0))), |rect, centre, size, colour| {
            rows.push((rect, centre, size, colour));
        });
        assert_eq!(rows.len(), 5);
        // Together they are the glyph, top to bottom, with no gap.
        assert_eq!(rows[0].0.min, Vec2::new(10.0, 20.0));
        assert_eq!(rows[4].0.max, Vec2::new(18.0, 30.0));
        assert!(rows.windows(2).all(|w| w[0].0.max.y == w[1].0.min.y));
        assert_eq!(rows[0].1, Vec2::new(5.0, 1.0));
        // Lighter at the top than at the foot.
        assert!(rows[0].3.red > rows[4].3.red);
    }

    #[test]
    fn without_a_gradient_a_glyph_is_one_piece_in_its_colour() {
        let letter = glyph(Vec2::new(5.0, 5.0), Vec2::new(8.0, 10.0));
        let mut pieces = Vec::new();
        glyph_pieces(&letter, LinearRgba::RED, None, |_, _, _, colour| pieces.push(colour));
        assert_eq!(pieces, vec![LinearRgba::RED]);
    }
}
