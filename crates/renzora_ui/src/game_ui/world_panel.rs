//! World-space UI: render a [`UiCanvas`] whose `render_space == "world"` onto a
//! plane in the 3D scene (a monitor on a wall, a floating menu in VR) instead of
//! the normal fullscreen canvas.
//!
//! The canvas entity is *everything at once* — the 3D object (Transform-placed
//! quad/mesh), the template holder, and the script host — so `{{ }}` bindings
//! resolve against it natively, exactly like a screen canvas. That's the whole
//! reason this replaced the old separate `WorldUiPanel`: a script attached to the
//! canvas is on the same entity the bindings read.
//!
//! A world canvas resolves at runtime into three pieces tracked on the
//! non-serialized [`WorldUiPanelLive`]:
//!
//! 1. an offscreen `Image` (same descriptor recipe as `canvas_render`);
//! 2. a dedicated `Camera2d` targeting it (`IsolatedCamera`, transparent clear);
//! 3. a UI root routed to that camera via `UiTargetCamera`, carrying a copy of
//!    the template path plus [`MarkupBindingHost`]`(canvas)` so the markup builds
//!    there but its bindings resolve against the **canvas** (where the script is).
//!    `draw2d` then routes the root through a layout and draw camera of its own
//!    for that camera, exactly as it does a screen canvas, so the UI is drawn
//!    into the image by the 2D shape renderer.
//!
//! The canvas itself gains a quad showing the image (texture mode), unlit
//! unless the canvas is `lit`, or
//! in mesh mode has its boxes drawn on it as 3D shapes (`draw2d`, whose layout
//! camera the root's camera then is: inactive, its image only a size), text
//! included, over an invisible quad kept so the canvas can still be clicked in
//! the viewport. The
//! runtime pieces are rebuilt from the serialized [`UiCanvas`] on load, so they
//! survive save/load without being serialized themselves.

use bevy::camera::{ClearColorConfig, RenderTarget};
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
};
use bevy::ui::{ComputedNode, ComputedUiTargetCamera, ContentSize, UiTargetCamera};

use crate::markup::binding::MarkupBindingHost;

use super::components::{HtmlTemplatePath, UiCanvas, UiMarkup};

/// World meters per reference pixel for a world canvas at unit `Transform` scale.
/// Chosen so a 1280×720 reference reads ~1.6×0.9 m by default; the entity's
/// `Transform` then scales it to taste (there is deliberately no size field).
const WORLD_CANVAS_UNITS_PER_PX: f32 = 0.00125;

/// The offscreen layout/RTT resolution of a world canvas — its reference dims.
pub(crate) fn canvas_resolution(canvas: &UiCanvas) -> UVec2 {
    UVec2::new(
        canvas.reference_width.max(16.0) as u32,
        canvas.reference_height.max(16.0) as u32,
    )
}

/// The world-space quad size at unit scale (before the entity `Transform`).
pub(crate) fn canvas_size(canvas: &UiCanvas) -> Vec2 {
    canvas_resolution(canvas).as_vec2() * WORLD_CANVAS_UNITS_PER_PX
}

/// The generated, camera-routed UI root a world canvas's markup builds under.
///
/// Exists so the canvas invariants in `GameUiPlugin` can tell this root apart
/// from a genuinely orphaned widget (a widget with no `UiCanvas` ancestor renders
/// into the editor's own UI). A world root is parentless *by design* (routed by
/// `UiTargetCamera`, not ancestry), so without this marker every one would get a
/// stray `UiCanvas` healed around it moments after spawning.
#[derive(Component)]
pub struct WorldUiRoot;

/// Back-link from a world canvas's generated entities (its offscreen camera, its
/// UI root, its emitted mesh children) to the [`UiCanvas`] that owns them.
///
/// Those entities are NOT children of the canvas (the camera/root are routed by
/// `UiTargetCamera`, not ancestry), so deleting the canvas — or switching it back
/// to screen space — leaves them orphaned. [`cleanup_orphaned_world_ui`] uses this
/// link to tear them down in either case.
#[derive(Component)]
pub(crate) struct WorldUiPanelOwner(pub Entity);

