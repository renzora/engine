//! Native (bevy_ui) 2D viewport chrome — rulers, selection outline + resize
//! handles, and the cursor-coordinate readout (published to the status bar's
//! left side via [`Cursor2dReadout`], not drawn beside the pointer).
//!
//! This is the screen-space half of the 2D editor: the world-space grid lives
//! in `renzora_gizmo::grid_2d` (drawn into the offscreen image *under* the
//! sprites), while everything here is painted *over* the rendered viewport as
//! flat, root-level absolute UI nodes in window coordinates — the same approach
//! `modal_hud` uses. We do it in `renzora_viewport` (not the gizmo crate)
//! for two reasons: Bevy's 2D gizmos can't draw text (rulers need tick labels),
//! and gizmos render at z=0 *beneath* sprites, whereas selection handles must
//! sit on top of whatever they're framing.
//!
//! Geometry comes from each viewport's own 2D camera (`ViewportCamera2d`)
//! projected through that slot's panel rect, so the rulers are drawn for every
//! open 2D viewport and each tracks its own pan/zoom. Selection chrome stays on
//! the focused slot (where the picker hit-tests). The whole thing is rebuilt
//! every frame (cheap — a few dozen nodes per viewport) and gated on 2D view +
//! edit mode, so it never bleeds into 3D or the runtime view.

use bevy::prelude::*;
use bevy::sprite::Sprite;
use bevy::text::FontSource;
use bevy::math::Affine2;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;

use renzora_viewport_api::{
    ViewportBoxSelect2d, ViewportSettings, ViewportView, Viewports, VIEWPORT_COUNT,
};
use renzora_scene_api::{EditorCamera2d, Node2d, PickBounds2d, ViewportCamera2d};
use renzora_project_api::PlayModeState;
use renzora_editor_framework::EditorSelection;
use renzora_ember::font::{ui_font, EmberFonts};

/// Marker on every top-level node the 2D overlay spawns, so the whole thing
/// can be cleared in one query each frame before it's rebuilt. Holds the
/// viewport slot it was drawn for (see [`follow_panel_layout`]).
#[derive(Component)]
struct Overlay2dPart(usize);

/// The panel rect, logical px `(top-left, size)`, each slot's chrome was built
/// against this frame. That rect comes from the previous frame's layout (the
/// panel reports what it was laid out to), so [`follow_panel_layout`] compares
/// it with this frame's and moves the chrome across.
#[derive(Resource, Default)]
struct OverlayBuiltRects([Option<(Vec2, Vec2)>; VIEWPORT_COUNT]);

/// The cursor's 2D world coordinates, published for the status bar. `None`
/// whenever there's nothing meaningful to show (not in 2D view, pointer off
/// the panel, play mode). Lives here — not computed by the status item's
/// `render(&World)` — because projecting cursor→world needs the editor 2D
/// camera query, which a `&World` snapshot fn can't run.
#[derive(Resource, Default)]
struct Cursor2dReadout(Option<Vec2>);

/// Status-bar segment: `⌖ 128, -64` on the left while the cursor is over the
/// 2D viewport. Empty (item hidden) otherwise.
fn cursor_status_segments(world: &World) -> Vec<renzora_shell_api::ShellStatusSegment> {
    const MUTED: [u8; 3] = [150, 150, 164];
    let Some(pos) = world.get_resource::<Cursor2dReadout>().and_then(|r| r.0) else {
        return Vec::new();
    };
    vec![renzora_shell_api::ShellStatusSegment::new(
        "crosshair",
        format!("{:.0}, {:.0}", pos.x, pos.y),
        MUTED,
    )]
}

/// The focused 2D camera's orthographic scale, published for the status bar's
/// zoom readout. `None` outside 2D edit mode (item hidden). Lives in a resource
/// for the same reason as [`Cursor2dReadout`]: reading the camera's `Projection`
/// needs a query the status item's `render(&World)` snapshot fn can't run.
#[derive(Resource, Default)]
struct Zoom2dReadout(Option<f32>);

/// Status-bar segment: `🔍 100%`, sitting just to the right of the cursor
/// coordinate readout (order -19 vs -20). Shown whenever the 2D view is active
/// (the zoom label moved here from the viewport toolbar); empty otherwise. Scale
/// 1.0 reads as 100%; zooming in (smaller scale) grows the percentage.
fn zoom_status_segments(world: &World) -> Vec<renzora_shell_api::ShellStatusSegment> {
    const MUTED: [u8; 3] = [150, 150, 164];
    let Some(scale) = world.get_resource::<Zoom2dReadout>().and_then(|r| r.0) else {
        return Vec::new();
    };
    if scale <= 0.0 {
        return Vec::new();
    }
    let pct = (100.0 / scale).round() as i32;
    vec![renzora_shell_api::ShellStatusSegment::new(
        "magnifying-glass",
        format!("{pct}%"),
        MUTED,
    )]
}

/// Publish the focused 2D camera's zoom for [`zoom_status_segments`]. `None`
/// outside 2D edit mode so the segment disappears there.
fn publish_zoom_2d(
    mut readout: ResMut<Zoom2dReadout>,
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    camera: Query<&Projection, With<EditorCamera2d>>,
) {
    let in_2d = settings.is_some_and(|s| s.viewport_view == ViewportView::Two);
    let editing = !play.is_some_and(|p| p.is_in_play_mode());
    let want = if in_2d && editing {
        match camera.single() {
            Ok(Projection::Orthographic(o)) => Some(o.scale),
            _ => None,
        }
    } else {
        None
    };
    if readout.0 != want {
        readout.0 = want;
    }
}

/// Thickness of the ruler bars, in window pixels.
pub(crate) const RULER: f32 = 18.0;
/// Target spacing between labelled ruler ticks, in window pixels. The actual
/// step is rounded to a 1-2-5 sequence so labels land on readable values.
const TICK_TARGET_PX: f32 = 80.0;
/// Side length of the square resize handles, in window pixels. Matches the
/// `HANDLE_HIT_RADIUS` the picker uses so what you see is what you can grab.
const HANDLE_PX: f32 = 9.0;

/// Z-band for the 2D overlay chrome, *relative to the container the viewport
/// is docked in* (see [`viewport_z_base`]). Must sit above the dock content
/// (the rendered viewport image, node-graph parts at 0-10) but BELOW the global
/// bottom panel (100) when that panel overlays the workspace, and below every
/// popup/menu (500-700), so an open toolbar dropdown paints over the rulers.
///
/// The rulers used to be absolute at 100-102: a tie with the bottom panel that
/// they won on tree order, so in Overlay mode the left ruler and its labels
/// painted straight down over the Terminal/Assets panel covering the viewport.
///
/// Selection chrome sits BELOW the ruler bars: the outline of a selection
/// near the panel edge slides *under* the rulers instead of striping across
/// them (the rulers are frame chrome; nothing in-world may paint over them).
/// Within the selection-chrome container, handles stack above outlines by
/// child order (they're spawned after).
const Z_SELECTION: i32 = 50;
const Z_RULER_BAR: i32 = 60;
const Z_RULER_TICK: i32 = 61;
const Z_RULER_LABEL: i32 = 62;

/// Stacking base for one viewport slot's chrome: the highest `GlobalZIndex`
/// claimed by the viewport node or any ancestor. The chrome is spawned at the
/// window root (it is positioned in window coordinates), so it can't inherit
/// its host's depth the way the viewport image does. 0 in the main dock; the
/// bottom panel's tier when the viewport is docked inside it, a floating dock
/// window's when torn off. Same walk as ember's `z_tier_rebase`.
fn viewport_z_base(
    slot: usize,
    vp_nodes: &Query<(Entity, &crate::panel::NativeViewport)>,
    parents: &Query<&ChildOf>,
    depths: &Query<&GlobalZIndex, Without<Overlay2dPart>>,
) -> i32 {
    let Some((node, _)) = vp_nodes.iter().find(|(_, v)| v.0 == slot) else {
        return 0;
    };
    let mut base = depths.get(node).map(|z| z.0).unwrap_or(0).max(0);
    let mut cur = node;
    while let Ok(c) = parents.get(cur) {
        cur = c.parent();
        if let Ok(z) = depths.get(cur) {
            base = base.max(z.0);
        }
    }
    base
}

