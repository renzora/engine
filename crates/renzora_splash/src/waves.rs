//! The splash and loading screen backdrop: drifting ribbons of silk over a
//! violet sky, drawn by `waves.wesl`.
//!
//! One pass, no scene and no offscreen target, so it costs a fraction of what
//! a 3D cinematic would and runs the same on an integrated GPU. With Launcher
//! Effects set to Reduced it still draws, but holds still: the sky and ribbons
//! are the theme, and a flat colour in their place would read as broken.
//!
//! On the launcher it also draws the selected project's picture between the
//! sky and the ribbons; see `crate::hero`.
//!
//! **Two ways to draw it.** The loading screen draws it as a UI material, in
//! its place among the loading screen's nodes. The launcher marks its view
//! [`WaveOnCamera`], and there it is a 2D mesh the UI camera draws before any
//! UI: the launcher's cards frost what is behind them (see [`Frosted`]), and
//! Bevy's blur works on what the camera drew, which UI is drawn after. A UI
//! material backdrop would leave the cards blurring a blank target.

use bevy::asset::{uuid_handle, Asset};
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use bevy::sprite_render::{Material2d, Material2dPlugin, MeshMaterial2d};
use bevy::ui::{CalculatedClip, ComputedNode, ComputedUiTargetCamera, UiGlobalTransform, UiSystems};
use bevy::ui_render::prelude::{MaterialNode, UiMaterial};
use bevy::ui_render::{BlurRegionCamera, BlurSetting, UiMaterialPlugin, DEFAULT_MAX_BLUR_REGIONS_COUNT};

/// A node that shows the backdrop. Give it a fullscreen `Node`.
#[derive(Component)]
#[require(WaveInputs)]
pub(crate) struct WaveView;

/// On a [`WaveView`]: draw it with the camera rather than as UI, so the
/// launcher's [`Frosted`] cards have something to blur.
#[derive(Component)]
pub(crate) struct WaveOnCamera;

/// What the backdrop shows besides the sky. On the launcher `crate::hero` sets
/// `hero.x`, how far the picture has faded in. On the loading screen
/// `crate::loading_screen` sets `hero.y` to the load's progress and `hero.z`
/// to 1, which turns the ribbons into the progress bar: lit up to `hero.y`,
/// dim past it.
#[derive(Component, Default)]
pub(crate) struct WaveInputs {
    pub hero: Vec4,
    pub picture: Handle<Image>,
}

/// A launcher card that frosts the backdrop behind it. Bevy has its own
/// marker for this, but it blurs a node's whole rectangle even where a scroll
/// view has clipped the node away, so a card scrolled under a page's heading
/// would smear the heading's backdrop; this one is clipped first.
#[derive(Component, Default, Clone, Copy)]
pub struct Frosted;

/// The one render layer the camera-drawn backdrop is on, so only the launcher's
/// own camera draws it and no viewport camera ever does.
const WAVE_LAYER: usize = 29;

/// The blur behind a frosted card: dual Kawase, as wide as a Gaussian costing
/// many times more, which matters on a 5K window.
const FROST: BlurSetting = BlurSetting::DualKawase { mip_count: 4, offset: 1.5 };

const UI_SHADER: Handle<Shader> = uuid_handle!("4b0e6d2a-8f51-4c39-a7e2-1d6f90b3c5a4");
const MESH_SHADER: Handle<Shader> = uuid_handle!("9e27c41b-3d8a-4f06-b5c9-72a1e4d8f063");

/// The picture, then the seasonal decorations it draws over itself: two files
/// for reading, one module to the compiler.
const BODY: &str = concat!(include_str!("waves.wesl"), "\n", include_str!("seasons.wesl"));
const UI_IMPORT: &str = "import bevy_ui_render::ui_vertex_output::UiVertexOutput;";
const MESH_IMPORT: &str = "import bevy_sprite_render::mesh2d::vertex_output::VertexOutput;";

