//! Systems that apply viewport render toggles and visualization modes.
//!
//! Two mechanisms:
//!   - Textures / lighting / wireframe / shadows: mutate [`StandardMaterial`]
//!     directly. Only covers StandardMaterial — other material types (terrain,
//!     foliage) ignore these toggles.
//!   - Visualization modes: swap each mesh's material for a
//!     [`ViewportDebugMaterial`] driven by `viewport_debug.wesl`. Works with
//!     any source material type through the generic
//!     [`apply_visualization_mode_for<M>`] system.

use bevy::pbr::{wireframe::WireframeConfig, Material, MeshMaterial3d};
use bevy::prelude::*;
use renzora_scene_api::EditorCamera;
use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;

use crate::debug_material::{DebugParams, ViewportDebugMaterial};
use crate::settings::{RenderToggles, ViewportSettings, VisualizationMode};

// ── Standard-material toggle state (textures/lighting) ──────────────────────

#[derive(Resource, Default)]
pub struct OriginalMaterialStates {
    states: HashMap<AssetId<StandardMaterial>, MaterialState>,
}

#[derive(Clone)]
struct MaterialState {
    unlit: bool,
    base_color: Color,
    base_color_texture: Option<Handle<Image>>,
    emissive: LinearRgba,
    emissive_texture: Option<Handle<Image>>,
    normal_map_texture: Option<Handle<Image>>,
    metallic_roughness_texture: Option<Handle<Image>>,
    occlusion_texture: Option<Handle<Image>>,
    alpha_mode: AlphaMode,
    metallic: f32,
    perceptual_roughness: f32,
}

impl MaterialState {
    fn capture(m: &StandardMaterial) -> Self {
        Self {
            unlit: m.unlit,
            base_color: m.base_color,
            base_color_texture: m.base_color_texture.clone(),
            emissive: m.emissive,
            emissive_texture: m.emissive_texture.clone(),
            normal_map_texture: m.normal_map_texture.clone(),
            metallic_roughness_texture: m.metallic_roughness_texture.clone(),
            occlusion_texture: m.occlusion_texture.clone(),
            alpha_mode: m.alpha_mode,
            metallic: m.metallic,
            perceptual_roughness: m.perceptual_roughness,
        }
    }

    fn apply_to(&self, m: &mut StandardMaterial) {
        m.unlit = self.unlit;
        m.base_color = self.base_color;
        m.base_color_texture = self.base_color_texture.clone();
        m.emissive = self.emissive;
        m.emissive_texture = self.emissive_texture.clone();
        m.normal_map_texture = self.normal_map_texture.clone();
        m.metallic_roughness_texture = self.metallic_roughness_texture.clone();
        m.occlusion_texture = self.occlusion_texture.clone();
        m.alpha_mode = self.alpha_mode;
        m.metallic = self.metallic;
        m.perceptual_roughness = self.perceptual_roughness;
    }
}

/// What [`update_render_toggles`] last acted on.
///
/// The visualization mode belongs here as much as the toggles do, even though
/// this system never renders it: it decides whether the *swap* path owns the
/// materials, and therefore whether this system leaves them mutated. Tracking
/// the toggles alone made "nothing changed" wrong whenever only the
/// visualization moved, and the restore that owed the materials their real
/// colours back never ran. See the guard in `update_render_toggles`.
#[derive(Resource, Default)]
pub struct LastToggleState {
    toggles: Option<RenderToggles>,
    viz: Option<VisualizationMode>,
    /// Whether the mesh editor was open, which decides who draws the wires.
    editing: Option<bool>,
}

/// Generated blockout grid used as the base-color texture when the Textures
/// toggle is off. It's the same image a freshly spawned untextured primitive
/// wears, so "this has no texture" reads identically whether you got there by
/// spawning a shape or by flipping the toggle — a recognizable "no material"
/// default rather than a flat fill. Built once at startup.
#[derive(Resource)]
pub struct DefaultGridTexture(pub Handle<Image>);

impl FromWorld for DefaultGridTexture {
    fn from_world(world: &mut World) -> Self {
        // Reuse the engine-wide handle when it's already there (the runtime
        // inserts renzora_render_api::GridTexture at startup) so Textures-off
        // and "fresh untextured shape" share one image; otherwise build it
        // from the same contract-crate source of truth.
        if let Some(shared) = world.get_resource::<renzora_render_api::GridTexture>() {
            return Self(shared.color.clone());
        }
        let image = renzora_render_api::build_grid_image();
        let mut assets = world.resource_mut::<Assets<Image>>();
        Self(assets.add(image))
    }
}

