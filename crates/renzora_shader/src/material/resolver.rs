//! Material resolver — watches entities with `MaterialRef` and resolves them
//! to the appropriate `GraphMaterial` or `CodeShaderMaterial`.

use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::path::Path;
use std::sync::Arc;

use bevy::prelude::*;
use renzora_material_api::MaterialTarget;
use uuid::Uuid;

use super::codegen::{self, FunctionRegistry, MaterialParam};
use super::graph::{MaterialDomain, MaterialFunction, MaterialGraph};
use super::material_ref::MaterialRef;
use super::runtime::{
    new_graph_material, FallbackTexture, GraphMaterial, GraphMaterialShaderState,
};
use crate::runtime::{CodeShaderMaterial, ShaderCache};

/// Scan the directory containing a material file for sibling
/// `*.material_function` files and build a local registry.
fn load_sibling_functions(material_path: &str) -> FunctionRegistry {
    let mut registry: FunctionRegistry = HashMap::new();
    let Some(parent) = Path::new(material_path).parent() else {
        return registry;
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return registry;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("material_function") {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        match serde_json::from_str::<MaterialFunction>(&content) {
            Ok(mat_fn) => {
                registry.insert(mat_fn.name.clone(), mat_fn);
            }
            Err(e) => {
                warn!(
                    "Failed to parse material function '{}': {}",
                    path.display(),
                    e
                );
            }
        }
    }
    registry
}

/// Cache of compiled materials to avoid redundant recompilation.
///
/// `.material` graphs that fall in the "trivial" subset (texture + factor →
/// PBR pin) compile to plain `StandardMaterial` and live in
/// `standard_materials`. Anything procedural (math, noise, animation, custom
/// WGSL) compiles to a `GraphMaterial` (`ExtendedMaterial<StandardMaterial,
/// SurfaceGraphExt>`) and lives in `graph_materials`. A given path is in at
/// most one map at a time; `invalidate` clears all maps so a graph that
/// crosses the trivial/procedural boundary on edit recompiles cleanly.
#[derive(Resource, Default)]
pub struct MaterialCache {
    /// Compiled trivial materials — plain StandardMaterial assets that go
    /// through Bevy's stock PBR pipeline. The vast majority of imported
    /// .material files land here.
    standard_materials: HashMap<String, Handle<bevy::pbr::StandardMaterial>>,
    /// Compiled procedural materials — ExtendedMaterial wrapping a custom
    /// fragment shader generated from the graph.
    graph_materials: HashMap<String, Handle<GraphMaterial>>,
    /// Compiled code shader materials by file path.
    code_materials: HashMap<String, Handle<CodeShaderMaterial>>,
    /// Per-master metadata extracted at compile time. Material instances of
    /// procedural masters look this up to find slot indices for their
    /// override map and to copy the master's authored defaults into the
    /// instance's parameter buffer. Keyed by master `.material` path.
    master_meta: HashMap<String, MasterMeta>,
    /// `(node, first line, last line)` source maps from codegen, keyed by
    /// `.material` path. What lets `report_material_problems` put a compile
    /// error on a graph node. Sits here rather than in `MasterMeta` because
    /// the precompiled path reads it from the saved `.material`, not from
    /// a compile.
    node_line_maps: HashMap<String, Vec<(u64, u32, u32)>>,
    /// Compiled Sprite-domain materials, for `sprite_material`. Here rather
    /// than in a cache of its own so [`MaterialCache::invalidate`], which the
    /// editor calls on save, reaches sprites too.
    sprite_materials: HashMap<String, Handle<super::sprite_material::SpriteGraphExt>>,
    /// Tracks which paths have been loaded (for future hot-reload).
    #[allow(dead_code)]
    loaded_paths: HashMap<String, u64>,
    /// Paths whose compiled material nothing but this cache held at the last
    /// [`MaterialCache::prune_unused`]. Dropped on the next one if still so.
    unused: HashSet<String>,
}

/// Whether this cache's handle is the only strong one left. The asset server
/// tracks assets through weak references, so no other holder means no entity,
/// panel or per-tab pin is using the asset.
fn held_only_here<A: Asset>(handle: &Handle<A>) -> bool {
    matches!(handle, Handle::Strong(arc) if Arc::strong_count(arc) == 1)
}

/// Compile-time metadata about a master `.material` file that material
/// instances need to build their per-instance overrides.
#[derive(Clone)]
pub struct MasterMeta {
    /// Parameters in slot order — index in this `Vec` equals the
    /// `material_params.slots[i]` index the master's WGSL reads from.
    pub parameters: Vec<MaterialParam>,
}

impl MaterialCache {
    /// Remove a cached material so the resolver re-loads it from disk.
    pub fn invalidate(&mut self, path: &str) {
        self.standard_materials.remove(path);
        self.graph_materials.remove(path);
        self.code_materials.remove(path);
        self.master_meta.remove(path);
        self.node_line_maps.remove(path);
        self.sprite_materials.remove(path);
        self.loaded_paths.remove(path);
        self.unused.remove(path);
    }

    /// Let go of compiled materials nothing else uses any more. Each held its
    /// textures, so without this a closed scene's materials, and every texture
    /// they sample, stayed in memory for the rest of the session.
    ///
    /// A path is dropped only once it has been unused on two calls in a row,
    /// so a material cached for an entity whose commands have not landed yet
    /// is never mistaken for an unused one. The
    /// parameter metadata stays, since it is small and material instances
    /// read it. A dropped material is compiled again when next asked for.
    pub fn prune_unused(&mut self) -> usize {
        let idle: HashSet<String> = self
            .standard_materials
            .iter()
            .filter(|(_, h)| held_only_here(h))
            .map(|(p, _)| p)
            .chain(self.graph_materials.iter().filter(|(_, h)| held_only_here(h)).map(|(p, _)| p))
            .chain(self.code_materials.iter().filter(|(_, h)| held_only_here(h)).map(|(p, _)| p))
            .chain(self.sprite_materials.iter().filter(|(_, h)| held_only_here(h)).map(|(p, _)| p))
            .cloned()
            .collect();
        let stale: Vec<String> = idle.intersection(&self.unused).cloned().collect();
        for path in &stale {
            self.standard_materials.remove(path);
            self.graph_materials.remove(path);
            self.code_materials.remove(path);
            self.sprite_materials.remove(path);
        }
        self.unused = idle;
        for path in &stale {
            self.unused.remove(path);
        }
        stale.len()
    }

    pub(super) fn sprite_material(
        &self,
        path: &str,
    ) -> Option<Handle<super::sprite_material::SpriteGraphExt>> {
        self.sprite_materials.get(path).cloned()
    }

    pub(super) fn insert_sprite_material(
        &mut self,
        path: &str,
        handle: Handle<super::sprite_material::SpriteGraphExt>,
    ) {
        self.sprite_materials.insert(path.to_string(), handle);
    }

    /// Number of `.material` files that compiled to plain
    /// `StandardMaterial` (the trivial fast path).
    pub fn standard_count(&self) -> usize {
        self.standard_materials.len()
    }

    /// Number of `.material` files that compiled to procedural
    /// `GraphMaterial` (custom WGSL fragment).
    pub fn graph_count(&self) -> usize {
        self.graph_materials.len()
    }

    /// Number of `.shader` / `.wgsl` files compiled into
    /// `CodeShaderMaterial`.
    pub fn code_count(&self) -> usize {
        self.code_materials.len()
    }

    /// Number of compiled masters whose parameter metadata is cached
    /// for derived material instances.
    pub fn master_meta_count(&self) -> usize {
        self.master_meta.len()
    }
}

/// Every two seconds, drop the cached materials nothing uses any more (see
/// [`MaterialCache::prune_unused`]). In `Last`, after every command of the
/// frame has landed, so a handle just handed to an entity is already counted.
fn prune_material_cache(time: Res<Time<Real>>, mut cache: ResMut<MaterialCache>, mut next: Local<f32>) {
    let now = time.elapsed_secs();
    if now < *next {
        return;
    }
    *next = now + 2.0;
    let dropped = cache.bypass_change_detection().prune_unused();
    if dropped > 0 {
        debug!("[material cache] released {dropped} unused material(s)");
    }
}

/// Marker component added to entities that have been resolved. Defined in the
/// contract crate (every panel that rebinds a material has to remove it) and
/// re-exported here so the resolver's own module path keeps working.
pub use renzora_material_api::MaterialResolved;

/// Outcome of compiling a `.material` file. The classifier in
/// `standard_build` decides which variant we get based on the graph's nodes.
enum CompiledMaterial {
    /// Trivial graph — compiled to a plain StandardMaterial. Renders via
    /// Bevy's stock PBR pipeline, no custom shader.
    Standard(Handle<bevy::pbr::StandardMaterial>),
    /// Procedural graph — compiled to a custom WGSL fragment running on top
    /// of StandardMaterial via ExtendedMaterial. Carries the parameter list
    /// so callers can stash per-master metadata for instance overrides.
    Graph {
        handle: Handle<GraphMaterial>,
        parameters: Vec<MaterialParam>,
        /// Codegen warnings. `Some` only when this resolve ran the codegen
        /// itself — the precompiled path compiles at save time, where the
        /// save site owns the warning, so `None` means "not ours to report".
        warnings: Option<Vec<String>>,
        /// `(node, first line, last line)` — the source map compile errors
        /// are attributed through. From codegen on the live path, from the
        /// embedded artifact's meta (or the legacy `.wgsl.meta` sidecar) on
        /// the precompiled one.
        node_lines: Vec<(u64, u32, u32)>,
    },
}

/// Plugin that resolves `MaterialRef` components to actual materials.
pub struct MaterialResolverPlugin;

impl Plugin for MaterialResolverPlugin {
    fn build(&self, app: &mut App) {
        info!("[runtime] MaterialResolverPlugin");
        app.init_resource::<MaterialCache>()
            .init_resource::<super::perf::MaterialPerfStats>()
            .init_resource::<renzora_project_api::VirtualFileReader>()
            .init_resource::<renzora_diagnostics_api::content_problems::ContentProblems>()
            .register_type::<MaterialRef>()
            .register_type::<super::material_ref::MaterialOverrides>()
            .register_type::<super::material_ref::ParamValue>()
            .init_resource::<renzora_diagnostics_api::diagnostics::MaterialCacheCounts>()
            .init_resource::<super::alpha_override::AlphaVariantCache>()
            .add_systems(
                Update,
                (
                    // Each has work only on what its gate names: a ref that
                    // changed, a ref not yet resolved, a cache that changed.
                    // A change made while one is skipped is still newer than
                    // its last run.
                    re_resolve_changed_material_refs
                        .run_if(any_match_filter::<Changed<MaterialRef>>),
                    resolve_material_refs.run_if(any_match_filter::<(
                        With<MaterialRef>,
                        Without<MaterialResolved>,
                        Without<Sprite>,
                        Without<renzora_material_api::MaterialOwned>,
                    )>),
                    publish_cache_counts.run_if(resource_changed::<MaterialCache>),
                )
                    .chain(),
            )
            .add_systems(Last, prune_material_cache)
            // Overlays (terrain paint layers) wear a shared material at their
            // own alpha mode; deriving the variant has to see the handle the
            // resolver just attached, hence the explicit `after` (which is
            // also what gets a command sync point inserted between the two).
            .add_systems(
                Update,
                (
                    super::alpha_override::apply_material_alpha_overrides
                        .after(resolve_material_refs),
                    super::alpha_override::clear_material_on_ref_removed,
                ),
            );
        // Problems-panel validation: re-composes every graph material's WGSL
        // against all of bevy_pbr's modules and naga-validates it on the main
        // thread. Editor-only — a shipped game has no Problems panel.
        //
        // Gated TWICE, because neither gate alone is enough:
        //
        //   * The `editor` feature keeps `validate.rs` and its `naga_oil`
        //     dependency out of a build that resolves only runtime crates.
        //     That is a binary-size win, and it is ALL it is: `xtask` builds
        //     with one `cargo build --workspace`, so cargo unifies features
        //     across both executables and `renzora_material_editor`'s opt-in
        //     turns this feature on for the runtime binary too. Confirm with
        //     `cargo tree -p renzora_app -p renzora_editor_app -i
        //     renzora_shader -e features` — `editor` is active there, and
        //     absent from `-p renzora_app` alone.
        //   * So correctness rides on `EditorSession`, decided at runtime from
        //     whether the editor bundle is present. Same signal the rest of
        //     the engine branches on, and the only one a shipped game cannot
        //     accidentally satisfy.
        #[cfg(feature = "editor")]
        app
            .init_resource::<MaterialValidationPending>()
            .init_resource::<ValidatorSettle>()
            .add_systems(
                PreUpdate,
                track_validator_settle
                    .after(ensure_shader_validator)
                    .run_if(in_editor_session),
            )
            // `PreUpdate`: the validator arrives via `Commands`, and a material
            // resolved the same frame reports nothing, then is never looked at
            // again. `resource_changed` because the check otherwise allocates
            // a map over every shader each frame, forever; library assets only
            // stream in while the asset set is actually changing.
            .add_systems(
                PreUpdate,
                ensure_shader_validator
                    .run_if(resource_changed::<Assets<Shader>>)
                    .run_if(in_editor_session),
            )
            .add_systems(
                Update,
                report_material_problems
                    .after(resolve_material_refs)
                    .run_if(in_editor_session),
            );
    }
}

/// Resolve again any entity whose [`MaterialRef`] now names a different file
/// than the one it was resolved from.
///
/// The resolver works only on entities without `MaterialResolved`, so a ref
/// changed in place kept drawing its old material unless whoever changed it
/// also took the marker off. The editor's own panels do; Live Link, a script
/// or anything else writing the component does not, and a material changed in
/// the editor while the game ran never reached the game. The marker records
/// its source path, so a real change is told apart from a write of the same
/// value.
fn re_resolve_changed_material_refs(
    mut commands: Commands,
    changed: Query<(Entity, &MaterialRef, &MaterialResolved), Changed<MaterialRef>>,
) {
    for (entity, material, resolved) in &changed {
        if material.0 != resolved.source_path {
            commands.entity(entity).remove::<MaterialResolved>();
        }
    }
}

/// Whether this process is an editor session rather than a shipped game.
///
/// Absent resource reads as "game": `EditorSession` is inserted during runtime
/// setup, so a system scheduled before it lands must not assume editor.
#[cfg(feature = "editor")]
fn in_editor_session(session: Option<Res<renzora_project_api::EditorSession>>) -> bool {
    session.is_some_and(|s| s.is_editor())
}

/// The fragment source each graph material's shader was built from, as
/// codegen (or a saved `.material`) wrote it, keyed by shader uuid.
///
/// For a `.material` saved before Bevy 0.20 the bound `Shader` holds a WESL
/// translation, but the node source map indexes lines of the text the
/// material holds, and the validator maps its errors back onto those lines.
/// So that text is what gets validated. A side table
/// rather than a field because the uuid is all `GraphMaterial` can carry (see
/// `surface_ext.rs`); entries are dropped once their shader is gone.
#[cfg(feature = "editor")]
fn authored_sources() -> std::sync::MutexGuard<'static, HashMap<Uuid, String>> {
    static SOURCES: std::sync::OnceLock<std::sync::Mutex<HashMap<Uuid, String>>> =
        std::sync::OnceLock::new();
    SOURCES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// A graph material's shader id, derived from the shader's source.
///
/// Materials made by the same graph, which is most of an imported model's,
/// differ only in the textures they bind, so their shaders are the same text.
/// A fresh random id for each made Bevy compile every one of them separately,
/// several render pipelines apiece: the Bistro's 132 materials queued 520
/// pipelines and drew black for twelve seconds after the project opened. The
/// same source now gets the same id, so a shader and its pipelines are compiled
/// once and shared. A changed graph gives a changed source and so a new id,
/// which is still what makes an edited material recompile.
///
/// Two differently keyed hashes make up the 128 bits, which only have to agree
/// within one run of the editor.
fn shader_uuid_for(source: &str) -> Uuid {
    use std::hash::{Hash, Hasher};
    let half = |salt: &str| {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        salt.hash(&mut hasher);
        source.hash(&mut hasher);
        hasher.finish()
    };
    Uuid::from_u64_pair(half("renzora graph shader, high"), half("renzora graph shader, low"))
}

/// How many material validations are still running in the background.
///
/// Zero means every material the editor holds has its verdict in
/// `ContentProblems`; tests wait on it rather than on a frame count.
#[cfg(feature = "editor")]
#[derive(Resource, Default)]
pub struct MaterialValidationPending(pub usize);

/// Frames the shader-library count must hold still before materials are
/// validated against it.
///
/// Libraries stream in over many frames while a project loads, and each new
/// one invalidates every verdict. Validating on every change compiled each
/// material several times over during a load, for verdicts thrown away a few
/// frames later.
#[cfg(feature = "editor")]
const LIBRARY_SETTLE_FRAMES: u32 = 10;

/// One material's validation, running on the async compute pool.
#[cfg(feature = "editor")]
struct ValidationJob {
    uuid: Uuid,
    libraries: usize,
    task: bevy::tasks::Task<Vec<renzora_diagnostics_api::content_problems::ContentProblem>>,
}

/// Compile the WGSL each graph material binds and record what the compiler says.
///
/// Keyed on the shader uuid rather than driven off the resolve, because the
/// validator needs bevy_pbr's libraries and those land a frame after the first
/// material resolves. A fresh uuid per compile catches recompiles too.
///
/// The compiles run on the async compute pool. Each costs tens of
/// milliseconds, and a scene's worth of them on the main thread froze the
/// editor for seconds while a project loaded.
#[cfg(feature = "editor")]
#[allow(clippy::too_many_arguments)]
fn report_material_problems(
    mut checked: Local<HashMap<String, (Uuid, usize)>>,
    mut jobs: Local<HashMap<String, ValidationJob>>,
    mut settle: Local<(usize, u32)>,
    mut pending: ResMut<MaterialValidationPending>,
    cache: Res<MaterialCache>,
    graph_materials: Option<Res<Assets<GraphMaterial>>>,
    shaders: Option<Res<Assets<Shader>>>,
    validator: Option<Res<super::validate::ShaderValidator>>,
    mut problems: ResMut<renzora_diagnostics_api::content_problems::ContentProblems>,
) {
    let (Some(validator), Some(graph_materials), Some(shaders)) =
        (validator, graph_materials, shaders)
    else {
        return;
    };
    let libraries = validator.library_count();
    let current_uuid = |path: &str| {
        cache
            .graph_materials
            .get(path)
            .and_then(|handle| graph_materials.get(handle))
            .and_then(|m| m.extension.shader_uuid)
    };
    // Materials with the same source share one shader id (see
    // `shader_uuid_for`), so an id leaving one material may still be another's.
    let in_use = |uuid: Uuid| {
        cache
            .graph_materials
            .values()
            .any(|handle| graph_materials.get(handle).and_then(|m| m.extension.shader_uuid) == Some(uuid))
    };

    // Collect finished compiles. A verdict for a shader that has since been
    // replaced, or a material that left the cache, describes nothing on
    // screen, so it is dropped instead of reported.
    jobs.retain(|path, job| {
        let Some(found) = bevy::tasks::futures::check_ready(&mut job.task) else {
            return true;
        };
        if current_uuid(path) == Some(job.uuid) {
            // Logged to both consoles, once per compile (the uuid key):
            // `warn!` feeds Scene Diagnostics via `runtime_warnings`,
            // `console_error` feeds the Console panel's buffer.
            for problem in &found {
                warn!("{}: {}", path, problem.message);
                renzora_log_api::console_error("Material", format!("{path}: {}", problem.message));
            }
            // Errors only: the compile sites own the Warning rows for this path.
            problems.set_severity(
                path.clone(),
                renzora_diagnostics_api::content_problems::ProblemSeverity::Error,
                found,
            );
            checked.insert(path.clone(), (job.uuid, job.libraries));
        }
        false
    });
    // Dropping a task cancels it.
    jobs.retain(|path, _| cache.graph_materials.contains_key(path));

    // Drop the authored source of a material that left the cache. Only ever by
    // a uuid this system recorded: the table is shared by every `App` in the
    // process (the tests run several), so pruning by "not in my shader
    // assets" would delete another app's entries.
    checked.retain(|path, (uuid, _)| {
        let keep = cache.graph_materials.contains_key(path);
        if !keep && !in_use(*uuid) {
            authored_sources().remove(uuid);
        }
        keep
    });

    if settle.0 != libraries {
        *settle = (libraries, 0);
    } else {
        settle.1 = settle.1.saturating_add(1);
    }
    let settled = settle.1 >= LIBRARY_SETTLE_FRAMES;

    // Every material still owed a verdict: running, or waiting for the
    // libraries to settle.
    let mut outstanding = 0;
    for (path, handle) in &cache.graph_materials {
        let Some(uuid) = graph_materials
            .get(handle)
            .and_then(|m| m.extension.shader_uuid)
        else {
            continue;
        };
        // The library count is part of the key: a verdict reached against a
        // validator that had fewer libraries was reached against imports that
        // had not arrived yet, and has to be taken again.
        if checked.get(path) == Some(&(uuid, libraries)) {
            continue;
        }
        // A recompile replaced this path's shader; its old source is dead.
        if let Some((old, _)) = checked.get(path).filter(|(old, _)| *old != uuid && !in_use(*old)) {
            authored_sources().remove(old);
        }
        // Wait for the shader itself, which lands with the material.
        if !shaders.contains(&Handle::<Shader>::Uuid(uuid, PhantomData)) {
            continue;
        }
        let Some(source) = authored_sources().get(&uuid).cloned() else {
            continue;
        };
        outstanding += 1;
        // Not while the libraries are still arriving, and never a second
        // compile of this exact shader against these libraries.
        if !settled
            || jobs
                .get(path)
                .is_some_and(|job| job.uuid == uuid && job.libraries == libraries)
        {
            continue;
        }
        let node_lines = cache.node_line_maps.get(path).cloned().unwrap_or_default();
        let job_validator = validator.clone();
        let task = bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::new)
            .spawn(async move { job_validator.problems_for_source(&source, &node_lines) });
        // Replaces (and so cancels) a compile of an older shader or library set.
        jobs.insert(path.clone(), ValidationJob { uuid, libraries, task });
    }
    pending.0 = outstanding;
}