/// Runtime pieces backing a resolved world canvas. Not reflect-registered: rebuilt
/// from [`UiCanvas`] on load, never serialized.
#[derive(Component)]
pub struct WorldUiPanelLive {
    pub(crate) camera: Entity,
    pub(crate) ui_root: Entity,
    /// The offscreen target — also the picking pointer's render target.
    pub(crate) image: Handle<Image>,
}

pub(crate) fn register(app: &mut App) {
    // The consumer owns the resource and the ordering: producers live in crates
    // that never link this one (renzora_xr, renzora_viewport), so they can only
    // declare set membership. `init_resource` here means world canvases work even
    // in a build with no XR and no editor viewport.
    app.init_resource::<renzora_scene_api::WorldUiPointers>();
    app.configure_sets(
        Update,
        renzora_scene_api::WorldUiPointerSet::Publish.before(renzora_scene_api::WorldUiPointerSet::Consume),
    );
    app.add_systems(
        Update,
        publish_game_mouse_ray.in_set(renzora_scene_api::WorldUiPointerSet::Publish),
    );
    app.add_systems(
        Update,
        // Canvases resolve before the pointers that hit-test them, so a canvas
        // added this frame is clickable this frame rather than next.
        (
            // Its only query is filtered on these two changes (the observers
            // below make a loaded canvas count as one).
            sync_world_ui_canvases.run_if(any_match_filter::<(
                With<UiCanvas>,
                Or<(Changed<UiCanvas>, Changed<HtmlTemplatePath>)>,
            )>),
            mark_scene_ui_stale.run_if(any_with_component::<WorldUiPanelLive>),
            build_scene_ui_copies.run_if(any_with_component::<SceneUiStale>),
            cleanup_orphaned_world_ui,
            drive_world_ui_pointers,
        )
            .chain()
            .in_set(renzora_scene_api::WorldUiPointerSet::Consume),
    );
    // Scene load inserts components by reflection, which does NOT bump change
    // ticks, so `Changed<UiCanvas>`/`Changed<HtmlTemplatePath>` never fires for a
    // loaded canvas and it would stay unbuilt. These observers force the change on
    // the reflection insert so the sync rebuilds it next frame. Both are needed
    // because the two components load in an unspecified order.
    app.add_observer(mark_canvas_changed_on_canvas_insert);
    app.add_observer(mark_canvas_changed_on_path_insert);
    app.add_observer(mark_canvas_changed_on_path_remove);
}

/// Bump a [`UiCanvas`]'s change tick so `sync_world_ui_canvases` reprocesses it.
fn touch_canvas(world: &mut World, entity: Entity) {
    if let Some(mut canvas) = world.get_mut::<UiCanvas>(entity) {
        canvas.set_changed();
    }
}

fn mark_canvas_changed_on_canvas_insert(trigger: On<Insert<UiCanvas>>, mut commands: Commands) {
    let entity = trigger.entity;
    commands.queue(move |world: &mut World| touch_canvas(world, entity));
}

fn mark_canvas_changed_on_path_insert(
    trigger: On<Insert<HtmlTemplatePath>>,
    canvases: Query<(), With<UiCanvas>>,
    mut commands: Commands,
) {
    let entity = trigger.entity;
    // Only canvases — a plain markup holder is handled by the generic pipeline.
    if canvases.get(entity).is_err() {
        return;
    }
    commands.queue(move |world: &mut World| touch_canvas(world, entity));
}