/// The bindings `waves.wesl` reads, in material bind group `group`: 1 for a UI
/// material, 2 for a 2D mesh material.
fn header(group: u32) -> String {
    format!(
        "struct WaveUniforms {{\n    params: vec4<f32>,\n    hero: vec4<f32>,\n    season: vec4<f32>,\n}};\n\
         @group({group}) @binding(0) var<uniform> u: WaveUniforms;\n\
         @group({group}) @binding(1) var picture: texture_2d<f32>;\n\
         @group({group}) @binding(2) var picture_sampler: sampler;\n"
    )
}

fn ui_source() -> String {
    format!(
        "{UI_IMPORT}\n{}{BODY}\n@fragment\nfn fragment(in: UiVertexOutput) -> @location(0) vec4<f32> {{\n    return backdrop(in.uv);\n}}\n",
        header(1)
    )
}

fn mesh_source() -> String {
    format!(
        "{MESH_IMPORT}\n{}{BODY}\n@fragment\nfn fragment(in: VertexOutput) -> @location(0) vec4<f32> {{\n    return backdrop(in.uv);\n}}\n",
        header(2)
    )
}

/// The backdrop as a UI material (the loading screen).
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub(crate) struct WaveMaterial {
    /// x = time, y = width (px), z = height (px), w = 1 to animate, 0 to hold.
    #[uniform(0)]
    params: Vec4,
    #[uniform(0)]
    hero: Vec4,
    /// x = the season (see [`crate::season::shader_index`]). Set once, when
    /// the material is made.
    #[uniform(0)]
    season: Vec4,
    #[texture(1)]
    #[sampler(2)]
    picture: Handle<Image>,
}

impl UiMaterial for WaveMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(UI_SHADER)
    }
}

/// The same backdrop as a 2D mesh material (the launcher). Same fields, same
/// shader body; only the bind group and the vertex input differ.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub(crate) struct WaveMeshMaterial {
    #[uniform(0)]
    params: Vec4,
    #[uniform(0)]
    hero: Vec4,
    #[uniform(0)]
    season: Vec4,
    #[texture(1)]
    #[sampler(2)]
    picture: Handle<Image>,
}

impl Material2d for WaveMeshMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(MESH_SHADER)
    }
}

/// On a camera-drawn [`WaveView`]: the mesh drawing it.
#[derive(Component)]
struct WaveMesh(Entity);

/// On the mesh: the view it draws, and what it changed on the camera it
/// borrowed, to put back when the launcher closes.
#[derive(Component)]
struct LentCamera {
    view: Entity,
    camera: Option<Entity>,
    layers_before: Option<RenderLayers>,
}

fn insert_shaders(mut shaders: ResMut<Assets<Shader>>) {
    let _ = shaders.insert(&UI_SHADER, Shader::from_wesl(ui_source(), "renzora_splash/waves_ui.wesl"));
    let _ = shaders.insert(&MESH_SHADER, Shader::from_wesl(mesh_source(), "renzora_splash/waves_mesh.wesl"));
}

pub(crate) fn register(app: &mut App) {
    app.add_systems(Startup, insert_shaders);
    app.add_plugins((
        UiMaterialPlugin::<WaveMaterial>::default(),
        Material2dPlugin::<WaveMeshMaterial>::default(),
    ));
    app.add_systems(
        Update,
        (attach_waves, lend_camera, sync_waves).chain().run_if(any_with_component::<WaveView>),
    );
    // Every frame, whether or not a view is left: this is what puts the camera
    // back once the launcher has gone.
    app.add_systems(Update, return_camera.run_if(any_with_component::<LentCamera>));
    // After Bevy's own region sync, which empties every blur camera's list in
    // `UiSystems::PostLayout`.
    app.add_systems(
        PostUpdate,
        frost_cards.after(UiSystems::PostLayout).run_if(any_with_component::<Frosted>),
    );
}