/// Build the validator once the shader libraries have loaded, and rebuild it
/// whenever their number changes.
///
/// Not at plugin-build time: bevy_pbr's libraries are embedded assets and only
/// land in `Assets<Shader>` over the frames that follow, so a validator built
/// on the first one that appears is missing most of the imports a material
/// needs.
#[cfg(feature = "editor")]
fn ensure_shader_validator(
    mut commands: Commands,
    existing: Option<Res<super::validate::ShaderValidator>>,
    shaders: Option<Res<Assets<Shader>>>,
) {
    let Some(shaders) = shaders else { return };
    let count = super::validate::library_count(&shaders);
    if count == 0 || existing.map(|v| v.library_count()) == Some(count) {
        return;
    }
    commands.insert_resource(super::validate::ShaderValidator::new(&shaders));
}

/// System that finds entities with `MaterialRef` + `Mesh3d` that don't yet have a resolved material,
/// loads the file, compiles it, and attaches the material handle.
#[allow(clippy::too_many_arguments)]
/// How long one frame may spend building materials the cache does not hold.
const RESOLVE_BUDGET: std::time::Duration = std::time::Duration::from_millis(6);

fn resolve_material_refs(
    mut commands: Commands,
    // Sprites wear a `SpriteMaterial`, resolved by `sprite_material`.
    // A mesh whose material its own system owns (a particle draw) is never
    // given a second one: see `MaterialOwned`.
    query: Query<
        (Entity, &MaterialRef),
        (
            Without<MaterialResolved>,
            Without<Sprite>,
            Without<renzora_material_api::MaterialOwned>,
        ),
    >,
    mut cache: ResMut<MaterialCache>,
    mut perf: ResMut<super::perf::MaterialPerfStats>,
    mut problems: ResMut<renzora_diagnostics_api::content_problems::ContentProblems>,
    standard_materials: Option<ResMut<Assets<bevy::pbr::StandardMaterial>>>,
    graph_materials: Option<ResMut<Assets<GraphMaterial>>>,
    code_materials: Option<ResMut<Assets<CodeShaderMaterial>>>,
    shaders: Option<ResMut<Assets<Shader>>>,
    shader_state: Option<ResMut<GraphMaterialShaderState>>,
    shader_cache: Option<ResMut<ShaderCache>>,
    // One parameter, because a system takes at most sixteen.
    (shader_registry, mut code_gate): (
        Option<Res<crate::registry::ShaderBackendRegistry>>,
        CodeShaderGate,
    ),
    fallback_texture: Option<Res<FallbackTexture>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    file_reader: Option<Res<renzora_project_api::VirtualFileReader>>,
    asset_server: Res<AssetServer>,
) {
    use super::perf::MaterialKind;
    // `bevy::platform::time::Instant`, never `std`'s — std's panics on wasm.
    use bevy::platform::time::Instant;
    let Some(mut standard_materials) = standard_materials else {
        return;
    };
    let Some(mut graph_materials) = graph_materials else {
        return;
    };
    let Some(mut code_materials) = code_materials else {
        return;
    };
    let Some(mut shaders) = shaders else {
        return;
    };
    let Some(mut shader_state) = shader_state else {
        return;
    };
    let Some(mut shader_cache) = shader_cache else {
        return;
    };
    let Some(shader_registry) = shader_registry else {
        return;
    };
    let default_reader = renzora_project_api::VirtualFileReader::default();
    let reader = file_reader.as_deref().unwrap_or(&default_reader);
    // Opening a scene with the Bistro in it asks for well over a hundred
    // materials the cache has never seen, and reading and building every one
    // in the same frame froze the editor for 600 ms. Work past the budget waits
    // for the next frame: the entity keeps no `MaterialResolved`, so the query
    // finds it again, and meanwhile it shows the material it was imported with.
    // Cache hits are cheap and always run, and at least one miss runs per frame
    // so a single slow material still makes progress.
    let frame_start = Instant::now();
    let mut built_one = false;
    for (entity, mat_ref) in query.iter() {
        let path = &mat_ref.0;

        // Check the trivial (StandardMaterial) cache first — it's the fast
        // path for imported materials.
        if let Some(handle) = cache.standard_materials.get(path) {
            // Strip any leftover GraphMaterial from a prior render frame so
            // the entity ends up with exactly one MeshMaterial3d component.
            commands
                .entity(entity)
                .remove::<MeshMaterial3d<GraphMaterial>>();
            commands.entity(entity).try_insert((
                MeshMaterial3d(handle.clone()),
                MaterialResolved {
                    source_path: path.clone(),
                },
            ));
            perf.record_cache_hit(path, MaterialKind::Standard);
            continue;
        }

        // Check graph material cache (procedural path)
        if let Some(handle) = cache.graph_materials.get(path) {
            commands
                .entity(entity)
                .remove::<MeshMaterial3d<bevy::pbr::StandardMaterial>>();
            commands.entity(entity).try_insert((
                MeshMaterial3d(handle.clone()),
                MaterialResolved {
                    source_path: path.clone(),
                },
            ));
            perf.record_cache_hit(path, MaterialKind::Graph);
            continue;
        }

        // Check code material cache
        if let Some(handle) = cache.code_materials.get(path) {
            commands.entity(entity).try_insert((
                MeshMaterial3d(handle.clone()),
                MaterialResolved {
                    source_path: path.clone(),
                },
            ));
            perf.record_cache_hit(path, MaterialKind::Code);
            continue;
        }

        if built_one && frame_start.elapsed() >= RESOLVE_BUDGET {
            continue;
        }
        built_one = true;

        // Resolve asset-relative path to full filesystem path via CurrentProject.
        // Normalize to forward slashes and strip leading "./" for rpak compatibility.
        let fs_path = if std::path::Path::new(path).is_absolute() {
            path.clone()
        } else if let Some(ref proj) = project {
            let raw = proj.resolve_path(path).to_string_lossy().to_string();
            let normalized = raw.replace('\\', "/");
            normalized
                .strip_prefix("./")
                .unwrap_or(&normalized)
                .to_string()
        } else {
            path.clone()
        };

        // Determine file type and resolve. `.material` is the unified
        // extension for both masters and derived (instance) files —
        // content distinguishes (presence of a non-empty `master`
        // field). `.material_instance` is kept as a deprecated suffix
        // so projects with old files keep loading; new instances are
        // always written as `.material`.
        if path.ends_with(".material") || path.ends_with(".material_instance") {
            let is_derived = is_derived_material_file(&fs_path, reader);
            let start = Instant::now();
            let result = if is_derived {
                resolve_material_instance_file(
                    &fs_path,
                    project.as_deref(),
                    &mut cache,
                    &mut standard_materials,
                    &mut graph_materials,
                    &mut shaders,
                    &mut shader_state,
                    &fallback_texture,
                    &asset_server,
                    reader,
                )
            } else {
                resolve_material_file(
                    &fs_path,
                    project.as_deref(),
                    &mut standard_materials,
                    &mut graph_materials,
                    &mut shaders,
                    &mut shader_state,
                    &fallback_texture,
                    &asset_server,
                    reader,
                )
            };
            let compile_dur = start.elapsed();
            match result {
                Some(CompiledMaterial::Standard(handle)) => {
                    // A trivial material is a plain `StandardMaterial` on Bevy's
                    // own pipeline — no generated WGSL, so nothing to be wrong.
                    problems.clear_path(path);
                    cache
                        .standard_materials
                        .insert(path.clone(), handle.clone());
                    commands
                        .entity(entity)
                        .remove::<MeshMaterial3d<GraphMaterial>>();
                    commands.entity(entity).try_insert((
                        MeshMaterial3d(handle),
                        MaterialResolved {
                            source_path: path.clone(),
                        },
                    ));
                    perf.record_compile_success(path, MaterialKind::Standard, compile_dur);
                }
                Some(CompiledMaterial::Graph { handle, parameters, warnings, node_lines }) => {
                    cache.graph_materials.insert(path.clone(), handle.clone());
                    // This resolve ran the codegen, so it owns the path's
                    // Warning rows. `None` (precompiled, instance) leaves
                    // them to whoever compiled the shader.
                    if let Some(warnings) = warnings {
                        problems.set_severity(
                            path.clone(),
                            renzora_diagnostics_api::content_problems::ProblemSeverity::Warning,
                            warnings
                                .iter()
                                .map(|w| renzora_diagnostics_api::content_problems::ContentProblem {
                                    severity: renzora_diagnostics_api::content_problems::ProblemSeverity::Warning,
                                    message: w.clone(),
                                    line: None,
                                    node_id: None,
                                })
                                .collect(),
                        );
                    }
                    // Master-meta only applies to non-derived files —
                    // derived files inherit their master's parameter
                    // list, which we don't re-cache here.
                    if !is_derived {
                        cache
                            .master_meta
                            .insert(path.clone(), MasterMeta { parameters });
                        cache.node_line_maps.insert(path.clone(), node_lines);
                    }
                    commands
                        .entity(entity)
                        .remove::<MeshMaterial3d<bevy::pbr::StandardMaterial>>();
                    commands.entity(entity).try_insert((
                        MeshMaterial3d(handle),
                        MaterialResolved {
                            source_path: path.clone(),
                        },
                    ));
                    perf.record_compile_success(path, MaterialKind::Graph, compile_dur);
                }
                None => {
                    let err = format!(
                        "compile returned None (derived={}, fs_path={})",
                        is_derived, fs_path
                    );
                    warn!("Failed to resolve material file: {} ({})", path, err);
                    renzora_log_api::console_error("Material", format!("Failed to resolve {path}: {err}"));
                    problems.set(
                        path.clone(),
                        vec![renzora_diagnostics_api::content_problems::ContentProblem {
                            severity: renzora_diagnostics_api::content_problems::ProblemSeverity::Error,
                            message: err.clone(),
                            line: None,
                            node_id: None,
                        }],
                    );
                    commands.entity(entity).try_insert(MaterialResolved {
                        source_path: path.clone(),
                    });
                    perf.record_compile_failure(path, compile_dur, err);
                }
            }
        } else if path.ends_with(".shader")
            || path.ends_with(".wgsl")
            || path.ends_with(".wesl")
            || path.ends_with(".glsl")
            || path.ends_with(".frag")
            || path.ends_with(".vert")
        {
            // A `.wgsl` paired with a `<path>.meta` sidecar is compiled output
            // from the legacy three-file layout — assemble it as a
            // GraphMaterial so a scene still renders if something points
            // straight at one. Current editors embed the shader in the
            // `.material` and write no `.wgsl` at all.
            //
            // No sidecar → hand-written shader, which is a first-class asset
            // in its own right: it falls through to the raw-shader path and
            // stays editable in place (including hot-reload).
            if path.ends_with(".wgsl") {
                if let Some((wgsl, meta)) =
                    load_compiled_from_vfs(&fs_path, project.as_deref(), reader)
                {
                    let (handle, parameters) = assemble_graph_material(
                        &fs_path,
                        wgsl,
                        meta.domain,
                        meta.alpha_mode,
                        meta.double_sided,
                        meta.requires_transmission,
                        &meta.texture_bindings,
                        meta.parameters,
                        // Legacy `.wgsl` + `.meta` layout — no graph beside it.
                        None,
                        &mut graph_materials,
                        &mut shaders,
                        &fallback_texture,
                        &asset_server,
                    );
                    cache.graph_materials.insert(path.clone(), handle.clone());
                    cache
                        .master_meta
                        .insert(path.clone(), MasterMeta { parameters });
                    commands
                        .entity(entity)
                        .remove::<MeshMaterial3d<bevy::pbr::StandardMaterial>>();
                    commands.entity(entity).try_insert((
                        MeshMaterial3d(handle),
                        MaterialResolved {
                            source_path: path.clone(),
                        },
                    ));
                    continue;
                }
            }
            let start = Instant::now();
            let is_shader_file = path.ends_with(".shader");
            let compiled = if is_shader_file {
                compile_shader_file(&fs_path, &shader_registry, reader)
            } else {
                compile_raw_shader(&fs_path, path, &shader_registry, reader)
            };
            let wgsl = match compiled {
                Ok(wgsl) => wgsl,
                Err(message) => {
                    reject_code_shader(path, entity, vec![message], start, &mut commands, &mut problems, &mut perf);
                    continue;
                }
            };
            // Imports beside the shader are read through the same reader the
            // resolver uses, so a packed project checks what it will load.
            let read_file = |rel: &str| {
                let fs = project
                    .as_ref()
                    .map(|p| p.resolve_path(rel).to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|| rel.to_string());
                reader.read_string(&fs)
            };
            match code_gate.verdict(&wgsl, path, MaterialTarget::Mesh, &read_file) {
                // Not settled enough to judge yet. No `MaterialResolved`, so
                // the entity is tried again next frame and keeps its current
                // look meanwhile.
                CodeShaderVerdict::Wait => continue,
                CodeShaderVerdict::Reject(found) => {
                    reject_code_shader(path, entity, found, start, &mut commands, &mut problems, &mut perf);
                    continue;
                }
                CodeShaderVerdict::Bind => {}
            }
            problems.clear_path(path);
            let handle = if is_shader_file {
                let label = format!("code_shader://{}", fs_path);
                let shader_handle = shader_cache.get_or_insert(&wgsl, &label, &mut shaders);
                code_materials.add(CodeShaderMaterial { shader_handle, ..Default::default() })
            } else {
                bind_raw_shader(
                    &wgsl,
                    path,
                    project.as_deref(),
                    &asset_server,
                    &mut code_materials,
                    &mut shaders,
                    &mut shader_cache,
                    reader,
                )
            };
            cache.code_materials.insert(path.clone(), handle.clone());
            commands
                .entity(entity)
                .remove::<(MeshMaterial3d<bevy::pbr::StandardMaterial>, MeshMaterial3d<GraphMaterial>)>();
            commands.entity(entity).try_insert((
                MeshMaterial3d(handle),
                MaterialResolved {
                    source_path: path.clone(),
                },
            ));
            perf.record_compile_success(path, MaterialKind::Code, start.elapsed());
        } else {
            warn!("MaterialRef has unsupported extension: {}", path);
            commands.entity(entity).try_insert(MaterialResolved {
                source_path: path.clone(),
            });
        }
    }
}

