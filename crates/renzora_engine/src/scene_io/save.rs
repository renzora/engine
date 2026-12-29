//! Writing a scene out.
//!
//! [`save_scene`] and [`serialize_scene_to_string`] are the same pipeline with
//! different sinks: gather the named, non-chrome, non-derived entities, deny
//! every component that is runtime-rebuilt rather than authored, then serialize.
//! The two exclusion passes that matter most are the editor-chrome walk (see
//! [`has_hidden_ancestor`]) and the scene-instance / mesh-instance descendant
//! filters — content that lives in *another* file and would otherwise be baked
//! into this one on every save.

use bevy::prelude::*;
use renzora_log_api::*;
use renzora_scene_api::{EditorCamera, HideInHierarchy, MeshInstanceData, SceneEntityId};
use renzora_project_api::CurrentProject;
use renzora_bsn::bsn::{BsnSerializer, SceneSerializer};
use renzora_bsn::DynamicSceneBuilder;
use std::path::Path;

use super::deny::{DenyOptionalSubsystems, DenyUiCameraTargets};
use super::physics_filter::PhysicsFilter;

/// Whether any ancestor of `e` carries [`HideInHierarchy`]. The bevy_ui editor
/// chrome lives under such a root (renzora_shell tags its `ShellRoot`; gizmos and
/// previews tag theirs), but the marker sits ONLY on the root — its named child
/// widgets (dock tabs, hierarchy rows, inspector fields, glyph icons) otherwise
/// pass the direct `Without<HideInHierarchy>` save filter and get serialized into
/// the scene, where on reload they paint full-window over the editor (blank) and
/// the game (black). Mirrors the ancestor walk the scene-clear despawn path uses.
pub(crate) fn has_hidden_ancestor(world: &World, mut e: Entity) -> bool {
    while let Some(parent) = world.get::<ChildOf>(e).map(|c| c.parent()) {
        if world.get::<HideInHierarchy>(parent).is_some() {
            return true;
        }
        e = parent;
    }
    false
}

/// Whether `entity` came out of a model file: somewhere on its way up, a model
/// has a child that is not the scene's own. Such entities are spawned again on
/// load. One the user parented to a model carries a [`SceneEntityId`] and is
/// saved like any other; it used to be left out with the rest, silently.
pub(super) fn is_model_content(world: &World, entity: Entity) -> bool {
    let mut cursor = entity;
    while let Some(child_of) = world.get::<ChildOf>(cursor) {
        let parent = child_of.parent();
        if world.get::<MeshInstanceData>(parent).is_some() && world.get::<SceneEntityId>(cursor).is_none() {
            return true;
        }
        cursor = parent;
    }
    false
}

/// Give every entity in `entities` a [`SceneEntityId`] of its own.
///
/// An entity with no id, a zero id, or the same id as one already seen gets a
/// fresh one. The repeat case is the common one: duplicating an entity copies
/// its id along with everything else, and two entities answering to one id
/// would send a live edit to whichever the other process found first.
pub fn assign_scene_entity_ids(world: &mut World, entities: &[Entity]) {
    let mut seen = std::collections::HashSet::new();
    for &entity in entities {
        let current = world.get::<SceneEntityId>(entity).map(|id| id.0).unwrap_or(0);
        if current != 0 && seen.insert(current) {
            continue;
        }
        let fresh = SceneEntityId::new_random();
        seen.insert(fresh.0);
        if let Ok(mut e) = world.get_entity_mut(entity) {
            e.insert(fresh);
        }
    }
}