/// Distance of the rotate handle above the selection's top-center handle, in
/// window pixels. Matches `picker_2d::ROTATE_HANDLE_OFFSET_PX` so the drawn
/// handle is exactly where the picker hit-tests it.
const ROTATE_HANDLE_OFFSET_PX: f32 = 22.0;

/// Accent colour for selection chrome (matches the 3D outline orange).
const ACCENT: Color = Color::srgb(1.0, 0.6, 0.1);
/// [`ACCENT`] lightened, for the rotate button under the cursor.
const ACCENT_HOVER: Color = Color::srgb(1.0, 0.75, 0.35);
/// Diameter of the rotate button, in window pixels: big enough to read its
/// icon at a glance, matching the picker's grab radius round it
/// (`picker_2d::ROTATE_BUTTON_RADIUS`).
const ROTATE_BUTTON_PX: f32 = 28.0;
/// The selection outline's thickness, in window pixels: one selected object,
/// and each member of a multi-selection (drawn fainter inside the group frame).
const OUTLINE_PX: f32 = 2.5;
const OUTLINE_MULTI_PX: f32 = 1.5;

pub(crate) fn register(app: &mut App) {
    use renzora_shell_api::RenzoraShellExt;
    // Not gated on `in_two_view`/`not_in_play_mode`: the system must run every
    // frame so it can *clear* its overlay when the view leaves 2D (otherwise the
    // last frame's rulers/handles linger in the 3D/UI/play views). It draws only
    // while actually in 2D edit mode — see the guard inside.
    app.init_resource::<Cursor2dReadout>();
    app.init_resource::<renzora_viewport_api::outline::SpriteOutlines>();
    app.init_resource::<Zoom2dReadout>();
    // In `Update`, after the 2D camera has moved this frame. It once ran in
    // `PostUpdate` to read fresh `GlobalTransform`s, and the chrome it rebuilds
    // every frame stopped drawing at all: the selection box and rulers vanished.
    // The camera's pose is read from its `Transform` instead (see
    // `render_overlay_2d`), which the controller has already written.
    app.add_systems(
        Update,
        (
            publish_zoom_2d,
            render_overlay_2d
                .after(renzora_viewport_api::Camera2dControlSystems)
                // This frame's image size (see the projection in
                // `render_overlay_2d`).
                .after(crate::resolve_viewport_slots),
        )
            .run_if(in_state(renzora_editor_framework::SplashState::Editor)),
    );
    app.init_resource::<OverlayBuiltRects>().add_systems(
        PostUpdate,
        follow_panel_layout
            .after(bevy::ui::UiSystems::Layout)
            .before(bevy::ui::UiSystems::Clipping)
            .before(bevy::ui::UiSystems::Stack)
            .run_if(in_state(renzora_editor_framework::SplashState::Editor)),
    );
    // Cursor world coordinates live in the status bar's left side (next to
    // "Ready"), not floating beside the pointer — a label glued to the cursor
    // sits exactly where the user is looking/working.
    app.register_shell_status_item(renzora_shell_api::ShellStatusItem {
        id: "cursor-2d",
        align: renzora_shell_api::ShellStatusAlign::Left,
        order: -20,
        render: cursor_status_segments,
    });
    // The 2D zoom percentage, immediately to the right of the cursor readout
    // (order -19 > -20). Moved here from the viewport toolbar.
    app.register_shell_status_item(renzora_shell_api::ShellStatusItem {
        id: "zoom-2d",
        align: renzora_shell_api::ShellStatusAlign::Left,
        order: -19,
        render: zoom_status_segments,
    });
}

/// One viewport panel's screen rect + render-image size — the projection
/// context for the ruler/overlay maths. Built per slot from [`Viewports`] so the
/// overlay can be drawn for every open 2D viewport, not just the focused one.
#[derive(Clone, Copy)]
struct Panel2d {
    screen_position: Vec2,
    screen_size: Vec2,
}

/// Project a world-space point to window pixels through the 2D camera + panel
/// rect. Returns `None` if the point is off-screen or the panel has no size.
fn world_to_window(
    camera: &Camera,
    cam_gt: &GlobalTransform,
    panel: &Panel2d,
    world: Vec2,
) -> Option<Vec2> {
    // Through normalized device coordinates straight onto the panel rect: the
    // view's image always fills that rect, so this is right at any image
    // size. Scaling viewport pixels by `screen_size / current_size` went wrong
    // while a dock divider was being dragged, when the render image (which the
    // camera projects into) had not caught up with `current_size` yet, and
    // the selection box slid off the object until the drag stopped.
    if panel.screen_size.x <= 0.0 || panel.screen_size.y <= 0.0 {
        return None;
    }
    let ndc = camera.world_to_ndc(cam_gt, world.extend(0.0))?;
    let p = Vec2::new((ndc.x + 1.0) * 0.5 * panel.screen_size.x, (1.0 - ndc.y) * 0.5 * panel.screen_size.y);
    Some(p + panel.screen_position)
}

/// Put each viewport's chrome on the panel where this frame laid it out.
///
/// The chrome is built in `Update` from the panel rect the viewport reported,
/// and the viewport can only report the rect it was laid out to last frame.
/// While the window or a dock divider is being dragged the panel moves on
/// every frame, and its picture (stretched to fill the panel) moved with this
/// frame's layout while the rulers and the selection outline stayed on last
/// frame's rect: the grid slid off the ruler ticks and the outline off the
/// object, then both snapped back when the resize stopped.
///
/// Building the chrome after layout is not possible (a node spawned then is not
/// laid out until the next frame, and the overlay is rebuilt every frame), so
/// this runs straight after layout instead and maps everything drawn for the
/// old rect onto the new one: the same stretch the picture got. It is a no-op
/// on every frame the panel has not moved.
fn follow_panel_layout(
    built: Res<OverlayBuiltRects>,
    panels: Query<(&ComputedNode, &UiGlobalTransform, &crate::panel::NativeViewport)>,
    parts: Query<(Entity, &Overlay2dPart)>,
    children: Query<&Children>,
    mut transforms: Query<&mut UiGlobalTransform, Without<crate::panel::NativeViewport>>,
) {
    let mut maps: [Option<Affine2>; VIEWPORT_COUNT] = [None; VIEWPORT_COUNT];
    for (node, ugt, vp) in &panels {
        let (Some(Some((old_min, old_size))), Some(map)) = (built.0.get(vp.0), maps.get_mut(vp.0)) else {
            continue;
        };
        // Both rects in physical px, the space `UiGlobalTransform` is in.
        let scale = 1.0 / node.inverse_scale_factor();
        let new_size = node.size();
        let new_min = ugt.translation - new_size * 0.5;
        let (old_min, old_size) = (*old_min * scale, *old_size * scale);
        if new_size.x < 1.0 || old_size.x < 1.0 || new_size.y < 1.0 || old_size.y < 1.0 {
            continue;
        }
        if (new_min - old_min).abs().max_element() < 0.01 && (new_size - old_size).abs().max_element() < 0.01 {
            continue;
        }
        *map = Some(
            Affine2::from_translation(new_min)
                * Affine2::from_scale(new_size / old_size)
                * Affine2::from_translation(-old_min),
        );
    }
    if maps.iter().all(Option::is_none) {
        return;
    }
    let mut stack = Vec::new();
    for (root, part) in &parts {
        let Some(Some(map)) = maps.get(part.0) else { continue };
        stack.push(root);
        while let Some(e) = stack.pop() {
            if let Ok(mut t) = transforms.get_mut(e) {
                *t = UiGlobalTransform::from(*map * t.affine());
            }
            if let Ok(kids) = children.get(e) {
                stack.extend(kids.iter());
            }
        }
    }
}

