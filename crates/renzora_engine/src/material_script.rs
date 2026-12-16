//! `set_material_color { r, g, b, a }`: recolour an entity's material from a
//! script.
//!
//! The action was in the scripting vocabulary (`ScriptCommand::SetMaterialColor`
//! turns into it) with nothing answering it, so a colour pulse or a fade ran
//! without error and the object never changed.
//!
//! # Why the entity gets a material of its own first
//!
//! Materials are shared. Every blockout shape of one colour uses the same one
//! (`blockout::BlockoutMaterials`, so they batch), and every mesh given a
//! `.material` file uses that file's. Editing the shared asset would recolour
//! all of them, so the first time a script recolours an entity it gets a copy,
//! remembered in [`OwnMaterial`], and from then on that copy is edited in place.
//!
//! In place matters as much as the copy. A hue cycle sends a new colour every
//! frame; going through `MeshColor` would ask `BlockoutMaterials` for a shared
//! material per colour, and that cache keeps every one it has made, so the
//! script would leak a material a frame for as long as it ran.
//!
//! Channels are sRGB 0..1, like every other colour a script passes.
//!
//! # Targets
//!
//! The script's own entity, another one named by `entity_id` (as the Lua
//! binding sends it) or by name (`ScriptAction::on`). If the target has no
//! material of its own, as the root of an imported model never does, every mesh
//! below it is recoloured instead.
//!
//! `MeshColor` is left as it was: it is the colour the shape was authored
//! with, which is what a saved scene should keep, and a script's colour is a
//! play-time state.

use bevy::prelude::*;
use renzora_scripting_api::{ScriptAction, ScriptActionValue};

/// Marks an entity whose material was copied for it by [`handle_set_material_color`].
///
/// Holding the copy's id rather than a bare marker means a later swap (the
/// inspector assigning a new material, a `.material` file resolving) is
/// noticed: the handle no longer points at the copy, so the next recolour makes
/// a fresh copy of whatever is there now instead of editing a shared asset.
#[derive(Component, Debug, Clone)]
pub struct OwnMaterial {
    id: AssetId<StandardMaterial>,
    /// The alpha mode the material had before any recolour, to go back to
    /// once the colour is opaque again. Setting `Opaque` instead would throw
    /// away a material authored as `Mask` the first time a fade finished.
    original_alpha: AlphaMode,
}

/// Observer: `set_material_color { r, g, b, a }`.
#[allow(clippy::type_complexity)]
pub fn handle_set_material_color(
    trigger: On<ScriptAction>,
    mut commands: Commands,
    mut materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut meshes: Query<(&mut MeshMaterial3d<StandardMaterial>, Option<&OwnMaterial>)>,
    children: Query<&Children>,
    names: Query<(Entity, &Name)>,
) {
    let action = trigger.event();
    if action.name != "set_material_color" {
        return;
    }
    let Some(materials) = materials.as_deref_mut() else { return };
    let channel = |key: &str, default: f32| match action.args.get(key) {
        Some(ScriptActionValue::Float(v)) => *v,
        Some(ScriptActionValue::Int(v)) => *v as f32,
        _ => default,
    };
    // sRGB, as a script's colours are everywhere else (`on_draw`, lights): a
    // channel of 0.5 is the mid grey an author expects, not a pale one.
    let color = Color::srgba(channel("r", 1.0), channel("g", 1.0), channel("b", 1.0), channel("a", 1.0).clamp(0.0, 1.0));

    let Some(target) = target(action, &names) else { return };
    let targets: Vec<Entity> = if meshes.contains(target) {
        vec![target]
    } else {
        children.iter_descendants(target).filter(|e| meshes.contains(*e)).collect()
    };

    for entity in targets {
        let Ok((mut handle, own)) = meshes.get_mut(entity) else { continue };
        let original_alpha = match own {
            Some(own) if own.id == handle.0.id() => own.original_alpha,
            _ => {
                // Not ours yet: copy whatever material is there, so the edit
                // below touches nothing else that shares it.
                let Some(shared) = materials.get(&handle.0) else { continue };
                let copy = shared.clone();
                let original_alpha = copy.alpha_mode;
                handle.0 = materials.add(copy);
                commands.entity(entity).try_insert(OwnMaterial { id: handle.0.id(), original_alpha });
                original_alpha
            }
        };
        let Some(mut material) = materials.get_mut(&handle.0) else { continue };
        material.base_color = color;
        // Alpha below 1 needs blending to show, or a fade looks exactly like
        // the opaque colour; back at 1 the material gets its own mode again.
        material.alpha_mode = if color.alpha() < 1.0 { AlphaMode::Blend } else { original_alpha };
    }
}

