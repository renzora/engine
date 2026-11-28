//! The asset loading pipeline: load groups a game controls.
//!
//! The contract (what a game asks for, and the progress it reads back) is
//! `renzora_asset_api`; see it for the model. This module does the work:
//!
//! 1. **Apply requests.** Each frame the queued [`LoadCommand`]s are applied
//!    in order, moving groups through their states.
//! 2. **Expand.** A group's paths are turned into the files they stand for: a
//!    folder into everything in it, a scene or prefab (`.bsn`) into every asset
//!    path its text names, prefabs it names included, recursively. Done from
//!    the file contents, with nothing spawned, so a scene can be preloaded
//!    while another is playing.
//! 3. **Load.** Up to [`MAX_IN_FLIGHT`] files a frame go to Bevy's asset
//!    server, in the background. A kind an engine crate owns instead (audio)
//!    goes to its registered [`AssetKindHandler`], one a frame, since it may
//!    load synchronously.
//! 4. **Track.** Requests are polled until loaded or failed, the group's
//!    progress is written back, and a ready scene load switches its scene.
//!
//! A group holds a strong handle to everything it has loaded, which is what
//! keeps it resident: Bevy frees an asset when its last handle goes, so an
//! unloaded group's assets are freed unless something else still uses them.
//!
//! Files are read and listed through the [`Vfs`], so the same group works in
//! the editor's Play, an unpacked project and a packed export.

use std::collections::{HashMap, HashSet, VecDeque};

use bevy::asset::{LoadedUntypedAsset, RecursiveDependencyLoadState};
use bevy::prelude::*;
use renzora_asset_api::{
    AssetKindHandlers, AssetLoads, HandlerLoad, LoadCommand, LoadProgress, LoadReadState, LoadState, LoadZone,
    LoadZoneTarget, SceneActivation,
};
use renzora_scripting_api::component::ScriptComponent;
use renzora_scripting_api::script_extension::{Bind, Binding, ParamKind, ScriptExtension, ScriptExtensions};
use renzora_scripting_api::{ScriptAction, ScriptActionValue};

use crate::Vfs;

/// Files a group may have loading through the asset server at once. Enough to
/// keep the IO and decode threads busy without one group starving the rest of
/// the game's loads.
const MAX_IN_FLIGHT: usize = 16;

/// What a string in a scene file must end with to be taken as an asset it
/// references. A scene names its assets as quoted paths (`SpriteImagePath`,
/// `ParticleSystem.path`, a prefab's source, a model), so any quoted string
/// with one of these extensions is one, whichever component holds it,
/// including a user's own.
const ASSET_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "ktx2", "dds", "tga", "bmp", "webp", "hdr", "exr", "ogg", "wav", "mp3", "flac", "vfx",
    "bsn", "glb", "gltf", "rvg", "material", "ttf", "otf",
];

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<AssetLoads>()
        .init_resource::<AssetKindHandlers>()
        .init_resource::<Loader>()
        .register_type::<LoadReadState>()
        .register_type::<LoadZone>()
        .register_type::<LoadZoneTarget>()
        .add_observer(handle_load_actions)
        .add_systems(
            PreUpdate,
            (drive_load_zones.run_if(not(in_editor_session)), drive_asset_loads, sync_load_read_state).chain(),
        );
    app.world_mut()
        .get_resource_or_insert_with(ScriptExtensions::default)
        .register(LoadingScriptExtension);
}

/// The loader's own record of each group: what it holds, not what it reports.
#[derive(Resource, Default)]
struct Loader {
    groups: HashMap<String, Group>,
}

#[derive(Default)]
struct Group {
    state: LoadState,
    /// Paths given but not yet turned into files.
    unexpanded: VecDeque<String>,
    entries: Vec<Entry>,
    /// Every file and scene already in the group, so nothing is added twice
    /// and a scene that names itself does not loop.
    seen: HashSet<String>,
    scene: Option<(String, SceneActivation)>,
    activate_requested: bool,
    elapsed: f32,
    current: Option<String>,
    failures: Vec<(String, String)>,
}