/// Inverse of [`world_to_window`]: window pixels → 2D world space.
fn window_to_world(
    camera: &Camera,
    cam_gt: &GlobalTransform,
    panel: &Panel2d,
    win: Vec2,
) -> Option<Vec2> {
    if panel.screen_size.x <= 0.0 || panel.screen_size.y <= 0.0 {
        return None;
    }
    let in_rect = (win - panel.screen_position) / panel.screen_size;
    let ndc = Vec3::new(in_rect.x * 2.0 - 1.0, 1.0 - in_rect.y * 2.0, 0.0);
    camera.ndc_to_world(cam_gt, ndc).map(|w| w.truncate())
}

/// Ruler tick step: normally the 1-2-5 "nice" spacing, but while the 2D grid
/// is shown, a power-of-two multiple (or subdivision) of the grid size — so
/// every labelled tick lands exactly on a grid line and the ruler never reads
/// as misaligned with the grid. Subdivisions (negative powers) still align:
/// grid lines sit on multiples of the grid size, which are multiples of any
/// `size / 2ᵏ` step.
fn ruler_step(raw: f32, grid_size: Option<f32>) -> f32 {
    let Some(grid) = grid_size.filter(|g| *g > 0.0) else {
        return nice_step(raw);
    };
    if raw <= 0.0 || raw.is_nan() {
        return grid;
    }
    let level = (raw / grid).log2().ceil().clamp(-6.0, 32.0);
    grid * 2f32.powf(level)
}

/// Round a raw spacing to the nearest 1-2-5×10ⁿ value so ruler ticks land on
/// human-readable world coordinates regardless of zoom.
fn nice_step(raw: f32) -> f32 {
    if raw <= 0.0 || raw.is_nan() {
        return 1.0;
    }
    let pow = 10f32.powf(raw.log10().floor());
    let frac = raw / pow;
    let mult = if frac < 1.5 {
        1.0
    } else if frac < 3.0 {
        2.0
    } else if frac < 7.0 {
        5.0
    } else {
        10.0
    };
    mult * pow
}

/// A sprite's effective render size in world units (custom_size → atlas rect →
/// native image size). `None` while the image is still loading.
fn sprite_size(sprite: &Sprite, images: &Assets<Image>) -> Option<Vec2> {
    if let Some(c) = sprite.custom_size {
        return Some(c);
    }
    if let Some(r) = sprite.rect {
        return Some(r.size());
    }
    let img = images.get(&sprite.image)?;
    Some(img.size_f32())
}

