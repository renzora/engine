//! Bind imported glTF meshes to the `.material` files the import pipeline wrote.
//!
//! # Why this lives in the runtime crate
//!
//! The importer extracts every glTF material into an editable
//! `<model_dir>/materials/<name>.material` graph, but nothing in a `.glb`
//! points back at those files. The link is re-established at spawn time by
//! walking the spawned hierarchy and tagging each mesh with a
//! [`renzora_material_api::MaterialRef`] derived from its authored glTF material name;
//! `renzora_shader`'s resolver then compiles the file and swaps out the
//! `StandardMaterial` Bevy's glTF loader attached.
//!
//! This whole chain used to live in `renzora_viewport`, which is an **editor**
//! plugin — so it never ran in a shipped game or in window/external play mode.
//! Every `.material` the importer wrote was, at runtime, a dead file, and the
//! game rendered whatever `bevy_gltf` had made of the raw glTF instead.
//!
//! For a model authored in core metal-rough that difference is invisible: the
//! raw material and the extracted graph say the same thing. For a model using
//! `KHR_materials_pbrSpecularGlossiness` it is total. Bevy does not implement
//! that extension, and exporters that use it often omit `pbrMetallicRoughness`
//! entirely — so the base colour texture (`diffuseTexture`, inside the
//! extension) is invisible to Bevy, and the missing block falls back to the
//! glTF defaults of `metallicFactor: 1.0`, `roughnessFactor: 1.0`. The result
//! is a scene of untextured white metal: correct in the editor, washed out in
//! the game, which is exactly how the bug presented.
//!
//! The editor still owns *hierarchy* concerns (flattening pass-through nodes,
//! hiding wrappers); only the material half moved here, so a game and the
//! editor viewport now agree on what a model looks like.

use bevy::ecs::entity::EntityHashSet;
use bevy::ecs::system::SystemParam;
use bevy::gltf::{Gltf, GltfMaterialName};
use bevy::pbr::MeshMaterial3d;
use bevy::prelude::*;
use bevy::world_serialization::WorldInstanceReady;

use renzora_scene_api::MeshInstanceData;

/// Marker on the top-level entity of an imported model. The gizmo and
/// animation tooling use this as the default "grab the whole thing" target,
/// and the spawn observers use its absence to tell a freshly-loaded model
/// from one that has already been decorated.
#[derive(Component, Debug, Clone, Copy)]
pub struct ImportedRoot;

/// Tracks a freshly-spawned glTF model that still needs its mesh entities
/// bound to `MaterialRef` components. Held on the [`ImportedRoot`] entity.
/// The `Handle<Gltf>` keeps the asset alive long enough for the binder to
/// run.
///
/// The marker lives on the parent for the entire life of the model: it is how
/// the binder knows a mesh that spawns late, or is moved in, belongs to a
/// model with materials of its own.
#[derive(Component)]
pub struct PendingMaterialBinding {
    pub gltf_handle: Handle<Gltf>,
}

/// What can put an unbound mesh into a model already walked: one that spawned
/// or was given its material late, a branch moved in from elsewhere, and a
/// mesh whose own `MaterialRef` was taken off before it was ever bound here.
#[derive(SystemParam)]
pub struct LateMeshes<'w, 's> {
    #[allow(clippy::type_complexity)]
    arrived: Query<
        'w,
        's,
        Entity,
        Or<(
            Added<Mesh3d>,
            Added<MeshMaterial3d<StandardMaterial>>,
            Added<GltfMaterialName>,
            Changed<ChildOf>,
        )>,
    >,
    parents: Query<'w, 's, &'static ChildOf>,
    unbound: RemovedComponents<'w, 's, renzora_material_api::MaterialRef>,
    finished: RemovedComponents<'w, 's, PendingMaterialBinding>,
}

/// Marker: this mesh entity has already been processed by the material
/// binder (it either got a `MaterialRef` or it has no extractable material).
/// Prevents repeat work on subsequent frames while the binding is still
/// pending for sibling meshes.
#[derive(Component)]
pub struct MaterialBindingDone;