/// What a code shader the resolver tried to bind came to, from
/// [`CodeShaderGate::verdict`].
// A game build binds without checking, so only the editor ever constructs
// the other two.
#[cfg_attr(not(feature = "editor"), allow(dead_code))]
pub(super) enum CodeShaderVerdict {
    /// Safe to put in a pipeline.
    Bind,
    /// Would abort wgpu, or does not compile: each message says why.
    Reject(Vec<String>),
    /// The shader libraries are still arriving, so a verdict now could reject
    /// a good shader for an import that has not landed. Ask again next frame.
    Wait,
}

/// Whether a hand-written mesh shader may be bound.
///
/// In the editor, every code shader is checked by
/// [`super::validate::ShaderValidator::code_shader_problems`] before it reaches
/// a pipeline: a shader that disagrees with the pipeline is an unrecoverable
/// wgpu error, which closed the editor the first time one was put on a mesh. A
/// shipped game binds without checking: it carries no validator, and its
/// shaders are ones the editor already bound.
#[cfg(feature = "editor")]
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct CodeShaderGate<'w, 's> {
    validator: Option<Res<'w, super::validate::ShaderValidator>>,
    settle: Option<Res<'w, ValidatorSettle>>,
    session: Option<Res<'w, renzora_project_api::EditorSession>>,
    /// Verdicts by (source and path, library count). A scene with one shader on
    /// a hundred meshes checks it once, and a new library set checks again.
    verdicts: Local<'s, HashMap<(u64, usize), Vec<String>>>,
}