/// Shipped-game mouse → world-UI ray (pointer id 2). Editor sessions publish the
/// same id from the viewport instead (renzora_viewport), so this gates off there.
fn publish_game_mouse_ray(
    session: Option<Res<renzora_project_api::EditorSession>>,
    windows: Query<&bevy::window::Window, With<bevy::window::PrimaryWindow>>,
    cameras: Query<
        (&Camera, &GlobalTransform, &bevy::camera::RenderTarget),
        (With<Camera3d>, Without<renzora_scene_api::IsolatedCamera>),
    >,
    stretched: Option<Res<renzora_viewport_api::StretchedView>>,
    mouse: Res<ButtonInput<MouseButton>>,
    pointers: Option<ResMut<renzora_scene_api::WorldUiPointers>>,
) {
    let Some(mut pointers) = pointers else { return };
    if session.is_some_and(|s| s.0) {
        return;
    }
    pointers.0.retain(|r| r.id != 2);
    let Ok(window) = windows.single() else { return };
    let Some(mut cursor) = window.cursor_position() else {
        return;
    };
    let Some((camera, camera_tf, target)) = cameras.iter().find(|(c, _, _)| c.is_active) else {
        return;
    };
    // A stretched game draws its camera into an image shown scaled in the
    // window, so the window cursor is first moved into that image's pixels.
    if let (Some(view), bevy::camera::RenderTarget::Image(_)) = (stretched.as_deref(), target) {
        let Some(in_view) = view.window_to_view(cursor) else { return };
        cursor = in_view;
    }
    let Ok(ray) = camera.viewport_to_world(camera_tf, cursor) else {
        return;
    };
    pointers.0.push(renzora_scene_api::WorldUiPointerRay {
        id: 2,
        ray,
        trigger: if mouse.pressed(MouseButton::Left) { 1.0 } else { 0.0 },
    });
}

/// One picking pointer per [`renzora_scene_api::WorldUiPointerRay`] source, driven by
/// ray-vs-quad hits. Picking consumes the pointer entities +
/// `PointerInput` messages exactly like the mouse, so `UiInteraction`, hover
/// states, `on_ui` markup callbacks — everything — works on world canvases
/// unmodified.
#[derive(Default)]
struct PanelPointer {
    entity: Option<Entity>,
    last_position: Option<Vec2>,
    pressed: bool,
}