struct Entry {
    path: String,
    size: Option<u64>,
    status: Status,
}

enum Status {
    Queued,
    Requested(Handle<LoadedUntypedAsset>),
    /// Loaded: the handle that keeps it resident, or the handler that holds it.
    Loaded(Holder),
    Failed,
}

enum Holder {
    Handle(#[allow(dead_code)] Handle<LoadedUntypedAsset>),
    Handler(usize),
    /// A scene file read for its references; nothing to hold.
    Nothing,
}

impl Group {
    fn progress(&self) -> LoadProgress {
        let mut p = LoadProgress {
            state: self.state,
            total: self.entries.len() as u32,
            current: self.current.clone(),
            failures: self.failures.clone(),
            elapsed: self.elapsed,
            ..default()
        };
        for e in &self.entries {
            let size = e.size.unwrap_or(0);
            p.total_bytes += size;
            match e.status {
                Status::Loaded(_) => {
                    p.loaded += 1;
                    p.loaded_bytes += size;
                }
                Status::Failed => {
                    p.failed += 1;
                    p.loaded_bytes += size;
                }
                _ => {}
            }
        }
        p
    }
}

/// Apply requests, expand, load, track, and write progress back.
fn drive_asset_loads(world: &mut World) {
    let commands = std::mem::take(&mut world.resource_mut::<AssetLoads>().commands);
    let dt = world.resource::<Time<Real>>().delta_secs();
    world.resource_scope(|world, mut loader: Mut<Loader>| {
        for (name, command) in commands {
            apply_command(world, &mut loader, name, command);
        }
        let mut handler_budget = 1;
        let names: Vec<String> = loader.groups.keys().cloned().collect();
        for name in names {
            let Some(group) = loader.groups.get_mut(&name) else { continue };
            advance(world, group, dt, &mut handler_budget);
        }
        let mut loads = world.resource_mut::<AssetLoads>();
        loads.progress.retain(|name, _| loader.groups.contains_key(name));
        for (name, group) in &loader.groups {
            let p = group.progress();
            if loads.progress.get(name) != Some(&p) {
                loads.progress.insert(name.clone(), p);
            }
        }
    });
}

fn apply_command(world: &mut World, loader: &mut Loader, name: String, command: LoadCommand) {
    if command == LoadCommand::Unload {
        if let Some(group) = loader.groups.remove(&name) {
            release(world, group);
        }
        return;
    }
    let group = loader.groups.entry(name).or_default();
    match command {
        LoadCommand::Create => {}
        LoadCommand::Append(paths) => {
            group.unexpanded.extend(paths);
            if group.state == LoadState::Ready {
                group.state = LoadState::Loading;
            }
        }
        LoadCommand::Start => {
            if matches!(group.state, LoadState::Idle | LoadState::Stopped | LoadState::Paused) {
                group.state = LoadState::Loading;
            }
        }
        LoadCommand::Pause => {
            if group.state == LoadState::Loading {
                group.state = LoadState::Paused;
            }
        }
        LoadCommand::Resume => {
            if group.state == LoadState::Paused {
                group.state = LoadState::Loading;
            }
        }
        LoadCommand::Stop => {
            if matches!(group.state, LoadState::Loading | LoadState::Paused) {
                group.state = LoadState::Stopped;
                // What was under way is let go: dropping the handle is the
                // only cancel Bevy has, and a later start requests it again.
                for e in &mut group.entries {
                    if matches!(e.status, Status::Requested(_)) {
                        e.status = Status::Queued;
                    }
                }
            }
        }
        LoadCommand::Scene { path, activation } => {
            group.unexpanded.push_back(path.clone());
            group.scene = Some((path, activation));
            if group.state == LoadState::Ready {
                group.state = LoadState::Loading;
            }
        }
        LoadCommand::Activate => group.activate_requested = true,
        LoadCommand::Unload => unreachable!("handled above"),
    }
}

/// Give back everything a group holds.
fn release(world: &mut World, group: Group) {
    for e in group.entries {
        if let Status::Loaded(Holder::Handler(i)) = e.status {
            world.resource_scope(|world, handlers: Mut<AssetKindHandlers>| {
                if let Some(h) = handlers.0.get(i) {
                    h.unload(world, &e.path);
                }
            });
        }
        // Handles drop with the entry.
    }
}

/// One frame of a group's work.
fn advance(world: &mut World, group: &mut Group, dt: f32, handler_budget: &mut usize) {
    if group.state != LoadState::Loading {
        maybe_activate(world, group);
        return;
    }
    group.elapsed += dt;

    // Expand what was given into files.
    while let Some(raw) = group.unexpanded.pop_front() {
        expand(world, group, &normalize(&raw));
    }

    // Poll what is under way.
    let server = world.get_resource::<AssetServer>().cloned();
    for e in &mut group.entries {
        let Status::Requested(handle) = &e.status else { continue };
        let Some(server) = &server else { continue };
        match server.get_recursive_dependency_load_state(handle.id()) {
            Some(RecursiveDependencyLoadState::Loaded) => {
                let handle = handle.clone();
                e.status = Status::Loaded(Holder::Handle(handle));
            }
            Some(RecursiveDependencyLoadState::Failed(err)) => {
                group.failures.push((e.path.clone(), err.to_string()));
                e.status = Status::Failed;
            }
            _ => {}
        }
    }

    // Start more.
    let mut in_flight = group.entries.iter().filter(|e| matches!(e.status, Status::Requested(_))).count();
    for i in 0..group.entries.len() {
        if in_flight >= MAX_IN_FLIGHT {
            break;
        }
        if !matches!(group.entries[i].status, Status::Queued) {
            continue;
        }
        let path = group.entries[i].path.clone();
        let ext = extension(&path);
        let handler = world.get_resource::<AssetKindHandlers>().and_then(|h| h.for_extension(&ext));
        if let Some(index) = handler {
            if *handler_budget == 0 {
                continue;
            }
            *handler_budget -= 1;
            group.current = Some(path.clone());
            let result = world.resource_scope(|world, handlers: Mut<AssetKindHandlers>| {
                handlers.0[index].load(world, &path)
            });
            group.entries[i].status = match result {
                HandlerLoad::Loaded => Status::Loaded(Holder::Handler(index)),
                HandlerLoad::Failed(why) => {
                    group.failures.push((path, why));
                    Status::Failed
                }
            };
            continue;
        }
        match &server {
            Some(server) => {
                group.current = Some(path.clone());
                group.entries[i].status = Status::Requested(server.load_builder().load_untyped(path));
                in_flight += 1;
            }
            None => {
                group.failures.push((path, "no asset server in this app".into()));
                group.entries[i].status = Status::Failed;
            }
        }
    }

    let done = group.unexpanded.is_empty()
        && group.entries.iter().all(|e| matches!(e.status, Status::Loaded(_) | Status::Failed));
    if done {
        group.state = LoadState::Ready;
        group.current = None;
        maybe_activate(world, group);
    }
}

/// Switch a ready scene load's scene, when its activation says so.
fn maybe_activate(world: &mut World, group: &mut Group) {
    if group.state != LoadState::Ready {
        return;
    }
    let Some((path, activation)) = group.scene.clone() else { return };
    if activation == SceneActivation::WhenReady || group.activate_requested {
        if let Some(mut pending) = world.get_resource_mut::<renzora_project_api::PendingSceneLoad>() {
            pending.requests.push(path);
        }
        group.state = LoadState::Activated;
    }
}

/// Turn one given path into the files it stands for.
fn expand(world: &mut World, group: &mut Group, path: &str) {
    if path.is_empty() || !group.seen.insert(path.to_string()) {
        return;
    }
    let ext = extension(path);
    if path.ends_with('/') || (ext.is_empty() && is_dir(world, path)) {
        let mut files = list_folder(world, path.trim_end_matches('/'));
        files.retain(|f| !is_not_an_asset(f));
        files.sort();
        for f in files {
            expand(world, group, &f);
        }
        return;
    }
    let size = file_size(world, path);
    if ext == "bsn" {
        // A scene or prefab: its references join the group, and the file
        // itself counts as one loaded asset (it is read here; the engine reads
        // it again when it spawns, from the OS cache).
        match read_file(world, path).and_then(|b| String::from_utf8(b).ok()) {
            Some(text) => {
                for r in scene_references(&text) {
                    group.unexpanded.push_back(r);
                }
                group.entries.push(Entry { path: path.to_string(), size, status: Status::Loaded(Holder::Nothing) });
            }
            None => {
                group.failures.push((path.to_string(), "could not read the scene file".into()));
                group.entries.push(Entry { path: path.to_string(), size, status: Status::Failed });
            }
        }
        return;
    }
    group.entries.push(Entry { path: path.to_string(), size, status: Status::Queued });
}

/// Every asset path a scene file's text names: each quoted string ending in a
/// known asset extension.
pub(crate) fn scene_references(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c != '"' {
            continue;
        }
        let start = i + 1;
        let mut end = None;
        let mut escaped = false;
        for (j, d) in chars.by_ref() {
            if escaped {
                escaped = false;
            } else if d == '\\' {
                escaped = true;
            } else if d == '"' {
                end = Some(j);
                break;
            }
        }
        let Some(end) = end else { break };
        let s = normalize(&text[start..end]);
        if ASSET_EXTENSIONS.contains(&extension(&s).as_str()) && !s.contains(['\n', '{', '(']) {
            out.push(s);
        }
    }
    out
}

