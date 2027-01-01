//! Meshes whose vertices move on the GPU, and whether to trace them at all.
//!
//! An acceleration structure is built once from a mesh's own vertices. Skinning
//! and vertex animation happen later, in shaders, so the ray tracer has such a
//! mesh only as it was modelled: a character in its bind pose, a tree on a
//! still day. The drawn mesh moves through that unseen one, and wherever it was
//! inside it every ray was blocked at once, in black patches: half a face, a
//! hole of darkness in a sheet. So the traced copy of such a mesh carries
//! Solari's `RaytracingAtRest`, which lets rays leaving a surface that has moved
//! pass through resting copies near their start (`trace_ray_masked` in
//! `bevy_solari`'s `scene/bindings.wesl`).
//!
//! Its shadows and reflections still do not follow the movement. That is a fair
//! trade for leaves, which stay close to where they rest, and a poorer one for
//! a character, so the two are separate settings on [`SolariGi`], and this
//! module keeps out whichever is switched off.

use bevy::mesh::skinning::SkinnedMesh;
use bevy::prelude::*;
use bevy::solari::realtime::SolariLighting;
use bevy::solari::scene::RaytracingMesh3d;
use renzora_render_api::TracedAtRest;
use renzora_solari_api::SolariGi;

use crate::SolariMeshSkip;

/// On a mesh [`SolariGi`] says not to trace. The systems that put meshes into
/// the ray-traced scene pass over anything carrying it.
#[derive(Component)]
pub(crate) struct LeftOut;

/// What [`moves`] reads off a mesh.
pub(crate) type Moves = (Has<SkinnedMesh>, Has<TracedAtRest>);

/// Whether a mesh is drawn somewhere other than where it is traced.
pub(crate) fn moves((skinned, at_rest): (bool, bool)) -> bool {
    skinned || at_rest
}

type Mover =(Entity, Has<SkinnedMesh>, Has<TracedAtRest>, Has<LeftOut>);
type IsMover = (With<Mesh3d>, Or<(With<SkinnedMesh>, With<TracedAtRest>, With<LeftOut>)>);

/// A mesh traced under a `StandardMaterial` it no longer has.
type Orphaned = (With<Mesh3d>, With<RaytracingMesh3d>, Without<MeshMaterial3d<StandardMaterial>>);

/// Keep [`LeftOut`] on exactly the moving meshes the settings rule out.
///
/// The first enabled [`SolariGi`] speaks for every camera, since they all share
/// one ray-traced scene.
pub(crate) fn leave_out_movers(
    mut commands: Commands,
    active: Query<(), With<SolariLighting>>,
    settings: Query<&SolariGi>,
    movers: Query<Mover, IsMover>,
    orphaned: Query<Entity, Orphaned>,
) {
    if active.is_empty() {
        return;
    }
    let gi = settings.iter().find(|gi| gi.enabled);
    let swaying = gi.is_none_or(|gi| gi.trace_swaying);
    let animated = gi.is_none_or(|gi| gi.trace_animated);
    for (entity, skinned, at_rest, left_out) in &movers {
        let leave = (skinned && !animated) || (at_rest && !swaying);
        if leave && !left_out {
            commands
                .entity(entity)
                .try_insert(LeftOut)
                .try_remove::<(RaytracingMesh3d, SolariMeshSkip)>();
        } else if !leave && left_out {
            commands.entity(entity).try_remove::<LeftOut>();
        }
    }
    // A mesh mirrored before its material was swapped for one the ray tracer
    // cannot read (wind does this a moment after a scene loads) is traced
    // through a twin from then on. Its own entry would be a second copy.
    for entity in &orphaned {
        commands.entity(entity).try_remove::<RaytracingMesh3d>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(gi: SolariGi) -> App {
        let mut app = App::new();
        app.add_systems(Update, leave_out_movers);
        app.world_mut().spawn(SolariLighting::default());
        app.world_mut().spawn(gi);
        app
    }

    fn set(app: &mut App, change: impl Fn(&mut SolariGi)) {
        let world = app.world_mut();
        for mut gi in world.query::<&mut SolariGi>().iter_mut(world) {
            change(&mut gi);
        }
        app.update();
    }

    /// Each switch takes out its own kind, leaves the other and everything
    /// still alone, and lets its kind back in.
    #[test]
    fn each_switch_leaves_out_its_own_kind() {
        let mut app = app(SolariGi::default());
        let mirrored = || RaytracingMesh3d(Handle::<Mesh>::default());
        let standard = || MeshMaterial3d(Handle::<StandardMaterial>::default());
        let still = app.world_mut().spawn((Mesh3d::default(), mirrored(), standard())).id();
        let character = app
            .world_mut()
            .spawn((Mesh3d::default(), mirrored(), standard(), SkinnedMesh::default()))
            .id();
        let leaf = app.world_mut().spawn((Mesh3d::default(), TracedAtRest)).id();
        app.update();
        let out = |app: &App, e: Entity| app.world().get::<LeftOut>(e).is_some();
        assert!(!out(&app, still) && !out(&app, character) && !out(&app, leaf), "both are traced by default");

        set(&mut app, |gi| gi.trace_animated = false);
        assert!(!out(&app, still) && out(&app, character) && !out(&app, leaf));
        assert!(app.world().get::<RaytracingMesh3d>(character).is_none(), "it must leave the traced scene");
        assert!(app.world().get::<RaytracingMesh3d>(still).is_some());

        set(&mut app, |gi| (gi.trace_animated, gi.trace_swaying) = (true, false));
        assert!(!out(&app, still) && !out(&app, character) && out(&app, leaf));

        set(&mut app, |gi| gi.trace_swaying = true);
        assert!(!out(&app, leaf));
    }

    /// Wind swaps a mesh's material after it was mirrored; what was mirrored
    /// must go, or it stays in the scene beside the twin.
    #[test]
    fn a_mesh_that_lost_its_standard_material_is_no_longer_traced_itself() {
        let mut app = app(SolariGi::default());
        let mesh = app
            .world_mut()
            .spawn((Mesh3d::default(), RaytracingMesh3d(Handle::<Mesh>::default()), TracedAtRest))
            .id();
        app.update();
        assert!(app.world().get::<RaytracingMesh3d>(mesh).is_none());
    }
}
