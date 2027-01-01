# Viewport API

The viewport layer describes the editor viewport: its settings and modes, its four camera slots and render targets, the render-layer numbers every preview uses, and small shared resources that let editor tools coordinate without depending on each other. Editor plugins read and write it; a few items (the run conditions, `GameUiScale`, render resolution and quality) matter to games too.

**Crate:** `renzora_viewport_api` · **Plugins and scripts:** `renzora::viewport_types`

Everything on this page is under `renzora::viewport_types::` (also `renzora::core::viewport_types::`) unless the table shows a root path. Three names are also at the root: `renzora::in_three_view`, `renzora::in_two_view` and `renzora::GameUiScale`. See [Viewport](/docs/r1-alpha9/editor/viewport) for what the user sees.

## Run conditions and the player's UI scale

| Name | Kind | What it is |
|---|---|---|
| `renzora::in_three_view` | run condition | True when the viewport is in 3D view, or when there is no viewport (a game). For gizmos and overlays that project through a 3D camera |
| `renzora::in_two_view` | run condition | True only when the editor viewport is in 2D view |
| `renzora::GameUiScale` | resource | The player's multiplier on the game UI's fitted size. `factor` (1.0 is as designed), `set(f)`, `effective()` (clamped to `MIN` 0.25 ..= `MAX` 4.0, non-finite counts as 1.0), `apply(fit)`. Applied on the next frame. Not saved: store the player's choice yourself and set it again on load. Lua reaches it with `set_setting("ui.scale", 1.25)` |

```rust
use renzora::bevy::prelude::*;
use renzora::{in_three_view, in_two_view, GameUiScale};

fn ui_scale(world: &mut World) {
    world.resource_mut::<GameUiScale>().set(1.25);
}

fn run_conditions(app: &mut App) {
    fn draw_my_3d_gizmo() {}
    fn draw_my_2d_overlay() {}
    app.add_systems(Update, (draw_my_3d_gizmo.run_if(in_three_view), draw_my_2d_overlay.run_if(in_two_view)));
}
```

See [Game UI](/docs/r1-alpha9/gameplay/game-ui).

## Viewport settings

