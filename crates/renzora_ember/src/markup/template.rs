//! Runtime: what happens to a `.html` template a canvas is given.
//!
//! `HtmlTemplatePath` is defined with the game UI components
//! (`game_ui::components`), which register it for reflection. This module owns
//! the loader trigger.
//!
//! **Imported, as a rule.** Once the file loads it becomes UI elements in the
//! scene and the path is dropped ([`import_pending_templates`]). What follows
//! describes the exception: a template using a container element that a scene
//! element cannot be yet, which is built live from the file.
//!
//! **Single entity model.** `HtmlTemplatePath` sits on the entity the user
//! spawned. As soon as it's set, an observer waits for the parsed
//! `HtmlTemplate` asset to become available, then `build_template_onto` walks
//! the AST and attaches the markup's components/children directly to that same
//! entity. There's no opaque "scope root" wrapper: just the components the
//! loader writes.
//!
//! Hot-reload: `hot_reload_templates` watches `AssetEvent::Modified`
//! and re-queues the holders, so `finalize_pending_templates` despawns the old
//! children and re-runs the loader. Saving a template in the code editor forces
//! the asset re-read that drives this.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use crate::markup::parse::HtmlTemplate;
pub use crate::game_ui::HtmlTemplatePath;

use crate::markup::loader::{build_template_onto, template_deps_ready, TemplateHandles};

/// When `HtmlTemplatePath` is set, kick off async loading of the `.html` and
/// queue a one-shot system that builds it onto the entity once the asset is
/// ready. Stores the load handle in `PendingTemplate` so the build can find
/// the template asset later.
#[derive(Component)]
struct PendingTemplate(Handle<HtmlTemplate>);

fn on_template_path_inserted(
    trigger: On<Insert<HtmlTemplatePath>>,
    paths: Query<&HtmlTemplatePath>,
    server: Res<AssetServer>,
    mut commands: Commands,
) {
    let entity = trigger.entity;
    let Ok(path) = paths.get(entity) else { return };
    if path.0.is_empty() {
        return;
    }
    let handle: Handle<HtmlTemplate> = server.load(path.0.clone());
    // A new path is a new file to ask about, which may convert where the
    // last one could not.
    commands.entity(entity).insert(PendingTemplate(handle)).remove::<StaysLive>();
}

/// Turn the template a canvas was given into UI elements in the scene, once
/// it has loaded, and drop the path: after this the scene is the record of
/// that UI and the file is not read again.
///
/// Every way a canvas gets a template ends here: a saved scene that still
/// names one, `hui_spawn` of a `.html`, a file dropped on the viewport, the
/// inspector's import. Doing it in the runtime rather than the editor is what
/// makes a game load the same UI the editor showed.
///
/// A template using a container element (`scroll`, `tabs`, `accordion`,
/// `popover`, `tree`) cannot become elements yet (see
/// `scene_node::unsupported_in_scene`), so it is left to
/// [`finalize_pending_templates`] to build live from the file as before.
fn import_pending_templates(world: &mut World) {
    let pending: Vec<(Entity, Handle<HtmlTemplate>)> = world
        .query_filtered::<(Entity, &PendingTemplate), (With<crate::game_ui::UiCanvas>, With<HtmlTemplatePath>)>()
        .iter(world)
        .filter(|(e, _)| world.get::<StaysLive>(*e).is_none())
        .map(|(e, p)| (e, p.0.clone()))
        .collect();
    for (canvas, handle) in pending {
        let server = world.resource::<AssetServer>().clone();
        let Some(template) = world.resource::<Assets<HtmlTemplate>>().get(&handle) else {
            continue;
        };
        let html = String::from_utf8_lossy(&template.source).to_string();
        let dir = crate::markup::loader::template_dir(&server, &handle);
        let path = server.get_path(&handle).map(|p| p.to_string()).unwrap_or_default();
        let name = world.get::<Name>(canvas).map(|n| n.as_str().to_string()).unwrap_or_default();
        match crate::markup::scene_node::unsupported_in_scene(&html, &server) {
            Ok(None) => {}
            Ok(Some(tag)) => {
                info!("ui: `{name}` keeps `{path}` as a live template: <{tag}> cannot be a scene element yet");
                world.entity_mut(canvas).insert(StaysLive);
                continue;
            }
            Err(err) => {
                crate::markup::report::console_warn(format!("`{path}` on `{name}` does not parse: {err}"));
                world.entity_mut(canvas).remove::<(PendingTemplate, HtmlTemplatePath)>();
                continue;
            }
        }
        // The path goes first, so no live build is started for it, then any
        // earlier live build (a hot reload's, or the one a saved scene carried
        // its children of) is cleared before the elements arrive.
        world.entity_mut(canvas).remove::<(PendingTemplate, HtmlTemplatePath)>();
        let kids: Vec<Entity> = world.get::<Children>(canvas).map(|k| k.to_vec()).unwrap_or_default();
        for kid in kids {
            if world.get::<Node>(kid).is_some() && world.get::<crate::game_ui::components::UiMarkup>(kid).is_none() {
                world.entity_mut(kid).despawn();
            }
        }
        if let Err(err) = crate::markup::scene_node::import_markup_from(world, canvas, None, &html, dir.as_deref()) {
            crate::markup::report::console_warn(format!("`{path}` on `{name}` does not import: {err}"));
        }
    }
}