#[cfg(feature = "editor")]
impl CodeShaderGate<'_, '_> {
    pub(super) fn verdict(
        &mut self,
        source: &str,
        asset_path: &str,
        target: MaterialTarget,
        read_file: &dyn Fn(&str) -> Option<String>,
    ) -> CodeShaderVerdict {
        if let Some(refusal) = wrong_target(source, target) {
            return CodeShaderVerdict::Reject(vec![refusal]);
        }
        if !self.session.as_ref().is_some_and(|s| s.is_editor()) {
            return CodeShaderVerdict::Bind;
        }
        let Some(validator) = self.validator.as_ref() else {
            return CodeShaderVerdict::Wait;
        };
        if self.settle.as_ref().map_or(0, |s| s.0) < LIBRARY_SETTLE_FRAMES {
            return CodeShaderVerdict::Wait;
        }
        let key = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            source.hash(&mut hasher);
            asset_path.hash(&mut hasher);
            (target == MaterialTarget::Sprite).hash(&mut hasher);
            (hasher.finish(), validator.library_count())
        };
        let found = self
            .verdicts
            .entry(key)
            .or_insert_with(|| validator.code_shader_problems(source, asset_path, target, read_file));
        if found.is_empty() {
            CodeShaderVerdict::Bind
        } else {
            CodeShaderVerdict::Reject(found.clone())
        }
    }
}