// ── Debug material swap state (visualization modes) ─────────────────────────

/// Per-entity backup of the original `MeshMaterial3d<M>` handle, parameterized
/// by the source material type so many types can coexist.
#[derive(Component)]
pub struct ViewportDebugBackup<M: Asset>(pub Handle<M>);

/// Per-material-type cache of ViewportDebugMaterial handles.
#[derive(Resource)]
pub struct DebugMaterialCache<M: Asset> {
    map: HashMap<AssetId<M>, Handle<ViewportDebugMaterial>>,
    _p: PhantomData<M>,
}
impl<M: Asset> Default for DebugMaterialCache<M> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            _p: PhantomData,
        }
    }
}

/// Per-material-type last applied debug mode. `None` = not swapped.
#[derive(Resource)]
pub struct LastVizState<M: Asset> {
    mode: Option<f32>,
    _p: PhantomData<M>,
}
impl<M: Asset> Default for LastVizState<M> {
    fn default() -> Self {
        Self {
            mode: None,
            _p: PhantomData,
        }
    }
}

const MODE_FLAT_CLAY: f32 = 5.0;
const MODE_MATCAP: f32 = 6.0;

fn viz_to_mode_index(v: VisualizationMode) -> Option<f32> {
    match v {
        VisualizationMode::None => None,
        VisualizationMode::Normals => Some(0.0),
        VisualizationMode::Roughness => Some(1.0),
        VisualizationMode::Metallic => Some(2.0),
        VisualizationMode::Depth => Some(3.0),
        VisualizationMode::UvChecker => Some(4.0),
        VisualizationMode::Matcap => Some(MODE_MATCAP),
        // Drawn over the finished frame by the virtual geometry renderer;
        // materials stay as they are.
        VisualizationMode::VgClusters
        | VisualizationMode::VgTriangles
        | VisualizationMode::VgLod
        | VisualizationMode::VgInstances
        | VisualizationMode::VgResidency => None,
        // Drawn by the SSIL pass in place of the frame, the same way.
        VisualizationMode::SsilLight
        | VisualizationMode::SsilOcclusion
        | VisualizationMode::SsilHistory => None,
    }
}

/// Pick the debug-shader mode for the current settings, or None to unswap.
/// `is_custom`: custom materials (terrain, foliage, …) can't have their texture
/// maps stripped or be flipped to `unlit` the way `StandardMaterial` can, so for
/// them `!textures` / `!lighting` fall back to the flat-clay debug swap. For
/// `StandardMaterial` (`is_custom = false`) both are handled in
/// `update_render_toggles` by mutating the material in place — stripping its
/// texture maps while leaving it lit — so real scene lighting + shadows survive a
/// textures-off view instead of being replaced by the unlit, shadowless clay
/// shader. (Textures-off used to swap StandardMaterial to flat clay too, which is
/// why turning textures off looked like it also turned lighting + shadows off.)
fn desired_mode_inner(settings: &ViewportSettings, is_custom: bool) -> Option<f32> {
    // Mesh hidden — let the standard-material pass discard its pixels instead
    // of swapping in the (still-solid) debug shader.
    if !settings.render_toggles.mesh {
        return None;
    }
    if let Some(m) = viz_to_mode_index(settings.visualization_mode) {
        return Some(m);
    }
    if is_custom && (!settings.render_toggles.textures || !settings.render_toggles.lighting) {
        return Some(MODE_FLAT_CLAY);
    }
    None
}

fn desired_mode(settings: &ViewportSettings) -> Option<f32> {
    desired_mode_inner(settings, false)
}

fn desired_mode_custom(settings: &ViewportSettings) -> Option<f32> {
    desired_mode_inner(settings, true)
}

fn default_debug_params(mode: f32) -> DebugParams {
    DebugParams {
        config: Vec4::new(mode, 0.5, 0.0, 0.0),
        extra: Vec4::new(0.1, 200.0, 16.0, 0.0),
    }
}

fn standard_debug_params(mode: f32, src: &StandardMaterial) -> DebugParams {
    let has_mr = src.metallic_roughness_texture.is_some();
    DebugParams {
        config: Vec4::new(
            mode,
            src.perceptual_roughness,
            src.metallic,
            if has_mr { 1.0 } else { 0.0 },
        ),
        extra: Vec4::new(0.1, 200.0, 16.0, 0.0),
    }
}