/// On a canvas whose template cannot become scene elements yet, so it is
/// built live and [`import_pending_templates`] stops asking about it.
#[derive(Component)]
struct StaysLive;

/// Each frame, finish loading any `PendingTemplate` entities whose asset has
/// arrived: clear any pre-existing children, then build the markup tree onto
/// them and drop the marker.
///
/// The children wipe matters for three independent cases:
///   * **Scene reload** — saved scenes also captured the previously-built
///     children. On load, the scene loader spawns the parent + all those
///     children, then we'd build on top, doubling the tree. The Insert observer
///     can't help here: it fires before the scene loader has finished parenting
///     the children, so it would see an empty `Children` and clear nothing.
///   * **Hot-reload** of the `.html` asset (re-inserts `PendingTemplate`
///     against the same entity).
///   * **Path edit** in the inspector (`HtmlTemplatePath` reinserted with a new
///     value; the observer re-queues `PendingTemplate`).
#[allow(clippy::too_many_arguments)]
fn finalize_pending_templates(
    server: Res<AssetServer>,
    templates: Res<Assets<HtmlTemplate>>,
    mut keeper: ResMut<TemplateHandles>,
    pending: Query<(Entity, &PendingTemplate, Has<HtmlTemplatePath>, Has<StaysLive>)>,
    canvases: Query<&crate::game_ui::UiCanvas>,
    // Scene UI nodes (`UiMarkup`) are the canvas's own content, saved with the
    // scene; only the previous template build is cleared.
    has_node: Query<(), (With<Node>, Without<crate::game_ui::components::UiMarkup>)>,
    children_q: Query<&Children>,
    binding_host: Query<&crate::markup::binding::MarkupBindingHost>,
    mut commands: Commands,
) {
    let no_overrides: HashMap<String, String> = HashMap::default();
    for (entity, marker, has_path, stays_live) in &pending {
        // The path went away while the file was loading (the canvas was
        // imported, or its template cleared): building now would put the old
        // template beside what replaced it.
        //
        if !has_path {
            commands.entity(entity).remove::<PendingTemplate>();
            continue;
        }
        // A world canvas is a 3D object: its live template is built on the
        // root `world_panel` generates for it, which holds a path of its own,
        // never on the canvas. The marker stays until the import has looked
        // at the file, which may be frames after this first sees it.
        if canvases.get(entity).is_ok_and(|c| c.is_world()) {
            if stays_live {
                commands.entity(entity).remove::<PendingTemplate>();
            }
            continue;
        }
        // Just check the asset is available — `is_loaded_with_dependencies` can
        // gate on transitive deps that never resolve for self-contained
        // templates and leave us in pending forever.
        let Some(template) = templates.get(&marker.0) else {
            continue;
        };
        // Make sure every `template="path"` reference (recursively) is loaded
        // before we build. Skipping a frame is fine — the entity keeps its
        // `PendingTemplate` and we retry next tick. Avoids the half-built
        // state where a node has `template="x.html"` but x.html hasn't loaded
        // yet, leading to a bare placeholder in the output.
        let dir = crate::markup::loader::template_dir(&server, &marker.0);
        if !template_deps_ready(template, dir.as_deref(), &server, &templates, &mut keeper) {
            continue;
        }

        // Model: the `HtmlTemplatePath` holder is expected to be a `UiCanvas`
        // root, and the markup tree builds as a **child** inside it. The canvas
        // keeps its own full-size root node; the template is content within it.
        // To read another entity's data, name it in the binding:
        // `{{ World Environment.Sun.azimuth }}`.
        //
        // Clear the previous build first by despawning the holder's
        // `Node`-bearing children (the old template root + stale scene builds);
        // non-UI children are left intact.
        if let Ok(kids) = children_q.get(entity) {
            for child in kids.iter() {
                if has_node.get(child).is_ok() {
                    // This despawn is what invalidates an editor selection
                    // pointing at a markup node — saving a `.html` rebuilds the
                    // whole subtree. It is *not* cleared here: this crate ships
                    // in games and does not have the editor contract, so
                    // `EditorSelection` is not reachable. The editor prunes dead
                    // ids centrally instead — see `prune_dead_selection` in
                    // `renzora_editor_framework`, which covers every despawn
                    // rather than only this one.
                    commands.entity(child).despawn();
                }
            }
        }

        // Hidden from the hierarchy like every node the loader builds under it —
        // see the note beside the `HideInHierarchy` insert in `loader/apply.rs`. The
        // wrapper needs its own because that marker does not cascade in the
        // hierarchy panel.
        let child = commands.spawn(renzora_scene_api::HideInHierarchy).id();
        commands.entity(entity).add_child(child);

        info!(
            "markup: building template `{}` under canvas {entity} (root {child})",
            server
                .get_path(&marker.0)
                .map(|p| p.to_string())
                .unwrap_or_else(|| "<no path>".into())
        );
        // Binding host is normally the holder itself, but a world-space canvas
        // builds its template on a generated offscreen root while the script lives
        // on the canvas — `MarkupBindingHost` redirects the host there so bindings
        // resolve against the canvas's components (see its doc).
        let host = binding_host.get(entity).map(|h| h.0).unwrap_or(entity);
        build_template_onto(
            &mut commands,
            &server,
            host,  // binding source for bare paths (`{{ health }}`, `fill="…"`)
            child, // build target = the template root, a child of the holder
            template,
            marker.0.clone(),
            &templates,
            &no_overrides,
        );
        // Keep the root template's asset alive past this build so editing the
        // file emits `AssetEvent::Modified` and hot-reload can react. Without an
        // owner the handle drops with `PendingTemplate` below and the asset is
        // GC'd.
        if let Some(path) = server.get_path(&marker.0) {
            keeper.keep(path.to_string(), marker.0.clone());
        }
        commands.entity(entity).remove::<PendingTemplate>();
    }
}