/// Format a world coordinate for a ruler label: whole numbers when the step is
/// ≥ 1, otherwise enough decimals to distinguish adjacent ticks.
fn fmt_coord(v: f32, step: f32) -> String {
    if step >= 1.0 {
        format!("{}", v.round() as i64)
    } else if step >= 0.1 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

#[allow(clippy::too_many_arguments)]
fn render_overlay_2d(
    mut commands: Commands,
    mut readout: ResMut<Cursor2dReadout>,
    existing: Query<Entity, With<Overlay2dPart>>,
    viewports: Option<Res<Viewports>>,
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    fonts: Option<Res<EmberFonts>>,
    selection: Option<Res<EditorSelection>>,
    box_select: Option<Res<ViewportBoxSelect2d>>,
    images: Res<Assets<Image>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras_2d: Query<(&ViewportCamera2d, &Camera, &Transform, &Projection)>,
    sprites: Query<(&GlobalTransform, &Sprite)>,
    node2ds: Query<(&GlobalTransform, Option<&PickBounds2d>, Option<&renzora_scene_api::PickOutline2d>), With<Node2d>>,
    // Tupled: the system sits at bevy's 16-param cap, so the collider-edit and
    // y-sort chrome inputs share one slot, as do the stacking-base lookups.
    (collider_edit, shapes, ysorts, vp_nodes, parents, depths): (
        Option<Res<renzora_physics::ColliderEditMode>>,
        Query<&renzora_physics::CollisionShapeData>,
        Query<&renzora_scene_api::YSort>,
        Query<(Entity, &crate::panel::NativeViewport)>,
        Query<&ChildOf>,
        Query<&GlobalZIndex, Without<Overlay2dPart>>,
    ),
    (outlines, mouse, mut built): (
        Res<renzora_viewport_api::outline::SpriteOutlines>,
        Res<ButtonInput<MouseButton>>,
        ResMut<OverlayBuiltRects>,
    ),
) {
    // Clear last frame's overlay first — unconditionally, so switching away from
    // 2D (or entering play) removes the rulers/handles instead of leaving them
    // stuck on screen. Same story for the status-bar coordinate readout: it's
    // cleared here and only re-published when the cursor section below runs.
    for e in &existing {
        commands.entity(e).despawn();
    }
    if readout.0.is_some() {
        readout.0 = None;
    }
    // Filled in below for each slot drawn, so a slot drawn nothing this frame
    // is not moved by `follow_panel_layout`.
    built.0 = [None; VIEWPORT_COUNT];

    // Selection outline/handles follow the cursor's viewport by default; the
    // "gizmos in all viewports" setting draws them in every view at once (matching
    // the 3D gizmo).
    let all_viewports = settings
        .as_ref()
        .map(|s| s.gizmos_all_viewports)
        .unwrap_or(false);

    // Pixel art on an isometric grid is framed by a cube (see `IsoCube`).
    let iso_grid = settings
        .as_ref()
        .is_some_and(|s| s.grid_shape_2d == renzora_scene_api::grid::GridShape::Isometric);
    // Draw only in 2D view + edit mode.
    let (in_2d, show_rulers, show_coords, ruler_grid) = settings
        .map(|s| {
            (
                s.viewport_view == ViewportView::Two,
                // An isometric map's axes run diagonally, so rulers counting
                // screen-aligned world units say nothing about which tile is
                // where; they only take space while the grid is isometric.
                s.show_rulers_2d && s.grid_shape_2d != renzora_scene_api::grid::GridShape::Isometric,
                s.show_cursor_coords_2d,
                // While the grid is shown, ruler ticks align to it.
                (s.show_grid_2d && s.grid_size_2d > 0.0).then_some(s.grid_size_2d),
            )
        })
        .unwrap_or((false, true, true, None));
    let editing = !play.is_some_and(|p| p.is_in_play_mode());
    if !in_2d || !editing {
        return;
    }

    let Some(viewports) = viewports else { return };

    // Map each slot to its 2D camera so the overlay can be drawn for EVERY open
    // viewport, not just the focused one.
    // The pose comes from the camera's `Transform`, which the 2D controller
    // wrote earlier this frame. Its `GlobalTransform` is only refreshed in
    // `PostUpdate`, so projecting through that drew the chrome one frame behind
    // and the selection box trailed every pan. The editor's 2D cameras are
    // roots, so the two are the same thing once propagated.
    //
    // The zoom is the same story: the camera's projection matrix is rebuilt
    // from its `Projection` in `PostUpdate` too, so after a wheel tick the
    // chrome was projected with the previous zoom for one frame and visibly
    // jumped. A copy of the camera with the matrix rebuilt from this frame's
    // `Projection` is projected through instead.
    //
    // And the size it is rebuilt for is the slot's image, not the camera's
    // own idea of its target. `resolve_viewport_slots` resizes the image
    // earlier this frame, while the camera learns the new size only in
    // `PostUpdate`; the frame is rendered at the new size, so projecting at the
    // old one put the selection outline a little off for one frame on every
    // step of a window or panel resize, and it jiggled round the object.
    let mut cams: [Option<(Camera, GlobalTransform)>; VIEWPORT_COUNT] = Default::default();
    for (vc, camera, transform, projection) in cameras_2d.iter() {
        if vc.0 < VIEWPORT_COUNT {
            let mut camera = camera.clone();
            let image_size = viewports.slots.get(vc.0).map(|s| s.current_size).filter(|s| s.x > 0 && s.y > 0);
            if let Some(size) = image_size.or_else(|| camera.physical_viewport_size()) {
                let mut projection = projection.clone();
                projection.update(size.x as f32, size.y as f32);
                camera.computed.clip_from_view = projection.get_clip_from_view();
            }
            cams[vc.0] = Some((camera, GlobalTransform::from(*transform)));
        }
    }

    let font = fonts.as_ref().map(|f| f.ui.clone());
    let cursor_win = windows.single().ok().and_then(|w| w.cursor_position());

    // ── Rulers + cursor marker: every docked 2D viewport, each off its own
    // camera + panel rect (so a zoomed-out view rules to its own scale) ──────
    for (i, cam) in cams.iter().enumerate() {
        let Some(slot) = viewports.slots.get(i) else { continue };
        // A workspace without this panel leaves its `screen_*` frozen at the
        // last-docked values (its resize requests stop), so the rect alone can't
        // tell us it's gone — `docked` can.
        if !slot.docked || slot.screen_size.x <= 1.0 || slot.screen_size.y <= 1.0 {
            continue;
        }
        let Some((ref camera, ref cam_gt)) = *cam else { continue };
        let panel = Panel2d {
            screen_position: slot.screen_position,
            screen_size: slot.screen_size,
        };
        let origin = slot.screen_position;
        let size = slot.screen_size;
        // Every viewport now carries the in-viewport toolbar strip flush on its
        // top edge, so the ruler chrome starts below it on all slots.
        // No toolbar offset: the bar is above the scene now, not over it.
        let top_offset = 0.0;
        let z_base = viewport_z_base(i, &vp_nodes, &parents, &depths);
        built.0[i] = Some((origin, size));

        if show_rulers {
            draw_rulers(
                &mut commands,
                i,
                camera,
                cam_gt,
                &panel,
                origin,
                size,
                top_offset,
                ruler_grid,
                font.as_ref(),
                z_base,
            );
        }

        // Cursor marker + coordinate readout for the hovered viewport only.
        if slot.hovered {
            if let Some(cursor) = cursor_win {
                let inside = cursor.x >= origin.x
                    && cursor.y >= origin.y
                    && cursor.x <= origin.x + size.x
                    && cursor.y <= origin.y + size.y;
                if inside {
                    // Marker lines projected onto each ruler — meaningless
                    // without the ruler bars behind them, so they toggle too.
                    if show_rulers {
                        spawn_tick(
                            &mut commands,
                            i,
                            cursor.x - 0.5,
                            origin.y + top_offset,
                            1.0,
                            RULER,
                            ACCENT,
                            z_base,
                        );
                        spawn_tick(
                            &mut commands,
                            i,
                            origin.x,
                            cursor.y - 0.5,
                            RULER,
                            1.0,
                            ACCENT,
                            z_base,
                        );
                    }
                    // Coordinates go to the status bar (left side), not a
                    // floating label chasing the pointer. Settings-toggleable
                    // (Settings → Viewport → 2D Cursor Coordinates).
                    if show_coords {
                        readout.0 = window_to_world(camera, cam_gt, &panel, cursor);
                    }
                }
            }
        }
    }

    // ── Selection chrome for EVERY docked 2D viewport ───────────────────────
    // Each viewport shows its own selection outline + resize/rotate handles,
    // projected through its OWN camera (so a zoomed-out view frames the selection
    // at its own scale) — mirroring the 3D per-slot gizmo. Interaction still runs
    // against the focused view (the picker hit-tests there), so the handles in the
    // other viewports are a visual echo; the box-select rubber-band therefore only
    // draws in the focused viewport, where the drag is actually happening.
    let band = box_select.as_ref().and_then(|b| b.0);
    let selected = selection.as_ref().map(|s| s.get_all()).unwrap_or_default();
    let primary = selection.as_ref().and_then(|s| s.get());
    let focused = viewports.focused.min(VIEWPORT_COUNT - 1);
    if band.is_none() && selected.is_empty() {
        return;
    }

    for (i, cam) in cams.iter().enumerate() {
        let Some(slot) = viewports.slots.get(i) else { continue };
        if !slot.docked || slot.screen_size.x <= 1.0 || slot.screen_size.y <= 1.0 {
            continue;
        }
        let Some((ref camera, ref cam_gt)) = *cam else { continue };
        let panel = Panel2d {
            screen_position: slot.screen_position,
            screen_size: slot.screen_size,
        };
        let origin = slot.screen_position;
        let size = slot.screen_size;

        // By default the selection outline/handles show only in the focused
        // viewport (the one the cursor is in); the setting shows them everywhere.
        if i != focused && !all_viewports {
            continue;
        }
        // The rubber-band is window-space geometry for the focused panel, so it
        // only makes sense in that panel.
        let slot_band = if i == focused { band } else { None };
        if slot_band.is_none() && selected.is_empty() {
            continue;
        }

        // ── Selection chrome + box-select band, clipped to the panel ────────
        // All selection visuals live under ONE absolute container matching the
        // panel rect with `Overflow::clip`, children positioned relative to it,
        // so a selection dragged past the panel edge can't paint over a
        // neighbouring panel.
        let chrome_root = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(origin.x),
                    top: Val::Px(origin.y),
                    width: Val::Px(size.x),
                    height: Val::Px(size.y),
                    overflow: bevy::ui::Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::NONE),
                GlobalZIndex(viewport_z_base(i, &vp_nodes, &parents, &depths) + Z_SELECTION),
                bevy::picking::Pickable::IGNORE,
                // See the ruler spawns below: named chrome is saved unless it
                // opts out.
                renzora_scene_api::HideInHierarchy,
                Overlay2dPart(i),
                Name::new("selection-chrome-2d"),
            ))
            .id();

        // Rubber-band rect (drawn while a box-select drag is in flight).
        if let Some((a, b)) = slot_band {
            let min = a.min(b) - origin;
            let dims = (a - b).abs();
            commands.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(min.x),
                    top: Val::Px(min.y),
                    width: Val::Px(dims.x.max(1.0)),
                    height: Val::Px(dims.y.max(1.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(ACCENT.with_alpha(0.08)),
                BorderColor::all(ACCENT),
                bevy::picking::Pickable::IGNORE,
                ChildOf(chrome_root),
                Name::new("box-select-2d"),
            ));
        }

        // Selection outlines: every selected entity gets one. A single selection
        // gets resize/rotate handles; several get one frame round them all
        // instead, and no handles. Handles on just one of them (as there used
        // to be) read as a frame for the group but resized only that one tile.
        let multi = selected.len() > 1;
        let mut group_box: Option<(Vec2, Vec2)> = None;
        for &entity in &selected {
        // Resolve the entity's centre + half-size in world units, plus its z
        // rotation. Sprites use their effective render size; bare Node2d
        // groups get a small fixed box so empty groups still show feedback.
        // The traced outline of a sprite's picture, in its local space at its
        // drawn size; the frame follows it instead of the bounding rectangle.
        let mut traced: Option<Vec<Vec<Vec2>>> = None;
        // Pixel art scales evenly from its corners and has no edge handles;
        // its top-centre spot is the rotate handle (`picker_2d` hit-tests the
        // same layout).
        let mut pixel_art = false;
        // The box the handles sit on, as (centre offset in local space, half
        // extents): the sprite's bounds, or for pixel art the tight box round
        // what it draws, so the corners sit on the picture rather than out in
        // its transparent margin.
        let mut handle_box: Option<(Vec2, Vec2)> = None;
        // On an isometric grid, the cube pixel art is framed by, in its local
        // space; its corners are the handles (`picker_2d` hit-tests the same).
        let mut cube: Option<renzora_viewport_api::outline::IsoCube> = None;
        // A filled 2D shape: framed by its own outline, with no box handles
        // (see below).
        let mut shape_outline = false;
        let (center, half, angle) = if let Ok((gt, sprite)) = sprites.get(entity) {
            pixel_art = renzora_viewport_api::sprite_pick::is_pixel_art(sprite, &images);
            let Some(s) = sprite_size(sprite, &images) else {
                continue;
            };
            if s.x <= 0.0 || s.y <= 0.0 {
                continue;
            }
            let angle = gt.rotation().to_euler(EulerRot::XYZ).2;
            if let Some(t) = outlines.traced(sprite, &images) {
                let flip = Vec2::new(if sprite.flip_x { -1.0 } else { 1.0 }, if sprite.flip_y { -1.0 } else { 1.0 });
                traced = Some(t.loops.iter().map(|l| l.iter().map(|p| *p * flip * s).collect()).collect());
            }
            if pixel_art {
                let (lo, hi) = outlines.local_bounds(sprite, &images, s);
                handle_box = Some(((lo + hi) * 0.5, (hi - lo) * 0.5));
                if iso_grid {
                    cube = outlines.local_cube(sprite, &images, s);
                }
            }
            (gt.translation().truncate(), s * 0.5, angle)
        } else if let Ok((gt, bounds, outline)) = node2ds.get(entity) {
            let angle = gt.rotation().to_euler(EulerRot::XYZ).2;
            // Known footprint (particle travel envelope) beats the fixed box,
            // so the frame matches what's on screen and the picker's hit area.
            // The offset shifts the frame to the envelope centre (a snow
            // emitter's box hangs below it, a fire plume's rises above).
            let (half, offset) = bounds
                .map(|b| (b.half_extents, b.offset))
                .unwrap_or((Vec2::splat(20.0), Vec2::ZERO));
            let center = gt.translation().truncate() + Rot2::radians(angle) * offset;
            // A shape is outlined round what it draws, the way a sprite's
            // traced picture is, rather than by the box round it. The points
            // are local to the entity, so they are scaled and moved to be
            // relative to the box centre the outline is drawn from.
            if let Some(outline) = outline {
                let scale = gt.scale().truncate();
                traced = Some(vec![outline.0.iter().map(|p| *p * scale - offset).collect()]);
                shape_outline = true;
            }
            (center, half, angle)
        } else {
            continue;
        };

        // Y-sort line: the world-space height this entity sorts from
        // (`y + offset` — see `apply_y_sort`). Drawn for selected y-sorted
        // entities while the left button is held: dragging the sprite past a
        // neighbour, or dragging Sort Offset in the Inspector, shows where the
        // two swap draw order (when their cyan lines cross). Shown all the
        // time it ran through the bottom handles of every selected prop and
        // read as part of the frame.
        if let (Ok(ysort), true) = (ysorts.get(entity), mouse.pressed(MouseButton::Left)) {
            let reach = handle_box.map_or(half, |(_, h)| h);
            draw_y_sort_line_2d(
                &mut commands, chrome_root, camera, cam_gt, &panel, origin, center, reach,
                ysort.offset,
            );
        }

        // Collider edit mode replaces the PRIMARY's selection chrome with the
        // collider's own frame (green, so it can't be mistaken for the sprite
        // resize frame). Interaction lives in `renzora_gizmo::collider_edit_2d`,
        // which hit-tests the exact same geometry.
        if primary == Some(entity)
            && collider_edit.as_deref().is_some_and(|c| c.active)
        {
            if let Ok(shape) = shapes.get(entity) {
                draw_collider_chrome_2d(
                    &mut commands, chrome_root, camera, cam_gt, &panel, origin, center, angle,
                    shape,
                );
                continue;
            }
        }

        // The selection frame follows the entity's rotation: project the
        // centre and the two (rotated) local half-axes into window space, then
        // draw one border node of the projected size rotated via
        // `UiTransform` — bevy_ui rotates a node about its own centre, which
        // is exactly the frame pivot.
        let rot = Rot2::radians(angle);
        let Some(center_win) = world_to_window(camera, cam_gt, &panel, center) else {
            continue;
        };
        let Some(x_edge) =
            world_to_window(camera, cam_gt, &panel, center + rot * Vec2::new(half.x, 0.0))
        else {
            continue;
        };
        let Some(y_edge) =
            world_to_window(camera, cam_gt, &panel, center + rot * Vec2::new(0.0, half.y))
        else {
            continue;
        };
        let ax = x_edge - center_win;
        let ay = y_edge - center_win;
        let rect = Vec2::new(ax.length() * 2.0, ay.length() * 2.0);
        if rect.x <= 0.0 || rect.y <= 0.0 {
            continue;
        }
        // Screen-space rotation of the box (window y points down, so this is
        // the world rotation mirrored — reading it off the projected axis
        // keeps the two spaces from ever disagreeing).
        let screen_rot = Rot2::radians(ax.to_angle());
        let center_panel = center_win - origin;
        // Grow the group frame by this entity's four (rotated) corners.
        for corner in [ax + ay, ax - ay, -ax + ay, -ax - ay] {
            let p = center_panel + corner;
            group_box = Some(match group_box {
                Some((lo, hi)) => (lo.min(p), hi.max(p)),
                None => (p, p),
            });
        }

        // Outline: lighter when it is one of several, so the group frame reads
        // as the selection. The traced picture when there is one, else the
        // rectangle.
        let outline_color = if multi { ACCENT.with_alpha(0.45) } else { ACCENT };
        if let Some(cube) = &cube {
            // Isometric pixel art: the box in the room the object fills, its
            // three back edges faint since the object stands in front of them.
            let thickness = if multi { OUTLINE_MULTI_PX } else { OUTLINE_PX };
            for ([a, b], hidden) in cube.edges() {
                let (Some(a), Some(b)) = (
                    world_to_window(camera, cam_gt, &panel, center + rot * a),
                    world_to_window(camera, cam_gt, &panel, center + rot * b),
                ) else {
                    continue;
                };
                let color = if hidden { outline_color.with_alpha(outline_color.alpha() * 0.35) } else { outline_color };
                draw_segment(&mut commands, chrome_root, a - origin, b - origin, color, if hidden { 1.0 } else { thickness });
            }
        } else if let Some((box_offset, bh)) = handle_box {
            // Pixel art: a box round what the sprite draws, with the corner
            // handles on it. A traced edge round every stair-step read as
            // noise on a busy isometric room; the box says "this object" and
            // is where the handles are.
            let c = center + rot * box_offset;
            let corners = [Vec2::new(-bh.x, bh.y), Vec2::new(bh.x, bh.y), Vec2::new(bh.x, -bh.y), Vec2::new(-bh.x, -bh.y)];
            let window: Vec<Vec2> = corners
                .iter()
                .filter_map(|p| world_to_window(camera, cam_gt, &panel, c + rot * *p))
                .map(|w| w - origin)
                .collect();
            if window.len() == 4 {
                draw_closed_outline(&mut commands, chrome_root, &window, outline_color, if multi { OUTLINE_MULTI_PX } else { OUTLINE_PX });
            }
        } else if let Some(loops) = &traced {
            for points in loops {
                let window: Vec<Vec2> = points
                    .iter()
                    .filter_map(|p| world_to_window(camera, cam_gt, &panel, center + rot * *p))
                    .map(|w| w - origin)
                    .collect();
                if window.len() == points.len() {
                    draw_closed_outline(&mut commands, chrome_root, &window, outline_color, if multi { OUTLINE_MULTI_PX } else { OUTLINE_PX });
                }
            }
        } else {
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(center_panel.x - rect.x * 0.5),
                top: Val::Px(center_panel.y - rect.y * 0.5),
                width: Val::Px(rect.x),
                height: Val::Px(rect.y),
                border: UiRect::all(Val::Px(if multi { OUTLINE_MULTI_PX } else { OUTLINE_PX })),
                ..default()
            },
            bevy::ui::UiTransform::from_rotation(screen_rot),
            BackgroundColor(Color::NONE),
            BorderColor::all(outline_color),
            bevy::picking::Pickable::IGNORE,
            ChildOf(chrome_root),
            Name::new("selection-outline-2d"),
        ));
        }

        if primary != Some(entity) || multi {
            continue;
        }
        // A shape's handles are its own points and size dots
        // (`renzora_shape_2d_editor`); the box handles here only resize a
        // sprite, so on a shape they did nothing and sat over its points.
        if shape_outline {
            continue;
        }

        // Resize handles at the (rotated) corners + edge midpoints of the
        // handle box, each rotated with the frame so corner squares stay flush
        // with it; pixel art has the corners only. Spawned after the outline
        // so they stack above it within the chrome container.
        let (box_offset, bh) = handle_box.unwrap_or((Vec2::ZERO, half));
        let box_center = center + rot * box_offset;
        // World positions of the resize handles: the cube's four outer
        // corners, or the box's corners (and, for smooth sprites, its edge
        // midpoints).
        let handle_points: Vec<Vec2> = match &cube {
            Some(c) => c.handle_corners().iter().map(|p| center + rot * *p).collect(),
            None => [
                Vec2::new(-bh.x, bh.y),
                Vec2::new(0.0, bh.y),
                Vec2::new(bh.x, bh.y),
                Vec2::new(-bh.x, 0.0),
                Vec2::new(bh.x, 0.0),
                Vec2::new(-bh.x, -bh.y),
                Vec2::new(0.0, -bh.y),
                Vec2::new(bh.x, -bh.y),
            ]
            .into_iter()
            .filter(|o| !pixel_art || (o.x != 0.0 && o.y != 0.0))
            .map(|o| box_center + rot * o)
            .collect(),
        };
        for world_point in handle_points {
            let Some(pos) = world_to_window(camera, cam_gt, &panel, world_point) else {
                continue;
            };
            let pos = pos - origin;
            commands.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(pos.x - HANDLE_PX * 0.5),
                    top: Val::Px(pos.y - HANDLE_PX * 0.5),
                    width: Val::Px(HANDLE_PX),
                    height: Val::Px(HANDLE_PX),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                bevy::ui::UiTransform::from_rotation(screen_rot),
                BackgroundColor(Color::WHITE),
                BorderColor::all(ACCENT),
                bevy::picking::Pickable::IGNORE,
                ChildOf(chrome_root),
                Name::new("selection-handle-2d"),
            ));
        }

        // Rotate handle: a round button with the rotate icon, floating above
        // the handle box's top edge along its local up, at a constant
        // on-screen offset. The picker hit-tests the same spot
        // (`picker_2d::ROTATE_HANDLE_OFFSET_PX`).
        // A cube's sits straight up on screen from its highest corner.
        let box_center_win = world_to_window(camera, cam_gt, &panel, box_center).unwrap_or(center_win);
        let rotate_from = match &cube {
            Some(c) => world_to_window(camera, cam_gt, &panel, center + rot * c.crown()).map(|t| (t, -Vec2::Y)),
            None => world_to_window(camera, cam_gt, &panel, box_center + rot * Vec2::new(0.0, bh.y))
                .map(|t| (t, (t - box_center_win).normalize_or_zero())),
        };
        if let Some((top_center, dir)) = rotate_from {
            if dir != Vec2::ZERO {
                let pos = top_center + dir * ROTATE_HANDLE_OFFSET_PX - origin;
                // Connector stem from the frame to the button, so it reads as
                // attached to the selection. Pixel art has no top-centre
                // handle for it to start from, so it stands free.
                let stem_len = ROTATE_HANDLE_OFFSET_PX - HANDLE_PX * 0.5;
                let stem_center = top_center + dir * (stem_len * 0.5) - origin;
                if !pixel_art {
                commands.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(stem_center.x - 0.5),
                        top: Val::Px(stem_center.y - stem_len * 0.5),
                        width: Val::Px(1.0),
                        height: Val::Px(stem_len),
                        ..default()
                    },
                    // The stem is a vertical bar; rotate it to lie along `dir`.
                    // `dir` is 90° off the bar's axis reference, hence the offset.
                    bevy::ui::UiTransform::from_rotation(Rot2::radians(
                        dir.to_angle() - std::f32::consts::FRAC_PI_2,
                    )),
                    BackgroundColor(ACCENT),
                    bevy::picking::Pickable::IGNORE,
                    ChildOf(chrome_root),
                    Name::new("rotate-stem-2d"),
                ));
                }
                // A white rotate icon on a solid accent disc, ringed in dark
                // so it stands out on a light wall and a dark floor alike (a
                // bare orange icon was lost on wood). Under the cursor the disc
                // brightens, so it reads as the thing a click will act on. No
                // white rim: a white circle round it looked like a stray handle.
                let d = ROTATE_BUTTON_PX;
                let hovered = cursor_win.is_some_and(|c| (c - origin - pos).length() <= d * 0.5 + 2.0);
                let button = commands
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(pos.x - d * 0.5),
                            top: Val::Px(pos.y - d * 0.5),
                            width: Val::Px(d),
                            height: Val::Px(d),
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(d * 0.5)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(if hovered { ACCENT_HOVER } else { ACCENT }),
                        BorderColor::all(Color::srgba(0.0, 0.0, 0.0, 0.6)),
                        bevy::picking::Pickable::IGNORE,
                        ChildOf(chrome_root),
                        Name::new("rotate-handle-2d"),
                    ))
                    .id();
                if let Some(fonts) = fonts.as_ref() {
                    let icon = renzora_ember::font::icon_text(
                        &mut commands,
                        &fonts.phosphor,
                        "arrow-clockwise",
                        (255, 255, 255),
                        d - 10.0,
                    );
                    commands.entity(icon).insert((bevy::picking::Pickable::IGNORE, ChildOf(button)));
                }
            }
        }
        }
        // One frame round the whole selection when there are several. Not on
        // an isometric grid: each object has its own cube there, and a
        // screen-aligned rectangle round them all cut across the room as if
        // it were part of it.
        if let (true, false, Some((lo, hi))) = (multi, iso_grid, group_box) {
            let size = hi - lo;
            commands.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(lo.x),
                    top: Val::Px(lo.y),
                    width: Val::Px(size.x.max(1.0)),
                    height: Val::Px(size.y.max(1.0)),
                    border: UiRect::all(Val::Px(1.5)),
                    ..default()
                },
                BackgroundColor(Color::NONE),
                BorderColor::all(ACCENT),
                bevy::picking::Pickable::IGNORE,
                ChildOf(chrome_root),
                Name::new("selection-group-2d"),
            ));
        }
    }
}