fn drive_world_ui_pointers(
    mut commands: Commands,
    rays: Option<Res<renzora_scene_api::WorldUiPointers>>,
    canvases: Query<(&UiCanvas, &WorldUiPanelLive, &GlobalTransform)>,
    mut pointer_inputs: MessageWriter<bevy::picking::pointer::PointerInput>,
    mut locations: Query<&mut bevy::picking::pointer::PointerLocation>,
    mut state: Local<std::collections::HashMap<u8, PanelPointer>>,
) {
    use bevy::picking::pointer::{
        Location, PointerAction, PointerButton, PointerId, PointerInput, PointerLocation,
    };

    const TRIGGER_PRESS: f32 = 0.6;
    const TRIGGER_RELEASE: f32 = 0.4;

    let Some(rays) = rays else { return };

    // A producer that stopped publishing (cursor left the viewport, session
    // ended) must not leave its pointer stuck hovering/pressed: release and park
    // pointers whose ray is absent this frame.
    let live_ids: Vec<u8> = rays.0.iter().map(|r| r.id).collect();
    for (id, pointer) in state.iter_mut() {
        if live_ids.contains(id) {
            continue;
        }
        let Some(entity) = pointer.entity else { continue };
        if pointer.pressed {
            pointer.pressed = false;
            if let Ok(Some(location)) = locations.get(entity).map(|l| l.location.clone()) {
                pointer_inputs.write(PointerInput::new(
                    PointerId::Custom(uuid::Uuid::from_u128(0x7e5a_0000_u128 + *id as u128)),
                    location,
                    PointerAction::Release(PointerButton::Primary),
                ));
            }
        }
        pointer.last_position = None;
        if let Ok(mut pointer_location) = locations.get_mut(entity) {
            if pointer_location.location.is_some() {
                pointer_location.location = None;
            }
        }
    }

    for ray_source in rays.0.iter() {
        let pointer = state.entry(ray_source.id).or_default();
        let pointer_id =
            PointerId::Custom(uuid::Uuid::from_u128(0x7e5a_0000_u128 + ray_source.id as u128));
        let entity = *pointer.entity.get_or_insert_with(|| {
            commands
                .spawn((
                    pointer_id,
                    PointerLocation { location: None },
                    Name::new(format!("World UI Pointer {}", ray_source.id)),
                    renzora_scene_api::HideInHierarchy,
                ))
                .id()
        });

        // Nearest canvas hit along the ray.
        let mut best: Option<(f32, Location)> = None;
        for (canvas, live, transform) in canvases.iter() {
            let size = canvas_size(canvas);
            let normal = transform.affine().matrix3 * Vec3::Z;
            let denom = ray_source.ray.direction.dot(normal);
            if denom.abs() < 1e-6 {
                continue;
            }
            let t = (transform.translation() - ray_source.ray.origin).dot(normal) / denom;
            if t <= 0.0 || best.as_ref().is_some_and(|(bt, _)| *bt < t) {
                continue;
            }
            let hit = ray_source.ray.origin + *ray_source.ray.direction * t;
            let local = transform.affine().inverse().transform_point3(hit);
            let half = size * 0.5;
            if local.x.abs() > half.x || local.y.abs() > half.y {
                continue;
            }
            // Quad-local XY → UI pixels (UI y grows downward).
            let uv = Vec2::new(local.x / size.x + 0.5, 0.5 - local.y / size.y);
            let position = uv * canvas_resolution(canvas).as_vec2();
            best = Some((
                t,
                Location {
                    target: bevy::camera::NormalizedRenderTarget::Image(live.image.clone().into()),
                    position,
                },
            ));
        }

        match best {
            Some((_, location)) => {
                let delta = pointer
                    .last_position
                    .map(|previous| location.position - previous)
                    .unwrap_or(Vec2::ZERO);
                pointer.last_position = Some(location.position);
                if let Ok(mut pointer_location) = locations.get_mut(entity) {
                    pointer_location.location = Some(location.clone());
                }
                pointer_inputs.write(PointerInput::new(
                    pointer_id,
                    location.clone(),
                    PointerAction::Move { delta },
                ));
                if !pointer.pressed && ray_source.trigger > TRIGGER_PRESS {
                    pointer.pressed = true;
                    pointer_inputs.write(PointerInput::new(
                        pointer_id,
                        location,
                        PointerAction::Press(PointerButton::Primary),
                    ));
                } else if pointer.pressed && ray_source.trigger < TRIGGER_RELEASE {
                    pointer.pressed = false;
                    pointer_inputs.write(PointerInput::new(
                        pointer_id,
                        location,
                        PointerAction::Release(PointerButton::Primary),
                    ));
                }
            }
            None => {
                // Ray left every canvas: release a held press so buttons don't
                // stick, then park the pointer off-target.
                if pointer.pressed {
                    pointer.pressed = false;
                    if let Ok(Some(location)) = locations.get(entity).map(|l| l.location.clone()) {
                        pointer_inputs.write(PointerInput::new(
                            pointer_id,
                            location,
                            PointerAction::Release(PointerButton::Primary),
                        ));
                    }
                }
                pointer.last_position = None;
                if let Ok(mut pointer_location) = locations.get_mut(entity) {
                    if pointer_location.location.is_some() {
                        pointer_location.location = None;
                    }
                }
            }
        }
    }
}