/// Without the editor feature there is no validator, and nothing to wait for.
#[cfg(not(feature = "editor"))]
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct CodeShaderGate<'w, 's> {
    _session: Option<Res<'w, renzora_project_api::EditorSession>>,
    _local: Local<'s, ()>,
}

#[cfg(not(feature = "editor"))]
impl CodeShaderGate<'_, '_> {
    pub(super) fn verdict(
        &mut self,
        source: &str,
        _: &str,
        target: MaterialTarget,
        _: &dyn Fn(&str) -> Option<String>,
    ) -> CodeShaderVerdict {
        match wrong_target(source, target) {
            Some(refusal) => CodeShaderVerdict::Reject(vec![refusal]),
            None => CodeShaderVerdict::Bind,
        }
    }
}

/// A shader written for the other pipeline. Checked in a game as well as the
/// editor, because it costs a scan of the text and the alternative is a wgpu
/// abort: a sprite shader's inputs and bindings exist only in the 2D
/// pipeline, and a mesh shader's only in the 3D one.
fn wrong_target(source: &str, target: MaterialTarget) -> Option<String> {
    let written_for = MaterialTarget::of_shader_source(source);
    (written_for != target).then(|| match written_for {
        MaterialTarget::Sprite => {
            "is a sprite shader (it imports bevy_sprite_render), so it goes on a sprite, not a mesh.".to_string()
        }
        MaterialTarget::Mesh => {
            "is a mesh shader. A sprite shader imports bevy_sprite_render for its inputs; see the Shaders docs."
                .to_string()
        }
    })
}

/// Frames since the shader validator was last rebuilt, which is how long the
/// library set has held still.
#[cfg(feature = "editor")]
#[derive(Resource, Default)]
struct ValidatorSettle(u32);

#[cfg(feature = "editor")]
fn track_validator_settle(
    validator: Option<Res<super::validate::ShaderValidator>>,
    mut settle: ResMut<ValidatorSettle>,
) {
    match validator {
        Some(v) if !v.is_changed() => settle.0 = settle.0.saturating_add(1),
        _ => settle.0 = 0,
    }
}

/// A code shader that will not be bound: say why in the Console and the
/// Problems panel, and mark the entity resolved so it is not tried every frame.
/// It keeps whatever it wore before, which after an edit is the last version
/// that worked. Saving the file again resolves it afresh.
fn reject_code_shader(
    path: &str,
    entity: Entity,
    messages: Vec<String>,
    start: bevy::platform::time::Instant,
    commands: &mut Commands,
    problems: &mut renzora_diagnostics_api::content_problems::ContentProblems,
    perf: &mut super::perf::MaterialPerfStats,
) {
    use renzora_diagnostics_api::content_problems::{ContentProblem, ProblemSeverity};
    for message in &messages {
        renzora_log_api::console_error("Material", format!("{path}: {message}"));
    }
    perf.record_compile_failure(path, start.elapsed(), messages.join("; "));
    problems.set(
        path.to_string(),
        messages
            .into_iter()
            .map(|message| ContentProblem {
                severity: ProblemSeverity::Error,
                message,
                line: None,
                node_id: None,
            })
            .collect(),
    );
    commands.entity(entity).try_insert(MaterialResolved {
        source_path: path.to_string(),
    });
}