/// Sanitize a material name for use as a filename. Mirrors
/// `renzora_shader::material::on_pbr_material_extracted` so binding paths
/// agree with the writer.
pub fn sanitize_material_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if safe.is_empty() {
        "material".to_string()
    } else {
        safe
    }
}

/// The `<model_dir>/materials` directory a model's extracted `.material`
/// files live in, as a project-relative asset path.
///
/// Splits the string itself rather than going through `std::path`, and
/// normalizes separators *before* the split. `Path::parent` is
/// platform-sensitive: on Linux a backslash is an ordinary filename
/// character, so a Windows-style `models\bistro\bistro.glb` is a single
/// component with no parent, and normalizing afterwards is too late to
/// recover the directory. That matters beyond the test that caught it —
/// an asset path is recorded by whichever machine did the import, so a
/// project authored on Windows has to resolve on a Linux runtime, where
/// the fallback would silently bind every mesh to a bare `materials/`
/// that isn't there. A wrong `MaterialRef` fails quietly, leaving the raw
/// glTF material in place, which is the exact failure this module exists
/// to prevent.
fn materials_dir_for(model_path: &str) -> String {
    let normalized = model_path.replace('\\', "/");
    let model_dir = normalized.rsplit_once('/').map_or("", |(dir, _)| dir);
    if model_dir.is_empty() {
        "materials".to_string()
    } else {
        format!("{}/materials", model_dir)
    }
}

/// The `.material` a mesh with the authored glTF material `material_name`
/// binds to, or `None` when the importer never wrote one.
///
/// Only an imported model has a `materials/` folder: a `.glb` copied into the
/// project by hand, by a tool or from the engine's presets renders with the
/// materials inside it and nothing else. Binding it anyway pointed every mesh
/// at a file that is not there, which the resolver reports as an error, once
/// per mesh entity, so a scattered preset filled the Console with thousands
/// of them. With no file the mesh keeps the glTF material it already wears,
/// which is the right material for such a model.
///
/// `exists` answers for an asset-relative path, so the test needs no project.
fn bound_material_path(
    materials_dir_rel: &str,
    material_name: &str,
    exists: impl FnOnce(&str) -> bool,
) -> Option<String> {
    let path = format!(
        "{}/{}.material",
        materials_dir_rel,
        sanitize_material_name(material_name)
    );
    exists(&path).then_some(path)
}

/// Whether the `.material` at asset-relative `path` can be read, resolved the
/// way `renzora_shader`'s resolver resolves a `MaterialRef`, so a file this
/// says is there is one the resolver can open: on disk in the editor, in the
/// archive in a packed game.
fn material_file_exists(
    path: &str,
    project: Option<&renzora_project_api::CurrentProject>,
    reader: &renzora_project_api::VirtualFileReader,
) -> bool {
    let fs_path = match project {
        Some(project) if !std::path::Path::new(path).is_absolute() => {
            let raw = project.resolve_path(path).to_string_lossy().replace('\\', "/");
            raw.strip_prefix("./").unwrap_or(&raw).to_string()
        }
        _ => path.to_string(),
    };
    reader.read_string(&fs_path).is_some()
}

/// Which `.material` files exist, remembered across the frames one load takes
/// to bind.
///
/// Answering by reading each file took 700 ms in one frame when a scene with
/// the Bistro in it opened: well over a hundred materials, each opened and read
/// in full on the main thread just to learn that it was there, and the answers
/// were thrown away at the end of the frame while the model kept spawning. On
/// disk a folder is now listed once and every name in it answered from that;
/// a reader with no listing (a packed game, the web build) is still asked per
/// file, but only once per file per load.
#[derive(Default)]
pub struct MaterialFiles {
    /// Asset-relative materials folder -> the file names in it.
    listed: std::collections::HashMap<String, std::collections::HashSet<String>>,
    /// Asset-relative path -> whether the reader could open it.
    asked: std::collections::HashMap<String, bool>,
}

impl MaterialFiles {
    fn clear(&mut self) {
        self.listed.clear();
        self.asked.clear();
    }

