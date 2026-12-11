//! A video playing on a 3D mesh: a TV's screen, a billboard, a plane.
//!
//! A [`VideoPlayer`] on a mesh entity plays on that mesh; one with a `screen`
//! slot name plays on the meshes under it whose material has that name, so a
//! TV model keeps its case and stand. Here because this crate owns what a
//! mesh wears: the screen's material is swapped for one showing the frame and
//! marked [`MaterialOwned`], so the resolver does not put the file's material
//! back over it, and when the video goes the mesh is handed back to its
//! [`MaterialRef`] (or the plain material it had).
//!
//! A mesh may wear one material only: two at once pair one's pipeline with
//! the other's bind group and crash the renderer (see `MaterialOwned`), so
//! every kind this crate puts on a mesh is taken off before the video's goes
//! on.
//!
//! The screen draws unlit by default: the video's own colours, which no
//! camera exposure or lighting changes, as a screen gives off its own light.
//! `lit` shades it like a printed poster instead.

use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use renzora_material_api::{MaterialOwned, MaterialRef, MaterialResolved};
use renzora_video_api::{VideoFrame, VideoPlayer};

use super::GraphMaterial;
use crate::runtime::CodeShaderMaterial;

/// On a mesh showing a video: whose, and the material it wore before, put
/// back if it had no file to be resolved from again.
#[derive(Component)]
pub struct VideoScreen {
    player: Entity,
    material: Handle<StandardMaterial>,
    before: Option<Handle<StandardMaterial>>,
}

pub(crate) struct VideoScreenPlugin;

impl Plugin for VideoScreenPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, show_videos_on_meshes);
    }
}

/// Whether a mesh is the slot called `name`: the stem of the `.material` file
/// it wears (the importer names each file after its glTF material, and binds
/// every imported mesh to one), or the mesh's own name. Not the glTF material
/// name itself: a lean export may leave glTF out.
fn slot_is(name: &str, mesh: Option<&Name>, file: Option<&MaterialRef>) -> bool {
    let name = name.trim();
    mesh.is_some_and(|m| m.as_str().eq_ignore_ascii_case(name))
        || file.is_some_and(|f| {
            std::path::Path::new(&f.0)
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case(name) || s.eq_ignore_ascii_case(&super::sanitize(name)))
        })
}

type MeshSlot<'a> = (
    Option<&'a Name>,
    Option<&'a MaterialRef>,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Has<MaterialOwned>,
    Option<&'a VideoScreen>,
);

