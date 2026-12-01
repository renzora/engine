//! 2D viewport grid — a faint line mesh spaced at the editor's configured
//! tile size, drawn *behind* the sprites — plus the amber camera boundary.
//!
//! The grid used to be drawn with Bevy gizmos, on the assumption that gizmos
//! render into the offscreen image under the sprites. They don't: 2D gizmo
//! phase items are queued with `sort_key: FloatOrd(f32::INFINITY)`
//! (bevy_gizmos_render `pipeline_2d.rs`), so they sort last in `Transparent2d`
//! and paint over every sprite no matter what. The grid is therefore a real
//! `Mesh2d` — a line-list with vertex colors under the shared white
//! `ColorMaterial` — parked at [`GRID_Z`], far below the z range scene sprites
//! occupy, so the normal transparent-phase z sort puts it behind them.
//!
//! Spacing comes from `ViewportSettings.grid_size_2d` (the number input next
//! to the toolbar's Grid switch) — its own setting, independent of the snap
//! step. `grid_shape_2d` picks square cells, 2:1 isometric diamonds, or
//! regular pointy- or flat-topped hexagons that wide. Visibility is the 2D-only `ViewportSettings.show_grid_2d`, toggled by
//! the toolbar's grid pill: on by default, and deliberately independent of the 3D
//! `show_grid` so hiding one view's grid doesn't blank the other's. The camera boundary stays a gizmo
//! (drawing over sprites is *desired* for a frame marker) and shows whenever
//! the 2D view is active, grid on or off. Both are edit-mode only.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::RenderLayers;
use bevy::mesh::{Mesh, PrimitiveTopology};
use bevy::prelude::*;
use bevy::sprite_render::{AlphaMode2d, ColorMaterial};

use renzora_viewport_api::{
    ViewportSettings, ViewportView, Viewports, VIEWPORT_2D_GRID_LAYER_BASE, VIEWPORT_COUNT,
};
use renzora_scene_api::grid::{GridShape, TileGrid};
use renzora_scene_api::ViewportCamera2d;
use renzora_project_api::PlayModeState;

/// Grid depth: far behind the z=0 plane sprites spawn on, but inside the 2D
/// camera's default clip range (orthographic near is -1000).
const GRID_Z: f32 = -900.0;

/// Marker for a per-slot 2D grid mesh entity (editor-owned; `HideInHierarchy`
/// keeps it out of the hierarchy panel, scene saves, and scene clears).
///
/// The index is the viewport slot this grid belongs to. The mesh sits on that
/// slot's grid render layer (`VIEWPORT_2D_GRID_LAYER_BASE + slot`), so only that
/// slot's 2D camera draws it — giving each viewport an independent grid framed
/// to its own zoom, instead of one shared grid that changes when any view zooms.
#[derive(Component)]
pub struct Grid2dMesh(pub usize);

/// One resolved grid pass: line spacing, the first line's world position
/// (an exact multiple of the spacing), cell counts, alpha. The full frame
/// state is two of these + the line colour — cheap to compare, so the mesh is
/// only rebuilt on pan/zoom/setting changes, not every frame.
#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) struct GridPass {
    /// World position of the pass's min-corner line intersection. Always a
    /// multiple of `spacing` on both axes, so every generated line is too.
    start: Vec2,
    spacing: f32,
    cells: UVec2,
    alpha: u8,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) struct GridKey {
    minor: GridPass,
    major: GridPass,
    color: [u8; 3],
    /// The cell shape. For anything but squares a pass's `start` and `cells`
    /// are in cell units (see `renzora::core::grid`) rather than world units,
    /// so the key still only changes when the view crosses a whole cell.
    shape: GridShape,
}

/// The grid of one non-square pass: 2:1 diamonds or regular hexagons
/// `spacing` wide.
fn shaped_grid(shape: GridShape, spacing: f32) -> TileGrid {
    TileGrid::new(shape, spacing, 0.0)
}