/// Files a folder holds beside its assets that no loader takes: credits and
/// readmes, scripts (compiled, not loaded), import sidecars, hidden files.
/// Left out of a folder's expansion so a group over `art/` does not report
/// `CREDITS.md` as a failure. Named explicitly, a file is still tried.
const NOT_ASSETS: &[&str] = &["md", "txt", "toml", "meta", "rs", "lua", "import"];

fn is_not_an_asset(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.starts_with('.') || NOT_ASSETS.contains(&extension(path).as_str())
}

/// Forward slashes, single ones (a scene's text escapes a backslash as `\\`),
/// no leading `./`.
fn normalize(path: &str) -> String {
    let mut p = path.trim().replace('\\', "/");
    while p.contains("//") {
        p = p.replace("//", "/");
    }
    p.strip_prefix("./").unwrap_or(&p).to_string()
}

fn extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

fn project_path(world: &World, rel: &str) -> Option<std::path::PathBuf> {
    world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| p.resolve_path(rel))
}

fn is_dir(world: &World, rel: &str) -> bool {
    if let Some(archive) = world.get_resource::<Vfs>().and_then(|v| v.archive()) {
        let prefix = format!("{rel}/");
        if archive.paths().any(|p| p.starts_with(&prefix)) {
            return true;
        }
    }
    project_path(world, rel).is_some_and(|p| p.is_dir())
}