/// Resolve added/changed world canvases. A change tears the old camera/root down
/// and rebuilds — template edits, reference-size and mode changes all take the
/// same (cheap, rare) path. Triggered by a change to *either* the [`UiCanvas`] or
/// the [`HtmlTemplatePath`].
#[allow(clippy::too_many_arguments)]
fn sync_world_ui_canvases(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    canvases: Query<
        (
            Entity,
            &UiCanvas,
            Option<&HtmlTemplatePath>,
            Option<&WorldUiPanelLive>,
            Option<&ComputedNode>,
        ),
        Or<(Changed<UiCanvas>, Changed<HtmlTemplatePath>)>,
    >,
    children: Query<&Children>,
    // The previous build to clear: a screen template's nodes, never the
    // canvas's own scene UI, which is what a world canvas now shows.
    built_node: Query<(), (With<Node>, Without<UiMarkup>)>,
    scene_nodes: Query<(), With<UiMarkup>>,
) {
    for (entity, canvas, template, live, laid_out) in canvases.iter() {
        let template = template.map(|t| t.0.as_str()).unwrap_or_default();
        // A screen-space canvas is handled by the normal UI pipeline. If it *was*
        // a world canvas (has live pieces), tear them down and hand it back: drop
        // the quad + generated entities and restore a screen root `Node`.
        if !canvas.is_world() {
            if let Some(live) = live {
                commands.entity(live.camera).try_despawn();
                commands.entity(live.ui_root).try_despawn();
                commands.entity(entity).remove::<(WorldUiPanelLive, Mesh3d, MeshMaterial3d<StandardMaterial>)>();
                commands
                    .entity(entity)
                    .insert(super::components::canvas_root_node(canvas));
            }
            continue;
        }

        // (Re)build from scratch. Drop the previous camera/root so a live mode
        // switch matches a fresh reload.
        if let Some(live) = live {
            commands.entity(live.camera).try_despawn();
            commands.entity(live.ui_root).try_despawn();
        }
        // Despawn anything this entity built as a screen canvas: the screen
        // template's UI-node children (they'd be a broken taffy subtree once
        // the canvas loses its own `Node`). The world template rebuilds fresh
        // on the generated `ui_root` below.
        if let Ok(ch) = children.get(entity) {
            for c in ch.iter() {
                if built_node.get(c).is_ok() {
                    commands.entity(c).try_despawn();
                }
            }
        }
        // The canvas stops being a UI root, but Bevy only clears the camera it
        // handed its subtree when the root gains a parent. Left in place, the
        // scene nodes under the sign keep the screen camera and their last
        // screen layout, and bevy_ui draws them on the screen as well as on
        // the sign. Removing the propagation takes the inherited values off
        // every descendant.
        commands.entity(entity).remove::<(
            bevy::app::Propagate<ComputedUiTargetCamera>,
            bevy::app::Propagate<bevy::ui::ComputedUiRenderTargetInfo>,
        )>();
        // A world canvas is a 3D object, not a screen node — fully un-UI it so
        // bevy_ui stops laying it out (into the screen corner) and lets the mesh
        // render as a plain 3D object. `ComputedNode`/`ContentSize` linger after a
        // bare `Node` removal, so strip them explicitly.
        commands.entity(entity).remove::<(
            Node,
            ComputedNode,
            ComputedUiTargetCamera,
            ContentSize,
            UiTargetCamera,
            GlobalZIndex,
        )>();
        // On the screen→world flip the canvas still carries the `Transform` that UI
        // layout left on it (≈ screen-centre pixels) — that would fling the quad
        // far off. Reset to the origin so it lands in front of the user, ready to
        // be grabbed. Only on that transition, so re-syncs from a template edit
        // don't clobber where the user placed it.
        //
        // The transition is told by a `ComputedNode` that UI layout has sized,
        // not by a `Node` alone: a scene saved while a world canvas wrongly
        // carried a `Node` (the screen healer used to give it one) brings that
        // `Node` back on load, and every sign in a street was reset to the
        // origin of its cell. A reflection load never brings a `ComputedNode`,
        // and only layout gives one a size.
        if laid_out.is_some_and(|c| c.size() != Vec2::ZERO) {
            commands.entity(entity).insert(Transform::default());
        }

        let size = canvas_size(canvas);

        let shows_scene_ui = template.is_empty()
            && children.get(entity).is_ok_and(|ch| ch.iter().any(|c| scene_nodes.contains(c)));
        if template.is_empty() && !shows_scene_ui {
            // Nothing to show → a plain dark surface (sized by the Transform).
            commands.entity(entity).insert((
                Mesh3d(meshes.add(Rectangle::new(size.x, size.y))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color: Color::srgb(0.07, 0.08, 0.10),
                    unlit: true,
                    cull_mode: None,
                    ..default()
                })),
            ));
            commands.entity(entity).remove::<WorldUiPanelLive>();
            continue;
        }

        // Offscreen target — canvas_render's recipe.
        let res = canvas_resolution(canvas);
        let extent = Extent3d {
            width: res.x.clamp(16, 7680),
            height: res.y.clamp(16, 4320),
            depth_or_array_layers: 1,
        };
        let mut image = Image {
            texture_descriptor: TextureDescriptor {
                label: Some("world_ui_canvas"),
                size: extent,
                dimension: TextureDimension::D2,
                format: TextureFormat::Bgra8UnormSrgb,
                mip_level_count: 1,
                sample_count: 1,
                usage: TextureUsages::TEXTURE_BINDING
                    | TextureUsages::COPY_DST
                    | TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
            // No CPU copy: only the GPU draws into or samples a render
            // target, and wgpu zero-fills one created without data.
            data: None,
            ..default()
        };
        image.resize(extent);
        let mesh_mode = canvas.is_mesh_mode();
        if mesh_mode {
            // Only its size is read, to lay the UI out against: mesh mode
            // draws the boxes on the canvas itself, never into the image.
            image.asset_usage = bevy::asset::RenderAssetUsages::MAIN_WORLD;
        }
        let image_handle = images.add(image);

        let camera = if mesh_mode {
            // A layout camera like `draw2d`'s: never active and neither 2D
            // nor 3D, so bevy_ui lays the root out and picks against it but
            // draws none of it. `draw2d::paint` puts the boxes on the canvas.
            commands.spawn((
                Camera { is_active: false, order: -30, ..default() },
                // Same bundle as `Camera`: its on_add hook warns unless the
                // graph is already there. Never active, renders nothing.
                bevy::render::camera::CameraRenderGraph::new(bevy::core_pipeline::Core2d),
                Projection::Orthographic(OrthographicProjection::default_2d()),
                // Picking skips an inactive camera's UI unless it has this.
                super::draw2d::UiLayoutCamera,
            ))
        } else {
            commands.spawn((
                Camera2d,
                Camera {
                    // Transparent clear: the quad composites over the scene.
                    clear_color: ClearColorConfig::Custom(Color::NONE),
                    order: -30,
                    ..default()
                },
                // It draws nothing itself: the UI root is drawn into the image
                // by the 2D draw camera `draw2d` pairs with it, and the
                // scene's own sprites and shapes are not on the sign.
                bevy::camera::visibility::RenderLayers::none(),
            ))
        }
        .insert((
            RenderTarget::Image(image_handle.clone().into()),
            renzora_scene_api::IsolatedCamera,
            renzora_scene_api::HideInHierarchy,
            WorldUiPanelOwner(entity),
            Name::new("World UI Canvas Camera"),
        ))
        .id();

        let ui_root = commands
            .spawn((
                Name::new("World UI Canvas Root"),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    ..default()
                },
                UiTargetCamera(camera),
                // The UI builds here (routed to the offscreen camera), but its
                // `{{ }}` bindings must resolve against the canvas, where the
                // script and any game components live. `MarkupBindingHost`
                // redirects the build host so `{{ health }}` / `fill="health"`
                // read the canvas, exactly like a screen canvas reads itself.
                MarkupBindingHost(entity),
                WorldUiRoot,
                WorldUiPanelOwner(entity),
                renzora_scene_api::HideInHierarchy,
            ))
            .id();
        if shows_scene_ui {
            commands.entity(entity).insert(SceneUiStale);
        } else {
            commands.entity(ui_root).insert(HtmlTemplatePath(template.to_string()));
        }

        let surface = if mesh_mode {
            // Drawn as nothing; it is there so the canvas can still be
            // clicked and outlined in the viewport like any other object.
            StandardMaterial {
                base_color: Color::NONE,
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                cull_mode: None,
                ..default()
            }
        } else {
            // Lit as a matte card, like a mesh-mode sign's shapes (see
            // `UiCanvas::lit`), from whichever side is seen.
            StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: Some(image_handle.clone()),
                unlit: !canvas.lit,
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.0,
                alpha_mode: AlphaMode::Blend,
                cull_mode: None,
                double_sided: true,
                ..default()
            }
        };
        commands.entity(entity).insert((
            Mesh3d(meshes.add(Rectangle::new(size.x, size.y))),
            MeshMaterial3d(materials.add(surface)),
            WorldUiPanelLive {
                camera,
                ui_root,
                image: image_handle,
            },
        ));
    }
}