/// A closed polyline through `points` (panel space), one thin rotated node per
/// edge: the traced selection outline.
fn draw_closed_outline(commands: &mut Commands, chrome_root: Entity, points: &[Vec2], color: Color, thickness: f32) {
    for i in 0..points.len() {
        draw_segment(commands, chrome_root, points[i], points[(i + 1) % points.len()], color, thickness);
    }
}

/// One line from `a` to `b` (panel space): a thin node rotated onto it.
fn draw_segment(commands: &mut Commands, chrome_root: Entity, a: Vec2, b: Vec2, color: Color, thickness: f32) {
    let d = b - a;
    let len = d.length();
    if len < 0.5 {
        return;
    }
    let mid = (a + b) * 0.5;
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            // Half a thickness longer at each end so the joins close.
            left: Val::Px(mid.x - (len + thickness) * 0.5),
            top: Val::Px(mid.y - thickness * 0.5),
            width: Val::Px(len + thickness),
            height: Val::Px(thickness),
            ..default()
        },
        bevy::ui::UiTransform::from_rotation(Rot2::radians(d.to_angle())),
        BackgroundColor(color),
        bevy::picking::Pickable::IGNORE,
        ChildOf(chrome_root),
        Name::new("selection-outline-2d"),
    ));
}

/// Green tint for the collider-edit frame — clearly not the orange sprite
/// selection, matching the 3D collider handles' resize green.
const COLLIDER: Color = Color::srgb(0.35, 0.9, 0.45);