/// Template asset ids the editor has explicitly asked to hot-reload after a
/// save. Only `Modified` events for ids in here rebuild the UI.
///
/// The gate matters because the inspector's attribute writeback *also* dirties
/// the asset — it calls `Assets::get_mut` (emits `Modified`) and rewrites the
/// `.html` (the file watcher emits another `Modified`) — yet it already updated
/// the live entity in place and must NOT trigger a rebuild, which would despawn
/// the node the user has selected and is mid-edit on. So instead of reacting to
/// every `Modified`, we react only to saves that registered here. External edits
/// (a different editor) are intentionally out of scope.
#[derive(Resource, Default)]
pub struct TemplateReloadRequests(pub bevy::platform::collections::HashSet<AssetId<HtmlTemplate>>);

impl TemplateReloadRequests {
    /// Register `path`'s template asset so the next `Modified` for it triggers a
    /// rebuild. Resolving the handle here (instead of in the caller) keeps
    /// `HtmlTemplate` out of the editor crate's dependency surface.
    pub fn request(&mut self, server: &AssetServer, path: &str) {
        let handle: Handle<HtmlTemplate> = server.load(path.to_string());
        self.0.insert(handle.id());
    }
}

/// Ask for a rebuild when a `.html` is edited outside the editor.
///
/// [`TemplateReloadRequests`] gates rebuilds to templates the editor saved,
/// because the inspector's attribute writeback also dirties the asset and a
/// blanket reaction would despawn the node the user is mid-edit on. That gate
/// is right, and it also meant an edit in a text editor did nothing at all.
///
/// This registers external edits with the same gate, so they take the identical
/// path a save does. The two are told apart by content: the writeback claims its
/// bytes through `SelfWrites`, so its own write is recognised and skipped here
/// while a genuine outside edit is not.
fn request_reload_for_external_edits(
    mut changes: MessageReader<renzora_project_api::project_files::ProjectFileChanged>,
    mut requests: ResMut<TemplateReloadRequests>,
    self_writes: Option<Res<renzora_project_api::project_files::SelfWrites>>,
    server: Res<AssetServer>,
) {
    use renzora_project_api::project_files::AssetKind;

    if changes.is_empty() {
        return;
    }
    for change in changes.read() {
        if change.kind != AssetKind::UiTemplate || !change.is_live() {
            continue;
        }
        if let Some(sw) = self_writes.as_ref() {
            if std::fs::read(&change.path).is_ok_and(|b| sw.matches(&change.path, &b)) {
                continue;
            }
        }
        // Project-relative: that is the form a template is loaded by, so the
        // handle resolved here is the one the asset server already holds.
        requests.request(&server, &change.relative);
    }
}