/// The shader a `.shader` JSON file holds, compiled by its backend.
fn compile_shader_file(
    path: &str,
    registry: &crate::registry::ShaderBackendRegistry,
    reader: &renzora_project_api::VirtualFileReader,
) -> Result<String, String> {
    let content = reader.read_string(path).ok_or_else(|| "could not be read".to_string())?;
    let shader_file: crate::file::ShaderFile =
        serde_json::from_str(&content).map_err(|e| format!("is not a shader file ({e})"))?;
    let language = if shader_file.language.is_empty() {
        crate::file::detect_language(&shader_file.shader_source).to_string()
    } else {
        shader_file.language.clone()
    };
    registry
        .compile(&language, &shader_file.shader_source)
        .map_err(|e| e.message)
}

/// The shader a hand-written file (.wgsl, .wesl, .glsl, .frag, .vert)
/// compiles to, its language detected from the file.
pub(super) fn compile_raw_shader(
    path: &str,
    asset_path: &str,
    registry: &crate::registry::ShaderBackendRegistry,
    reader: &renzora_project_api::VirtualFileReader,
) -> Result<String, String> {
    let source = reader.read_string(path).ok_or_else(|| "could not be read".to_string())?;

    // A post-process effect binds the screen texture where a mesh pipeline
    // puts the view uniform, so building a mesh material from one aborts the
    // process in wgpu at pipeline creation. The drop targets refuse it; this
    // covers a scene that already names one as a mesh's material.
    if renzora_render_api::is_effect_source(&source) {
        return Err(format!(
            "{asset_path} is a post-process effect, not a material. Add it to a Post Process component instead."
        ));
    }

    let language = if path.ends_with(".wesl") {
        "WESL".to_string()
    } else {
        crate::file::detect_language(&source).to_string()
    };
    registry.compile(&language, &source).map_err(|e| e.message)
}

/// A `CodeShaderMaterial` for a checked hand-written shader.
///
/// `asset_path` is the project-relative path the mesh references. A WESL
/// shader is registered under it, because that is what its relative imports
/// (`import super::noise::fbm;`) resolve against, and the files it imports
/// are loaded beside it.
#[allow(clippy::too_many_arguments)]
fn bind_raw_shader(
    wgsl: &str,
    asset_path: &str,
    project: Option<&renzora_project_api::CurrentProject>,
    asset_server: &AssetServer,
    materials: &mut Assets<CodeShaderMaterial>,
    shaders: &mut Assets<Shader>,
    shader_cache: &mut ShaderCache,
    reader: &renzora_project_api::VirtualFileReader,
) -> Handle<CodeShaderMaterial> {
    let asset_path = asset_path.replace('\\', "/");
    let shader_handle = shader_cache.get_or_insert_with_imports(wgsl, &asset_path, shaders, |file| {
        let fs = project
            .map(|p| p.resolve_path(file).to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| file.to_string());
        reader.read_string(&fs).map(|_| asset_server.load::<Shader>(file.to_string()))
    });
    materials.add(CodeShaderMaterial {
        shader_handle,
        ..Default::default()
    })
}

/// Read and parse a `.material` file, then route through either the trivial
/// (StandardMaterial) compiler or the full graph codegen.
///
/// The classifier in `standard_build::try_build_standard_material` walks the
/// graph; if every reachable node maps onto a StandardMaterial field, we
/// Detect whether a `.material` file is a *derived* (instance) material
/// — i.e. it has a non-empty `master` field pointing at another file —
/// or a *master* (graph) material. Used by the resolver to dispatch
/// without relying on file-extension hints. Reads the file once via
/// the same VFS reader the resolvers use.
///
/// A master `.material` deserializes as [`MaterialGraph`] (`nodes`,
/// `domain`, etc.), which has no `master` field; `MaterialInstance`
/// deserialization fails on it because `master` is required.
/// A derived `.material` has the inverse shape.
///
/// Returns `false` on read errors / parse failures so missing or
/// malformed files fall through to the master-resolver path, which
/// already handles those cases gracefully.
fn is_derived_material_file(path: &str, reader: &renzora_project_api::VirtualFileReader) -> bool {
    use super::instance::MaterialInstance;
    let Some(content) = reader.read_string(path) else {
        return false;
    };
    serde_json::from_str::<MaterialInstance>(&content)
        .map(|inst| !inst.master.is_empty())
        .unwrap_or(false)
}

/// produce a plain `Handle<StandardMaterial>` — same Material asset every
/// other PBR mesh in the scene uses, so we share the stock PBR pipeline and
/// pay zero per-material shader compile.
///
/// Returns `None` if the file is missing, unparseable, or — for procedural
/// graphs — fails to compile to WGSL.
fn resolve_material_file(
    path: &str,
    project: Option<&renzora_project_api::CurrentProject>,
    standard_materials: &mut Assets<bevy::pbr::StandardMaterial>,
    graph_materials: &mut Assets<GraphMaterial>,
    shaders: &mut Assets<Shader>,
    shader_state: &mut GraphMaterialShaderState,
    fallback_texture: &Option<Res<FallbackTexture>>,
    asset_server: &AssetServer,
    reader: &renzora_project_api::VirtualFileReader,
) -> Option<CompiledMaterial> {
    let content = match reader.read_string(path) {
        Some(c) => c,
        None => {
            error!("Failed to read material file '{}'", path);
            return None;
        }
    };

    let graph: MaterialGraph = match serde_json::from_str(&content) {
        Ok(g) => g,
        Err(e) => {
            error!("Failed to parse material file '{}': {}", path, e);
            return None;
        }
    };

    // Everything that reaches here is a 3D mesh (sprites resolve through
    // `sprite_material`), and a sprite's shader reads bindings a 3D pipeline
    // does not have: binding it would fail when the pipeline is built.
    if graph.domain == MaterialDomain::Sprite {
        renzora_log_api::console_error(
            "Material",
            format!("{path} is a Sprite material; it can only be used on a sprite"),
        );
        return None;
    }

    // Trivial fast path: graph is just textures + factors → PBR pins.
    // Compiles directly to StandardMaterial; no shader codegen, shared with
    // Bevy's stock PBR pipeline. Imported glTF materials all land here.
    if let Some(mat) = super::standard_build::try_build_standard_material(&graph, asset_server) {
        return Some(CompiledMaterial::Standard(standard_materials.add(mat)));
    }

    // Compiled shader baked into the `.material` on save — the normal path.
    // Everything the renderer needs is right here, so codegen never runs.
    // An artifact from an older codegen falls through to live codegen below,
    // which is what carries a codegen change to materials saved before it, and
    // so does one whose alpha mode or sidedness the file has since changed.
    if let Some(compiled) = graph.compiled.as_ref().filter(|c| c.is_usable_for(&graph)) {
        let meta = &compiled.meta;
        let node_lines = meta.node_line_map.clone();
        let (handle, parameters) = assemble_graph_material(
            path,
            compiled.wgsl.clone(),
            meta.domain,
            meta.alpha_mode,
            meta.double_sided,
            meta.requires_transmission,
            &meta.texture_bindings,
            meta.parameters.clone(),
            Some(&graph),
            graph_materials,
            shaders,
            fallback_texture,
            asset_server,
        );
        return Some(CompiledMaterial::Graph { handle, parameters, warnings: None, node_lines });
    }

    // Legacy three-file layout: the shader lives in a `.wgsl` beside this
    // material with a `.wgsl.meta` sidecar. Materials written before the
    // artifact was embedded land here until their next save.
    if let Some(wgsl_path) = graph.wgsl_path.as_deref() {
        if let Some((wgsl, meta)) = load_compiled_from_vfs(wgsl_path, project, reader) {
            let node_lines = meta.node_line_map.clone();
            let (handle, parameters) = assemble_graph_material(
                wgsl_path,
                wgsl,
                meta.domain,
                meta.alpha_mode,
                meta.double_sided,
                meta.requires_transmission,
                &meta.texture_bindings,
                meta.parameters,
                // The shader came from a sidecar, but the graph is right here
                // in the `.material` — approximate the base from it.
                Some(&graph),
                graph_materials,
                shaders,
                fallback_texture,
                asset_server,
            );
            return Some(CompiledMaterial::Graph { handle, parameters, warnings: None, node_lines });
        }
        warn!(
            "Material '{}' references missing or unreadable wgsl '{}'; falling back to live codegen",
            path, wgsl_path
        );
    }

    // Nothing compiled to load — a graph that has never been saved, or one
    // whose last compile failed. Run the full graph→WGSL codegen now so it
    // still renders while the user is working on it.
    let (handle, parameters, warnings, node_lines) = resolve_graph_material_from_graph(
        path,
        &graph,
        graph_materials,
        shaders,
        shader_state,
        fallback_texture,
        asset_server,
    )?;
    Some(CompiledMaterial::Graph { handle, parameters, warnings: Some(warnings), node_lines })
}