/// Every file under `rel`, project-relative, from the archive or the disk.
fn list_folder(world: &World, rel: &str) -> Vec<String> {
    let prefix = format!("{rel}/");
    if let Some(archive) = world.get_resource::<Vfs>().and_then(|v| v.archive()) {
        let found: Vec<String> = archive.paths().filter(|p| p.starts_with(&prefix)).map(str::to_string).collect();
        if !found.is_empty() {
            return found;
        }
    }
    let Some(root) = project_path(world, rel) else { return Vec::new() };
    let mut out = Vec::new();
    let mut stack = vec![(root, rel.to_string())];
    while let Some((dir, rel_dir)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else { continue };
        for entry in read.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel_path = format!("{rel_dir}/{name}");
            if entry.path().is_dir() {
                stack.push((entry.path(), rel_path));
            } else {
                out.push(rel_path);
            }
        }
    }
    out
}

fn file_size(world: &World, rel: &str) -> Option<u64> {
    if let Some(entry) = world.get_resource::<Vfs>().and_then(|v| v.archive()).and_then(|a| a.entry(rel)) {
        return Some(entry.compressed_size);
    }
    project_path(world, rel).and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len())
}

fn read_file(world: &World, rel: &str) -> Option<Vec<u8>> {
    if let Some(bytes) = world.get_resource::<Vfs>().and_then(|v| v.archive()).and_then(|a| a.get(rel)) {
        return Some(bytes);
    }
    project_path(world, rel).and_then(|p| std::fs::read(p).ok())
}