// ── System: toggle standard-material render flags (textures/lighting) ──────

pub fn update_render_toggles(
    settings: Res<ViewportSettings>,
    mut wireframe_config: ResMut<WireframeConfig>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut original_states: ResMut<OriginalMaterialStates>,
    mut last_state: ResMut<LastToggleState>,
    grid: Res<DefaultGridTexture>,
    mut material_events: MessageReader<AssetEvent<StandardMaterial>>,
) {
    let toggles = settings.render_toggles;
    let viz = settings.visualization_mode;

    // The mesh editor draws its own wires, so the global pipeline stands down
    // while it is open.
    //
    // Both were drawing the same mesh: two white lines a fraction of a pixel
    // apart, which reads as one thick smeared one. Worse, they disagree about
    // what an edge is. The mesh editor draws the quads you are actually editing;
    // the wireframe pipeline draws the triangles underneath them, so every face
    // gained a diagonal that belongs to no edge you can select. Its overlay is
    // the better of the two here, and it is the one that can colour a selection.
    let editing = matches!(
        settings.viewport_mode,
        renzora_viewport_api::ViewportMode::Edit
            | renzora_viewport_api::ViewportMode::Sculpt
    );
    let global_wireframe = toggles.wireframe && !editing;
    // The visualization mode counts as a change here, not just the toggles.
    //
    // Wireframe leaves every `StandardMaterial` blanked (below) and hands the
    // screen to the wireframe pipeline. Solid then hands them to the *swap*
    // path, which returns early and leaves them blanked, correctly, because the
    // debug material is what renders. Material and Rendered are the same
    // toggles as Solid with the swap off, so with only the toggles tracked this
    // read as "nothing changed", returned before the restore, and left every
    // mesh in the scene discarding its own fragments — invisible, with no way
    // back short of touching an unrelated toggle.
    let toggles_changed = last_state.toggles != Some(toggles)
        || last_state.viz != Some(viz)
        || last_state.editing != Some(editing);

    // A saved state holds the material's texture handles, so it has to go when
    // the material does. Kept, it is the only thing left holding a closed
    // scene's textures, every one of them, for as long as the editor runs.
    let mut new_materials = false;
    for event in material_events.read() {
        match event {
            AssetEvent::Added { .. } => new_materials = true,
            AssetEvent::Removed { id } => {
                original_states.states.remove(id);
            }
            _ => {}
        }
    }

    // When the viz-swap path is active, StandardMaterial is handled by the debug
    // shader — don't mutate it here. Only the visualization modes swap now;
    // textures-off is handled below by stripping the material's texture maps in
    // place so it stays lit + shadowed. Mesh-off bypasses the swap so we can
    // discard pixels via the standard pipeline.
    let swap_active = toggles.mesh && viz_to_mode_index(settings.visualization_mode).is_some();
    let is_default = toggles.mesh && toggles.textures && toggles.lighting && !toggles.wireframe;

    // Mesh-hidden path: discard every StandardMaterial fragment via alpha mask.
    // Wireframe is rendered by a separate pipeline that picks up Mesh3d, so it
    // remains visible when mesh is off.
    if !toggles.mesh {
        if !toggles_changed && !new_materials {
            return;
        }
        last_state.toggles = Some(toggles);
        last_state.viz = Some(viz);
        last_state.editing = Some(editing);
        wireframe_config.global = global_wireframe;

        let ids: Vec<AssetId<StandardMaterial>> = materials.iter().map(|(id, _)| id).collect();
        for id in &ids {
            if !original_states.states.contains_key(id) {
                if let Some(m) = materials.get(*id) {
                    original_states
                        .states
                        .insert(*id, MaterialState::capture(m));
                }
            }
        }
        for (_, m) in materials.iter_mut() {
            m.base_color = Color::NONE;
            m.alpha_mode = AlphaMode::Mask(0.5);
        }
        return;
    }

    if (swap_active || is_default || !new_materials) && !toggles_changed {
        return;
    }

    if toggles_changed {
        last_state.toggles = Some(toggles);
        last_state.viz = Some(viz);
        last_state.editing = Some(editing);
        wireframe_config.global = global_wireframe;
    }

    if swap_active {
        return;
    }

    let ids: Vec<AssetId<StandardMaterial>> = materials.iter().map(|(id, _)| id).collect();
    for id in &ids {
        if !original_states.states.contains_key(id) {
            if let Some(m) = materials.get(*id) {
                original_states
                    .states
                    .insert(*id, MaterialState::capture(m));
            }
        }
    }

    if is_default {
        for (id, state) in &original_states.states {
            if let Some(mut m) = materials.get_mut(*id) {
                state.apply_to(&mut m);
            }
        }
        return;
    }

    for id in ids {
        let original = original_states.states.get(&id).cloned();
        let Some(mut material) = materials.get_mut(id) else {
            continue;
        };
        if let Some(ref orig) = original {
            orig.apply_to(&mut material);
        }
        if !toggles.lighting {
            material.unlit = true;
        }
        if !toggles.textures {
            // Textures-off = the default "no material" blockout grid, STILL lit
            // by the real scene lights and receiving shadows. Swap the base-color
            // map for the generated grid (matching a freshly spawned untextured
            // primitive) and drop the other maps; leave `unlit` driven solely by
            // the lighting toggle above so shading + shadows are unaffected.
            // (Without this, textures-off swapped the whole mesh to the unlit
            // flat-clay shader, which read as lighting + shadows being turned off
            // too.) Force matte PBR (non-metallic, fairly rough) so every
            // untextured surface reads consistently regardless of its material.
            material.base_color = Color::WHITE;
            material.base_color_texture = Some(grid.0.clone());
            material.emissive = LinearRgba::BLACK;
            material.emissive_texture = None;
            material.normal_map_texture = None;
            material.metallic = 0.0;
            material.metallic_roughness_texture = None;
            material.perceptual_roughness = 0.8;
            material.occlusion_texture = None;
        }
    }
}