#[allow(clippy::type_complexity)]
fn attach_waves(
    mut commands: Commands,
    mut ui_materials: ResMut<Assets<WaveMaterial>>,
    mut mesh_materials: ResMut<Assets<WaveMeshMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    setting: Option<Res<renzora_project_api::SplashSeasonSetting>>,
    views: Query<(Entity, Has<WaveOnCamera>), (With<WaveView>, Without<MaterialNode<WaveMaterial>>, Without<WaveMesh>)>,
) {
    for (e, on_camera) in &views {
        let choice = setting.as_ref().map_or_else(Default::default, |s| s.0);
        let season = Vec4::new(crate::season::shader_index(choice), 0.0, 0.0, 0.0);
        if on_camera {
            let material = mesh_materials.add(WaveMeshMaterial {
                params: Vec4::ZERO,
                hero: Vec4::ZERO,
                season,
                picture: Handle::default(),
            });
            let mesh = commands
                .spawn((
                    Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
                    MeshMaterial2d(material),
                    // Placed and sized every frame by `sync_waves`.
                    Transform::default(),
                    RenderLayers::layer(WAVE_LAYER),
                    LentCamera { view: e, camera: None, layers_before: None },
                    Name::new("splash-waves-mesh"),
                ))
                .id();
            // try_insert: the view can go the same frame it arrives.
            commands.entity(e).try_insert(WaveMesh(mesh));
        } else {
            let handle = ui_materials.add(WaveMaterial {
                params: Vec4::ZERO,
                hero: Vec4::ZERO,
                season,
                picture: Handle::default(),
            });
            commands.entity(e).try_insert(MaterialNode(handle));
        }
    }
}

/// Let the camera the launcher's UI is drawn on see the backdrop's layer, and
/// give it the blur. Done once the UI has a camera, which is a frame or two in.
fn lend_camera(
    mut commands: Commands,
    views: Query<&ComputedUiTargetCamera, With<WaveView>>,
    mut meshes: Query<&mut LentCamera>,
    cameras: Query<Option<&RenderLayers>, With<Camera>>,
) {
    for mut lent in &mut meshes {
        if lent.camera.is_some() {
            continue;
        }
        let Some(camera) = views.get(lent.view).ok().and_then(ComputedUiTargetCamera::get) else { continue };
        let Ok(layers) = cameras.get(camera) else { continue };
        lent.layers_before = layers.cloned();
        lent.camera = Some(camera);
        let with_waves = layers.cloned().unwrap_or_default().with(WAVE_LAYER);
        commands.entity(camera).try_insert((with_waves, BlurRegionCamera::new(FROST)));
    }
}

/// Put the camera back as it was and drop the mesh once its view is gone.
fn return_camera(
    mut commands: Commands,
    meshes: Query<(Entity, &LentCamera)>,
    views: Query<(), With<WaveView>>,
) {
    for (mesh, lent) in &meshes {
        if views.contains(lent.view) {
            continue;
        }
        if let Some(camera) = lent.camera {
            if let Ok(mut c) = commands.get_entity(camera) {
                c.remove::<BlurRegionCamera<DEFAULT_MAX_BLUR_REGIONS_COUNT>>();
                match lent.layers_before.clone() {
                    Some(layers) => c.insert(layers),
                    None => c.remove::<RenderLayers>(),
                };
            }
        }
        commands.entity(mesh).despawn();
    }
}

