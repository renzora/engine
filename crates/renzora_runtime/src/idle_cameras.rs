//! Release the render-world side of cameras that have been inactive a while.
//!
//! When a camera goes inactive, Bevy's `extract_cameras` takes `ExtractedCamera`
//! and the rest of its extracted parts off the camera's render entity, but
//! leaves everything the prepare systems put there: `ViewTarget` (two
//! full-size colour textures), the depth texture, the prepass and G-buffer
//! textures, bloom's mips, TAA history and every other per-view texture, ours
//! included. Those systems only visit cameras that still have
//! `ExtractedCamera`, so nothing ever takes them off again. Every preview and
//! capture camera that rendered once (a material preview, a thumbnail, the
//! launcher's backdrop) kept a whole frame's worth of textures for the rest of
//! the session: nine sets on the Bistro with two cameras actually rendering.
//!
//! The fix is not in Bevy's source (it is not ours to edit), so it is made
//! from the main world: a camera inactive for [`IDLE_SECS`] loses
//! `SyncToRenderWorld`, and Bevy despawns its render entity with everything
//! on it. When the camera is made active again the marker goes back on, in
//! `Last` of that same frame, so extraction gives it a fresh render entity
//! before it renders; its per-view history starts over, as it would for a
//! new camera.
//!
//! `RenderEntity` has to come off with the marker. Bevy's sync despawns the
//! render entity but leaves the main entity's `RenderEntity` pointing at it,
//! and putting the marker back while that is still there panics ("already
//! synchronized").

use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::sync_world::{RenderEntity, SyncToRenderWorld};

/// How long a camera stays inactive before its render side is released. Long
/// enough that a camera switched off for a frame or two (a capture between
/// shots, a viewport layout change) keeps its textures.
const IDLE_SECS: f64 = 2.0;

/// On a camera whose render side [`release_idle_cameras`] released, so only
/// those get the marker back.
#[derive(Component)]
struct RenderSideReleased;

pub(crate) fn register(app: &mut App) {
    app.add_systems(Last, release_idle_cameras);
}

fn release_idle_cameras(
    mut commands: Commands,
    time: Res<Time<Real>>,
    cameras: Query<(Entity, &Camera, Has<RenderEntity>, Has<RenderSideReleased>)>,
    mut idle_since: Local<HashMap<Entity, f64>>,
) {
    let now = time.elapsed_secs_f64();
    for (entity, camera, synced, released) in &cameras {
        if camera.is_active {
            idle_since.remove(&entity);
            if released {
                commands
                    .entity(entity)
                    .remove::<RenderSideReleased>()
                    .insert(SyncToRenderWorld::default());
            }
            continue;
        }
        if released || !synced {
            continue;
        }
        let since = *idle_since.entry(entity).or_insert(now);
        if now - since >= IDLE_SECS {
            idle_since.remove(&entity);
            commands
                .entity(entity)
                .remove::<(SyncToRenderWorld, RenderEntity)>()
                .insert(RenderSideReleased);
        }
    }
    if !idle_since.is_empty() {
        idle_since.retain(|entity, _| cameras.contains(*entity));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The marker and the render entity go together, and come back when the
    /// camera does: anything else either leaks the textures or panics in
    /// Bevy's sync.
    #[test]
    fn an_idle_camera_lets_go_and_comes_back() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_systems(Update, release_idle_cameras);
        let camera = app
            .world_mut()
            .spawn((
                Camera { is_active: false, ..default() },
                SyncToRenderWorld::default(),
                RenderEntity::from(Entity::PLACEHOLDER),
            ))
            .id();
        app.update();
        assert!(app.world().get::<RenderEntity>(camera).is_some(), "released before it was idle");

        std::thread::sleep(std::time::Duration::from_secs_f64(IDLE_SECS + 0.1));
        app.update();
        let e = app.world().entity(camera);
        assert!(!e.contains::<SyncToRenderWorld>() && !e.contains::<RenderEntity>());
        assert!(e.contains::<RenderSideReleased>());

        app.world_mut().get_mut::<Camera>(camera).unwrap().is_active = true;
        app.update();
        let e = app.world().entity(camera);
        assert!(e.contains::<SyncToRenderWorld>() && !e.contains::<RenderSideReleased>());
    }
}