`ViewportSettings` is a resource and the single source of truth for the viewport header: read it to follow the user's choices, write it to change them.

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::ViewportSettings` | resource | All viewport display, overlay, camera and snap settings (fields below) |
| `renzora::viewport_types::RenderToggles` | struct | `textures`, `wireframe`, `lighting`, `shadows`, `mesh` |
| `renzora::viewport_types::VisualizationMode` | enum | Debug views: `None`, `Normals`, `Roughness`, `Metallic`, `Depth`, `UvChecker`, `Matcap`, virtual geometry views (`VgClusters`, `VgTriangles`, `VgLod`, `VgInstances`, `VgResidency`) and SSIL views (`SsilLight`, `SsilOcclusion`, `SsilHistory`). `ALL`, `label()`, `menu_label()`, `group()`, `is_feature_view()`, `is_virtual_geometry()`, `is_ssil()` |
| `renzora::viewport_types::VisualizationGroup` | enum | The Visualization submenu a mode is in: `General`, `VirtualGeometry`, `Ssil` |
| `renzora::viewport_types::ViewportView` | enum | `Three` (default) or `Two`. `ALL`, `label()` |
| `renzora::viewport_types::ViewportMode` | enum | `Scene` (shown as Select, the default), `Edit`, `Sculpt`, `Paint`, `Erase` (2D tile eraser). `for_view(view)` lists the built-in modes a view offers; `label()` |
| `renzora::viewport_types::ViewportModeRegistry` | resource | Modes contributed by plugins. `register(mode, views)` (idempotent), `unregister(mode)`, `available(view)`, `allows(view, mode)`. A mode a view does not list cannot stay active |
| `renzora::viewport_types::ProjectionMode` | enum | `Perspective` (default), `Orthographic` |
| `renzora::viewport_types::CollisionGizmoVisibility` | enum | `Off`, `SelectedOnly` (default), `Always` |
| `renzora::viewport_types::LabelScope` | enum | Which entities get name labels: `All`, `TopLevel` (default), `Meshes`, `Selected`. `label()`, `from_debug(s)` |
| `renzora::viewport_types::CameraSettingsState` | struct | `move_speed`, `look_sensitivity`, `orbit_sensitivity`, `pan_sensitivity`, `zoom_sensitivity`, `invert_y`, `distance_relative_speed`, `editor_camera_source` |
| `renzora::viewport_types::EditorCameraSource` | enum | Which scene camera the editor view mirrors: `Default` (FOV follows the default camera) or `Selected` (jumps to the selected camera). `ALL`, `label()`, `from_label()` |
| `renzora::viewport_types::SnapSettings` | struct | Translate, rotate and scale snapping (`*_enabled`, `*_snap`), `translate_edge_snap`, `scale_bottom_anchor`, object snap and floor snap (`floor_y`) |
| `renzora::viewport_types::ViewAngleCommand` | struct | A requested `yaw` and `pitch` for the camera to snap to |
| `renzora::viewport_types::ViewportGizmoSpace` | resource | Per-slot transform gizmo space: `local[slot]` is true for Local, false for World |
| `renzora::viewport_types::PhysicsDebugView` | resource | Physics debug drawing: `contacts`, `velocities`, `simulated_shapes`, `sleep`, `queries`. Session state, not saved |
| `renzora::viewport_types::return_to_select` | function | `return_to_select(world)` puts the viewport back in plain select mode (turns off measure, eyedropper, paint and erase), for actions that hand the user new entities to move |

Important `ViewportSettings` fields: `render_toggles`, `visualization_mode`, `viewport_view`, `viewport_mode`, `projection_mode`, `camera`, `snap`, `show_grid`, `grid_divisions`, `show_subgrid`, the 2D options (`show_grid_2d`, `grid_size_2d`, `grid_shape_2d` (a [`GridShape`](/docs/r1-alpha9/api/scene)), `grid_color_2d`, `show_rulers_2d`, `show_guides_2d`, `smart_snap_2d`, `pixel_snap_2d`, `lasso_select_2d`, `measure_2d`, `eyedropper_2d`, `show_gizmos_2d`, `show_cursor_coords_2d`), the overlays (`show_axis_gizmo`, `show_stats`, `show_scene_icons`, `show_game_ui` (the Game UI switch, for the 2D and 3D views alike), `show_labels` with `label_size`, `label_color`, `label_max_distance`, `label_scope`, `show_selection_box`, `show_skeleton_gizmos`, `show_light_gizmos`, `show_camera_gizmos`, `show_pivot`, `collision_gizmo_visibility`), the gizmo options (`gizmo_drag_opacity`, `gizmos_all_viewports`, `gizmo_pivot_bottom`), `realtime` (render every frame instead of only after changes), `toolbar_order`, and the one-shot requests `pending_view_angle` and `pending_camera_home`.

```rust
use renzora::bevy::prelude::*;
use renzora::viewport_types::{ViewportMode, ViewportModeRegistry, ViewportSettings, ViewportView};

fn register_mode(mut registry: ResMut<ViewportModeRegistry>) {
    registry.register(ViewportMode::Sculpt, &[ViewportView::Three]);
}

fn read_settings(settings: Res<ViewportSettings>) {
    if settings.viewport_view == ViewportView::Two && settings.show_grid_2d {
        let size = settings.grid_size_2d;
    }
}
```

### Debug views in a game

The Visualization menu reaches editor cameras only. A game that wants a debug view, for a developer overlay, asks for it on its own camera.

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::DebugView` | component | Shows a `VisualizationMode` on the camera it is on. `of(own, editor_camera, settings)` says what a camera shows |

Only the views a rendering feature draws itself work this way (`is_feature_view()`: virtual geometry and SSIL). The others swap materials, which only the editor does. The camera runs without TAA or DLSS while one is shown. Remove the component to go back to the picture.

```rust
use renzora::bevy::prelude::*;
use renzora::viewport_types::{DebugView, VisualizationMode};

fn show_clusters(world: &mut World, camera: Entity) {
    world.entity_mut(camera).insert(DebugView(VisualizationMode::VgClusters));
}
```

### Saved preferences