// ── Generic viz-mode swap system (works for any Material type) ─────────────

fn apply_swap_generic<M: Material>(
    commands: &mut Commands,
    settings: &ViewportSettings,
    last_viz: &mut LastVizState<M>,
    cache: &mut DebugMaterialCache<M>,
    debug_materials: &mut Assets<ViewportDebugMaterial>,
    source_materials: &Assets<M>,
    q_src: &Query<(Entity, &MeshMaterial3d<M>), Without<ViewportDebugBackup<M>>>,
    q_swapped: &Query<
        (Entity, &ViewportDebugBackup<M>),
        With<MeshMaterial3d<ViewportDebugMaterial>>,
    >,
    desired_fn: fn(&ViewportSettings) -> Option<f32>,
) {
    let desired = desired_fn(settings);
    let changed = last_viz.mode != desired;

    let Some(mode_idx) = desired else {
        // Unswap everything if we were swapped.
        if changed {
            last_viz.mode = None;
            for (entity, backup) in q_swapped.iter() {
                commands
                    .entity(entity)
                    .insert(MeshMaterial3d(backup.0.clone()))
                    .remove::<ViewportDebugBackup<M>>()
                    .remove::<MeshMaterial3d<ViewportDebugMaterial>>();
            }
        }
        return;
    };

    // Mode changed — update cached debug-material uniforms.
    if changed {
        last_viz.mode = Some(mode_idx);
        for dbg_handle in cache.map.values() {
            if let Some(mut dbg) = debug_materials.get_mut(dbg_handle) {
                dbg.params.config.x = mode_idx;
            }
        }
    }

    for (entity, mm) in q_src.iter() {
        let src_handle = mm.0.clone();
        let src_id = src_handle.id();

        let dbg_handle = cache
            .map
            .entry(src_id)
            .or_insert_with(|| {
                let mut dbg = ViewportDebugMaterial::default();
                // If this is a StandardMaterial we can fill scalar roughness/metallic
                // and the MR texture; for other materials those stay defaults and the
                // shader falls back to scalar values.
                let src_any = source_materials.get(src_id);
                let any_mat: Option<&dyn std::any::Any> = src_any.map(|m| m as &dyn std::any::Any);
                if let Some(std_mat) = any_mat.and_then(|a| a.downcast_ref::<StandardMaterial>()) {
                    dbg.params = standard_debug_params(mode_idx, std_mat);
                    dbg.mr_texture = std_mat.metallic_roughness_texture.clone();
                } else {
                    dbg.params = default_debug_params(mode_idx);
                }
                debug_materials.add(dbg)
            })
            .clone();

        if let Some(mut dbg) = debug_materials.get_mut(&dbg_handle) {
            dbg.params.config.x = mode_idx;
        }

        commands
            .entity(entity)
            .insert(ViewportDebugBackup::<M>(src_handle))
            .insert(MeshMaterial3d(dbg_handle))
            .remove::<MeshMaterial3d<M>>();
    }
}