    fn exists(
        &mut self,
        path: &str,
        dir_rel: &str,
        on_disk: bool,
        project: Option<&renzora_project_api::CurrentProject>,
        reader: &renzora_project_api::VirtualFileReader,
    ) -> bool {
        if on_disk {
            if let Some(project) = project {
                let names = self.listed.entry(dir_rel.to_string()).or_insert_with(|| {
                    std::fs::read_dir(project.resolve_path(dir_rel))
                        .map(|entries| {
                            entries
                                .flatten()
                                .map(|e| file_key(&e.file_name().to_string_lossy()))
                                .collect()
                        })
                        .unwrap_or_default()
                });
                let file = path.rsplit_once('/').map_or(path, |(_, f)| f);
                return names.contains(&file_key(file));
            }
        }
        *self
            .asked
            .entry(path.to_string())
            .or_insert_with(|| material_file_exists(path, project, reader))
    }
}

/// A file name as the filesystem compares it: Windows ignores case, so a
/// listing must too, or a file the old per-file read found would stop binding.
fn file_key(name: &str) -> String {
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

/// Arm material binding for a scene that Bevy has just finished spawning.
///
/// `scene_root` is the entity holding the world-asset root — the child
/// `finish_mesh_instance_rehydrate` (runtime) or `renzora_scene`'s equivalent
/// (editor) spawned under the `MeshInstanceData` entity. Walks up to that
/// parent, marks it [`ImportedRoot`], and attaches [`PendingMaterialBinding`]
/// so [`bind_material_refs`] picks it up.
///
/// Returns the `MeshInstanceData` parent when it armed one, so the editor's
/// observer can hang its own (hierarchy-flattening) work off the same signal
/// without duplicating the walk.
pub fn arm_material_binding(
    scene_root: Entity,
    commands: &mut Commands,
    asset_server: &AssetServer,
    parents: &Query<&ChildOf>,
    mesh_instances: &Query<&MeshInstanceData, Without<ImportedRoot>>,
) -> Option<Entity> {
    if scene_root == Entity::PLACEHOLDER {
        return None;
    }

    // Scene-root child → `MeshInstanceData` parent. If the bearer isn't a
    // child, this isn't a model-load scene at all — bail.
    let parent = parents.get(scene_root).ok()?.parent();
    let mesh_instance = mesh_instances.get(parent).ok()?;

    let Some(model_path) = mesh_instance.model_path.clone() else {
        // No GLB to bind. Mark it imported anyway so the `Without<ImportedRoot>`
        // filter keeps us out of any future ready event this entity fires.
        commands.entity(parent).try_insert(ImportedRoot);
        return None;
    };

    // Bevy hands back the same handle for a path already loaded; calling
    // load again is a refcount bump on the cached asset.
    let gltf_handle: Handle<Gltf> = asset_server.load(model_path);
    commands
        .entity(parent)
        .try_insert((ImportedRoot, PendingMaterialBinding { gltf_handle }));
    Some(parent)
}

/// Observer: bring scene-loaded model instances onto the material-binding
/// path the moment Bevy finishes spawning the glTF hierarchy.
///
/// Polling on "has children" races Bevy's incremental spawner — the scene
/// child appears the same frame the asset lands while `write_to_world` is
/// still in flight. The ready event fires exactly once, after every entity
/// in the scene is committed to the world.
///
/// This is the game-side registration; the editor registers
/// `renzora_viewport`'s observer instead, which calls the same helper and
/// additionally arms the hierarchy flatten pass.
pub fn bind_scene_models_on_ready(
    trigger: On<WorldInstanceReady>,
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    parents: Query<&ChildOf>,
    mesh_instances: Query<&MeshInstanceData, Without<ImportedRoot>>,
) {
    arm_material_binding(
        trigger.event().entity,
        &mut commands,
        &asset_server,
        &parents,
        &mesh_instances,
    );
}

/// System: walks each [`PendingMaterialBinding`] model, finds its mesh
/// descendants, and inserts a `MaterialRef` pointing at the per-material
/// `.material` file the import pipeline wrote.
///
/// A model is walked once, when its glTF is there, and after that only the
/// parts of it that arrive later are ([`LateMeshes`]). Bevy's scene spawner
/// populates large GLBs incrementally: a city block can take dozens of frames
/// to fully spawn, and an early "found one mesh, done" version left most of
/// those meshes unbound. The answer to that was to walk every model again
/// every frame for as long as it lived, which in a finished level was 0.7 ms
/// a frame of visiting thousands of entities with nothing left to bind.
///
/// The work is idempotent: the query filter excludes meshes that already
/// carry `MaterialRef` / [`MaterialBindingDone`].
pub fn bind_material_refs(
    mut commands: Commands,
    pending_query: Query<(Entity, Ref<PendingMaterialBinding>, Ref<MeshInstanceData>)>,
    children_query: Query<&Children>,
    // Bevy 0.19: glTF materials became a separate `GltfMaterial` asset, so the
    // mesh's `StandardMaterial` AssetId no longer matches `gltf.materials` ids.
    // Bevy instead tags each mesh entity with `GltfMaterialName` (the authored
    // material name), which we match directly — more robust than the old
    // by-id map. `MeshMaterial3d` is kept only to detect "has a material".
    mesh_mat_query: Query<
        (&MeshMaterial3d<StandardMaterial>, Option<&GltfMaterialName>),
        (
            With<Mesh3d>,
            Without<MaterialBindingDone>,
            Without<renzora_material_api::MaterialRef>,
        ),
    >,
    gltf_assets: Res<Assets<Gltf>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    file_reader: Option<Res<renzora_project_api::VirtualFileReader>>,
    mut late: LateMeshes,
    mut files: Local<MaterialFiles>,
    mut walked: Local<EntityHashSet>,
) {
    // Read whatever happens below: what is left unread is reported again.
    let unbound: Vec<Entity> = late.unbound.read().collect();
    // Forget what was learned once nothing is binding, so the next import
    // (which writes new `.material` files) is checked afresh.
    if pending_query.is_empty() {
        files.clear();
        walked.clear();
        return;
    }
    for root in late.finished.read() {
        walked.remove(&root);
    }
    let default_reader = renzora_project_api::VirtualFileReader::default();
    let reader = file_reader.as_deref().unwrap_or(&default_reader);
    // Only the editor and a loose-folder game read the project from disk; a
    // packed game or the web build installs its own reader, which has no
    // directory listing, so those keep asking per file. The resource is always
    // there (the material resolver installs the disk one), so it is the reader
    // that says which it is, not whether one exists.
    let on_disk = file_reader.as_deref().is_none_or(|r| r.is_disk());
    // Where to look for unbound meshes, and the materials folder they bind to.
    let mut starts: Vec<(Entity, String)> = Vec::new();
    for (root_entity, pending, mesh_data) in pending_query.iter() {
        if walked.contains(&root_entity) && !pending.is_changed() && !mesh_data.is_changed() {
            continue;
        }
        if gltf_assets.get(&pending.gltf_handle).is_none() {
            // GLB still loading. Wait: `PendingMaterialBinding` holds the
            // handle so the asset is kept alive.
            walked.remove(&root_entity);
            continue;
        }

        // No `model_path` means there's nothing to bind to; the marker is
        // useless on this entity, so drop it.
        let Some(model_path) = mesh_data.model_path.as_deref() else {
            commands
                .entity(root_entity)
                .remove::<PendingMaterialBinding>();
            continue;
        };
        walked.insert(root_entity);
        starts.push((root_entity, materials_dir_for(model_path)));
    }
    // Anything that arrived after its model was walked. A model not walked yet
    // is left to its own walk.
    for entity in late.arrived.iter().chain(unbound) {
        let mut at = Some(entity);
        while let Some(root) = at {
            if let Ok((_, _, mesh_data)) = pending_query.get(root) {
                if let (true, Some(model_path)) = (walked.contains(&root), mesh_data.model_path.as_deref()) {
                    starts.push((entity, materials_dir_for(model_path)));
                }
                break;
            }
            at = late.parents.get(root).ok().map(|p| p.parent());
        }
    }

    // A model that has just spawned reports every one of its entities as
    // arrived; each is still visited once.
    let mut seen = EntityHashSet::default();
    for (start, materials_dir_rel) in starts {
        // Spans for the profiler: loading a large model (Bistro, a car with
        // ninety materials) made this system take 600 to 800 ms in one frame,
        // and these say whether that is the walk or the file checks.
        let _walk = info_span!("material_binding: walk model").entered();
        let mut stack: Vec<Entity> = vec![start];
        while let Some(entity) = stack.pop() {
            // A model parented under this one binds to its own folder.
            if !seen.insert(entity) || (entity != start && pending_query.contains(entity)) {
                continue;
            }
            if let Ok(kids) = children_query.get(entity) {
                stack.extend(kids.iter());
            }
            if let Ok((_mat, mat_name)) = mesh_mat_query.get(entity) {
                // Bind to `<material name>.material`, the same name
                // `extract_glb_materials` used for the file, when that file
                // was written. Otherwise (no authored name, or a model that
                // was never imported) mark it done so it is not retried.
                let bound = mat_name.and_then(|name| {
                    bound_material_path(&materials_dir_rel, &name.0, |path| {
                        let _check = info_span!("material_binding: file check").entered();
                        files.exists(path, &materials_dir_rel, on_disk, project.as_deref(), reader)
                    })
                });
                match bound {
                    Some(path) => {
                        commands
                            .entity(entity)
                            .insert((renzora_material_api::MaterialRef(path), MaterialBindingDone));
                    }
                    None => {
                        commands.entity(entity).insert(MaterialBindingDone);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An app whose project has every file asked for.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Gltf>()
            .init_asset::<StandardMaterial>()
            .insert_resource(renzora_project_api::VirtualFileReader::new(|_: &str| Some(String::new())))
            .add_systems(Update, bind_material_refs);
        app
    }

    fn gltf() -> Gltf {
        Gltf {
            scenes: Vec::new(),
            named_scenes: Default::default(),
            meshes: Vec::new(),
            named_meshes: Default::default(),
            skins: Vec::new(),
            named_skins: Default::default(),
            materials: Vec::new(),
            named_materials: Default::default(),
            nodes: Vec::new(),
            named_nodes: Default::default(),
            default_scene: None,
            animations: Vec::new(),
            named_animations: Default::default(),
            source: None,
        }
    }

    fn model(app: &mut App, path: &str, gltf_handle: Handle<Gltf>) -> Entity {
        let data = MeshInstanceData {
            model_path: Some(path.into()),
        };
        app.world_mut().spawn((data, PendingMaterialBinding { gltf_handle })).id()
    }

    fn mesh(app: &mut App, parent: Option<Entity>) -> Entity {
        let mesh = (
            Mesh3d::default(),
            MeshMaterial3d::<StandardMaterial>::default(),
            GltfMaterialName("Brick".into()),
        );
        let entity = app.world_mut().spawn(mesh).id();
        if let Some(parent) = parent {
            app.world_mut().entity_mut(entity).insert(ChildOf(parent));
        }
        entity
    }

    fn bound(app: &App, entity: Entity) -> Option<String> {
        app.world().get::<renzora_material_api::MaterialRef>(entity).map(|m| m.0.clone())
    }

    /// Meshes there when the model is walked, spawned into it afterwards, and
    /// moved into it on a branch are all bound; one outside any model is not.
    #[test]
    fn late_meshes_are_bound_without_walking_the_model_again() {
        let mut app = app();
        let file = app.world_mut().resource_mut::<Assets<Gltf>>().add(gltf());
        let root = model(&mut app, "models/a/a.glb", file);
        let first = mesh(&mut app, Some(root));
        app.update();
        let expected = Some("models/a/materials/Brick.material".to_string());
        assert_eq!(bound(&app, first), expected);

        let late = mesh(&mut app, Some(first));
        let branch = app.world_mut().spawn_empty().id();
        let moved = mesh(&mut app, Some(branch));
        let stray = mesh(&mut app, None);
        app.update();
        assert_eq!(bound(&app, late), expected);
        assert_eq!(bound(&app, moved), None);

        app.update();
        app.world_mut().entity_mut(branch).insert(ChildOf(root));
        app.update();
        assert_eq!(bound(&app, moved), expected);
        assert_eq!(bound(&app, stray), None);
    }

    /// The marker can be on before the glTF asset is there.
    #[test]
    fn a_model_waits_for_its_gltf() {
        let mut app = app();
        let file = app.world().resource::<Assets<Gltf>>().reserve_handle();
        let root = model(&mut app, "models/a/a.glb", file.clone());
        let child = mesh(&mut app, Some(root));
        app.update();
        app.update();
        assert_eq!(bound(&app, child), None);
        app.world_mut().resource_mut::<Assets<Gltf>>().insert(&file, gltf()).unwrap();
        app.update();
        assert!(bound(&app, child).is_some());
    }

    /// A model placed under another keeps its own materials, whichever of the
    /// two is walked first.
    #[test]
    fn a_model_inside_another_binds_to_its_own_folder() {
        let mut app = app();
        let file = app.world_mut().resource_mut::<Assets<Gltf>>().add(gltf());
        let outer = model(&mut app, "models/a/a.glb", file.clone());
        let inner = model(&mut app, "models/b/b.glb", file);
        app.world_mut().entity_mut(inner).insert(ChildOf(outer));
        let child = mesh(&mut app, Some(inner));
        app.update();
        let late = mesh(&mut app, Some(inner));
        app.update();
        for entity in [child, late] {
            assert_eq!(bound(&app, entity).as_deref(), Some("models/b/materials/Brick.material"));
        }
    }

    /// Taking a mesh's own material off before it was ever bound here lets the
    /// model's come back.
    #[test]
    fn a_mesh_that_loses_its_own_material_is_bound() {
        let mut app = app();
        let file = app.world_mut().resource_mut::<Assets<Gltf>>().add(gltf());
        let root = model(&mut app, "models/a/a.glb", file);
        let child = mesh(&mut app, Some(root));
        let own = renzora_material_api::MaterialRef("mine.material".into());
        app.world_mut().entity_mut(child).insert(own);
        app.update();
        app.update();
        assert_eq!(bound(&app, child).as_deref(), Some("mine.material"));
        app.world_mut().entity_mut(child).remove::<renzora_material_api::MaterialRef>();
        app.update();
        assert_eq!(bound(&app, child).as_deref(), Some("models/a/materials/Brick.material"));
    }

    #[test]
    fn materials_dir_sits_beside_the_model() {
        assert_eq!(
            materials_dir_for("models/bistro/bistro.glb"),
            "models/bistro/materials"
        );
    }

    #[test]
    fn materials_dir_handles_a_bare_filename() {
        assert_eq!(materials_dir_for("bistro.glb"), "materials");
    }

    #[test]
    fn materials_dir_normalizes_backslashes() {
        assert_eq!(
            materials_dir_for("models\\bistro\\bistro.glb"),
            "models/bistro/materials"
        );
    }

    /// A model copied in rather than imported has no `materials/` folder, so
    /// its meshes keep their glTF material instead of naming a missing file.
    #[test]
    fn binds_only_to_a_material_the_importer_wrote() {
        let written = ["models/rock/materials/Moss_Rock.material"];
        let exists = |path: &str| written.contains(&path);
        assert_eq!(
            bound_material_path("models/rock/materials", "Moss Rock", exists),
            Some("models/rock/materials/Moss_Rock.material".to_string())
        );
        assert_eq!(bound_material_path("models/materials", "boulder_01", exists), None);
    }

    /// The binder and the importer have to agree on the filename or every
    /// `MaterialRef` points at a file that isn't there — which fails silently,
    /// leaving the raw glTF material in place.
    #[test]
    fn sanitize_matches_the_writer() {
        assert_eq!(sanitize_material_name("bat1-structure"), "bat1-structure");
        assert_eq!(sanitize_material_name("Wood Floor.001"), "Wood_Floor_001");
        assert_eq!(sanitize_material_name(""), "material");
    }
}
