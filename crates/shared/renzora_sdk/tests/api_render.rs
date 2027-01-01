//! Every path and example on docs/r1-alpha9/api/render.md, compiled. A failure here means the page needs the same change.
//!
//! Default features only. Left out, because they need a renzora_sdk feature
//! that is off by default: `renzora::postprocess` (postprocess),
//! `renzora::grid::{InfiniteGrid, InfiniteGridSettings}` (grid), and
//! `renzora::{TracedStandIn, SolariShadedTransparent}` (render_3d), with the
//! page's ground grid and custom render pass examples.
#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;
use renzora::bevy;

// GPU and lighting markers, ray tracer contracts.
use renzora::{GpuIsIntegrated, GpuRaytracing, ReflectsParticles, SolariLit, SsilLit, TracedAtRest, TracedGeometry, TracedGeometryWanted, TracedStandInsWanted};
// Auto exposure, post effects, viewport environment.
use renzora::{is_effect_file, is_effect_source, AutoExposureSettings, PostEffect, PostEffectValue, PostEffects};
use renzora::EnvironmentSuppressed;
// Blockout grid.
use renzora::{build_grid_image, build_grid_normal_image, GridTexture, GRID_CELLS};
// The modules, and the other routes the page names.
use renzora::auto_exposure::AutoExposureSettings as _;
use renzora::blockout_grid::GridTexture as _;
use renzora::core::blockout_grid::GRID_CELLS as _;
use renzora::core::environment_suppressed::EnvironmentSuppressed as _;
use renzora::environment_suppressed::EnvironmentSuppressed as _;
use renzora::gi::{GpuRaytracing as _, SolariGi as _, SolariLit as _};
use renzora::post_effects::PostEffects as _;
use renzora::RenderPhase;
use renzora::{bytemuck, indexmap};

mod markers {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::{GpuRaytracing, SolariLit};

    fn ray_traced_cameras(gpu: Option<Res<GpuRaytracing>>, cameras: Query<Entity, (With<Camera>, With<SolariLit>)>) {
        if gpu.is_some_and(|g| g.enabled) {
            info!("{} cameras are ray traced", cameras.iter().count());
        }
    }
}

mod drawn_meshes {
    use super::{bevy, renzora};
    use renzora::{DrawnMeshes, ScriptCtx};

    fn show_meshes(ctx: &mut ScriptCtx) {
        if let Some(mut meshes) = ctx.world().get_resource_mut::<DrawnMeshes>() {
            meshes.wanted = true;
            renzora::console_log::console_info("Meshes", format!("{} of {} drawn", meshes.drawn, meshes.total));
        }
    }
}

mod virtual_geometry {
    use super::{bevy, renzora};
    use renzora::{ScriptCtx, VirtualGeometrySettings, DEFAULT_BUDGET_MB};

    fn coarser_models(ctx: &mut ScriptCtx) {
        if let Some(mut settings) = ctx.world().get_resource_mut::<VirtualGeometrySettings>() {
            settings.lod_error_pixels = 2.0;
        }
    }
}

mod exposure {
    use super::{bevy, renzora};
    use renzora::{AutoExposureSettings, ScriptCtx};

    fn darker_nights(ctx: &mut ScriptCtx) {
        let mut cameras = ctx.world().query::<&mut AutoExposureSettings>();
        for mut exposure in cameras.iter_mut(ctx.world()) {
            exposure.keep_dark_strength = 0.8;
        }
    }
}

mod post {
    use super::{bevy, renzora};
    use renzora::{PostEffects, ScriptCtx};

    fn add_crt(ctx: &mut ScriptCtx) {
        if let Some(mut post) = ctx.get_mut::<PostEffects>() {
            post.push("shaders/crt.wesl");
            if let Some(crt) = post.effects.last_mut() {
                crt.set_value("curvature", 0.25);
            }
        }
    }
}

mod blockout {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::GridTexture;

    fn blockout_material(grid: Option<Res<GridTexture>>, mut materials: ResMut<Assets<StandardMaterial>>) -> Option<Handle<StandardMaterial>> {
        let grid = grid?;
        Some(materials.add(StandardMaterial {
            base_color: Color::srgb(0.9, 0.5, 0.2),
            base_color_texture: Some(grid.color.clone()),
            normal_map_texture: Some(grid.normal.clone()),
            ..default()
        }))
    }
}

mod gpu_crates {
    use super::{bevy, renzora};
    use renzora::bytemuck;

    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    #[bytemuck(crate = "renzora::bytemuck")]
    #[repr(C)]
    struct GlowUniform {
        strength: f32,
        radius: f32,
    }
}

// Names the page mentions in prose.
fn mentioned(post: PostEffect, env: EnvironmentSuppressed, integrated: GpuIsIntegrated, geometry: TracedGeometry) {
    let _ = (post.value("x"), PostEffect::new("a.wesl"), env.active, env.clear, integrated.yes, geometry.0);
    let _ = (build_grid_image(), build_grid_normal_image(), is_effect_source(""), is_effect_file(std::path::Path::new("a.wesl")));
    let _ = [RenderPhase::Gi, RenderPhase::HdrPost, RenderPhase::LdrPost, RenderPhase::Overlay];
    let _ = AutoExposureSettings::default().keep_dark_pivot_ev;
}

#[test]
fn every_documented_path_resolves() {}
