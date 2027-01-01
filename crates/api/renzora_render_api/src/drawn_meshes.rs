//! How many of the scene's meshes are really drawn, for performance overlays.
//!
//! `ViewVisibility` no longer answers that. Meshes are culled on the GPU, so on
//! the CPU it says only that a mesh is not hidden by the scene, and an overlay
//! counting it reported thousands of meshes "in view" that no one could see.

use bevy::prelude::*;

/// What the camera that covers the most of the screen drew, a few times a
/// second while [`DrawnMeshes::wanted`] is set.
///
/// A mesh drawn as virtual geometry counts when at least one of its clusters
/// was drawn: it was in the camera's view and nothing nearer hid all of it. An
/// ordinary mesh counts when it is in the camera's view, hidden or not, since
/// nothing culls those by what is in front of them.
///
/// Inserted by the virtual geometry plugin, so absent from a build without it.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawnMeshes {
    /// Set this to have the rest kept up to date. Counting costs a little on
    /// the GPU and the CPU, so it is off until something asks.
    pub wanted: bool,
    /// Every mesh in the scene.
    pub total: u32,
    /// The ones drawn.
    pub drawn: u32,
    /// Clusters of virtual geometry drawn.
    pub clusters_drawn: u32,
    /// Clusters that were in view but not drawn, because something nearer hides
    /// them.
    pub clusters_hidden: u32,
}
