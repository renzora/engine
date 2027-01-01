//! Every path and example on docs/r1-alpha9/api/solari.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;
use renzora::bevy;

// Settings.
use renzora::{DlssMode, SolariDenoiser, SolariGi, SolariQuality, SolariResolution};
// DLSS support.
use renzora::DlssSupport;
// Diagnostics.
use renzora::{SolariCoverage, SolariDebugMode, SolariDiagnostics, SolariDiagnosticsRequest, SolariFrameStats};
// The same through `renzora::gi`, with the render half beside it.
use renzora::gi::{SolariGi as _, SolariLit as _};

mod settings {
    use super::{bevy, renzora};
    use renzora::{ScriptCtx, SolariDenoiser, SolariGi, SolariQuality, SolariResolution};

    fn performance_mode(ctx: &mut ScriptCtx) {
        let mut settings = ctx.world().query::<&mut SolariGi>();
        for mut solari in settings.iter_mut(ctx.world()) {
            solari.quality = SolariQuality::Medium;
            solari.resolution = SolariResolution::Performance;
            solari.set_denoiser(SolariDenoiser::Auto);
        }
    }
}

mod dlss {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::{DlssSupport, SolariGi};

    fn which_denoiser(world: &World, solari: &SolariGi) -> &'static str {
        let dlss = world.get_resource::<DlssSupport>().is_some_and(|d| d.ray_reconstruction);
        let choice = solari.denoiser_choice();
        if choice.wants_dlss() && dlss {
            "DLSS Ray Reconstruction"
        } else if choice.wants_built_in() {
            "built-in"
        } else {
            "none"
        }
    }
}

mod diagnostics {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::{SolariDebugMode, SolariDiagnostics, SolariDiagnosticsRequest};

    fn show_noise(world: &mut World) {
        world.insert_resource(SolariDiagnosticsRequest {
            view: SolariDebugMode::NoiseEstimate,
            stats: true,
            ..default()
        });
        if let Some(stats) = world.get_resource::<SolariDiagnostics>().and_then(|d| d.frame.clone()) {
            info!("{} lighting rays last frame", stats.lighting_rays());
        }
    }
}

// Names the page mentions in prose.
fn mentioned(solari: SolariGi, request: SolariDiagnosticsRequest, support: DlssSupport, coverage: SolariCoverage) {
    let _ = (solari.restir_enabled(), solari.restir, solari.dlss_mode, solari.suppress_shadow_maps, solari.light_proxies, solari.glass_reflections, solari.particle_reflections, solari.trace_swaying, solari.trace_animated, solari.denoise, solari.dlss);
    let _ = (SolariQuality::ALL, SolariQuality::LABELS, SolariQuality::High.label(), SolariQuality::from_label("Low"));
    let _ = (SolariResolution::Quality.scale(), SolariResolution::ALL, DlssMode::ALL, DlssMode::from_label("DLAA"));
    let _ = (SolariDenoiser::LABELS, SolariDenoiser::Off.label(), SolariDebugMode::WorldCache.legend(), request.is_active());
    let _ = (support.compiled, support.super_resolution, coverage.stripped_copies, coverage.stand_ins);
}

#[test]
fn every_documented_path_resolves() {}