/// The authored part of `entities`: every component a save keeps, with the
/// runtime-rebuilt ones denied and anything that cannot serialize dropped.
///
/// The one definition of "what a scene is made of", shared by both save paths
/// and by the live link, which sends the editor's changes to a running game. It
/// was two hand-kept copies in this file, which had already drifted apart: the
/// string path never learned to drop the render-world links and shadow
/// cascades. A third copy in the live link would have been a third way for an
/// edit to mean something different depending on where it went.
///
/// `with_resources` adds the plugin-owned global resources a full scene save
/// writes; a caller that only wants entity components passes `false`.
pub fn extract_authored(
    world: &mut World,
    entities: Vec<Entity>,
    with_resources: bool,
) -> renzora_bsn::DynamicScene {
    let type_registry = world.resource::<AppTypeRegistry>().clone();
    let physics = PhysicsFilter::new(world);
    let mut builder = DynamicSceneBuilder::from_world(world)
        .deny_all_resources()
        .deny_render_3d_materials()
        .deny_terrain_material()
        .deny_component::<Camera3d>()
        .deny_component::<Camera>()
        // Bevy UI camera-target plumbing — see `DenyUiCameraTargets`.
        .deny_ui_camera_targets()
        .deny_component::<ViewVisibility>()
        .deny_component::<Children>()
        .deny_component::<bevy::camera::primitives::Aabb>()
        // Runtime mirror of the camera's projection, rebuilt every frame.
        .deny_component::<crate::camera_script::CameraReadState>()
        // The settings mirror a game keeps on every scripted entity so
        // `get_setting` can read it. Runtime state, rebuilt every frame; a
        // scene that saved it would carry one session's settings into the file.
        .deny_component::<renzora_project_api::SettingsReadState>()
        .deny_component::<bevy::render::sync_world::SyncToRenderWorld>()
        .deny_component::<bevy::input::gamepad::Gamepad>()
        .deny_component::<bevy::input::gamepad::GamepadSettings>()
        // Animation runtime state — ephemeral, must rebuild on load.
        .deny_animation_state()
        // Networking: replication bookkeeping is runtime-only.
        .deny_network_components()
        .extract_entities(entities.into_iter());
    if with_resources {
        // Plugin-owned globals. Opt-in, because `deny_all_resources` above
        // cannot express this — it filters by `TypeId`, which a
        // layout-registered type does not have. A full scene save wants them; a
        // subtree snapshot or a prefab does not, and neither calls this.
        builder = builder.extract_raw_resources();
    }
    let mut scene = builder.build();

    // Strip components that can't be serialized or are editor-only.
    let registry = type_registry.read();
    for entity in &mut scene.entities {
        let id = entity.entity;
        let ui_node = entity
            .components
            .iter()
            .any(|c| c.reflect_type_path() == UI_MARKUP_TYPE_PATH);
        entity.components.retain(|component| {
            let type_name = component.reflect_type_path();
            if ui_node && is_built_from_ui_markup(type_name) {
                return false;
            }
            // Legacy: `bevy_mod_outline` was removed (selection highlight is
            // now the bounding-box gizmo only). Kept as a cheap string check so
            // a scene saved before that still loads without unknown-type noise.
            if type_name.starts_with("bevy_mod_outline::") {
                return false;
            }
            // A physics backend's own components, and generated physics
            // data: see `physics_filter`.
            if !physics.keep(id, type_name) {
                return false;
            }
            // Transient render-world links + per-frame computed data that
            // 0.19 made reflectable, so they now leak into saves. `RenderEntity`
            // is a stale render-world id; the `Cascades*` blobs are recomputed
            // shadow matrices each frame (they're what bloated this file to
            // ~85 KB); `InheritedVisibility` is derived from `Visibility`
            // (`ViewVisibility` is already denied above). All are re-added at
            // runtime, so dropping them is lossless.
            if matches!(
                type_name,
                "bevy_render::sync_world::RenderEntity"
                    | "bevy_light::cascade::Cascades"
                    | "bevy_camera::primitives::CascadesFrusta"
                    | "bevy_camera::visibility::CascadesVisibleEntities"
                    | "bevy_camera::visibility::InheritedVisibility"
            ) {
                return false;
            }
            if is_engine_managed(type_name) {
                return false;
            }
            let serializer = bevy::reflect::serde::TypedReflectSerializer::new(
                component.as_partial_reflect(),
                &registry,
            );
            // Try serializing to a throwaway RON value
            ron::ser::to_string(&serializer).is_ok()
        });
    }
    drop(registry);
    stamp_sibling_indices(world, &mut scene);
    scene
}

/// The type path of a scene UI node's markup (`renzora_ui`'s `UiMarkup`),
/// matched by name because the engine does not depend on the UI crate.
const UI_MARKUP_TYPE_PATH: &str = "renzora::ui::UiMarkup";