/// Tear down any entity generated *for* a world canvas — its offscreen camera, its
/// UI root, or a mesh child emitted by mesh mode — once its owner is no longer a
/// live world canvas (deleted, or switched back to screen space).
///
/// This is the catch-all: it keys off [`WorldUiPanelOwner`] on the *generated*
/// entities, which survive even when the canvas entity is fully deleted (the
/// common case: select it, press Delete). `try_despawn` is recursive, so
/// despawning the UI root drops its whole built subtree too.
fn cleanup_orphaned_world_ui(
    mut commands: Commands,
    owned: Query<(Entity, &WorldUiPanelOwner)>,
    canvases: Query<&UiCanvas>,
) {
    for (entity, owner) in owned.iter() {
        let owner_is_world = canvases.get(owner.0).map(|c| c.is_world()).unwrap_or(false);
        if !owner_is_world {
            commands.entity(entity).try_despawn();
        }
    }
}

/// On a world canvas whose scene UI changed since its sign was last drawn.
///
/// A world canvas is a 3D object, so the UI under it in the hierarchy is not
/// laid out where it stands: Bevy lays out only a UI tree whose root has no
/// parent, and a sign is free to be the child of a cart or a door. The sign
/// shows a copy instead, built from the scene nodes onto the canvas's
/// generated root, and the scene nodes stay the record that is edited, undone
/// and saved. This marker is what says the copy is out of date.
#[derive(Component)]
pub(crate) struct SceneUiStale;