Viewport settings are per user, saved in the `[viewport]` section of `~/.renzora/settings.toml`, not in the project.

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::PersistedViewportSettings` | struct | The saved form of `ViewportSettings`. `from_settings(&settings)` and `apply(&mut settings)`. Missing fields take defaults |
| `renzora::viewport_types::DEFAULT_GRID_COLOR_2D` | constant | `[255, 255, 255, 10]`, the faint default 2D grid colour |
| `renzora::viewport_types::EditorPrefs` | struct | The old `[editor]` section of `project.toml`, kept only so older project files can be migrated. Nothing writes it |

## Slots, render target and the editor camera

The editor has up to `VIEWPORT_COUNT` (4) viewport panels. Slot 0 is the main viewport; the focused slot is the one under the cursor, and its camera carries the `EditorCamera` marker (see [Scene API](/docs/r1-alpha9/api/scene)).

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::VIEWPORT_COUNT` | constant | `4` |
| `renzora::viewport_types::Viewports` | resource | `slots: [ViewportSlot; 4]` and `focused` |
| `renzora::viewport_types::ViewportSlot` | struct | One slot: `image`, `camera_entity`, `camera_2d_entity`, `pan_2d`, `zoom_2d` (0 means not framed yet), `current_size`, `screen_position`, `screen_size`, `hovered`, `docked`, orbit (`focus`, `distance`, `yaw`, `pitch`), `pending_view_angle`. `aspect()` |
| `renzora::viewport_types::ViewportState` | resource | The focused viewport: `image_handle`, `current_size`, `hovered`, `screen_position`, `screen_size`, `docked` (check it before trusting the rect) |
| `renzora::viewport_types::cover_crop` | function | `cover_crop(image, panel) -> Option<Rect>`: the centred part of an image with the panel's shape, a zoom-to-fill. `None` when the shapes already match |
| `renzora::viewport_types::EditorCameraMatrix` | resource | The editor camera's `clip_from_world`, `world_from_clip`, `cam_pos`, `cam_forward`, and `valid`. Updated every frame, for overlays projected on the CPU |
| `renzora::viewport_types::CameraOrbitSnapshot` | resource | The editor camera's `yaw`, `pitch` and `distance`, for the axis gizmo |
| `renzora::viewport_types::PivotMarkerState` | resource | The orbit pivot marker: `position`, `distance`, `locked`, `opacity` (0 is hidden) |
| `renzora::viewport_types::NavOverlayState` | resource | Atomic drag state from the on-screen pan, zoom and orbit buttons (deltas scaled by 1000) |
| `renzora::viewport_types::EDITOR_ZOOM_MIN`, `EDITOR_ZOOM_MAX` | constants | The editor camera's orbit distance limits, 0.5 and 100 |
| `renzora::viewport_types::AXIS_X`, `AXIS_Y`, `AXIS_Z`, `AXIS_NEG_X`, `AXIS_NEG_Y`, `AXIS_NEG_Z` | constants | The editor's axis colours as `(r, g, b)` bytes |

## Render resolution and quality

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::RenderResolution` | enum | `Full` (default), `Half`, `Quarter`. `scale()`, `label()`, `from_label()`, `ALL`. A camera chooses one with the `CameraRenderResolution` component |
| `renzora::viewport_types::ViewportRenderResolution` | resource | The resolution the editor viewport renders at, taken each frame from the selected, default or first scene camera |
| `renzora::viewport_types::GraphicsQuality` | enum | The project's graphics tier: `Low`, `Medium` (default), `High`. Defined in the project layer and re-exported here |
| `renzora::viewport_types::QualityGate` | enum | What a tier does to an effect: `Disabled` or `Downgraded`. Defined in the project layer |

## Redraw, pausing and progress

The viewport renders only for a short while after something changes, then holds its last image, unless `ViewportSettings::realtime` is on. These resources let plugins work with that.

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::ViewportHold` | resource | Pauses viewport rendering while any reason is held. `set(reason, held)` (safe to call every frame), `is_held()`, `reasons()` |
| `renzora::viewport_types::ViewportOverlayChanged` | resource | Touch it mutably when something the overlay draws changed without an entity changing, so the overlay redraws. Touch it only on real changes |
| `renzora::viewport_types::ViewportWork` | resource | Progress cards shown over the viewport. `items`, `get(id)`, `differs(id, next)`, `set(id, next)` (`None` removes). The first item is shown |
| `renzora::viewport_types::WorkItem` | struct | `id`, `label`, `done`, `total` |