/// Drop the cached debug material of each source material that has been
/// removed.
///
/// The cache is keyed by the source material and its debug material holds
/// that material's metallic/roughness texture, so an entry outliving its
/// material keeps the texture of a scene that has since closed.
pub fn forget_removed_materials<M: Material>(
    mut cache: ResMut<DebugMaterialCache<M>>,
    mut events: MessageReader<AssetEvent<M>>,
) {
    for event in events.read() {
        if let AssetEvent::Removed { id } = event {
            cache.map.remove(id);
        }
    }
}

/// Whether [`apply_visualization_mode_for`] has work: a visualization mode is
/// wanted (it then swaps any material that appeared since), or one was applied
/// and has to be undone. With neither, it would return without touching
/// anything.
pub fn viz_swap_live<M: Material>(settings: Res<ViewportSettings>, last_viz: Res<LastVizState<M>>) -> bool {
    desired_mode(&settings).is_some() || last_viz.mode.is_some()
}

/// [`viz_swap_live`] for [`apply_visualization_mode_for_custom`].
pub fn viz_swap_live_custom<M: Material>(settings: Res<ViewportSettings>, last_viz: Res<LastVizState<M>>) -> bool {
    desired_mode_custom(&settings).is_some() || last_viz.mode.is_some()
}

/// Viz-swap system for `StandardMaterial` — textures-off and lighting are both
/// handled by mutating the material in place in `update_render_toggles` (strip
/// texture maps / set `unlit`), so this swap only fires for visualization modes.
pub fn apply_visualization_mode_for<M: Material>(
    mut commands: Commands,
    settings: Res<ViewportSettings>,
    mut last_viz: ResMut<LastVizState<M>>,
    mut cache: ResMut<DebugMaterialCache<M>>,
    mut debug_materials: ResMut<Assets<ViewportDebugMaterial>>,
    source_materials: Res<Assets<M>>,
    q_src: Query<(Entity, &MeshMaterial3d<M>), Without<ViewportDebugBackup<M>>>,
    q_swapped: Query<
        (Entity, &ViewportDebugBackup<M>),
        With<MeshMaterial3d<ViewportDebugMaterial>>,
    >,
) {
    apply_swap_generic(
        &mut commands,
        &settings,
        &mut last_viz,
        &mut cache,
        &mut debug_materials,
        &source_materials,
        &q_src,
        &q_swapped,
        desired_mode,
    );
}

/// Viz-swap system for custom materials (terrain, foliage, etc.). Also fires
/// on `!lighting`, because those shaders don't expose an unlit flag.
pub fn apply_visualization_mode_for_custom<M: Material>(
    mut commands: Commands,
    settings: Res<ViewportSettings>,
    mut last_viz: ResMut<LastVizState<M>>,
    mut cache: ResMut<DebugMaterialCache<M>>,
    mut debug_materials: ResMut<Assets<ViewportDebugMaterial>>,
    source_materials: Res<Assets<M>>,
    q_src: Query<(Entity, &MeshMaterial3d<M>), Without<ViewportDebugBackup<M>>>,
    q_swapped: Query<
        (Entity, &ViewportDebugBackup<M>),
        With<MeshMaterial3d<ViewportDebugMaterial>>,
    >,
) {
    apply_swap_generic(
        &mut commands,
        &settings,
        &mut last_viz,
        &mut cache,
        &mut debug_materials,
        &source_materials,
        &q_src,
        &q_swapped,
        desired_mode_custom,
    );
}

// ── System: shadow toggle + point-light shadow budget ───────────────────────

/// Maximum number of point lights allowed to cast real-time shadows at once.
///
/// Every shadow-casting point light re-renders the scene to six cube-map faces
/// each frame, so scenes that ship 20+ punctual lights (e.g. Sponza's lamps)
/// spend most of the GPU frame on point-light shadow maps. Like Unity/Unreal/
/// Godot, we cap the count: only the nearest `N` point lights to the editor
/// camera cast shadows; the rest stay fully lit but shadowless. Raising this
/// trades frame time for more shadowing lights.
const MAX_SHADOW_CASTING_POINT_LIGHTS: usize = 4;

