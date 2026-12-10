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

use bevy::camera::visibility::{add_visibility_class, VisibilityClass};
use bevy::color::LinearRgba;
use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::render::sync_world::TemporaryRenderEntity;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use bevy::sprite_render::{ExtractedSlice, ExtractedSlices, ExtractedSprite, ExtractedSpriteKind, ExtractedSprites};
use bevy::text::{ComputedTextBlock, TextColor, TextLayoutInfo};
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
    (&'static ComputedNode, &'static ComputedTextBlock, &'static TextLayoutInfo, Option<&'static TextShadow>),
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
        let Ok((computed, block, layout, shadow)) = boxes.get(of.0) else {
            continue;
        };
        // From the glyphs' frame (the content box's top-left, y down, in the
        // box's own pixels) to the world: across to the content box, y turned
        // over, then the box's place.
        let to_box = Affine2::from_translation(computed.content_box().min);
        let base = *global * GlobalTransform::from_scale(Vec3::new(1.0, -1.0, 1.0));
        let clip = clip.map(|c| c.0);
        let scale = 1.0 / computed.inverse_scale_factor.max(1e-6);

        if let Some(shadow) = shadow.filter(|s| s.color.alpha() > 0.0) {
            // Behind the text, a hair nearer the box than its glyphs.
            let shifted = Affine2::from_translation(shadow.offset * scale) * to_box;
            let colour = LinearRgba::from(shadow.color);
            push_glyphs(&mut commands, &mut sprites, &mut slices, proxy, base, shifted, -1e-4, layout, clip, |_| colour);
        }
        push_glyphs(&mut commands, &mut sprites, &mut slices, proxy, base, to_box, 0.0, layout, clip, |section| {
            block
                .entities()
                .get(section as usize)
                .and_then(|t| colours.get(t.entity).ok())
                .map(|c| LinearRgba::from(c.0))
                .unwrap_or_default()
        });
    }
}

/// Add a box's glyphs to the frame, one sprite per run of glyphs sharing a
/// colour and an atlas page.
#[allow(clippy::too_many_arguments)]
fn push_glyphs(
    commands: &mut Commands,
    sprites: &mut ExtractedSprites,
    slices: &mut ExtractedSlices,
    proxy: Entity,
    base: GlobalTransform,
    to_box: Affine2,
    nudge: f32,
    layout: &TextLayoutInfo,
    clip: Option<Rect>,
    colour_of: impl Fn(u32) -> LinearRgba,
) {
    let t = to_box.translation;
    let transform = base * GlobalTransform::from_translation(Vec3::new(t.x, t.y, nudge));
    let mut start = slices.slices.len();
    let glyphs = &layout.glyphs;
    for (i, glyph) in glyphs.iter().enumerate() {
        let size = glyph.atlas_info.rect.size();
        let inside = clip.is_none_or(|clip| {
            let centre = transform.transform_point(glyph.position.extend(0.0)).truncate();
            let half = size * 0.5 * transform.scale().truncate().abs();
            !clip.intersect(Rect::from_center_half_size(centre, half)).is_empty()
        });
        if inside {
            slices.slices.push(ExtractedSlice { offset: glyph.position, rect: glyph.atlas_info.rect, size });
        }
        let run_ends = glyphs.get(i + 1).is_none_or(|next| {
            next.section_index != glyph.section_index || next.atlas_info.texture != glyph.atlas_info.texture
        });
        let end = slices.slices.len();
        if run_ends && end > start {
            let render_entity = commands.spawn(TemporaryRenderEntity::default()).id();
            sprites.sprites.push(ExtractedSprite {
                main_entity: proxy,
                render_entity,
                transform,
                color: colour_of(glyph.section_index),
                image_handle_id: glyph.atlas_info.texture,
                flip_y: true,
                kind: ExtractedSpriteKind::Slices { indices: start..end },
            });
            start = end;
        }
    }
}