See also `ViewportRedrawDemand` and `ViewportRedrawExempt` on the [Scene API](/docs/r1-alpha9/api/scene) page.

```rust
use renzora::bevy::prelude::*;
use renzora::viewport_types::{ViewportHold, ViewportWork, WorkItem};

fn hold(mut hold: ResMut<ViewportHold>, busy: Local<bool>) {
    hold.set("my_plugin_bake", *busy);
}

fn progress(mut work: ResMut<ViewportWork>) {
    let next = Some(WorkItem { id: "my_bake", label: "Baking lightmaps".into(), done: 3, total: 10 });
    if work.differs("my_bake", next.as_ref()) {
        work.set("my_bake", next);
    }
}
```

## Cursor and tool coordination

Small resources several editor tools share. Most are rewritten every frame by their owner.

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::ModalToolActive` | resource | `true` while a modal draw tool owns the left mouse button; other click handlers should stand down |
| `renzora::viewport_types::ViewportCursorRequest` | resource | The OS cursor the viewport wants while hovered (`Option<SystemCursorIcon>`, `None` for no opinion) |
| `renzora::viewport_types::DropCursorRequest` | resource | The cursor an asset drag wants over its current target; beats every widget's own. Clear only what you set |
| `renzora::viewport_types::AssetDropClaimedByUi` | resource | `true` while the asset being dragged would drop into the game UI under the pointer (a particle effect onto a UI element). The viewport's own drop leaves it alone |
| `renzora::viewport_types::ViewportBoxSelect2d` | resource | The 2D rubber band in window pixels, `Option<(start, current)>` |
| `renzora::viewport_types::Guides2d` | resource | 2D guide lines in world units: `vertical` (x values) and `horizontal` (y values). Saved per project |
| `renzora::viewport_types::GuideHover2d` | resource | The pointer is on a ruler or guide |
| `renzora::viewport_types::OverlayHover2d` | resource | The pointer is on an overlay's handle, or on the game UI drawn over the scene. Each overlay sets its own state with `set(owner, hot)`; `any()` says whether one has it, and both the 2D and the 3D picker then leave a click alone. `set_cursor(owner, icon)` names the cursor its handle wants, which the 2D picker shows in place of its own |
| `renzora::viewport_types::Camera2dControlSystems` | system set | The systems that pan and zoom the 2D editor cameras. Run 2D overlays after it |
| `renzora::viewport_types::Zoom2dRequest` | resource | A one-shot zoom for the focused 2D view: `Option<Zoom2dAction>` |
| `renzora::viewport_types::Zoom2dAction` | enum | `Percent(f32)` (100 is one world unit per render pixel) or `Frame(Rect)` |
| `renzora::viewport_types::StretchedView` | resource | While viewport stretch is on: the game image's `size` and the `rect` it is shown in, in window pixels. `window_to_view(cursor)` turns a window cursor into the game cameras' pixels (`None` over the letterbox bars); use it before casting a ray from the cursor |

## Render layers

Every preview panel and thumbnail rig owns exactly one Bevy `RenderLayers` index, and they are all listed here so no two collide. Layer 0 is the scene and layer 1 the shared world-space overlays. A plugin that adds its own offscreen rig should pick a free layer (2 to 5, 28 or 29 at the time of writing) and should never reuse one of these.

All are `usize` constants under `renzora::viewport_types::`.

| Name | Kind | What it is |
|---|---|---|
| `SPLASH_CHAMBER_LAYER` | constant | 6: the splash screen |
| `MATERIAL_THUMBNAIL_LAYER` | constant | 7: `.material` thumbnails |
| `MODEL_THUMBNAIL_LAYER` | constant | 8: model thumbnails |
| `SHADER_PREVIEW_LAYER` | constant | 9: the shader editor preview |
| `STUDIO_PREVIEW_LAYER` | constant | 10: the animation studio preview |
| `MATERIAL_PREVIEW_LAYER` | constant | 11: the material editor preview |
| `PARTICLE_PREVIEW_LAYER` | constant | 12: unused, kept so older plugins still build |
| `MODEL_VIEWER_LAYER` | constant | 13: the hub's model viewer |
| `MATERIAL_VIEWER_LAYER` | constant | 14: the hub's material viewer |
| `SHAPE_THUMBNAIL_LAYER` | constant | 15: Shape Library thumbnails |
| `IMPORT_PREVIEW_LAYER` | constant | 16: the import dialog's model preview |
| `IMPORT_MATERIAL_PREVIEW_LAYER` | constant | 17: the import dialog's material preview |
| `MATERIAL_PREVIEW_2D_LAYER` | constant | 18: the sprite material preview |
| `VFX_PREVIEW_LAYER` | constant | 19: the `.vfx` effect editor preview |
| `VIEWPORT_2D_GRID_LAYER_BASE` | constant | 20: each slot's 2D grid is on `20 + slot` |
| `VIEWPORT_3D_GIZMO_LAYER_BASE` | constant | 24: each slot's 3D gizmos are on `24 + slot` |
| `SURFACE_PROBE_LAYER` | constant | 28: the swatches procedural materials are measured on for ray tracing |
| `RENDER_SCALE_BLIT_LAYER` | constant | 30: the runtime's render-scale upscale |
| `VIEWPORT_STRETCH_BLIT_LAYER` | constant | 31: the runtime's viewport stretch |

```rust
use renzora::bevy::camera::visibility::RenderLayers;
use renzora::viewport_types::MATERIAL_PREVIEW_LAYER;