/// Maximum number of spot lights allowed to cast real-time shadows at once,
/// the nearest to the editor camera.
///
/// Spot lights used to follow the shadow toggle with no budget, on the
/// assumption that scenes have few of them. A lit street does not: the Bistro
/// with its shop downlights and facade uplighters has 31, each re-rendering the
/// whole scene into its own shadow map every frame, which took the editor from
/// about 30 frames a second to 5. One map each rather than six, so more of them
/// fit in the budget a point light gets.
const MAX_SHADOW_CASTING_SPOT_LIGHTS: usize = 8;

/// Maximum number of directional lights allowed to cast shadows at once.
///
/// Each directional light renders the full cascade set (typically 4 splits)
/// every frame. Scenes frequently end up with two "suns" — the editor's own
/// `Sun` plus a directional light imported from a glTF — which doubles cascade
/// cost for no visual benefit. Only the brightest casts shadows.
const MAX_SHADOW_CASTING_DIRECTIONAL_LIGHTS: usize = 1;

/// The `n` lights nearest the camera (all of them, in no order, without one).
fn nearest_lights(camera: Option<Vec3>, lights: impl Iterator<Item = (Entity, Vec3)>, n: usize) -> HashSet<Entity> {
    let mut scored: Vec<(Entity, f32)> = lights
        .map(|(e, at)| (e, camera.map_or(0.0, |c| c.distance_squared(at))))
        .collect();
    scored.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(n).map(|(e, _)| e).collect()
}

/// The lights allowed to cast shadows this frame: the shadow toggle and the
/// budgets below, decided in the main world and applied in the render world by
/// [`apply_shadow_budget`].
///
/// The budget used to be written into each light's own `shadow_maps_enabled`,
/// every frame. That made the field mean "the budget picked this one" rather
/// than what the user set: every light was a candidate whatever it said, so a
/// street of 28 shadowless lamps still got 4 cube shadow maps plus 8 spot maps
/// (32 renders of the whole Bistro a frame, 7 FPS), and switching Shadows off
/// on a light in the Inspector was undone the next frame. A scene saved then
/// also stored the budget's choice in place of the author's. Now a light's own
/// setting is never touched; only the lights that ask for shadows compete for
/// the budget, and the losers are switched off in their extracted copies.
#[derive(Resource, Clone, Default, bevy::render::extract_resource::ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct ShadowBudget {
    /// Whether any budget applies. `false` until the first decision, so a
    /// frame before it suppresses nothing.
    active: bool,
    allowed: HashSet<Entity>,
}

impl ShadowBudget {
    pub(crate) fn allows(&self, entity: Entity) -> bool {
        !self.active || self.allowed.contains(&entity)
    }
}