fn in_editor_session(session: Option<Res<renzora_project_api::EditorSession>>) -> bool {
    session.is_some_and(|s| s.0)
}

/// The group a zone loads into.
fn zone_group(entity: Entity, zone: &LoadZone) -> String {
    if zone.group.trim().is_empty() {
        format!("zone:{entity}")
    } else {
        zone.group.trim().to_string()
    }
}

/// Load each [`LoadZone`]'s group as a target comes near, unload it once they
/// have all left. `loaded` remembers which zones hold their group (and under
/// what name, so a renamed or despawned zone still releases the right one).
fn drive_load_zones(
    zones: Query<(Entity, &LoadZone, &GlobalTransform)>,
    targets: Query<&GlobalTransform, With<LoadZoneTarget>>,
    cameras: Query<(&GlobalTransform, &Camera)>,
    mut loads: ResMut<AssetLoads>,
    mut loaded: Local<HashMap<Entity, String>>,
) {
    let mut points: Vec<Vec3> = targets.iter().map(GlobalTransform::translation).collect();
    if points.is_empty() {
        points.extend(cameras.iter().filter(|(_, c)| c.is_active).map(|(t, _)| t.translation()));
    }
    let mut alive = HashSet::new();
    for (entity, zone, transform) in &zones {
        alive.insert(entity);
        let group = zone_group(entity, zone);
        let nearest = points.iter().map(|p| p.distance(transform.translation())).fold(f32::INFINITY, f32::min);
        if loaded.get(&entity).is_some_and(|g| *g != group) {
            release_zone(&mut loaded, &mut loads, entity);
        }
        match loaded.contains_key(&entity) {
            false if nearest <= zone.radius => {
                loads.preload(&group, &zone.path_list());
                loaded.insert(entity, group);
            }
            true if nearest > zone.effective_unload_radius() => release_zone(&mut loaded, &mut loads, entity),
            _ => {}
        }
    }
    let gone: Vec<Entity> = loaded.keys().filter(|e| !alive.contains(e)).copied().collect();
    for entity in gone {
        release_zone(&mut loaded, &mut loads, entity);
    }
}

/// Stop a zone holding its group, unloading the group once no zone does:
/// zones given one name share one group.
fn release_zone(loaded: &mut HashMap<Entity, String>, loads: &mut AssetLoads, entity: Entity) {
    if let Some(group) = loaded.remove(&entity) {
        if !loaded.values().any(|g| *g == group) {
            loads.unload(&group);
        }
    }
}

/// Keep a [`LoadReadState`] on every scripted entity while groups exist, for
/// the script functions that read progress. Rebuilt only when progress moved.
fn sync_load_read_state(
    loads: Res<AssetLoads>,
    session: Option<Res<renzora_project_api::EditorSession>>,
    scripted: Query<(Entity, Option<&LoadReadState>), With<ScriptComponent>>,
    added: Query<(), Added<ScriptComponent>>,
    mut commands: Commands,
) {
    if session.is_some_and(|s| s.0) || loads.progress.is_empty() {
        return;
    }
    if !loads.is_changed() && added.is_empty() {
        return;
    }
    let state = LoadReadState::from_loads(&loads);
    for (e, current) in &scripted {
        if current != Some(&state) {
            commands.entity(e).insert(state.clone());
        }
    }
}