/// Feed the shader its clock, size and picture, and fit the mesh to its view.
///
/// Holds still only when Launcher Effects is set to **Reduced** by hand. It
/// used to follow the setting's resolved value, and `Auto` resolves to reduced
/// on ultrawide and 4K displays, so on exactly the screens where the backdrop is
/// most visible it never moved. A still frame costs the GPU the same as a
/// moving one here (the shader runs either way), so `Auto` has nothing to save.
#[allow(clippy::type_complexity)]
fn sync_waves(
    time: Res<Time>,
    setting: Option<Res<renzora_project_api::SplashEffectsSetting>>,
    mut ui_materials: ResMut<Assets<WaveMaterial>>,
    mut mesh_materials: ResMut<Assets<WaveMeshMaterial>>,
    views: Query<
        (&ComputedNode, &UiGlobalTransform, &WaveInputs, Option<&MaterialNode<WaveMaterial>>, Option<&WaveMesh>),
        With<WaveView>,
    >,
    mut meshes: Query<(&MeshMaterial2d<WaveMeshMaterial>, &LentCamera, &mut Transform)>,
    cameras: Query<(&Camera, &GlobalTransform)>,
) {
    let held = setting.is_some_and(|s| s.0 == renzora_project_api::SplashEffects::Reduced);
    let animate = if held { 0.0 } else { 1.0 };
    let t = time.elapsed_secs();
    for (cn, ui_xf, inputs, node, mesh) in &views {
        let size = cn.size();
        let params = Vec4::new(t, size.x, size.y, animate);
        if let Some(mut m) = node.and_then(|n| ui_materials.get_mut(&n.0)) {
            m.params = params;
            m.hero = inputs.hero;
            if m.picture != inputs.picture {
                m.picture = inputs.picture.clone();
            }
        }
        let Some(WaveMesh(mesh)) = mesh else { continue };
        let Ok((material, lent, mut xf)) = meshes.get_mut(*mesh) else { continue };
        // Ask the camera where the view's corners are in the world, rather
        // than assume where its projection puts the origin: the editor's UI
        // camera does not centre it, and a quad sized and centred on the
        // assumption covered only the window's top-left quarter.
        if let Some((camera, cam_xf)) = lent.camera.and_then(|c| cameras.get(c).ok()) {
            let inv = cn.inverse_scale_factor();
            let half = size * 0.5;
            let min = (ui_xf.translation - half) * inv;
            let max = (ui_xf.translation + half) * inv;
            if let (Ok(a), Ok(b)) =
                (camera.viewport_to_world_2d(cam_xf, min), camera.viewport_to_world_2d(cam_xf, max))
            {
                let centre = (a + b) * 0.5;
                let scale = (b - a).abs().max(Vec2::ONE).extend(1.0);
                // Well inside the default 2D depth range (1000 either side of
                // the camera), wherever the camera sits.
                let translation = centre.extend(cam_xf.translation().z - 500.0);
                if xf.scale != scale || xf.translation != translation {
                    xf.scale = scale;
                    xf.translation = translation;
                }
            }
        }
        if let Some(mut m) = mesh_materials.get_mut(&material.0) {
            m.params = params;
            m.hero = inputs.hero;
            if m.picture != inputs.picture {
                m.picture = inputs.picture.clone();
            }
        }
    }
}

/// Hand every visible [`Frosted`] card to its camera's blur, cut to what its
/// scroll view and the window leave of it.
#[allow(clippy::type_complexity)]
fn frost_cards(
    mut cameras: Query<&mut BlurRegionCamera<DEFAULT_MAX_BLUR_REGIONS_COUNT>>,
    cards: Query<
        (&ComputedNode, &UiGlobalTransform, &InheritedVisibility, &ComputedUiTargetCamera, Option<&CalculatedClip>),
        With<Frosted>,
    >,
    mut counts: Local<Vec<(Entity, usize)>>,
) {
    counts.clear();
    for (node, xf, visible, target, clip) in &cards {
        if !visible.get() || node.is_empty() {
            continue;
        }
        let Some(camera_entity) = target.get() else { continue };
        let Ok(mut camera) = cameras.get_mut(camera_entity) else { continue };
        let full = Rect::from_center_size(xf.translation, node.size());
        let clip = match clip.map(|c| c.rects()) {
            None => None,
            // Scrolled or paged wholly out of sight.
            Some(None) => continue,
            Some(Some(rects)) => window_space_clip(rects),
        };
        let Some((rect, radii)) = clip_region(full, node.border_radius(), clip) else { continue };
        // Past Bevy's limit it warns once per card per frame, so stop short of
        // it. Cards scrolled out of sight were skipped above, so this only
        // bites with more than that many cards on screen at once.
        let count = match counts.iter_mut().find(|(e, _)| *e == camera_entity) {
            Some((_, n)) => n,
            None => {
                counts.push((camera_entity, 0));
                &mut counts.last_mut().expect("just pushed").1
            }
        };
        if *count < DEFAULT_MAX_BLUR_REGIONS_COUNT {
            *count += 1;
            camera.rounded_blur(rect, radii);
        }
    }
}