/// Decide which lights cast shadows: none while the viewport's shadow toggle is
/// off, otherwise only lights whose own Shadows is on, and of those the
/// brightest [`MAX_SHADOW_CASTING_DIRECTIONAL_LIGHTS`] directional lights and
/// the nearest [`MAX_SHADOW_CASTING_POINT_LIGHTS`] point and
/// [`MAX_SHADOW_CASTING_SPOT_LIGHTS`] spot lights to the camera. Runs every
/// frame so the budget follows the camera.
///
/// **No shadows while nothing renders.** When 3D cameras exist but none is
/// active this frame (the viewport idling under render-on-change, or no
/// viewport on screen), no light is allowed shadows. Point and spot light
/// shadow maps belong to no camera, and Bevy renders them every frame whether
/// or not a camera will read them: the apartment's five shadowed lights cost
/// about 4 ms of GPU and 110 command buffers a frame with nothing on screen
/// changing. The frame a camera wakes, this runs after the activation systems,
/// lets the lights back in and marks them changed, so they are re-extracted
/// and their shadow maps rendered before that frame's cameras read them.
///
/// A light let back into the budget is marked changed, and that is the only
/// write to a light it makes; the value stays the same. Bevy re-extracts a
/// light only when one of its components changes, so the extracted copy
/// [`apply_shadow_budget`] switched off would otherwise stay off: walk
/// towards a lamp with Shadows on and it never got them back until something
/// else about it was edited. Marking it re-extracts it with its own setting.
///
/// The viewport overlay cameras do not count as rendering: they draw gizmos
/// and read no shadow map. Counting them let every gizmo hover bring the
/// shadows back and mark the lights changed, which is a scene change, so the
/// scene rendered too.
pub fn update_shadow_settings(
    camera: Query<&GlobalTransform, With<EditorCamera>>,
    cameras_3d: Query<
        &Camera,
        (With<Camera3d>, Without<renzora_scene_api::ViewportOverlayCamera>),
    >,
    settings: Res<ViewportSettings>,
    mut directional_lights: Query<(Entity, &mut DirectionalLight)>,
    mut point_lights: Query<(Entity, &GlobalTransform, &mut PointLight)>,
    mut spot_lights: Query<(Entity, &GlobalTransform, &mut SpotLight)>,
    mut budget: ResMut<ShadowBudget>,
) {
    // With no 3D camera at all there is nothing to save, so the budget stands.
    let nothing_renders = !cameras_3d.is_empty() && !cameras_3d.iter().any(|c| c.is_active);
    let mut allowed = HashSet::new();
    if settings.render_toggles.shadows && !nothing_renders {
        let cam = camera.iter().next().map(|t| t.translation());
        allowed.extend(nearest_lights(
            cam,
            spot_lights
                .iter()
                .filter(|(_, _, l)| l.shadow_maps_enabled)
                .map(|(e, xf, _)| (e, xf.translation())),
            MAX_SHADOW_CASTING_SPOT_LIGHTS,
        ));
        allowed.extend(nearest_lights(
            cam,
            point_lights
                .iter()
                .filter(|(_, _, l)| l.shadow_maps_enabled)
                .map(|(e, xf, _)| (e, xf.translation())),
            MAX_SHADOW_CASTING_POINT_LIGHTS,
        ));
        // Directional lights: only the brightest casts shadows (avoids paying
        // for a redundant second sun's full cascade set).
        let mut suns: Vec<(Entity, f32)> = directional_lights
            .iter()
            .filter(|(_, l)| l.shadow_maps_enabled)
            .map(|(e, l)| (e, l.illuminance))
            .collect();
        suns.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        allowed.extend(suns.into_iter().take(MAX_SHADOW_CASTING_DIRECTIONAL_LIGHTS).map(|(e, _)| e));
    }
    if budget.active && budget.allowed == allowed {
        return;
    }
    // Before the first decision nothing was switched off, so nothing needs
    // handing back.
    if budget.active {
        for &entity in allowed.difference(&budget.allowed) {
            if let Ok((_, mut light)) = directional_lights.get_mut(entity) {
                light.set_changed();
            } else if let Ok((_, _, mut light)) = point_lights.get_mut(entity) {
                light.set_changed();
            } else if let Ok((_, _, mut light)) = spot_lights.get_mut(entity) {
                light.set_changed();
            }
        }
    }
    budget.active = true;
    budget.allowed = allowed;
}

/// Switch shadows off on the extracted copy of every light the budget left
/// out. Before `prepare_lights`, which is what turns the flag into shadow
/// views. Spot lights extract as `ExtractedPointLight`. The copy is kept
/// between frames, so this only ever switches off; a light let back in is
/// re-extracted by [`update_shadow_settings`] instead.
pub fn apply_shadow_budget(
    budget: Option<Res<ShadowBudget>>,
    mut directional: Query<(&bevy::render::sync_world::MainEntity, &mut bevy::pbr::ExtractedDirectionalLight)>,
    mut point: Query<(&bevy::render::sync_world::MainEntity, &mut bevy::pbr::ExtractedPointLight)>,
) {
    let Some(budget) = budget else { return };
    for (main, mut light) in &mut directional {
        if light.shadow_maps_enabled && !budget.allows(main.id()) {
            light.shadow_maps_enabled = false;
        }
    }
    for (main, mut light) in &mut point {
        if light.shadow_maps_enabled && !budget.allows(main.id()) {
            light.shadow_maps_enabled = false;
        }
    }
}