/// The load group functions, as every script language gets them.
pub struct LoadingScriptExtension;

impl ScriptExtension for LoadingScriptExtension {
    fn name(&self) -> &str {
        "loading"
    }

    fn bindings(&self) -> Vec<Binding> {
        let named = |f: &str, doc: &str| Bind::action(f, f).arg("group", ParamKind::Str).doc(doc).build();
        vec![
            Bind::action("preload", "preload")
                .arg("group", ParamKind::Str)
                .arg("paths", ParamKind::Str)
                .doc("Make a load group from paths separated by commas (files, folders ending in /, scenes) and start loading it.")
                .build(),
            Bind::action("load_add", "load_add")
                .arg("group", ParamKind::Str)
                .arg("paths", ParamKind::Str)
                .doc("Add paths (separated by commas) to a load group, making it if needed.")
                .build(),
            named("load_create", "Make an empty load group, idle until started."),
            named("load_start", "Start loading a group, or carry on with a stopped one."),
            named("load_pause", "Request nothing new for a group until resumed."),
            named("load_resume", "Resume a paused load group."),
            named("load_stop", "Let go of what a group has not finished loading; what has stays."),
            named("load_unload", "Release everything a load group holds and forget it."),
            // Not `load_scene`: that is the core switch-now function a
            // language plugin already provides.
            Bind::action("preload_scene", "preload_scene")
                .arg("group", ParamKind::Str)
                .arg("path", ParamKind::Str)
                .arg("wait", ParamKind::Bool)
                .doc("Load a scene's assets as a group, then switch to it: when they are in, or with wait=true only once activate_scene is called.")
                .build(),
            named("activate_scene", "Switch to a waiting scene load's scene, now or as soon as its assets are in."),
            Bind::read("load_progress", "LoadReadState", "fraction[\"{0}\"]")
                .arg("group", ParamKind::Str)
                .doc("A load group's progress, 0 to 1.")
                .build(),
            Bind::read("load_ready", "LoadReadState", "ready[\"{0}\"]")
                .arg("group", ParamKind::Str)
                .doc("Whether everything in a load group has loaded or failed.")
                .build(),
            Bind::read("load_state", "LoadReadState", "state[\"{0}\"]")
                .arg("group", ParamKind::Str)
                .doc("A load group's state: idle, loading, paused, stopped, ready or activated.")
                .build(),
            Bind::read("load_loaded", "LoadReadState", "loaded[\"{0}\"]")
                .arg("group", ParamKind::Str)
                .doc("How many assets in a load group have loaded.")
                .build(),
            Bind::read("load_total", "LoadReadState", "total[\"{0}\"]")
                .arg("group", ParamKind::Str)
                .doc("How many assets a load group holds.")
                .build(),
            Bind::read("load_failed", "LoadReadState", "failed[\"{0}\"]")
                .arg("group", ParamKind::Str)
                .doc("How many assets in a load group failed to load.")
                .build(),
        ]
    }
}