/// Cyan tint for the y-sort line — a third colour so sort (cyan), collision
/// (green) and selection (orange) never read as each other.
const YSORT: Color = Color::srgb(0.35, 0.8, 1.0);

/// The y-sort gizmo: a horizontal line at the entity's sort height
/// (`world_y + Sort Offset`) with a diamond at its centre. World-space
/// horizontal on purpose — y-sorting compares world Y, so the line stays
/// level even on a rotated sprite, and two props swap draw order exactly
/// when their lines cross.
#[allow(clippy::too_many_arguments)]
fn draw_y_sort_line_2d(
    commands: &mut Commands,
    chrome_root: Entity,
    camera: &Camera,
    cam_gt: &GlobalTransform,
    panel: &Panel2d,
    origin: Vec2,
    entity_center: Vec2,
    half: Vec2,
    sort_offset: f32,
) {
    let sort_y = entity_center.y + sort_offset;
    // Overhang the sprite a little each side so the line reads as a level,
    // not an edge of the selection box.
    let reach = (half.x * 1.3).max(12.0);
    let Some(a) = world_to_window(
        camera,
        cam_gt,
        panel,
        Vec2::new(entity_center.x - reach, sort_y),
    ) else {
        return;
    };
    let Some(b) = world_to_window(
        camera,
        cam_gt,
        panel,
        Vec2::new(entity_center.x + reach, sort_y),
    ) else {
        return;
    };
    let left = a.x.min(b.x) - origin.x;
    let width = (b.x - a.x).abs().max(1.0);
    let y = a.y - origin.y;
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(left),
            top: Val::Px(y - 1.0),
            width: Val::Px(width),
            height: Val::Px(2.0),
            ..default()
        },
        BackgroundColor(YSORT),
        bevy::picking::Pickable::IGNORE,
        ChildOf(chrome_root),
        Name::new("y-sort-line-2d"),
    ));
    // Centre diamond — marks the sort point itself.
    const D: f32 = 7.0;
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(left + width * 0.5 - D * 0.5),
            top: Val::Px(y - D * 0.5),
            width: Val::Px(D),
            height: Val::Px(D),
            border: UiRect::all(Val::Px(1.5)),
            ..default()
        },
        bevy::ui::UiTransform::from_rotation(Rot2::radians(std::f32::consts::FRAC_PI_4)),
        BackgroundColor(Color::WHITE),
        BorderColor::all(YSORT),
        bevy::picking::Pickable::IGNORE,
        ChildOf(chrome_root),
        Name::new("y-sort-marker-2d"),
    ));
}