#[cfg(test)]
mod shadow_budget_tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<ViewportSettings>()
            .init_resource::<ShadowBudget>()
            .add_systems(Update, update_shadow_settings);
        app
    }

    fn point(app: &mut App, at: Vec3, shadows: bool) -> Entity {
        app.world_mut()
            .spawn((
                PointLight {
                    shadow_maps_enabled: shadows,
                    ..default()
                },
                GlobalTransform::from_translation(at),
            ))
            .id()
    }

    /// Only lights that ask for shadows get any, the budget caps them, and no
    /// light's own setting is ever rewritten: a street of shadowless lamps
    /// used to be handed shadow maps, and a light switched off in the
    /// Inspector was switched back on the next frame.
    #[test]
    fn only_lights_asking_for_shadows_compete_and_none_are_rewritten() {
        let mut app = app();
        let off = point(&mut app, Vec3::ZERO, false);
        let near: Vec<Entity> = (0..MAX_SHADOW_CASTING_POINT_LIGHTS)
            .map(|i| point(&mut app, Vec3::X * i as f32, true))
            .collect();
        let far = point(&mut app, Vec3::X * 1000.0, true);
        app.update();

        let budget = app.world().resource::<ShadowBudget>();
        assert!(!budget.allows(off), "a light with Shadows off is never given them");
        assert!(near.iter().all(|e| budget.allows(*e)));
        assert!(!budget.allows(far), "past the budget, the furthest goes without");

        let lights = app.world();
        assert!(!lights.get::<PointLight>(off).unwrap().shadow_maps_enabled);
        assert!(lights.get::<PointLight>(far).unwrap().shadow_maps_enabled, "the light's own setting stays");
    }

    /// A light let back into the budget is marked changed, so Bevy re-extracts
    /// it with its own Shadows setting. Its extracted copy keeps whatever
    /// `apply_shadow_budget` last wrote, and Bevy re-extracts only on a change,
    /// so without this a lamp switched off by the budget stayed shadowless after
    /// the camera came back to it.
    #[test]
    fn a_light_let_back_in_is_re_extracted() {
        #[derive(Resource, Default)]
        struct Touched(Vec<Entity>);
        let mut app = app();
        app.init_resource::<Touched>().add_systems(
            Update,
            (|lights: Query<Entity, Changed<PointLight>>, mut touched: ResMut<Touched>| {
                touched.0 = lights.iter().collect();
            })
            .after(update_shadow_settings),
        );
        let near: Vec<Entity> = (0..MAX_SHADOW_CASTING_POINT_LIGHTS)
            .map(|i| point(&mut app, Vec3::X * i as f32, true))
            .collect();
        let far = point(&mut app, Vec3::X * 1000.0, true);
        app.update();
        app.update();
        assert!(!app.world().resource::<ShadowBudget>().allows(far));
        assert!(app.world().resource::<Touched>().0.is_empty(), "a steady budget touches nothing");

        app.world_mut().despawn(near[0]);
        app.update();
        assert!(app.world().resource::<ShadowBudget>().allows(far));
        assert_eq!(app.world().resource::<Touched>().0, vec![far]);
        assert!(app.world().get::<PointLight>(far).unwrap().shadow_maps_enabled);
    }

    /// While every 3D camera is idle no light gets shadows, since nothing would
    /// read them; the frame one wakes they are back, and the lights are marked
    /// changed so Bevy re-extracts them with their own setting.
    #[test]
    fn idle_cameras_render_no_shadows_and_waking_hands_them_back() {
        #[derive(Resource, Default)]
        struct Touched(Vec<Entity>);
        let mut app = app();
        app.init_resource::<Touched>().add_systems(
            Update,
            (|lights: Query<Entity, Changed<PointLight>>, mut touched: ResMut<Touched>| {
                touched.0 = lights.iter().collect();
            })
            .after(update_shadow_settings),
        );
        let lit = point(&mut app, Vec3::ZERO, true);
        let camera = app
            .world_mut()
            .spawn((Camera3d::default(), Camera { is_active: true, ..default() }))
            .id();
        app.update();
        assert!(app.world().resource::<ShadowBudget>().allows(lit));

        app.world_mut().get_mut::<Camera>(camera).unwrap().is_active = false;
        app.update();
        assert!(!app.world().resource::<ShadowBudget>().allows(lit), "an idle viewport renders no shadow maps");
        assert!(app.world().resource::<Touched>().0.is_empty(), "going idle writes to no light");
        assert!(app.world().get::<PointLight>(lit).unwrap().shadow_maps_enabled, "the light's own setting stays");

        app.world_mut().get_mut::<Camera>(camera).unwrap().is_active = true;
        app.update();
        assert!(app.world().resource::<ShadowBudget>().allows(lit));
        assert_eq!(app.world().resource::<Touched>().0, vec![lit], "re-extracted on waking");
    }

    /// The viewport's shadow toggle switches every light off, and nothing
    /// stored on a light changes.
    #[test]
    fn the_shadow_toggle_allows_none() {
        let mut app = app();
        let lit = point(&mut app, Vec3::ZERO, true);
        app.world_mut().resource_mut::<ViewportSettings>().render_toggles.shadows = false;
        app.update();
        assert!(!app.world().resource::<ShadowBudget>().allows(lit));
        assert!(app.world().get::<PointLight>(lit).unwrap().shadow_maps_enabled);
    }
}