fn my_preview_layer() -> RenderLayers {
    RenderLayers::layer(MATERIAL_PREVIEW_LAYER)
}
```

## Sprite picking and outlines

Two modules for the 2D view: hit-testing a sprite the way it is drawn, and tracing the outline of its opaque pixels.

| Name | Kind | What it is |
|---|---|---|
| `renzora::viewport_types::sprite_pick::sprite_hit` | function | Whether a 2D world point lands on a sprite: inside its rotated box and not on a fully transparent pixel. While the image loads, the box alone decides |
| `renzora::viewport_types::sprite_pick::sprite_box_hit` | function | Whether a 2D world point is inside a sprite's rotated box, transparent pixels included. A click uses it when `sprite_hit` finds nothing |
| `renzora::viewport_types::sprite_pick::sprite_size` | function | The drawn size: `custom_size`, else the `rect`, else the image size. `None` while loading |
| `renzora::viewport_types::sprite_pick::native_size` | function | The picture's size in pixels (`rect` or the whole image) |
| `renzora::viewport_types::sprite_pick::sprite_alpha_at` | function | The alpha at a local point, honouring flips and `rect` |
| `renzora::viewport_types::sprite_pick::is_pixel_art` | function | Whether the sprite's image is sampled nearest-pixel |
| `renzora::viewport_types::outline::SpriteOutlines` | resource | A shared cache of traced sprite outlines. `traced(sprite, images)`, `local_bounds(sprite, images, size)`, `local_cube(sprite, images, size)` |
| `renzora::viewport_types::outline::Traced` | struct | `loops` (outline loops) and the tight box `min`, `max`, in the sprite's space scaled to -0.5..0.5 |
| `renzora::viewport_types::outline::IsoCube` | struct | The smallest isometric box enclosing a picture: `front`, `right`, `left`, `height`. `fit(points)`, `base()`, `top()`, `handle_corners()`, `crown()`, `edges()` |
| `renzora::viewport_types::outline::image_outline` | function | The outline loops of an image's opaque pixels within an optional rect |
| `renzora::viewport_types::outline::outline_loops` | function | The outer outline loops of a `w` by `h` grid given an `opaque(x, y)` test |
| `renzora::viewport_types::outline::MAX_TRACED_PIXELS` | constant | Images larger than this (1024 x 1024) are not traced |
| `renzora::viewport_types::outline::OPAQUE` | constant | The alpha (0.05) above which a pixel counts as opaque |

## For engine crates

Engine crates depend on the layer directly, `renzora_viewport_api = { path = "../api/renzora_viewport_api" }`, and write `renzora_viewport_api::ViewportSettings`, `renzora_viewport_api::sprite_pick::sprite_hit` and so on.

Every path on this page is compiled by `crates/shared/renzora_sdk/tests/api_viewport.rs`.