/// Whether a component on a scene UI node is one its markup builds: layout,
/// colours, text, picking, and the UI crate's own runtime state. A UI node
/// saves its `UiMarkup` and is built from it again on load, so a saved copy of
/// these would only be a stale duplicate, and one that outlived an edit to the
/// markup. Everything else on the node (its name, transform, scripts, the
/// user's own components) is saved as usual.
fn is_built_from_ui_markup(type_path: &str) -> bool {
    ["bevy_ui::", "bevy_ui_render::", "bevy_text::", "bevy_picking::", "renzora_ui::"]
        .iter()
        .any(|p| type_path.starts_with(p))
}

/// Write each child's place among its parent's children into the scene data
/// as a [`SiblingIndex`](renzora_scene_api::SiblingIndex), so a load can put
/// the children back in this order. Into the scene only: the live entities
/// never carry it.
fn stamp_sibling_indices(world: &World, scene: &mut renzora_bsn::DynamicScene) {
    for entity in &mut scene.entities {
        let id = entity.entity;
        let Some(parent) = world.get::<ChildOf>(id).map(|c| c.parent()) else { continue };
        let Some(at) = world.get::<Children>(parent).and_then(|kids| kids.iter().position(|k| k == id)) else {
            continue;
        };
        entity.components.push(Box::new(renzora_scene_api::SiblingIndex(at as u32)));
    }
}

/// Components the engine puts on a camera from settings saved elsewhere:
/// Solari's lighting from the World Environment's `SolariGi`, DLSS from it and
/// from `AntiAliasing`, and the jitter and mip bias TAA and DLSS bring with
/// them. A save leaves them out and a load drops them.
///
/// Saved, they came back on load without the markers saying the engine had
/// added them, so nothing took them away again. A game camera kept Solari with
/// nothing in the scene turning it on, and DLSS Ray Reconstruction with
/// Solari off: the ground rendered black under a lit sky, or a flickering
/// ghost of the scene. Dropping them on load as well heals scenes saved before
/// the save learned this, and games already exported with them.
pub(crate) fn is_engine_managed(type_path: &str) -> bool {
    type_path == "bevy_solari::realtime::SolariLighting"
        || type_path.starts_with("bevy_anti_alias::dlss::Dlss<")
        || type_path == "bevy_render::camera::TemporalJitter"
        || type_path == "bevy_render::camera::MipBias"
}

/// The entities a save of this world would write: named, and not editor
/// chrome, an autoload's, or the generated insides of a model or a nested
/// scene.
///
/// The one answer to "which entities are the scene", shared by [`save_scene`]
/// and by the live link, which uses it to notice an entity that has joined the
/// scene since the last look (a bullet the game spawned, a prop added in the
/// editor during Play) so it can be copied to the other process.
pub fn saveable_entities(world: &mut World) -> Vec<Entity> {
    let mut query = world.query_filtered::<Entity, (
        With<Name>,
        Without<HideInHierarchy>,
        Without<EditorCamera>,
        Without<bevy::input::gamepad::Gamepad>,
        // `Persistent` entities belong to a global/autoload scene, not to this
        // one — they were already in the world before it loaded and outlive it.
        // Saving them would bake a copy into every scene that happened to be
        // open, so the next load spawns two of each: two music players, two
        // HUD roots.
        Without<renzora_scene_api::Persistent>,
    )>();
    let mut entities: Vec<Entity> = query.iter(world).collect();

    // Exclude editor-chrome descendants (see `has_hidden_ancestor`): the shell
    // tags only its root with `HideInHierarchy`, so its named child widgets would
    // otherwise be baked into the scene and overlay the window on reload.
    entities.retain(|&entity| !has_hidden_ancestor(world, entity));

    // Exclude descendants of SceneInstance entities — those come from the
    // referenced source scene file and live there, not here. Only the instance
    // root (with its transform + any host overrides) is saved in the host.
    //
    // And what a model file spawned, which rehydration regenerates (see
    // `is_model_content`).
    entities.retain(|&entity| !is_model_content(world, entity));
    let generated_roots: std::collections::HashSet<Entity> = {
        let mut q = world.query_filtered::<Entity, With<renzora_scene_api::SceneInstance>>();
        q.iter(world).collect()
    };
    if !generated_roots.is_empty() {
        entities.retain(|&entity| {
            let mut cursor = entity;
            while let Some(child_of) = world.get::<ChildOf>(cursor) {
                let parent = child_of.parent();
                if generated_roots.contains(&parent) {
                    return false;
                }
                cursor = parent;
            }
            true
        });
    }
    entities
}