/// Mark the world canvas above every scene node that changed: an edit to its
/// markup, a node added or moved (the `Children` of the parent it left and the
/// one it joined both change), or a node deleted. A deletion leaves nothing to
/// walk up from, so it marks every world canvas showing scene UI; deletions
/// are rare and a rebuild is cheap.
///
/// A canvas's own `Children` count only when the scene nodes among them
/// change. Anything else the engine keeps under a canvas is not the UI: a
/// mesh-mode sign once kept its text meshes there, respawned whenever the text
/// moved, and counting them rebuilt the copy, whose first frame unlaid-out
/// moved the text again, so the sign rebuilt itself every frame, its shapes
/// flickering in and out with their meshes.
#[allow(clippy::too_many_arguments)]
fn mark_scene_ui_stale(
    mut commands: Commands,
    edited: Query<Entity, (With<UiMarkup>, Changed<UiMarkup>)>,
    restructured: Query<(Entity, &Children, Has<UiMarkup>), (Changed<Children>, Or<(With<UiMarkup>, With<UiCanvas>)>)>,
    scene_nodes: Query<(), With<UiMarkup>>,
    mut removed: RemovedComponents<UiMarkup>,
    mut emptied: RemovedComponents<Children>,
    parents: Query<&ChildOf>,
    canvases: Query<(&UiCanvas, Has<WorldUiPanelLive>, Has<HtmlTemplatePath>)>,
    all_live: Query<Entity, (With<WorldUiPanelLive>, Without<HtmlTemplatePath>)>,
    mut canvas_nodes: Local<bevy::ecs::entity::EntityHashMap<Vec<Entity>>>,
) {
    // Stops at the first canvas up the chain: a screen canvas nested in a
    // world one's hierarchy is its own UI, not part of the sign.
    let mut mark = |start: Entity| {
        let mut e = start;
        loop {
            if let Ok((canvas, live, has_template)) = canvases.get(e) {
                if canvas.is_world() && live && !has_template {
                    commands.entity(e).try_insert(SceneUiStale);
                }
                return;
            }
            match parents.get(e) {
                Ok(p) => e = p.parent(),
                Err(_) => return,
            }
        }
    };
    for e in &edited {
        mark(e);
    }
    for (e, kids, is_node) in &restructured {
        if !is_node {
            let nodes: Vec<Entity> = kids.iter().filter(|k| scene_nodes.contains(*k)).collect();
            if canvas_nodes.get(&e) == Some(&nodes) {
                continue;
            }
            canvas_nodes.insert(e, nodes);
        }
        mark(e);
    }
    for e in emptied.read() {
        canvas_nodes.remove(&e);
        mark(e);
    }
    if removed.read().count() > 0 {
        for canvas in &all_live {
            commands.entity(canvas).try_insert(SceneUiStale);
        }
    }
}