#[allow(clippy::too_many_arguments)]
fn show_videos_on_meshes(
    mut commands: Commands,
    players: Query<(Entity, &VideoPlayer, &VideoFrame)>,
    meshes: Query<MeshSlot, With<Mesh3d>>,
    children: Query<&Children>,
    screens: Query<(Entity, &VideoScreen)>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut showing: Local<HashSet<Entity>>,
) {
    let Some(mut materials) = materials else { return };
    showing.clear();
    for (player_entity, player, frame) in &players {
        // The meshes this player plays on.
        let mut targets: Vec<Entity> = Vec::new();
        if player.screen.trim().is_empty() {
            if meshes.contains(player_entity) {
                targets.push(player_entity);
            }
        } else {
            for entity in std::iter::once(player_entity).chain(children.iter_descendants(player_entity)) {
                if let Ok((mesh_name, file, ..)) = meshes.get(entity) {
                    if slot_is(&player.screen, mesh_name, file) {
                        targets.push(entity);
                    }
                }
            }
        }
        for target in targets {
            let Ok((_, _, standard, owned, screen)) = meshes.get(target) else { continue };
            showing.insert(target);
            match screen {
                Some(screen) if screen.player == player_entity => {
                    // Only touched when something changed: a material written
                    // to is prepared again, every frame for a playing video.
                    let stale = materials
                        .get(screen.material.id())
                        .is_none_or(|m| m.base_color_texture.as_ref() != Some(&frame.image) || m.unlit == player.lit);
                    if stale {
                        if let Some(mut m) = materials.get_mut(screen.material.id()) {
                            m.base_color_texture = Some(frame.image.clone());
                            m.unlit = !player.lit;
                        }
                    }
                }
                // Another player's screen, or a mesh some other system owns
                // (a particle effect's): left alone.
                Some(_) => {}
                None if owned => {}
                None => {
                    let material = materials.add(StandardMaterial {
                        base_color: Color::WHITE,
                        base_color_texture: Some(frame.image.clone()),
                        unlit: !player.lit,
                        ..default()
                    });
                    let before = standard.map(|s| s.0.clone());
                    commands
                        .entity(target)
                        .remove::<(MeshMaterial3d<GraphMaterial>, MeshMaterial3d<CodeShaderMaterial>)>()
                        .insert((
                            MeshMaterial3d(material.clone()),
                            MaterialOwned,
                            VideoScreen { player: player_entity, material, before },
                        ));
                }
            }
        }
    }
    // A screen whose video has gone (or that is no longer the slot named)
    // goes back to what it was.
    for (entity, screen) in &screens {
        if showing.contains(&entity) {
            continue;
        }
        let file = meshes.get(entity).ok().and_then(|(_, file, ..)| file);
        let mut ec = commands.entity(entity);
        ec.remove::<(VideoScreen, MaterialOwned, MeshMaterial3d<StandardMaterial>)>();
        match (&screen.before, file) {
            // Resolved again from its file, which is what it wore.
            (_, Some(_)) => {
                ec.remove::<MaterialResolved>();
            }
            (Some(before), None) => {
                ec.insert(MeshMaterial3d(before.clone()));
            }
            (None, None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_is_found_by_its_material_file_or_the_mesh_name() {
        let mesh = Name::new("Screen");
        assert!(slot_is("screen", Some(&mesh), None));
        let file = MaterialRef("models/tv/materials/TV_Screen.material".into());
        assert!(slot_is("tv_screen", None, Some(&file)));
        assert!(slot_is("TV Screen", None, Some(&file)), "a name with a space finds the file the importer wrote");
        assert!(!slot_is("Case", Some(&mesh), Some(&file)));
    }

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>()
            .init_asset::<StandardMaterial>()
            .add_plugins(VideoScreenPlugin);
        app
    }

    fn frame(app: &mut App) -> VideoFrame {
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
        VideoFrame { image, ..default() }
    }

    #[test]
    fn a_plane_wears_the_video_and_gets_its_own_material_back() {
        let mut app = app();
        let before = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        let frame = frame(&mut app);
        let plane = app
            .world_mut()
            .spawn((Mesh3d::default(), MeshMaterial3d(before.clone()), VideoPlayer::new("a.mp4"), frame.clone()))
            .id();
        app.update();
        let worn = app.world().get::<MeshMaterial3d<StandardMaterial>>(plane).unwrap().0.clone();
        assert_ne!(worn, before);
        let material = app.world().resource::<Assets<StandardMaterial>>().get(worn.id()).unwrap();
        assert_eq!(material.base_color_texture.as_ref(), Some(&frame.image));
        assert!(material.unlit, "a screen glows by default");
        assert!(app.world().get::<MaterialOwned>(plane).is_some(), "the resolver leaves it alone");

        app.world_mut().entity_mut(plane).remove::<(VideoPlayer, VideoFrame)>();
        app.update();
        assert_eq!(app.world().get::<MeshMaterial3d<StandardMaterial>>(plane).unwrap().0, before);
        assert!(app.world().get::<MaterialOwned>(plane).is_none());
    }

    #[test]
    fn only_the_named_slot_of_a_model_plays_and_a_file_material_is_resolved_again() {
        let mut app = app();
        let frame = frame(&mut app);
        let tv = app.world_mut().spawn((VideoPlayer { screen: "Screen".into(), ..VideoPlayer::new("a.mp4") }, frame)).id();
        let screen = app
            .world_mut()
            .spawn((
                Mesh3d::default(),
                MaterialRef("models/tv/materials/Screen.material".into()),
                MaterialResolved { source_path: "models/tv/materials/Screen.material".into() },
                ChildOf(tv),
            ))
            .id();
        let case = app
            .world_mut()
            .spawn((Mesh3d::default(), MaterialRef("models/tv/materials/Case.material".into()), ChildOf(tv)))
            .id();
        app.update();
        assert!(app.world().get::<VideoScreen>(screen).is_some());
        assert!(app.world().get::<VideoScreen>(case).is_none(), "the case keeps its material");

        app.world_mut().entity_mut(tv).remove::<VideoPlayer>();
        app.update();
        assert!(app.world().get::<VideoScreen>(screen).is_none());
        assert!(
            app.world().get::<MaterialResolved>(screen).is_none(),
            "resolved again from its file by the resolver"
        );
    }
}