/// Save specific entities to a RON file.
pub fn save_scene(world: &mut World, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let type_registry = world.resource::<AppTypeRegistry>().clone();

    let entities = saveable_entities(world);

    if entities.is_empty() {
        let content = "(entities: {}, resources: {})";
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, content)?;
        console_info("Scene", format!("Saved empty scene to {}", path.display()));
        info!("Saved empty scene to {}", path.display());
        return Ok(());
    }

    assign_scene_entity_ids(world, &entities);
    let scene = extract_authored(world, entities, true);

    let registry = type_registry.read();
    let serialized = BsnSerializer
        .serialize(&scene, &registry)
        .map_err(|e| format!("Scene serialization failed: {e}"))?;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, &serialized)?;
    // Claim the write, so the watcher event it is about to cause is recognised
    // as our own echo rather than as somebody editing the scene behind us. See
    // `renzora_project_api::project_files::SelfWrites` and `renzora_scene::hot_reload`.
    world
        .get_resource_or_insert_with(renzora_project_api::project_files::SelfWrites::default)
        .record(path, serialized.as_bytes());
    console_info(
        "Scene",
        format!(
            "Saved scene to {} ({} entities)",
            path.display(),
            scene.entities.len()
        ),
    );
    info!(
        "Saved scene to {} ({} entities)",
        path.display(),
        scene.entities.len()
    );
    Ok(())
}

/// Serialize scene entities to a RON string (same logic as `save_scene` but returns a string).
pub fn serialize_scene_to_string(world: &mut World) -> Result<String, Box<dyn std::error::Error>> {
    let type_registry = world.resource::<AppTypeRegistry>().clone();

    let mut entities: Vec<Entity> = Vec::new();
    let mut query = world.query_filtered::<Entity, (
        With<Name>,
        Without<HideInHierarchy>,
        Without<EditorCamera>,
        Without<bevy::input::gamepad::Gamepad>,
        // Global/autoload scene content — see the matching filter above.
        Without<renzora_scene_api::Persistent>,
    )>();
    for entity in query.iter(world) {
        entities.push(entity);
    }

    // Exclude editor-chrome descendants (see `has_hidden_ancestor`).
    entities.retain(|&entity| !has_hidden_ancestor(world, entity));

    // Exclude what a model file spawned (see `is_model_content`).
    entities.retain(|&entity| !is_model_content(world, entity));

    if entities.is_empty() {
        return Ok("(entities: {}, resources: {})".to_string());
    }

    let scene = extract_authored(world, entities, true);

    let registry = type_registry.read();
    let serialized = BsnSerializer
        .serialize(&scene, &registry)
        .map_err(|e| format!("Scene serialization failed: {e}"))?;

    Ok(serialized)
}