/// Read a `.wgsl` plus its `.wgsl.meta` sidecar via the project VFS. Both
/// must be present for this to succeed — a `.wgsl` without a sidecar isn't
/// a graph-material artifact (could be a hand-written code shader, handled
/// elsewhere) and can't be assembled into a `GraphMaterial`.
///
/// This reads the **legacy** three-file layout. Materials saved by a current
/// editor carry their shader in `MaterialGraph::compiled` and never reach
/// here; this exists so a project authored before that keeps rendering until
/// its materials are next saved.
///
/// `wgsl_path` is project-relative (as stored in `MaterialGraph::wgsl_path`).
/// The runtime VFS reader uses project-relative keys directly. The editor's
/// disk-backed default reader needs absolute paths, so resolve through the
/// project the same way the `.material` lookup does.
fn load_compiled_from_vfs(
    wgsl_path: &str,
    project: Option<&renzora_project_api::CurrentProject>,
    reader: &renzora_project_api::VirtualFileReader,
) -> Option<(String, super::precompiled::CompiledMaterialMeta)> {
    let resolve = |key: &str| -> String {
        if std::path::Path::new(key).is_absolute() {
            return key.to_string();
        }
        if let Some(proj) = project {
            let raw = proj.resolve_path(key).to_string_lossy().to_string();
            let normalized = raw.replace('\\', "/");
            return normalized
                .strip_prefix("./")
                .unwrap_or(&normalized)
                .to_string();
        }
        key.to_string()
    };

    let wgsl = reader.read_string(&resolve(wgsl_path))?;
    let meta_key = format!("{}.meta", wgsl_path);
    let meta_json = reader.read_string(&resolve(&meta_key))?;
    let meta: super::precompiled::CompiledMaterialMeta = match serde_json::from_str(&meta_json) {
        Ok(m) => m,
        Err(e) => {
            error!("Failed to parse '{}': {}", meta_key, e);
            return None;
        }
    };
    Some((wgsl, meta))
}

/// Read a `.material_instance` file, resolve its master, splice in the
/// instance's parameter overrides, and produce a fresh material handle.
///
/// Two paths:
///
/// **Trivial master** — classifier accepts `param/*` nodes by reading the
/// (override-patched) defaults, so overrides land on `StandardMaterial`
/// fields naturally. Each instance gets its own `Handle<StandardMaterial>`.
///
/// **Procedural master** — the master is compiled once (cached under its
/// own path); each instance clones the master's `GraphMaterial` and rewrites
/// only the parameter UBO with the instance's overrides on top of the
/// master's authored defaults. The shader UUID and texture bindings are
/// inherited from the master, so wgpu reuses the same specialized pipeline
/// across every instance.
fn resolve_material_instance_file(
    path: &str,
    project: Option<&renzora_project_api::CurrentProject>,
    cache: &mut MaterialCache,
    standard_materials: &mut Assets<bevy::pbr::StandardMaterial>,
    graph_materials: &mut Assets<GraphMaterial>,
    shaders: &mut Assets<Shader>,
    shader_state: &mut GraphMaterialShaderState,
    fallback_texture: &Option<Res<FallbackTexture>>,
    asset_server: &AssetServer,
    reader: &renzora_project_api::VirtualFileReader,
) -> Option<CompiledMaterial> {
    use super::instance::{
        apply_overrides_to_param_slots, graph_with_overrides_applied, MaterialInstance,
    };

    let content = match reader.read_string(path) {
        Some(c) => c,
        None => {
            error!("Failed to read material_instance file '{}'", path);
            return None;
        }
    };

    let instance: MaterialInstance = match serde_json::from_str(&content) {
        Ok(i) => i,
        Err(e) => {
            error!("Failed to parse material_instance '{}': {}", path, e);
            return None;
        }
    };

    // The instance stores `master` as an asset-relative path. Use it both
    // as the cache key (for downstream `cache.graph_materials` and
    // `cache.master_meta` lookups) and resolve a filesystem variant for the
    // file reader.
    let master_key = instance.master.clone();
    let master_fs_path = if Path::new(&master_key).is_absolute() {
        master_key.clone()
    } else if let Some(proj) = project {
        let raw = proj.resolve_path(&master_key).to_string_lossy().to_string();
        let normalized = raw.replace('\\', "/");
        normalized
            .strip_prefix("./")
            .unwrap_or(&normalized)
            .to_string()
    } else {
        master_key.clone()
    };

    let master_content = match reader.read_string(&master_fs_path) {
        Some(c) => c,
        None => {
            error!(
                "material_instance '{}' references missing master '{}'",
                path, master_fs_path
            );
            return None;
        }
    };

    let master_graph: MaterialGraph = match serde_json::from_str(&master_content) {
        Ok(g) => g,
        Err(e) => {
            error!(
                "Failed to parse master '{}' for instance '{}': {}",
                master_fs_path, path, e
            );
            return None;
        }
    };

    // ── Trivial path ────────────────────────────────────────────────────
    //
    // Patch overrides into the graph and re-classify. If the master qualifies
    // as trivial (and overrides don't introduce a node that would push it
    // off the trivial path — they can't, since they only edit param node
    // defaults), we get a fresh StandardMaterial whose factors and texture
    // handles reflect the overrides. No shader compilation, no uniform
    // plumbing — just a different StandardMaterial asset.
    let patched = graph_with_overrides_applied(&master_graph, &instance.overrides);
    if let Some(mat) = super::standard_build::try_build_standard_material(&patched, asset_server) {
        return Some(CompiledMaterial::Standard(standard_materials.add(mat)));
    }

    // ── Procedural path ────────────────────────────────────────────────
    //
    // 1. Ensure the master is compiled. If it isn't, compile it now and
    //    cache both the GraphMaterial handle and the parameter list. Two
    //    instances of the same master share this compilation.
    if !cache.graph_materials.contains_key(&master_key) {
        // Embedded artifact first, then the legacy `.wgsl` + sidecar for a
        // master an older editor wrote. Either way every instance reuses the
        // master's compiled shader; only the parameter UBO differs. An
        // artifact from an older codegen is skipped, as in the plain case.
        let from_precompiled = match master_graph.compiled.as_ref().filter(|c| c.is_usable_for(&master_graph)) {
            Some(compiled) => Some((
                master_key.clone(),
                (compiled.wgsl.clone(), compiled.meta.clone()),
            )),
            None => master_graph.wgsl_path.as_deref().and_then(|wp| {
                load_compiled_from_vfs(wp, project, reader).map(|loaded| (wp.to_string(), loaded))
            }),
        };
        let (handle, parameters, node_lines) = if let Some((wgsl_key, (wgsl, meta))) = from_precompiled {
            let node_lines = meta.node_line_map.clone();
            let (handle, parameters) = assemble_graph_material(
                &wgsl_key,
                wgsl,
                meta.domain,
                meta.alpha_mode,
                meta.double_sided,
                meta.requires_transmission,
                &meta.texture_bindings,
                meta.parameters,
                Some(&master_graph),
                graph_materials,
                shaders,
                fallback_texture,
                asset_server,
            );
            (handle, parameters, node_lines)
        } else {
            // Warnings drop here: the console already has them, and the panel
            // hears them under the master's own path when it resolves.
            let (handle, parameters, _, node_lines) = resolve_graph_material_from_graph(
                &master_fs_path,
                &master_graph,
                graph_materials,
                shaders,
                shader_state,
                fallback_texture,
                asset_server,
            )?;
            (handle, parameters, node_lines)
        };
        cache.graph_materials.insert(master_key.clone(), handle);
        cache
            .master_meta
            .insert(master_key.clone(), MasterMeta { parameters });
        cache.node_line_maps.insert(master_key.clone(), node_lines);
    }

    // 2. Pull the master GraphMaterial out of the asset store. We can't
    //    just clone the handle — instances need their own asset (different
    //    parameter UBO contents) — so we deep-clone the asset and add a
    //    new entry.
    let master_handle = cache.graph_materials.get(&master_key)?.clone();
    let master_meta = cache.master_meta.get(&master_key)?.clone();
    let mut instance_mat = graph_materials.get(&master_handle)?.clone();

    // 3. Overlay the instance's overrides on top of the master's defaults.
    //    The master's authored defaults are already in the slots from the
    //    initial compile; we only touch slots whose names appear in the
    //    override map.
    apply_overrides_to_param_slots(
        &mut instance_mat.extension.params.slots,
        &master_meta.parameters,
        &instance.overrides,
    );

    Some(CompiledMaterial::Graph {
        handle: graph_materials.add(instance_mat),
        // No new parameters were discovered — the instance shares the
        // master's parameter list. Returning empty so the dispatch site
        // doesn't accidentally insert a stale entry under the instance path.
        parameters: Vec::new(),
        warnings: None,
        node_lines: Vec::new(),
    })
}

