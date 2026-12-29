//! Baked sun shadows: draw the shadows of things that stand still once, and
//! only what moves every frame.
//!
//! # Why
//!
//! Bevy redraws every cascade of the sun's shadow from nothing each frame, so a
//! street with thousands of still pieces pays for all of them, up to four times
//! over, to arrive at the picture it had a frame ago. On the map this was
//! written for, that was 10 ms of a 29 ms frame.
//!
//! # How
//!
//! A cascade is normally fitted to what the camera sees, so it changes whenever
//! the camera turns and nothing in it can be kept. A baked cascade is instead a
//! box around the camera, wide enough for every direction it could turn to plus
//! some room to walk ([`cells`]). While the camera stays in that room the box
//! does not move, and the depth of the still casters in it stays right. That
//! depth is drawn once into a texture of ours, laid down in the live shadow map
//! at the start of each frame, and the casters that do move are drawn over it
//! ([`render`]). When the camera nears the edge the next box is drawn while the
//! current one is still in use, and they swap once it is complete, so there is
//! never a frame without shadows.
//!
//! Bevy's own shadow pass, materials and shaders do all of the drawing, so
//! masked leaves, node-graph materials, virtual geometry and both lighting
//! paths look as they do without this. Nothing is unwrapped, saved to disk or
//! baked by hand: it happens as the game runs.
//!
//! # What stays live
//!
//! - **The nearest cascade.** It is where a fitted cascade's extra sharpness
//!   shows and where swaying leaves are seen to sway. It is still made cheaper:
//!   Bevy hands every GPU-culled mesh in the level to every cascade, and here it
//!   gets only those near it.
//! - **Whatever moved, changed shape or was shown in the last few seconds**, and
//!   anything skinned or morphed. See [`casters`].
//! - **Everything, for a while**, when the sun itself moves or the camera jumps
//!   further than its box: shadows are then Bevy's own until a bake is ready.
//!   A sun in constant motion is therefore never baked, and never wrong.
//!
//! One thing is given up: a mesh whose shader moves it (wind sway) holds still
//! in the baked cascades, since nothing on the CPU says that it moves.

mod casters;
mod cells;
#[cfg(test)]
mod gpu_tests;
mod render;

use bevy::camera::visibility::VisibilitySystems;
use bevy::light::SimulationLightSystems;
use bevy::prelude::*;

use crate::Sun;

pub(crate) fn register(app: &mut App) {
    app.init_resource::<casters::Casters>()
        .init_resource::<cells::ShadowPlan>()
        .init_resource::<cells::FinishedBakes>()
        .add_systems(
            PostUpdate,
            (
                (casters::track_casters, cells::plan_shadows)
                    .chain()
                    .after(TransformSystems::Propagate)
                    .after(VisibilitySystems::CalculateBounds)
                    .after(VisibilitySystems::VisibilityPropagate)
                    .after(SimulationLightSystems::UpdateDirectionalLightCascades)
                    .before(SimulationLightSystems::UpdateLightFrusta)
                    .run_if(any_sun_is_baked),
                cells::forget_shadows.run_if(not(any_sun_is_baked)),
                cells::show_what_is_being_baked
                    .after(SimulationLightSystems::CheckLightVisibility)
                    .before(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible)
                    .run_if(any_sun_is_baked),
            ),
        );
}

/// The render world's half. In `finish`, because it needs the render device.
pub(crate) fn finish(app: &mut App) {
    render::finish(app);
}

fn any_sun_is_baked(suns: Query<(&Sun, &DirectionalLight)>) -> bool {
    suns.iter().any(|(sun, light)| sun.baked_shadows && light.shadow_maps_enabled)
}