/// Build the sign's copy of its scene UI: write the nodes out as markup and
/// build that onto the generated root, as a template would be.
///
/// Waits, keeping the marker, while a `template="..."` the markup uses is
/// still loading, for the reason `finalize_pending_templates` gives.
fn build_scene_ui_copies(world: &mut World) {
    use crate::markup::loader::{build_template_onto, template_deps_ready, TemplateHandles};
    use crate::markup::parse::HtmlTemplate;

    let stale: Vec<(Entity, Entity)> = world
        .query_filtered::<(Entity, &WorldUiPanelLive), With<SceneUiStale>>()
        .iter(world)
        .map(|(canvas, live)| (canvas, live.ui_root))
        .collect();
    for (canvas, root) in stale {
        if world.get_entity(root).is_err() {
            world.entity_mut(canvas).remove::<SceneUiStale>();
            continue;
        }
        let html = crate::markup::scene_node::export_html(world, canvas);
        let template = match crate::markup::scene_node::parse_html(&html, world.resource::<AssetServer>()) {
            Ok(t) => t,
            Err(err) => {
                let name = world.get::<Name>(canvas).map(|n| n.as_str().to_string()).unwrap_or_default();
                crate::markup::report::console_warn(format!("The UI on `{name}` could not be drawn on the sign: {err}"));
                world.entity_mut(canvas).remove::<SceneUiStale>();
                continue;
            }
        };
        let ready = world.resource_scope(|world, mut keeper: Mut<TemplateHandles>| {
            template_deps_ready(
                &template,
                None,
                world.resource::<AssetServer>(),
                world.resource::<Assets<HtmlTemplate>>(),
                &mut keeper,
            )
        });
        if !ready {
            continue;
        }

        let old: Vec<Entity> = world.get::<Children>(root).map(|k| k.to_vec()).unwrap_or_default();
        for kid in old {
            world.entity_mut(kid).despawn();
        }
        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, world);
            let child = commands.spawn(renzora_scene_api::HideInHierarchy).id();
            commands.entity(root).add_child(child);
            build_template_onto(
                &mut commands,
                world.resource::<AssetServer>(),
                canvas,
                child,
                &template,
                Handle::default(),
                world.resource::<Assets<HtmlTemplate>>(),
                &Default::default(),
            );
        }
        queue.apply(world);
        world.entity_mut(canvas).remove::<SceneUiStale>();
    }
}

/// Re-resolve a world canvas whose template path went away: Convert to
/// Entities on it, or a scene load converting it, leaves scene nodes to show
/// in its place. A removal is not a change, so `sync_world_ui_canvases` would
/// not otherwise see it.
fn mark_canvas_changed_on_path_remove(
    trigger: On<Remove<HtmlTemplatePath>>,
    canvases: Query<(), With<UiCanvas>>,
    mut commands: Commands,
) {
    let entity = trigger.entity;
    if canvases.get(entity).is_err() {
        return;
    }
    commands.queue(move |world: &mut World| touch_canvas(world, entity));
}