/// Compile an already-parsed [`MaterialGraph`] into a procedural
/// [`GraphMaterial`] (`ExtendedMaterial<StandardMaterial, SurfaceGraphExt>`).
///
/// Returns the asset handle, the parameter list the codegen discovered, and
/// its warnings. The parameter list is what callers cache in `MasterMeta` so
/// material instances of this master can write into the right uniform slots.
///
/// This is the path for graphs containing procedural / math / animation /
/// custom-WGSL nodes. Same code that used to live in `resolve_graph_material`
/// — the file-read and parse steps were lifted up into `resolve_material_file`
/// so the trivial classifier can run on the parsed graph without re-reading.
fn resolve_graph_material_from_graph(
    path: &str,
    graph: &MaterialGraph,
    materials: &mut Assets<GraphMaterial>,
    shaders: &mut Assets<Shader>,
    _shader_state: &mut GraphMaterialShaderState,
    fallback_texture: &Option<Res<FallbackTexture>>,
    asset_server: &AssetServer,
) -> Option<(Handle<GraphMaterial>, Vec<MaterialParam>, Vec<String>, Vec<(u64, u32, u32)>)> {
    // Load any sibling `.material_function` files in the same directory so the
    // graph can reference them via function/call nodes.
    let functions = load_sibling_functions(path);
    let registry = if functions.is_empty() {
        None
    } else {
        Some(&functions)
    };

    // Compile graph → WGSL
    let result = codegen::compile_with_functions(graph, registry);
    if !result.errors.is_empty() {
        for err in &result.errors {
            error!("Material compile error in '{}': {}", path, err);
            renzora_log_api::console_error("Material", format!("{path}: {err}"));
        }
        return None;
    }
    for warning in &result.warnings {
        warn!("Material compile warning in '{}': {}", path, warning);
        renzora_log_api::console_warn("Material", format!("{path}: {warning}"));
    }

    let (handle, parameters) = assemble_graph_material(
        path,
        result.fragment_shader,
        result.domain,
        graph.alpha_mode,
        graph.double_sided,
        result.requires_transmission,
        &result.texture_bindings,
        result.parameters,
        Some(graph),
        materials,
        shaders,
        fallback_texture,
        asset_server,
    );
    Some((handle, parameters, result.warnings, result.node_lines))
}

/// Build the `GraphMaterial` asset from already-compiled WGSL plus the
/// graph-level fields (alpha mode, double-sided) needed by the asset
/// assembler. Shared between live graph codegen and precompiled artifacts
/// loaded from a packaged build.
#[allow(clippy::too_many_arguments)]
fn assemble_graph_material(
    path: &str,
    fragment_shader: String,
    domain: MaterialDomain,
    alpha_mode: super::graph::AlphaMode,
    double_sided: bool,
    requires_transmission: bool,
    texture_bindings: &[super::codegen::TextureBinding],
    parameters: Vec<MaterialParam>,
    // The graph this material came from, when the caller has it. Used to fill
    // the base `StandardMaterial` with an approximation of the graph — see
    // `standard_build::apply_base_approximation` for why the base being empty
    // broke prepass cutouts, shadows and deferred at once. `None` only
    // for the legacy `.wgsl` + `.meta` layout, which has no graph beside it.
    graph: Option<&MaterialGraph>,
    materials: &mut Assets<GraphMaterial>,
    shaders: &mut Assets<Shader>,
    fallback_texture: &Option<Res<FallbackTexture>>,
    asset_server: &AssetServer,
) -> (Handle<GraphMaterial>, Vec<MaterialParam>) {
    // The compiled shader lives at a `Handle::Uuid` derived from its source.
    // The UUID lives in the extension's pipeline key so `specialize()` can
    // reconstruct the handle and swap it into the fragment stage. See
    // `surface_ext.rs` for why we can't store the `Handle<Shader>` directly
    // (packed-struct + non-Copy).
    let shader_uuid = shader_uuid_for(&fragment_shader);
    let shader_handle: Handle<Shader> = Handle::Uuid(shader_uuid, PhantomData);
    // Codegen writes WESL. A `.material` saved before Bevy 0.20 embeds the
    // old naga_oil dialect, which `shader_source` recognises and translates,
    // so the path's extension does not decide the dialect.
    #[cfg(feature = "editor")]
    authored_sources().insert(shader_uuid, fragment_shader.clone());
    let writes_gbuffer = super::codegen::supports_deferred(&fragment_shader);
    let virtual_geometry = super::codegen::supports_virtual_geometry(&fragment_shader);
    // Inserted once. Inserting again over the same handle reports the shader
    // as changed, and Bevy then rebuilds every pipeline that uses it: each
    // further material with this source would recompile all the earlier ones.
    if !shaders.contains(&shader_handle) {
        let shader = renzora_shader_api::shader_source::shader(
            fragment_shader,
            format!("material/{}.wesl", path.replace(['\\', ':'], "/").trim_start_matches('/')),
        );
        let _ = shaders.insert(&shader_handle, shader);
    }

    let mut mat = if let Some(fb) = fallback_texture {
        new_graph_material(fb)
    } else {
        new_graph_material(&FallbackTexture(Handle::default()))
    };
    mat.extension.shader_uuid = Some(shader_uuid);
    mat.extension.writes_gbuffer = writes_gbuffer;
    mat.extension.virtual_geometry = virtual_geometry;

    // Fill the base with as much of the graph as a StandardMaterial can hold,
    // before the authoritative per-material state below overwrites the fields
    // it owns. Every pass except the forward one — prepass, shadow, deferred —
    // shades from this.
    if let Some(graph) = graph {
        super::standard_build::apply_base_approximation(&mut mat.base, graph, asset_server);
        mat.extension.computed = super::standard_build::computed_pins(graph);
    }

    match domain {
        // Sprite never gets here: `resolve_material_file` refuses it for a 3D
        // mesh, and sprites resolve through `sprite_material`. Unlit is the
        // least wrong reading if one ever did.
        MaterialDomain::Unlit | MaterialDomain::Sprite => {
            mat.base.unlit = true;
        }
        MaterialDomain::Surface | MaterialDomain::Vegetation => {
            mat.base.unlit = false;
        }
    }

    if requires_transmission {
        mat.base.specular_transmission = 0.5;
    }

    super::standard_build::apply_surface_flags(&mut mat.base, alpha_mode, double_sided);

    for tb in texture_bindings {
        if tb.asset_path.is_empty() {
            continue;
        }
        let handle: Handle<Image> = super::codegen::load_texture_binding(asset_server, tb);
        if !mat.extension.set_texture(tb.kind, tb.binding, handle) {
            warn!(
                "Material '{}' wants more textures than the extension provides ({:?} slot {})",
                path, tb.kind, tb.binding
            );
        }
    }

    mat.extension.params.slots = super::instance::build_default_param_slots(&parameters);

    (materials.add(mat), parameters)
}

/// Publish the cache's sizes for the Material Resolver panel.
///
/// The panel used to read `MaterialCache` directly. It cannot any more: it is a
/// native plugin, which links `bevy`, `renzora` and `renzora_ui` and could
/// not name this type. Reading what it actually wanted showed four numbers, so
/// four numbers are what crosses the boundary, and the cache stays free to
/// change shape without touching a plugin.
///
/// Written only when a count moves. `MaterialCacheCounts` is `PartialEq` for
/// exactly this: a resource marked changed every frame would wake every reactive
/// binding watching it, and the cache is static in most frames.
fn publish_cache_counts(
    cache: Res<MaterialCache>,
    mut counts: ResMut<renzora_diagnostics_api::diagnostics::MaterialCacheCounts>,
) {
    let current = renzora_diagnostics_api::diagnostics::MaterialCacheCounts {
        standard: cache.standard_count(),
        graph: cache.graph_count(),
        code: cache.code_count(),
        master_meta: cache.master_meta_count(),
    };
    if *counts != current {
        *counts = current;
    }
}

#[cfg(test)]
mod tests {
    use super::shader_uuid_for;

    /// The point of the id: materials whose shaders are the same text share
    /// one shader, and so one set of pipelines.
    #[test]
    fn the_same_source_gets_the_same_shader_id() {
        assert_eq!(shader_uuid_for("fn a() {}"), shader_uuid_for("fn a() {}"));
    }

    /// And an edit must still recompile: a different source, a different id.
    #[test]
    fn a_different_source_gets_a_different_shader_id() {
        assert_ne!(shader_uuid_for("fn a() {}"), shader_uuid_for("fn b() {}"));
    }
}
