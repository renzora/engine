//! Hands frustum culling of ordinary meshes to the GPU.
//!
//! Bevy culls every mesh on the CPU each frame by default: once against each
//! camera and once more against every cascade of the sun's shadow. That work
//! scales with the number of meshes, not with how many of them change, so a
//! level of 26,000 static pieces spent about 3 ms of worker-thread time a frame
//! on it with nothing moving. A mesh carrying `NoCpuCulling` skips all of it:
//! the render world keeps it in a table updated only when it changes, and the
//! GPU culls it against the camera and every shadow view instead.
//!
//! Its `ViewVisibility` then simply follows `InheritedVisibility` (Bevy's
//! `check_visibility_gpu_culling`), so picking, mesh ray casts and anything
//! else that asks "is it shown" still get a sensible answer: shown unless
//! hidden.
//!
//! # What keeps CPU culling
//!
//! - **Meshes whose visibility class lacks `Mesh3d`.** Virtual geometry and
//!   Solari's see-through glass take a mesh out of Bevy's mesh passes by
//!   editing that class. The GPU-culled path never looks at the class, so a
//!   tagged one would be drawn by Bevy as well as by its own renderer.
//!   Virtual geometry also reads `ViewVisibility` to skip what no camera sees.
//! - **Skinned meshes.** The CPU culls them with bounds that follow the pose;
//!   the GPU would use the bind pose's, and could cull a raised arm.
//!
//! Where the GPU cannot cull (WebGL2), a tagged mesh is simply drawn without
//! culling, which is still correct.

use bevy::camera::visibility::{NoCpuCulling, VisibilityClass};
use bevy::mesh::skinning::SkinnedMesh;
use bevy::prelude::*;
use core::any::TypeId;

/// Tags each mesh that the GPU can cull, and untags one that stops qualifying.
///
/// Looks only at meshes that were just added, became skinned or had their
/// visibility class edited, so a level that is not changing costs nothing.
#[allow(clippy::type_complexity)]
pub(crate) fn hand_culling_to_gpu(
    mut commands: Commands,
    meshes: Query<
        (Entity, &VisibilityClass, Has<SkinnedMesh>, Has<NoCpuCulling>),
        (With<Mesh3d>, Or<(Added<Mesh3d>, Changed<VisibilityClass>, Added<SkinnedMesh>)>),
    >,
) {
    let mesh_class = TypeId::of::<Mesh3d>();
    for (entity, class, skinned, tagged) in &meshes {
        let wanted = !skinned && class.contains(&mesh_class);
        if wanted && !tagged {
            commands.entity(entity).try_insert(NoCpuCulling);
        } else if !wanted && tagged {
            commands.entity(entity).try_remove::<NoCpuCulling>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_systems(Update, hand_culling_to_gpu);
        app
    }

    /// The class Bevy's visibility plugin gives a mesh; a bare test app has no
    /// such plugin, so it is built by hand.
    fn mesh_class() -> VisibilityClass {
        let mut class = VisibilityClass::default();
        class.push(TypeId::of::<Mesh3d>());
        class
    }

    #[test]
    fn an_ordinary_mesh_is_culled_on_the_gpu() {
        let mut app = app();
        let mesh = app.world_mut().spawn((Mesh3d::default(), mesh_class())).id();
        app.update();
        assert!(app.world().entity(mesh).contains::<NoCpuCulling>());
    }

    #[test]
    fn a_skinned_mesh_keeps_cpu_culling() {
        let mut app = app();
        let mesh = app
            .world_mut()
            .spawn((Mesh3d::default(), SkinnedMesh::default(), mesh_class()))
            .id();
        app.update();
        assert!(!app.world().entity(mesh).contains::<NoCpuCulling>());
    }

    /// Virtual geometry swaps the class after the mesh exists; the tag must go
    /// with it, or Bevy would draw the proxy too.
    #[test]
    fn a_mesh_taken_out_of_mesh_passes_loses_the_tag() {
        struct Elsewhere;
        let mut app = app();
        let mesh = app.world_mut().spawn((Mesh3d::default(), mesh_class())).id();
        app.update();
        assert!(app.world().entity(mesh).contains::<NoCpuCulling>());
        app.world_mut().get_mut::<VisibilityClass>(mesh).unwrap()[0] = TypeId::of::<Elsewhere>();
        app.update();
        assert!(!app.world().entity(mesh).contains::<NoCpuCulling>());
    }
}