/// The area every clipping ancestor leaves, in the window's physical pixels.
/// Bevy keeps each one in its clipping node's own space; nothing on the
/// launcher is rotated, so its corners map straight back.
fn window_space_clip(rects: &[bevy::ui::CalculatedClipRect]) -> Option<Rect> {
    rects.iter().fold(None, |acc: Option<Rect>, c| {
        let to_window = c.world_to_clip_local.inverse();
        let a = to_window.transform_point2(c.rect.min);
        let b = to_window.transform_point2(c.rect.max);
        let r = Rect::from_corners(a, b);
        Some(acc.map_or(r, |acc| acc.intersect(r)))
    })
}

/// `full` cut to `clip`, or `None` if nothing is left. A corner keeps its
/// rounding only while neither edge beside it has been cut.
fn clip_region(
    full: Rect,
    mut radii: bevy::ui::ResolvedBorderRadius,
    clip: Option<Rect>,
) -> Option<(Rect, bevy::ui::ResolvedBorderRadius)> {
    let Some(clip) = clip else { return Some((full, radii)) };
    let rect = full.intersect(clip);
    if rect.width() < 1.0 || rect.height() < 1.0 {
        return None;
    }
    let (left, right) = (rect.min.x > full.min.x, rect.max.x < full.max.x);
    let (top, bottom) = (rect.min.y > full.min.y, rect.max.y < full.max.y);
    if top || left {
        radii.top_left = Vec2::ZERO;
    }
    if top || right {
        radii.top_right = Vec2::ZERO;
    }
    if bottom || right {
        radii.bottom_right = Vec2::ZERO;
    }
    if bottom || left {
        radii.bottom_left = Vec2::ZERO;
    }
    Some((rect, radii))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The structs the two imports bring in (copied from `bevy_ui_render`'s
    /// `ui_vertex_output.wesl` and `bevy_sprite_render`'s `vertex_output.wesl`,
    /// options left out), so a test can hand naga plain WGSL.
    const UI_VERTEX_STRUCT: &str = "struct UiVertexOutput {\n\
         @location(0) uv: vec2<f32>,\n\
         @location(1) border_widths: vec4<f32>,\n\
         @location(2) border_radius_x: vec4<f32>,\n\
         @location(3) border_radius_y: vec4<f32>,\n\
         @location(4) @interpolate(flat) size: vec2<f32>,\n\
         @builtin(position) position: vec4<f32>,\n\
         };";
    const MESH_VERTEX_STRUCT: &str = "struct VertexOutput {\n\
         @builtin(position) position: vec4<f32>,\n\
         @location(0) world_position: vec4<f32>,\n\
         @location(1) world_normal: vec3<f32>,\n\
         @location(2) uv: vec2<f32>,\n\
         };";

    /// The shader compiles only when the splash first draws it, so a mistake in
    /// it would otherwise first show as a blank launcher. Both versions are
    /// checked, each with its import swapped for the struct it brings in.
    #[test]
    fn both_wave_shaders_are_valid_wgsl() {
        for (name, source) in [
            ("ui", ui_source().replace(UI_IMPORT, UI_VERTEX_STRUCT)),
            ("mesh", mesh_source().replace(MESH_IMPORT, MESH_VERTEX_STRUCT)),
        ] {
            if let Err(e) = renzora_shader_api::wgsl::check(&source) {
                panic!("the {name} wave shader does not compile:\n{e}");
            }
        }
    }

    #[test]
    fn a_card_cut_by_its_scroll_view_loses_the_rounding_on_the_cut_side() {
        let r = Vec2::splat(12.0);
        let radii = bevy::ui::ResolvedBorderRadius { top_left: r, top_right: r, bottom_right: r, bottom_left: r };
        let full = Rect::new(0.0, 0.0, 100.0, 100.0);
        let (rect, out) = clip_region(full, radii, Some(Rect::new(0.0, 40.0, 200.0, 200.0))).unwrap();
        assert_eq!(rect, Rect::new(0.0, 40.0, 100.0, 100.0));
        assert_eq!(out.top_left, Vec2::ZERO);
        assert_eq!(out.top_right, Vec2::ZERO);
        assert_eq!(out.bottom_left, r);
        assert!(clip_region(full, radii, Some(Rect::new(0.0, 150.0, 100.0, 200.0))).is_none());
    }
}