/// Bevy system: maintain a 2D editor grid mesh *per viewport* + draw the camera
/// boundary.
///
/// Each open 2D viewport gets its own grid mesh, framed to that viewport's own
/// pan/zoom and rendered only into its slot (via a per-slot render layer). So
/// zooming one viewport rebuilds only that viewport's grid — the others are
/// untouched — instead of one shared grid that changed under every view.
///
/// Registered WITHOUT an `in_two_view` run condition on purpose: it must keep
/// running after the user leaves the 2D view (or enters play mode) to hide the
/// grid meshes — a gated system would simply stop and leave them visible.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_grid_2d(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut gizmos: Gizmos,
    settings: Option<Res<ViewportSettings>>,
    play_mode: Option<Res<PlayModeState>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    viewports: Option<Res<Viewports>>,
    cameras_2d: Query<(&ViewportCamera2d, &Camera, &GlobalTransform)>,
    mut grid: Query<(&Grid2dMesh, &Mesh2d, &mut Visibility)>,
    mut cache: Local<[Option<GridKey>; VIEWPORT_COUNT]>,
) {
    let hide_all = |grid: &mut Query<(&Grid2dMesh, &Mesh2d, &mut Visibility)>| {
        for (_, _, mut vis) in grid.iter_mut() {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
    };

    let Some(settings) = settings else { return };
    let in_play = play_mode.is_some_and(|pm| pm.is_in_play_mode());
    if settings.viewport_view != ViewportView::Two || in_play {
        hide_all(&mut grid);
        return;
    }

    // Camera / project boundary — the game window area at world (0,0)..(W,-H)
    // (Godot top-left convention), drawn once as a bright amber gizmo frame. It's
    // world-space on the shared gizmo layer, so it shows in every 2D viewport.
    // Independent of the grid switch.
    if let Some(project) = project {
        let w = project.config.viewport.width.max(1) as f32;
        let h = project.config.viewport.height.max(1) as f32;
        gizmos.rect_2d(
            Isometry2d::from_translation(Vec2::new(w * 0.5, -h * 0.5)),
            Vec2::new(w, h),
            Color::srgba(1.0, 0.78, 0.25, 0.85),
        );
    }

    let Some(viewports) = viewports else {
        hide_all(&mut grid);
        return;
    };

    // The grid's OWN size setting (toolbar input next to the Grid switch) —
    // deliberately not the snap step: tying them together made the snap pill
    // silently restyle the grid, and the default 1-unit snap never lined up
    // with 16-unit tiles.
    let grid_on = settings.show_grid_2d && settings.grid_size_2d > 0.0;

    // Resolve the wanted grid key for each docked slot from its OWN camera.
    let mut desired: [Option<GridKey>; VIEWPORT_COUNT] = [None; VIEWPORT_COUNT];
    if grid_on {
        for (vc, camera, cam_gt) in cameras_2d.iter() {
            if vc.0 >= VIEWPORT_COUNT {
                continue;
            }
            if !viewports.slots.get(vc.0).is_some_and(|s| s.docked) {
                continue;
            }
            desired[vc.0] = compute_grid_key(camera, cam_gt, &settings);
        }
    }

    // Reconcile the existing per-slot meshes: show + rebuild the ones that want
    // a grid this frame, hide the rest.
    let mut have = [false; VIEWPORT_COUNT];
    for (marker, mesh2d, mut vis) in grid.iter_mut() {
        if marker.0 >= VIEWPORT_COUNT {
            continue;
        }
        have[marker.0] = true;
        match desired[marker.0] {
            Some(key) => {
                if *vis != Visibility::Visible {
                    *vis = Visibility::Visible;
                }
                if cache[marker.0] != Some(key) {
                    // Insert-by-handle only fails if the handle's generation
                    // died — it can't here (the entity holds a strong handle).
                    let _ = meshes.insert(&mesh2d.0, build_grid_mesh(&key));
                    cache[marker.0] = Some(key);
                }
            }
            None => {
                if *vis != Visibility::Hidden {
                    *vis = Visibility::Hidden;
                }
            }
        }
    }

    // Spawn a mesh for any slot that wants a grid but doesn't have one yet, on
    // that slot's private grid render layer so only its camera draws it.
    for i in 0..VIEWPORT_COUNT {
        let Some(key) = desired[i] else { continue };
        if have[i] {
            continue;
        }
        let mesh = meshes.add(build_grid_mesh(&key));
        cache[i] = Some(key);
        commands.spawn((
            Grid2dMesh(i),
            Mesh2d(mesh),
            // Own material, NOT `Handle::<ColorMaterial>::default()` — Bevy
            // initializes the default 2D material magenta. White + Blend lets
            // the per-vertex colors (and their faint alpha) read through.
            MeshMaterial2d(materials.add(ColorMaterial {
                color: Color::WHITE,
                alpha_mode: AlphaMode2d::Blend,
                ..Default::default()
            })),
            Transform::from_xyz(0.0, 0.0, GRID_Z),
            RenderLayers::layer(VIEWPORT_2D_GRID_LAYER_BASE + i),
            Name::new(format!("2D Editor Grid {i}")),
            // Editor chrome: out of the hierarchy panel, scene saves, and
            // scene-clear despawns.
            renzora_scene_api::HideInHierarchy,
        ));
    }
}

/// Resolve one viewport's grid mesh key from its camera's framing, or `None`
/// when nothing should be drawn (camera not ready, or the whole grid faded out
/// at this zoom). The adaptive spacing / fade is computed from THIS camera, so
/// each viewport's grid matches its own zoom.
fn compute_grid_key(
    camera: &Camera,
    cam_gt: &GlobalTransform,
    settings: &ViewportSettings,
) -> Option<GridKey> {
    let tile = settings.grid_size_2d;

    // Cover the VISIBLE world rect. The camera's translation is the *top-left
    // corner* of the view (viewport_origin is top-left), so derive the visible
    // rect from the camera's own projection rather than its position.
    let size = camera.logical_target_size()?;
    let (Ok(a), Ok(b)) = (
        camera.viewport_to_world_2d(cam_gt, Vec2::ZERO),
        camera.viewport_to_world_2d(cam_gt, size),
    ) else {
        return None;
    };
    let view_min = a.min(b);
    let view_max = a.max(b);
    let extent = view_max - view_min;

    // How many render-image pixels one world unit covers at the current zoom.
    let px_per_world = size.x / extent.x.max(1e-6);

    // Adaptive spacing: a small grid size is sub-pixel at any zoom that shows
    // the whole camera boundary, so a fixed-step grid only ever appeared when
    // zoomed far in. Scale the DRAWN step up in powers of two until a cell
    // spans a readable number of pixels — every adaptive line remains a
    // multiple of the configured size, so alignment reads correctly at any
    // zoom.
    const MIN_CELL_PX: f32 = 12.0;
    let base_px = tile * px_per_world;
    if !base_px.is_finite() || base_px <= 0.0 {
        return None;
    }
    // Hexagons twice the size do not line up with the ones under them, so a
    // hex grid never coarsens and has no section lines: it fades out instead.
    let hex = settings.grid_shape_2d.is_hex();
    let level = if base_px >= MIN_CELL_PX || hex {
        0
    } else {
        ((MIN_CELL_PX / base_px).log2().ceil() as i32).clamp(0, 32)
    };
    let minor_span = tile * 2f32.powi(level);

    let major_step = if settings.show_subgrid && !hex { 8 } else { 1 };
    let major_span = minor_span * major_step as f32;

    // Each pass's first line sits on the multiple of ITS OWN spacing at (or
    // just below) the view's min corner — so every line is an EXACT multiple
    // of the spacing and always coincides with tile edges and the ruler's
    // zero. (An earlier centre+half-extent construction shifted the whole
    // pass by half a cell whenever its line count was odd: the grid visibly
    // missed the tiles, disagreed with the ruler, and jumped as pan/zoom
    // flipped the count's parity — the minor and major passes even shifted
    // independently, reading as doubled lines.)
    let start_for = |span: f32| -> Vec2 {
        Vec2::new(
            (view_min.x / span).floor() * span,
            (view_min.y / span).floor() * span,
        )
    };
    // Enough cells to cover the visible extent + a margin, capped so an extreme
    // zoom-out can't ask for a runaway line count.
    let cells_for = |span: f32| -> UVec2 {
        let cx = ((extent.x / span).ceil() as u32 + 2).clamp(1, 1024);
        let cy = ((extent.y / span).ceil() as u32 + 2).clamp(1, 1024);
        UVec2::new(cx, cy)
    };

    // Fade each grid out as its cells shrink on screen, so a zoomed-out view
    // doesn't collapse into a solid gray wash (Blender/Godot-style):
    // invisible below ~6px cells, full by ~18px.
    let fade = |cell_world: f32| ((cell_world * px_per_world - 6.0) / 12.0).clamp(0.0, 1.0);

    let [r, g, b, a_base] = settings.grid_color_2d;
    let minor_alpha = (a_base as f32 * fade(tile)) as u8;
    // Section lines are a touch brighter (1.6x, kept subtle: the grid should
    // whisper behind the art) and, being 8x coarser, stay visible longer. They
    // were 2x, which made every eighth line the first thing you saw.
    let major_alpha = ((a_base as f32 * 1.6).min(255.0) * fade(major_span)) as u8;

    // A diamond or hex grid's cells run along its two cell axes, so the range
    // to draw is the view's four corners in cell units, widened to whole cells.
    let shape = settings.grid_shape_2d;
    let iso = shape != GridShape::Square;
    let iso_range = |span: f32| -> (Vec2, UVec2) {
        let grid = shaped_grid(shape, span);
        let corners = [view_min, Vec2::new(view_max.x, view_min.y), view_max, Vec2::new(view_min.x, view_max.y)]
            .map(|p| grid.to_cell_space(p));
        let lo = corners.iter().fold(Vec2::splat(f32::MAX), |m, c| m.min(*c)).floor() - Vec2::ONE;
        let hi = corners.iter().fold(Vec2::splat(f32::MIN), |m, c| m.max(*c)).ceil() + Vec2::ONE;
        let cells = (hi - lo).max(Vec2::ONE).min(Vec2::splat(1024.0));
        (lo, cells.as_uvec2())
    };
    let pass = |span: f32, alpha: u8| -> GridPass {
        let (start, cells) = if iso { iso_range(span) } else { (start_for(span), cells_for(span)) };
        GridPass { start, spacing: span, cells, alpha }
    };

    let key = if hex {
        // One pass at the configured size, at full section-line strength
        // since there is nothing coarser to carry the structure.
        GridKey {
            minor: pass(tile, 0),
            major: pass(tile, major_alpha),
            color: [r, g, b],
            shape,
        }
    } else {
        GridKey {
            minor: pass(tile, if settings.show_subgrid { minor_alpha } else { 0 }),
            major: pass(major_span, major_alpha),
            color: [r, g, b],
            shape,
        }
    };

    if key.minor.alpha == 0 && key.major.alpha == 0 {
        return None;
    }
    Some(key)
}

/// Build the grid line-list: both passes in one mesh, per-vertex colors
/// carrying each pass's alpha. Vertices are in world space (the entity sits at
/// the origin, only offset in z), matching how the view-rect maths above
/// derived them.
fn build_grid_mesh(key: &GridKey) -> Mesh {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut colors: Vec<[f32; 4]> = Vec::new();

    for pass in [&key.minor, &key.major] {
        if pass.alpha == 0 {
            continue;
        }
        let color = Color::srgba_u8(key.color[0], key.color[1], key.color[2], pass.alpha)
            .to_linear()
            .to_f32_array();
        if key.shape.is_hex() {
            // Each hexagon's own three edges, so shared edges are drawn once.
            // `start` is in cell units here.
            let grid = shaped_grid(key.shape, pass.spacing);
            let lo = pass.start.floor().as_ivec2();
            let hi = lo + pass.cells.as_ivec2();
            for [a, b] in grid.grid_edges(lo, hi) {
                for p in [a, b] {
                    positions.push([p.x, p.y, 0.0]);
                    colors.push(color);
                }
            }
            continue;
        }
        if key.shape == GridShape::Isometric {
            // One line per whole cell along each axis, the full height of the
            // range along the other. `start` is in cell units here.
            let grid = shaped_grid(key.shape, pass.spacing);
            let (lo, n) = (pass.start, pass.cells.as_vec2());
            for i in 0..=pass.cells.x {
                let a = lo.x + i as f32;
                for p in [grid.corner(Vec2::new(a, lo.y)), grid.corner(Vec2::new(a, lo.y + n.y))] {
                    positions.push([p.x, p.y, 0.0]);
                    colors.push(color);
                }
            }
            for j in 0..=pass.cells.y {
                let b = lo.y + j as f32;
                for p in [grid.corner(Vec2::new(lo.x, b)), grid.corner(Vec2::new(lo.x + n.x, b))] {
                    positions.push([p.x, p.y, 0.0]);
                    colors.push(color);
                }
            }
            continue;
        }
        // `start` is a multiple of the spacing on both axes, so every line
        // below lands on an exact spacing multiple — flush with tile edges.
        let len = Vec2::new(
            pass.cells.x as f32 * pass.spacing,
            pass.cells.y as f32 * pass.spacing,
        );
        for i in 0..=pass.cells.x {
            let x = pass.start.x + i as f32 * pass.spacing;
            positions.push([x, pass.start.y, 0.0]);
            positions.push([x, pass.start.y + len.y, 0.0]);
            colors.push(color);
            colors.push(color);
        }
        for j in 0..=pass.cells.y {
            let y = pass.start.y + j as f32 * pass.spacing;
            positions.push([pass.start.x, y, 0.0]);
            positions.push([pass.start.x + len.x, y, 0.0]);
            colors.push(color);
            colors.push(color);
        }
    }

    let mut mesh = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh
}
