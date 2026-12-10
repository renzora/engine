//! The text on a world canvas in mesh mode, as SDF glyph meshes on its plane.
//!
//! A mesh-mode canvas's boxes are drawn by `draw2d::paint`, as the same shapes
//! a screen menu is drawn with, lying on the canvas in the 3D scene. Its text
//! cannot come along: `draw2d::text` hands bevy_ui's glyphs to the sprite
//! renderer, which draws only in 2D. So each text node is built here by
//! [`build_text_mesh`], the same SDF glyph-mesh builder the 3D Text entity
//! uses, as a child mesh placed at the node's position.
//!
//! The glyph meshes are sorted from the canvas's centre, as its shapes are
//! (see [`ShapeIn3d`](renzora_ui_api::shape::ShapeIn3d)), with no bias. Every
//! shape on the sign sorts below zero, so the text draws over all of them
//! from any angle. The one cost is that a box covering text (a dropdown open
//! over a label) does not hide it.
//!
//! ## Only rebuild on change
//!
//! Recreating meshes, materials and atlas strips is not cheap, and despawning
//! text meshes every frame while the render world may still reference them
//! drew freed vertex buffers as garbage triangles. So each canvas stores a
//! hash of the text it last built; a frame whose walk hashes the same touches
//! nothing.

use std::hash::Hasher;

use bevy::camera::visibility::NoFrustumCulling;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::text::{Font, FontAtlasSet, FontCx, FontSize, LayoutCx, RemSize, ScaleCx, TextColor, TextFont, TextPipeline};
use bevy::ui::{ComputedNode, UiGlobalTransform};

use renzora_text_mesh::{build_text_mesh, SdfTextMaterial, WORLD_UNITS_PER_PX};

use super::components::UiCanvas;
use super::world_panel::{canvas_resolution, canvas_size, WorldUiPanelLive, WorldUiPanelOwner};

/// Marks a child entity holding emitted text geometry, so it can be torn down and
/// rebuilt when the panel's content changes.
#[derive(Component)]
pub struct WorldUiTextGeom;

/// The content hash of the text a canvas last emitted. While the walk keeps
/// producing this same hash, the emitter leaves everything as-is (see the
/// module docs). `sync_world_ui_canvases` removes it on any canvas change to
/// force a clean rebuild.
#[derive(Component)]
pub(crate) struct WorldUiMeshBuilt(u64);

pub(crate) fn register(app: &mut App) {
    // Register the shared SDF material + shader. Idempotent: text3d may also
    // call it, and the guard dedupes since both link the same rlib type.
    renzora_text_mesh::ensure_sdf_material(app);
    // It works only on canvases, so with none in the world it has nothing to do.
    app.add_systems(Update, emit_world_ui_text.run_if(any_with_component::<UiCanvas>));
}

/// A text node collected during the walk, built into a mesh only on rebuild.
struct TextNode {
    /// Panel-local centre of the node (world units, pre-child-scale).
    center: Vec2,
    text: String,
    font: bevy::text::FontSource,
    size_px: f32,
    color: LinearRgba,
}

/// Fold a float into the running content hash by its exact bit pattern.
fn hash_f32(h: &mut impl Hasher, f: f32) {
    h.write_u32(f.to_bits());
}

/// Bevy's text pipeline resources, bundled so the emitter stays under the 16
/// system-param cap. [`build_text_mesh`] drives all of these to lay out and
/// rasterize a string (see its signature).
#[derive(SystemParam)]
struct TextCtx<'w> {
    pipeline: ResMut<'w, TextPipeline>,
    fonts: Res<'w, Assets<Font>>,
    atlas_set: ResMut<'w, FontAtlasSet>,
    font_cx: ResMut<'w, FontCx>,
    layout_cx: ResMut<'w, LayoutCx>,
    scale_cx: ResMut<'w, ScaleCx>,
    rem: Res<'w, RemSize>,
}