/// Save the current project's main scene.
pub fn save_current_scene(world: &mut World) {
    let Some(project) = world.get_resource::<CurrentProject>() else {
        warn!("No project open — cannot save scene");
        return;
    };
    // The scene the editor is *showing*, not the one a shipped game boots
    // into. Those are different settings and they routinely disagree.
    //
    // This wrote to `main_scene` unconditionally, which is only correct while
    // the two happen to match. Entering play mode saves first, so with
    // `main_scene` pointing at some other file — a character prefab, say —
    // pressing Play serialized the entire scene being edited over the top of
    // it. Silently, once per press, and to a file the user was not even
    // looking at.
    //
    // `editor_last_scene` is the active *scene tab's* path, kept in step by
    // the tab-switch handler in `renzora_scene`, which is the same source
    // Ctrl+S already uses. Falling back to `main_scene` keeps the old
    // behaviour for a world with no scene tab at all.
    let path = project
        .config
        .editor_last_scene
        .as_deref()
        .map(|scene| project.resolve_path(scene))
        .unwrap_or_else(|| project.main_scene_path());
    if let Err(e) = save_scene(world, &path) {
        error!("Failed to save scene: {}", e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::camera::{MipBias, TemporalJitter};

    /// A lid parented to a crate model is the user's and is saved; the meshes
    /// the crate's own file spawned are not, nor is anything hung on those.
    #[test]
    fn a_save_keeps_what_the_scene_parented_to_a_model() {
        let mut world = World::new();
        let model = |path: &str| MeshInstanceData { model_path: Some(path.into()) };
        let base = world.spawn((Name::new("crate"), SceneEntityId(1), model("models/crate.glb"))).id();
        let lid = world.spawn((Name::new("lid"), SceneEntityId(2), model("models/lid.glb"), ChildOf(base))).id();
        let lamp = world.spawn((Name::new("lamp"), SceneEntityId(3), ChildOf(lid))).id();
        let content = world.spawn((Name::new("SceneRoot"), ChildOf(base))).id();
        world.spawn((Name::new("mesh"), ChildOf(content)));
        world.spawn((Name::new("lid mesh"), ChildOf(lid)));

        let mut saved = saveable_entities(&mut world);
        saved.sort();
        let mut expected = vec![base, lid, lamp];
        expected.sort();
        assert_eq!(saved, expected);
    }

    /// What TAA and DLSS put on a camera is rebuilt from the settings that
    /// asked for it, so a save leaves it out; what the user set stays.
    #[test]
    fn a_save_leaves_out_what_anti_aliasing_puts_on_a_camera() {
        let atr = bevy::ecs::reflect::AppTypeRegistry::default();
        {
            let mut reg = atr.write();
            reg.register::<Name>();
            reg.register::<Transform>();
            reg.register::<TemporalJitter>();
            reg.register::<MipBias>();
        }
        let mut world = World::new();
        world.insert_resource(atr);
        let camera = world
            .spawn((
                Name::new("camera"),
                Transform::from_xyz(1.0, 2.0, 3.0),
                TemporalJitter::default(),
                MipBias(-1.0),
            ))
            .id();

        let scene = extract_authored(&mut world, vec![camera], false);
        let saved: Vec<&str> = scene.entities[0]
            .components
            .iter()
            .map(|c| c.reflect_type_path())
            .collect();
        assert!(saved.iter().any(|p| p.ends_with("::Transform")), "{saved:?}");
        assert!(saved.iter().any(|p| p.ends_with("::Name")), "{saved:?}");
        assert!(!saved.iter().any(|p| p.ends_with("::TemporalJitter")), "{saved:?}");
        assert!(!saved.iter().any(|p| p.ends_with("::MipBias")), "{saved:?}");
    }

    /// A stand-in with the UI crate's type path, which the engine cannot name.
    #[derive(Component, Reflect, Default)]
    #[reflect(Component, Default)]
    #[type_path = "renzora::ui"]
    struct UiMarkup {
        tag: String,
    }

    /// A UI node saves its markup and what the user put on it; the layout it
    /// was built into is rebuilt on load and stays out. The same layout on an
    /// entity without markup is the user's own and is saved.
    #[cfg(feature = "ui")]
    #[test]
    fn a_ui_node_saves_its_markup_and_not_what_was_built_from_it() {
        let atr = bevy::ecs::reflect::AppTypeRegistry::default();
        {
            let mut reg = atr.write();
            reg.register::<Name>();
            reg.register::<Transform>();
            reg.register::<UiMarkup>();
            reg.register::<bevy::ui::ZIndex>();
        }
        let mut world = World::new();
        world.insert_resource(atr);
        let node = world
            .spawn((Name::new("title"), Transform::default(), UiMarkup { tag: "text".into() }, bevy::ui::ZIndex(2)))
            .id();
        let plain = world.spawn((Name::new("plain"), bevy::ui::ZIndex(2))).id();

        let scene = extract_authored(&mut world, vec![node, plain], false);
        let saved = |e: Entity| -> Vec<&str> {
            scene
                .entities
                .iter()
                .find(|s| s.entity == e)
                .unwrap()
                .components
                .iter()
                .map(|c| c.reflect_type_path())
                .collect()
        };
        let n = saved(node);
        assert!(n.contains(&UI_MARKUP_TYPE_PATH), "{n:?}");
        assert!(n.iter().any(|p| p.ends_with("::Transform")), "{n:?}");
        assert!(!n.iter().any(|p| p.ends_with("::ZIndex")), "{n:?}");
        let p = saved(plain);
        assert!(p.iter().any(|p| p.ends_with("::ZIndex")), "{p:?}");
    }
}