/// A polygon collider's edit chrome: each edge as a thin line and each point
/// as a handle, at the positions `collider_edit_2d` hit-tests (offset, then
/// the shape's own turn, then the entity's).
#[allow(clippy::too_many_arguments)]
fn draw_polygon_chrome_2d(
    commands: &mut Commands,
    chrome_root: Entity,
    camera: &Camera,
    cam_gt: &GlobalTransform,
    panel: &Panel2d,
    origin: Vec2,
    entity_center: Vec2,
    angle: f32,
    shape: &renzora_physics::CollisionShapeData,
) {
    let rot = Rot2::radians(angle);
    let turn = Rot2::radians(shape.rotation.to_euler(EulerRot::XYZ).2);
    let offset = shape.offset.truncate();
    let points: Vec<Vec2> = shape
        .points
        .iter()
        .filter_map(|p| world_to_window(camera, cam_gt, panel, entity_center + rot * (offset + turn * *p)))
        .map(|w| w - origin)
        .collect();
    if points.len() < 2 || points.len() != shape.points.len() {
        return;
    }
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        let d = b - a;
        let len = d.length();
        if len < 0.5 {
            continue;
        }
        let mid = (a + b) * 0.5;
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(mid.x - len * 0.5),
                top: Val::Px(mid.y - 0.75),
                width: Val::Px(len),
                height: Val::Px(1.5),
                ..default()
            },
            bevy::ui::UiTransform::from_rotation(Rot2::radians(d.to_angle())),
            BackgroundColor(COLLIDER),
            bevy::picking::Pickable::IGNORE,
            ChildOf(chrome_root),
            Name::new("collider-polygon-edge-2d"),
        ));
    }
    for p in points {
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(p.x - HANDLE_PX * 0.5),
                top: Val::Px(p.y - HANDLE_PX * 0.5),
                width: Val::Px(HANDLE_PX),
                height: Val::Px(HANDLE_PX),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(Color::WHITE),
            BorderColor::all(COLLIDER),
            bevy::picking::Pickable::IGNORE,
            ChildOf(chrome_root),
            Name::new("collider-polygon-point-2d"),
        ));
    }
}

/// Draw the collider-edit chrome for the primary selection: the shape's
/// outline (a border node — rounded fully for circles/capsules, square for
/// boxes) plus the eight resize handles. Geometry mirrors
/// `renzora_gizmo::collider_edit_2d` exactly (shape centre = entity position +
/// rotated `offset`, half-extents per shape type), so what's drawn is what the
/// picker hit-tests — the two crates don't link, hence the twin math.
#[allow(clippy::too_many_arguments)]
fn draw_collider_chrome_2d(
    commands: &mut Commands,
    chrome_root: Entity,
    camera: &Camera,
    cam_gt: &GlobalTransform,
    panel: &Panel2d,
    origin: Vec2,
    entity_center: Vec2,
    angle: f32,
    shape: &renzora_physics::CollisionShapeData,
) {
    use renzora_physics::CollisionShapeType;
    if shape.shape_type == CollisionShapeType::Polygon {
        draw_polygon_chrome_2d(commands, chrome_root, camera, cam_gt, panel, origin, entity_center, angle, shape);
        return;
    }
    // Twin of `collider_edit_2d::collider_half`.
    let half = match shape.shape_type {
        CollisionShapeType::Box | CollisionShapeType::Mesh => shape.half_extents.truncate(),
        CollisionShapeType::Sphere | CollisionShapeType::Cylinder => Vec2::splat(shape.radius),
        CollisionShapeType::Capsule => {
            Vec2::new(shape.radius, shape.half_height + shape.radius)
        }
        CollisionShapeType::Polygon => unreachable!(),
    };
    if half.x <= 0.0 || half.y <= 0.0 {
        return;
    }
    let rot = Rot2::radians(angle);
    let center = entity_center + rot * shape.offset.truncate();

    // Same projected-axes construction as the selection frame above.
    let Some(center_win) = world_to_window(camera, cam_gt, panel, center) else {
        return;
    };
    let Some(x_edge) = world_to_window(camera, cam_gt, panel, center + rot * Vec2::new(half.x, 0.0))
    else {
        return;
    };
    let Some(y_edge) = world_to_window(camera, cam_gt, panel, center + rot * Vec2::new(0.0, half.y))
    else {
        return;
    };
    let ax = x_edge - center_win;
    let ay = y_edge - center_win;
    let rect = Vec2::new(ax.length() * 2.0, ay.length() * 2.0);
    if rect.x <= 0.0 || rect.y <= 0.0 {
        return;
    }
    let screen_rot = Rot2::radians(ax.to_angle());
    let center_panel = center_win - origin;

    // Circles and capsules read as their real silhouette by fully rounding the
    // border on the radius axis (a circle's box is square, so 50% = a circle;
    // a capsule's width is exactly 2·radius, so half the width = the caps).
    let corner = match shape.shape_type {
        CollisionShapeType::Box | CollisionShapeType::Mesh => Val::Px(0.0),
        _ => Val::Px(rect.x * 0.5),
    };

    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(center_panel.x - rect.x * 0.5),
            top: Val::Px(center_panel.y - rect.y * 0.5),
            width: Val::Px(rect.x),
            height: Val::Px(rect.y),
            border: UiRect::all(Val::Px(1.5)),
            border_radius: BorderRadius::all(corner),
            ..default()
        },
        bevy::ui::UiTransform::from_rotation(screen_rot),
        BackgroundColor(COLLIDER.with_alpha(0.08)),
        BorderColor::all(COLLIDER),
        bevy::picking::Pickable::IGNORE,
        ChildOf(chrome_root),
        Name::new("collider-outline-2d"),
    ));

    // Eight handles at the collider box's corners + edge midpoints — the same
    // positions `collider_edit_2d` hit-tests (entity-local: offset ± half).
    let local_offsets = [
        Vec2::new(-half.x, half.y),
        Vec2::new(0.0, half.y),
        Vec2::new(half.x, half.y),
        Vec2::new(-half.x, 0.0),
        Vec2::new(half.x, 0.0),
        Vec2::new(-half.x, -half.y),
        Vec2::new(0.0, -half.y),
        Vec2::new(half.x, -half.y),
    ];
    for offset in local_offsets {
        let Some(pos) = world_to_window(camera, cam_gt, panel, center + rot * offset) else {
            continue;
        };
        let pos = pos - origin;
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(pos.x - HANDLE_PX * 0.5),
                top: Val::Px(pos.y - HANDLE_PX * 0.5),
                width: Val::Px(HANDLE_PX),
                height: Val::Px(HANDLE_PX),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            bevy::ui::UiTransform::from_rotation(screen_rot),
            BackgroundColor(Color::WHITE),
            BorderColor::all(COLLIDER),
            bevy::picking::Pickable::IGNORE,
            ChildOf(chrome_root),
            Name::new("collider-handle-2d"),
        ));
    }
}