/// The entity an action is aimed at: `entity_id`, then a target name or id,
/// then the script's own entity.
fn target(action: &ScriptAction, names: &Query<(Entity, &Name)>) -> Option<Entity> {
    if let Some(ScriptActionValue::Int(id)) = action.args.get("entity_id") {
        return Some(Entity::from_bits(*id as u64));
    }
    match &action.target_entity {
        Some(target) => names
            .iter()
            .find(|(_, name)| name.as_str() == target)
            .map(|(entity, _)| entity)
            .or_else(|| target.parse::<u64>().ok().map(Entity::from_bits)),
        None => Some(action.entity),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<StandardMaterial>()
            .add_observer(handle_set_material_color);
        app
    }

    fn recolour(app: &mut App, entity: Entity, rgba: [f32; 4]) {
        let mut args = HashMap::new();
        for (key, value) in ["r", "g", "b", "a"].into_iter().zip(rgba) {
            args.insert(key.to_string(), ScriptActionValue::Float(value));
        }
        app.world_mut().trigger(ScriptAction { name: "set_material_color".into(), entity, target_entity: None, args });
        app.world_mut().flush();
    }

    fn color_of(app: &App, entity: Entity) -> (LinearRgba, AlphaMode) {
        let handle = &app.world().get::<MeshMaterial3d<StandardMaterial>>(entity).unwrap().0;
        let material = app.world().resource::<Assets<StandardMaterial>>().get(handle).unwrap();
        (material.base_color.to_linear(), material.alpha_mode)
    }

    /// Two shapes sharing a material: recolouring one leaves the other alone.
    #[test]
    fn a_shared_material_is_copied_not_edited() {
        let mut app = app();
        let shared = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let a = app.world_mut().spawn(MeshMaterial3d(shared.clone())).id();
        let b = app.world_mut().spawn(MeshMaterial3d(shared.clone())).id();

        recolour(&mut app, a, [1.0, 0.0, 0.0, 1.0]);

        assert_eq!(color_of(&app, a).0, Color::srgb(1.0, 0.0, 0.0).to_linear());
        assert_eq!(color_of(&app, b).0, StandardMaterial::default().base_color.to_linear());
    }

    /// A colour sent every frame edits one copy, rather than making a material
    /// a frame.
    #[test]
    fn recolouring_every_frame_makes_one_copy() {
        let mut app = app();
        let shared = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let a = app.world_mut().spawn(MeshMaterial3d(shared)).id();
        for i in 0..50 {
            recolour(&mut app, a, [i as f32 / 50.0, 0.5, 0.5, 1.0]);
        }
        assert_eq!(app.world().resource::<Assets<StandardMaterial>>().len(), 2);
    }

    /// Fading blends, and coming back to opaque restores the authored mode.
    #[test]
    fn alpha_blends_then_restores_the_original_mode() {
        let mut app = app();
        let mask = StandardMaterial { alpha_mode: AlphaMode::Mask(0.5), ..default() };
        let handle = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(mask);
        let a = app.world_mut().spawn(MeshMaterial3d(handle)).id();

        recolour(&mut app, a, [1.0, 1.0, 1.0, 0.3]);
        assert_eq!(color_of(&app, a).1, AlphaMode::Blend);
        recolour(&mut app, a, [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(color_of(&app, a).1, AlphaMode::Mask(0.5));
    }

    /// A model root has no material; the meshes below it are recoloured.
    #[test]
    fn a_model_root_recolours_its_meshes() {
        let mut app = app();
        let handle = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let root = app.world_mut().spawn_empty().id();
        let mesh = app.world_mut().spawn((MeshMaterial3d(handle), ChildOf(root))).id();

        recolour(&mut app, root, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(color_of(&app, mesh).0, Color::srgb(0.0, 1.0, 0.0).to_linear());
    }
}