#[allow(clippy::too_many_arguments)]
fn emit_world_ui_text(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut sdf_materials: ResMut<Assets<SdfTextMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut tcx: TextCtx,
    panels: Query<(Entity, &UiCanvas, Option<&WorldUiPanelLive>, Option<&WorldUiMeshBuilt>)>,
    children: Query<&Children>,
    text_children: Query<(), With<WorldUiTextGeom>>,
    nodes: Query<(
        &ComputedNode,
        &UiGlobalTransform,
        &InheritedVisibility,
        Option<&Text>,
        Option<&TextFont>,
        Option<&TextColor>,
    )>,
) {
    for (entity, canvas, live, built) in &panels {
        if !canvas.is_world() || !canvas.is_mesh_mode() {
            continue;
        }
        // Mesh mode but no template/root (e.g. the template was cleared) → drop any
        // text this canvas had emitted so stale glyphs don't sit on the dark surface
        // `sync_world_ui_canvases` now shows.
        let Some(live) = live else {
            if let Ok(ch) = children.get(entity) {
                for c in ch.iter() {
                    if text_children.get(c).is_ok() {
                        commands.entity(c).despawn();
                    }
                }
            }
            if built.is_some() {
                commands.entity(entity).remove::<WorldUiMeshBuilt>();
            }
            continue;
        };
        let panel_size = canvas_size(canvas);
        let res = canvas_resolution(canvas).as_vec2();
        let scale = panel_size / res; // world units per UI px
        // px (y-down, origin top-left) → panel-local world (centred, y-up).
        let to_local = |px: Vec2| Vec2::new((px.x - res.x * 0.5) * scale.x, -(px.y - res.y * 0.5) * scale.y);

        let mut texts: Vec<TextNode> = Vec::new();

        // Content hash accumulated over the DETERMINISTIC breadth-first walk, so
        // an unchanged layout hashes identically frame to frame.
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        hash_f32(&mut hasher, panel_size.x);
        hash_f32(&mut hasher, panel_size.y);

        // Breadth-first from the panel root: parents before children.
        let mut queue: std::collections::VecDeque<Entity> = std::collections::VecDeque::new();
        queue.push_back(live.ui_root);
        let mut order = 0u32;
        while let Some(n) = queue.pop_front() {
            if let Ok((cn, gt, visible, Some(text), Some(tf), tc)) = nodes.get(n) {
                let center = gt.translation;
                let s = text.0.trim();
                // A node bevy hasn't finished laying out has a non-finite
                // transform, which would emit triangles reaching to infinity.
                if visible.get() && !cn.is_empty() && center.is_finite() && !s.is_empty() {
                    let c = to_local(center);
                    let size_px = match tf.font_size {
                        FontSize::Px(p) => p,
                        _ => tcx.rem.0,
                    };
                    let color = tc.map(|c| c.0.to_linear()).unwrap_or(LinearRgba::WHITE);
                    for b in s.as_bytes() {
                        hasher.write_u8(*b);
                    }
                    for v in [c.x, c.y, size_px, color.red, color.green, color.blue, color.alpha] {
                        hash_f32(&mut hasher, v);
                    }
                    texts.push(TextNode { center: c, text: s.to_string(), font: tf.font.clone(), size_px, color });
                }
            }
            if let Ok(ch) = children.get(n) {
                queue.extend(ch.iter());
            }
            order += 1;
        }

        // Nothing changed since the last build → leave all geometry untouched.
        let hash = hasher.finish();
        if built.map(|b| b.0) == Some(hash) {
            continue;
        }

        if let Ok(ch) = children.get(entity) {
            for c in ch.iter() {
                if text_children.get(c).is_ok() {
                    commands.entity(c).despawn();
                }
            }
        }
        // `build_text_mesh` emits at a fixed WORLD_UNITS_PER_PX; the child's scale
        // maps that onto this panel's px→world scale (so a 24px label is 24px tall
        // on the panel, per axis). A font still loading yields None: leave the
        // hash unset so we retry next frame instead of freezing on missing text.
        let mut all_ready = true;
        let child_scale = Vec3::new(scale.x / WORLD_UNITS_PER_PX, scale.y / WORLD_UNITS_PER_PX, 1.0);
        // Lifted off the sign past the shapes (`draw2d::paint` lifts each box
        // a tenth of a pixel), though with no depth written this only keeps
        // the glyphs from sitting inside a shape's plane.
        let text_base_z = (order as f32 + 2.0) * 0.0005;
        for (i, t) in texts.iter().enumerate() {
            let built = build_text_mesh(
                &mut tcx.pipeline,
                &tcx.fonts,
                &mut tcx.atlas_set,
                &mut images,
                &mut tcx.font_cx,
                &mut tcx.layout_cx,
                &mut tcx.scale_cx,
                tcx.rem.0,
                t.font.clone(),
                &t.text,
                t.size_px,
            );
            let Some((mut mesh, strip)) = built else {
                all_ready = false;
                continue;
            };
            let z = text_base_z + i as f32 * 0.0001;
            let transform = Transform::from_translation(t.center.extend(z)).with_scale(child_scale);
            // Sorted from the canvas's centre (its origin), like its shapes.
            renzora_ui_api::shape::centre_mesh_on(&mut mesh, transform.to_matrix().inverse().transform_point3(Vec3::ZERO));
            let mesh_h = meshes.add(mesh);
            let mat = sdf_materials.add(SdfTextMaterial { color: t.color, atlas: strip });
            commands.spawn((
                Mesh3d(mesh_h),
                MeshMaterial3d(mat),
                transform,
                Visibility::default(),
                // Glyph meshes are tiny and the AABB of scaled generated geometry
                // is culling them in and out with the camera, so never cull.
                NoFrustumCulling,
                // Generated chrome: keep it out of the scene hierarchy AND out of
                // the selection outline (which would trace every glyph as stray
                // dotted lines; see renzora_gizmo::selection_visuals).
                renzora_scene_api::HideInHierarchy,
                WorldUiTextGeom,
                WorldUiPanelOwner(entity),
                ChildOf(entity),
            ));
        }

        if all_ready {
            commands.entity(entity).insert(WorldUiMeshBuilt(hash));
        } else {
            // A font wasn't ready: force a rebuild next frame.
            commands.entity(entity).remove::<WorldUiMeshBuilt>();
        }
    }
}