/// Hot-reload: when a template the editor saved has finished
/// re-reading from disk, rebuild every canvas that uses it.
///
/// We re-queue **all** `HtmlTemplatePath` holders rather than tracking which one
/// depends on the changed asset: a top-level template can pull in others via
/// `template="..."`, so a saved sub-template should still refresh the canvases
/// that embed it. There are only a handful of canvases, so the blanket rebuild
/// is cheap and avoids a brittle dependency graph. Re-inserting `PendingTemplate`
/// is all it takes — `finalize_pending_templates` does the despawn-and-rebuild
/// next tick, exactly as for a fresh path insert.
fn hot_reload_templates(
    mut events: MessageReader<AssetEvent<HtmlTemplate>>,
    mut requests: ResMut<TemplateReloadRequests>,
    server: Res<AssetServer>,
    // Same exclusion as `on_template_path_inserted`: a world canvas routes its
    // template to a generated `WorldUiRoot`, which is itself a holder and gets
    // re-queued here on its own. Re-queuing the canvas entity would build the
    // markup onto the 3D object.
    holders: Query<(Entity, &HtmlTemplatePath)>,
    canvases: Query<&crate::game_ui::UiCanvas>,
    mut commands: Commands,
) {
    // A save can surface as both a `reload()`-driven and a file-watcher-driven
    // `Modified` for the same id; consuming the id on the first means the second
    // is a no-op, so we rebuild once.
    let mut rebuild = false;
    for ev in events.read() {
        if let AssetEvent::Modified { id } = ev {
            if requests.0.remove(id) {
                rebuild = true;
            }
        }
    }
    if !rebuild {
        return;
    }
    for (entity, path) in &holders {
        if path.0.is_empty() {
            continue;
        }
        if canvases.get(entity).is_ok_and(|c| c.is_world()) {
            continue;
        }
        let handle: Handle<HtmlTemplate> = server.load(path.0.clone());
        commands.entity(entity).insert(PendingTemplate(handle));
    }
}

/// Rebuild every screen template from its file, as a save does.
///
/// For a change that alters how a template *builds* rather than what it says:
/// a game's theme switch, since every widget takes its colours when it is
/// spawned. A world canvas is skipped for the reason given in
/// [`hot_reload_templates`]; its generated holder rebuilds on its own.
pub fn rebuild_all(world: &mut World) {
    let holders: Vec<(Entity, String)> = {
        let mut q = world.query::<(Entity, &HtmlTemplatePath)>();
        q.iter(world)
            .filter(|(_, p)| !p.0.is_empty())
            .map(|(e, p)| (e, p.0.clone()))
            .collect()
    };
    let server = world.resource::<AssetServer>().clone();
    for (entity, path) in holders {
        if world.get::<crate::game_ui::UiCanvas>(entity).is_some_and(|c| c.is_world()) {
            continue;
        }
        let handle: Handle<HtmlTemplate> = server.load(path);
        world.entity_mut(entity).insert(PendingTemplate(handle));
    }
}

/// Runtime plugin: the path→tree binding, async load and finalize.
pub fn plugin(app: &mut App) {
    app.init_resource::<TemplateHandles>()
        .init_resource::<TemplateReloadRequests>()
        // Registered here as well as by the editor's file watcher, which is the
        // only thing that sends it; `add_message` is idempotent. Without it a
        // shipped game, which has no watcher, logged a validation error from
        // `request_reload_for_external_edits` several times a second.
        .add_message::<renzora_project_api::project_files::ProjectFileChanged>()
        .add_observer(on_template_path_inserted)
        .add_systems(
            Update,
            (
                // Before the reload it feeds, so an external edit is picked up
                // on the same frame an editor save would be.
                request_reload_for_external_edits,
                hot_reload_templates,
                // Before the live build, which is only for what this leaves.
                import_pending_templates.run_if(any_with_component::<PendingTemplate>),
                finalize_pending_templates,
            )
                .chain(),
        )
        .add_systems(
            Update,
            crate::markup::loader::apply_ui_font_to_markup_text
                .run_if(crate::markup::loader::markup_font_may_need_applying),
        );
}