/// The script functions above, turned into the same requests a Rust script
/// makes on [`AssetLoads`].
fn handle_load_actions(trigger: On<ScriptAction>, mut loads: ResMut<AssetLoads>) {
    let action = trigger.event();
    let text = |k: &str| match action.args.get(k) {
        Some(ScriptActionValue::String(s)) => Some(s.clone()),
        _ => None,
    };
    let flag = |k: &str| matches!(action.args.get(k), Some(ScriptActionValue::Bool(true)));
    let Some(group) = text("group") else { return };
    let paths = || -> Vec<String> {
        text("paths")
            .unwrap_or_default()
            .split([',', ';', '\n'])
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    };
    match action.name.as_str() {
        "preload" => loads.preload(&group, &paths()),
        "load_add" => loads.append(&group, &paths()),
        "load_create" => loads.create(&group),
        "load_start" => loads.start(&group),
        "load_pause" => loads.pause(&group),
        "load_resume" => loads.resume(&group),
        "load_stop" => loads.stop(&group),
        "load_unload" => loads.unload(&group),
        "preload_scene" => {
            let Some(path) = text("path") else { return };
            let activation = if flag("wait") { SceneActivation::Manual } else { SceneActivation::WhenReady };
            loads.load_scene(&group, &path, activation);
        }
        "activate_scene" => loads.activate(&group),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_asset_api::AssetKindHandler;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_scene_names_its_assets_as_quoted_paths() {
        let text = r#"
            entity 1 {
                renzora::core::components::SpriteImagePath: ("art/props/column.png"),
                renzora_particles::component::ParticleSystem: (path:"vfx\\fire.vfx"),
                bevy_ecs::name::Name: "brazier.png is not a path here because it is a name",
                x::Prefab: (source: "./prefabs/skeleton.bsn"),
                y::Label: ("hello"),
            }
        "#;
        assert_eq!(
            scene_references(text),
            vec!["art/props/column.png".to_string(), "vfx/fire.vfx".into(), "prefabs/skeleton.bsn".into()]
        );
    }

    /// A handler for a made-up `.fake` kind, so the state machine can be
    /// driven without an asset server: records loads and unloads.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Vec<String>>>);

    impl AssetKindHandler for Fake {
        fn handles(&self, ext: &str) -> bool {
            ext == "fake"
        }
        fn load(&self, _world: &mut World, path: &str) -> HandlerLoad {
            self.0.lock().unwrap().push(format!("load {path}"));
            if path.contains("missing") {
                HandlerLoad::Failed("not there".into())
            } else {
                HandlerLoad::Loaded
            }
        }
        fn unload(&self, _world: &mut World, path: &str) {
            self.0.lock().unwrap().push(format!("unload {path}"));
        }
    }

    fn world(fake: &Fake) -> World {
        let mut world = World::new();
        world.insert_resource(Time::<Real>::default());
        world.init_resource::<AssetLoads>();
        world.init_resource::<Loader>();
        world.init_resource::<renzora_project_api::PendingSceneLoad>();
        let mut handlers = AssetKindHandlers::default();
        handlers.register(fake.clone());
        world.insert_resource(handlers);
        world
    }

    fn frames(world: &mut World, n: usize) {
        for _ in 0..n {
            drive_asset_loads(world);
        }
    }

    #[test]
    fn a_group_loads_one_handler_asset_a_frame_and_counts_failures_as_done() {
        let fake = Fake::default();
        let mut w = world(&fake);
        w.resource_mut::<AssetLoads>().preload("g", &["a.fake", "missing.fake", "b.fake"]);
        frames(&mut w, 1);
        assert_eq!(w.resource::<AssetLoads>().progress("g").unwrap().loaded, 1);
        frames(&mut w, 3);
        let p = w.resource::<AssetLoads>().progress("g").unwrap().clone();
        assert_eq!((p.state, p.loaded, p.failed, p.total), (LoadState::Ready, 2, 1, 3));
        assert_eq!(p.fraction(), 1.0);
    }

    #[test]
    fn idle_and_paused_groups_load_nothing_and_unload_releases_everything() {
        let fake = Fake::default();
        let mut w = world(&fake);
        let mut loads = w.resource_mut::<AssetLoads>();
        loads.create("g");
        loads.append("g", &["a.fake", "b.fake"]);
        frames(&mut w, 2);
        assert!(fake.0.lock().unwrap().is_empty(), "an idle group loaded");

        w.resource_mut::<AssetLoads>().start("g");
        frames(&mut w, 1);
        w.resource_mut::<AssetLoads>().pause("g");
        frames(&mut w, 3);
        assert_eq!(w.resource::<AssetLoads>().progress("g").unwrap().state, LoadState::Paused);
        assert_eq!(fake.0.lock().unwrap().len(), 1, "a paused group kept loading");

        w.resource_mut::<AssetLoads>().resume("g");
        frames(&mut w, 2);
        assert!(w.resource::<AssetLoads>().is_ready("g"));

        w.resource_mut::<AssetLoads>().unload("g");
        frames(&mut w, 1);
        assert!(w.resource::<AssetLoads>().progress("g").is_none());
        let log = fake.0.lock().unwrap().clone();
        assert!(log.contains(&"unload a.fake".to_string()) && log.contains(&"unload b.fake".to_string()));
    }

    #[test]
    fn appending_to_a_ready_group_loads_the_new_assets() {
        let fake = Fake::default();
        let mut w = world(&fake);
        w.resource_mut::<AssetLoads>().preload("g", &["a.fake"]);
        frames(&mut w, 2);
        assert!(w.resource::<AssetLoads>().is_ready("g"));
        w.resource_mut::<AssetLoads>().append("g", &["b.fake", "a.fake"]);
        frames(&mut w, 2);
        let p = w.resource::<AssetLoads>().progress("g").unwrap().clone();
        assert_eq!((p.state, p.total), (LoadState::Ready, 2), "a path already in the group was added twice");
    }

    #[test]
    fn a_zone_loads_when_a_target_nears_and_unloads_past_the_wider_radius() {
        let fake = Fake::default();
        let mut w = world(&fake);
        let zone = w
            .spawn((
                LoadZone { group: "room".into(), paths: "a.fake, b.fake".into(), radius: 100.0, unload_radius: 200.0 },
                GlobalTransform::default(),
            ))
            .id();
        let player = w.spawn((LoadZoneTarget, GlobalTransform::from_xyz(150.0, 0.0, 0.0))).id();
        // Registered, not run once: the zone driver remembers in a `Local`
        // which zones hold their group, and a one-off run starts it empty.
        let zones = w.register_system(drive_load_zones);
        let step = |w: &mut World| {
            w.run_system(zones).unwrap();
            drive_asset_loads(w);
        };
        step(&mut w);
        assert!(w.resource::<AssetLoads>().progress("room").is_none(), "loaded from outside the radius");

        *w.get_mut::<GlobalTransform>(player).unwrap() = GlobalTransform::from_xyz(90.0, 0.0, 0.0);
        step(&mut w);
        step(&mut w);
        assert!(w.resource::<AssetLoads>().is_ready("room"));

        // Between the radii: kept.
        *w.get_mut::<GlobalTransform>(player).unwrap() = GlobalTransform::from_xyz(150.0, 0.0, 0.0);
        step(&mut w);
        assert!(w.resource::<AssetLoads>().is_ready("room"));

        *w.get_mut::<GlobalTransform>(player).unwrap() = GlobalTransform::from_xyz(250.0, 0.0, 0.0);
        step(&mut w);
        assert!(w.resource::<AssetLoads>().progress("room").is_none());
        assert!(fake.0.lock().unwrap().contains(&"unload a.fake".to_string()));
        let _ = zone;
    }

    #[test]
    fn a_manual_scene_load_switches_only_once_activated() {
        let fake = Fake::default();
        let mut w = world(&fake);
        // No scene file on disk: it fails, which still completes the group.
        w.resource_mut::<AssetLoads>().load_scene("next", "scenes/next.bsn", SceneActivation::Manual);
        frames(&mut w, 2);
        assert!(w.resource::<AssetLoads>().is_ready("next"));
        assert!(w.resource::<renzora_project_api::PendingSceneLoad>().requests.is_empty());
        w.resource_mut::<AssetLoads>().activate("next");
        frames(&mut w, 1);
        assert_eq!(w.resource::<renzora_project_api::PendingSceneLoad>().requests, vec!["scenes/next.bsn"]);
        assert_eq!(w.resource::<AssetLoads>().progress("next").unwrap().state, LoadState::Activated);
    }
}