/// Draw one viewport's ruler bars + labelled ticks. The bars frame the panel's
/// top and left edges; the ticks are projected through THIS panel's camera, so
/// each open viewport rules to its own pan/zoom rather than sharing one.
#[allow(clippy::too_many_arguments)]
fn draw_rulers(
    commands: &mut Commands,
    slot: usize,
    camera: &Camera,
    cam_gt: &GlobalTransform,
    panel: &Panel2d,
    origin: Vec2,
    size: Vec2,
    // Extra distance (window px) the bars start below the panel's top edge —
    // the in-viewport toolbar's height on the primary slot, 0 elsewhere. Only
    // the chrome shifts; the world math keeps using the true panel rect.
    top_offset: f32,
    ruler_grid: Option<f32>,
    font: Option<&FontSource>,
    // Stacking base of the container this viewport is docked in.
    z_base: i32,
) {
    let bar = Color::srgba(0.10, 0.11, 0.13, 0.92);
    let tick_col = Color::srgba(1.0, 1.0, 1.0, 0.35);
    let bar_top = origin.y + top_offset;

    // Top ruler bar.
    commands.spawn((
        overlay_node(origin.x, bar_top, size.x, RULER),
        BackgroundColor(bar),
        GlobalZIndex(z_base + Z_RULER_BAR),
        bevy::picking::Pickable::IGNORE,
        // Editor chrome, not scene content. Without this the scene *saver*
        // bakes it in: it serializes `With<Name>`, and these carry a `Name` so
        // the hierarchy and the debug log can identify them. A 2D scene saved
        // with the rulers on came back with a thousand `ruler-tick` entities in
        // the file — the loader prunes them again on the way in, so nothing
        // looks wrong until you open the `.bsn`.
        renzora_scene_api::HideInHierarchy,
        Overlay2dPart(slot),
        Name::new("ruler-top"),
    ));
    // Left ruler bar.
    commands.spawn((
        overlay_node(origin.x, bar_top, RULER, size.y - top_offset),
        BackgroundColor(bar),
        GlobalZIndex(z_base + Z_RULER_BAR),
        bevy::picking::Pickable::IGNORE,
        // Editor chrome, not scene content. Without this the scene *saver*
        // bakes it in: it serializes `With<Name>`, and these carry a `Name` so
        // the hierarchy and the debug log can identify them. A 2D scene saved
        // with the rulers on came back with a thousand `ruler-tick` entities in
        // the file — the loader prunes them again on the way in, so nothing
        // looks wrong until you open the `.bsn`.
        renzora_scene_api::HideInHierarchy,
        Overlay2dPart(slot),
        Name::new("ruler-left"),
    ));

    // Visible world bounds from the two panel corners.
    let (Some(tl), Some(br)) = (
        window_to_world(camera, cam_gt, panel, origin),
        window_to_world(camera, cam_gt, panel, origin + size),
    ) else {
        return;
    };
    let world_left = tl.x.min(br.x);
    let world_right = tl.x.max(br.x);
    let world_top = tl.y.max(br.y);
    let world_bottom = tl.y.min(br.y);

    let span_x = (world_right - world_left).max(1e-6);
    let span_y = (world_top - world_bottom).max(1e-6);
    let ppw_x = size.x / span_x;
    let ppw_y = size.y / span_y;
    let step_x = ruler_step(TICK_TARGET_PX / ppw_x, ruler_grid);
    let step_y = ruler_step(TICK_TARGET_PX / ppw_y, ruler_grid);

    // Vertical ticks along the top ruler.
    let mut x = (world_left / step_x).ceil() * step_x;
    let mut guard = 0;
    while x <= world_right && guard < 512 {
        guard += 1;
        if let Some(win) = world_to_window(camera, cam_gt, panel, Vec2::new(x, world_top)) {
            if win.x >= origin.x + RULER {
                spawn_tick(commands, slot, win.x - 0.5, bar_top, 1.0, RULER, tick_col, z_base);
                // Likewise a label runs right of its tick, past the right edge.
                if let Some(f) = font.filter(|_| win.x + LABEL_W <= origin.x + size.x) {
                    spawn_label(commands, slot, f, &fmt_coord(x, step_x), win.x + 2.0, bar_top + 2.0, z_base);
                }
            }
        }
        x += step_x;
    }

    // Horizontal ticks along the left ruler.
    let mut y = (world_bottom / step_y).ceil() * step_y;
    guard = 0;
    while y <= world_top && guard < 512 {
        guard += 1;
        if let Some(win) = world_to_window(camera, cam_gt, panel, Vec2::new(world_left, y)) {
            if win.y >= bar_top + RULER {
                spawn_tick(commands, slot, origin.x, win.y - 0.5, RULER, 1.0, tick_col, z_base);
                // A label hangs below its tick, so the last one could reach past
                // the view's bottom edge onto the panel tabs under it.
                if let Some(f) = font.filter(|_| win.y + LABEL_H <= origin.y + size.y) {
                    spawn_label(commands, slot, f, &fmt_coord(y, step_y), origin.x + 2.0, win.y, z_base);
                }
            }
        }
        y += step_y;
    }
}

/// Absolute-positioned node helper in window coords.
fn overlay_node(left: f32, top: f32, width: f32, height: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left),
        top: Val::Px(top),
        width: if width > 0.0 {
            Val::Px(width)
        } else {
            Val::Auto
        },
        height: if height > 0.0 {
            Val::Px(height)
        } else {
            Val::Auto
        },
        ..default()
    }
}

/// Spawn a thin tick line (used for ruler ticks and the cursor marker).
#[allow(clippy::too_many_arguments)]
fn spawn_tick(
    commands: &mut Commands,
    slot: usize,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    color: Color,
    z_base: i32,
) {
    commands.spawn((
        overlay_node(left, top, width, height),
        BackgroundColor(color),
        GlobalZIndex(z_base + Z_RULER_TICK),
        bevy::picking::Pickable::IGNORE,
        // Editor chrome, not scene content. Without this the scene *saver*
        // bakes it in: it serializes `With<Name>`, and these carry a `Name` so
        // the hierarchy and the debug log can identify them. A 2D scene saved
        // with the rulers on came back with a thousand `ruler-tick` entities in
        // the file — the loader prunes them again on the way in, so nothing
        // looks wrong until you open the `.bsn`.
        renzora_scene_api::HideInHierarchy,
        Overlay2dPart(slot),
        Name::new("ruler-tick"),
    ));
}

/// Spawn a small ruler tick label.
/// Room a ruler label needs past its tick: its 9px line on the left ruler, and
/// a typical "-1000" on the top one. Labels without it are left off rather than
/// drawn over whatever is beyond the view.
const LABEL_H: f32 = 12.0;
const LABEL_W: f32 = 28.0;

fn spawn_label(
    commands: &mut Commands,
    slot: usize,
    font: &FontSource,
    text: &str,
    left: f32,
    top: f32,
    z_base: i32,
) {
    commands.spawn((
        Text::new(text.to_string()),
        ui_font(font, 9.0),
        TextColor(Color::srgba(1.0, 1.0, 1.0, 0.75)),
        overlay_node(left, top, 0.0, 0.0),
        GlobalZIndex(z_base + Z_RULER_LABEL),
        bevy::picking::Pickable::IGNORE,
        // Editor chrome, not scene content. Without this the scene *saver*
        // bakes it in: it serializes `With<Name>`, and these carry a `Name` so
        // the hierarchy and the debug log can identify them. A 2D scene saved
        // with the rulers on came back with a thousand `ruler-tick` entities in
        // the file — the loader prunes them again on the way in, so nothing
        // looks wrong until you open the `.bsn`.
        renzora_scene_api::HideInHierarchy,
        Overlay2dPart(slot),
        Name::new("ruler-label"),
    ));
}
