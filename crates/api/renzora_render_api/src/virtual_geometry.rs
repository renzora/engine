//! What a game or a tool may change about how virtual geometry is drawn. The
//! renderer is `renzora_virtual_geometry`; this is here so that a script can
//! reach the settings without it.

use bevy::prelude::*;

/// Global switch, read every frame. Off reverts every converted mesh to
/// ordinary geometry; on converts them back.
#[derive(Resource, Clone, Debug)]
pub struct VirtualGeometrySettings {
    pub enabled: bool,
    /// How far, in pixels, a simplified cluster may deviate from the full
    /// detail surface before a finer one is drawn. One pixel is visually
    /// lossless; raising it trades detail for speed.
    pub lod_error_pixels: f32,
    /// GPU memory, in megabytes, the streamed cluster data may take. From the
    /// project's `[rendering] virtual_geometry_budget_mb`.
    pub budget_mb: u32,
    /// Leave out clusters that something nearer hides
    /// (occlusion culling). It never changes the picture, only the cost.
    pub occlusion: bool,
}

/// The streaming budget when the project does not set one.
pub const DEFAULT_BUDGET_MB: u32 = 512;

impl Default for VirtualGeometrySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            lod_error_pixels: 1.0,
            budget_mb: DEFAULT_BUDGET_MB,
            occlusion: true,
        }
    }
}
