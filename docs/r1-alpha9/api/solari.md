# Solari API

The Solari layer holds the settings of Solari, the engine's hardware ray-traced lighting: the `SolariGi` component that turns it on and tunes it, its quality, denoiser and resolution choices, DLSS modes and support, and the measurements the editor's Ray Tracing panel shows. Scripts change these to trade quality for speed at runtime; plugins read them to know how the scene is lit. How Solari works, and what it needs from a scene, is on [Solari](/docs/r1-alpha9/rendering/solari).

**Crate:** `renzora_solari_api` · **Plugins and scripts:** at the root of `renzora` (`renzora::SolariGi`, `renzora::DlssMode`, ...), and also under `renzora::gi`

The markers that say whether a camera is ray traced right now (`SolariLit`, `GpuRaytracing`) are in the [Render API](/docs/r1-alpha9/api/render). `renzora::gi` holds both halves, so `renzora::gi::SolariGi` and `renzora::gi::SolariLit` both work.

## Settings

`SolariGi` goes on a scene entity that is not a camera, usually the World Environment, and the engine routes it to the active cameras. While `enabled`, and only on a GPU that can ray trace, the Solari plugin lights those cameras.

| Name | Kind | What it is |
|---|---|---|
| `renzora::SolariGi` | component | Solari's settings. Saved in scenes |
| `renzora::SolariQuality` | enum | Cost against noise: `Low` (no ReSTIR, one bounce; for moving around, not for judging lighting), `Medium` (two bounces, half the samples), `High` (the default, three bounces), `Ultra` (four bounces, double the samples; for stills) |
| `renzora::SolariDenoiser` | enum | What removes the noise: `Auto` (the default: DLSS Ray Reconstruction where it can run, the built-in denoiser everywhere else), `BuiltIn` (always the built-in one), `Off` (the raw image) |
| `renzora::SolariResolution` | enum | How much of the view the built-in denoiser traces lighting at before upsampling: `Native` (every pixel), `Quality` (the default, about 67%), `Balanced` (about 58%), `Performance` (50%). Only lighting detail softens; geometry stays sharp. DLSS ignores it |
| `renzora::DlssMode` | enum | DLSS's render scale: `Auto`, `Dlaa` (native resolution), `Quality` (about 67%), `Balanced` (about 58%), `Performance` (50%), `UltraPerformance` (about 33%) |

`SolariGi` fields:

| Field | What it does |
|---|---|
| `enabled` | Solari on or off |
| `quality` | A `SolariQuality` preset |
| `restir` | `Option<bool>`: force ReSTIR on or off regardless of the preset; `None` follows it |
| `denoiser` | A `SolariDenoiser`. Read it through `denoiser_choice()` and set it with `set_denoiser()` (see below) |
| `dlss_mode` | DLSS's render scale while DLSS is the denoiser. Default `Balanced` |
| `resolution` | The built-in denoiser's `SolariResolution` |
| `suppress_shadow_maps` | Stop rendering shadow maps while Solari lights the scene, since nothing reads them. On by default; your lights are not changed |
| `light_proxies` | Give point and spot lights an invisible glowing sphere in the traced scene, because Solari only samples directional lights and emissive meshes. On by default. A spot light loses its cone |
| `glass_reflections` | Ray trace see-through materials (glass, clear coats) so they reflect the scene. On by default |
| `particle_reflections` | Show particles, liquids, fire and smoke in the reflections of polished surfaces. On by default |
| `trace_swaying` | Trace foliage, flags and other meshes the wind moves, as they stand at rest. On by default |
| `trace_animated` | Trace animated characters, in the pose they were modelled in. Off, they cast no traced shadow and are not reflected. On by default |
| `denoise`, `dlss` | Older settings that `denoiser` replaced, kept so old scenes load. Leave them alone |

Methods: `restir_enabled()` (the override, or the preset's own choice), `denoiser_choice()` (the denoiser asked for, reading an older scene's `denoise` and `dlss` the way they were meant) and `set_denoiser(choice)` (sets `denoiser` and clears the older settings so they no longer override it). Always use these two rather than the `denoiser` field directly.

Each enum offers `ALL` and `LABELS` (the Inspector's order and names), `label()` and `from_label(label)`. `SolariResolution::scale()` gives its fraction of the view; `SolariDenoiser::wants_dlss()` and `wants_built_in()` say what a choice uses.

```rust
use renzora::{ScriptCtx, SolariDenoiser, SolariGi, SolariQuality, SolariResolution};

fn performance_mode(ctx: &mut ScriptCtx) {
    let mut settings = ctx.world().query::<&mut SolariGi>();
    for mut solari in settings.iter_mut(ctx.world()) {
        solari.quality = SolariQuality::Medium;
        solari.resolution = SolariResolution::Performance;
        solari.set_denoiser(SolariDenoiser::Auto);
    }
}
```

## DLSS support

| Name | Kind | What it is |
|---|---|---|
| `renzora::DlssSupport` | resource | What this build and GPU can do with DLSS, written at startup by the Solari plugin: `compiled` (the build includes the DLSS SDK), `ray_reconstruction` and `super_resolution` (the GPU and driver support each on this run). Absent when the Solari plugin is not in the build |

```rust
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
```

See [DLSS](/docs/r1-alpha9/rendering/dlss) for getting a build with DLSS.

## Ray tracing diagnostics

The editor's Ray Tracing panel asks Solari to draw debug views and measure itself through these resources. A shipped game never has them, and measuring costs GPU time, so only ask while you show the results.

| Name | Kind | What it is |
|---|---|---|
| `renzora::SolariDiagnosticsRequest` | resource | What to show and measure: `view` (a `SolariDebugMode`), `split` (where `RawSplit` divides the image, 0 to 1), `stats` (measure every frame), `reference` (accumulate a path-traced reference), `reset_reference` (start it over). `is_active()` says whether it asks anything at all |
| `renzora::SolariDebugMode` | enum | A view drawn in place of the image: `None`, `RawSplit`, `HistoryLength`, `Rejected`, `NoiseEstimate`, `ReservoirConfidence`, `WorldCache`, `NotTraced` (what is missing from the traced scene), `Reference`, `ReferenceError`. `ALL`, `LABELS`, `label()`, `from_label()`, and `legend()` (one line explaining the colours) |
| `renzora::SolariDiagnostics` | resource | The results: `frame` (the latest `SolariFrameStats`, a few frames behind), `coverage`, `gpu_ms` (GPU time per Solari pass, by name), `world_cache_cells`, `dlss_running` |
| `renzora::SolariCoverage` | struct | Which meshes made it into the traced scene: `mirrored`, of those `stripped_copies` and `stand_ins`, and `skipped` (cannot be traced) and `excluded` (held back on purpose) |
| `renzora::SolariFrameStats` | struct | One frame's measurements: the view size, covered pixels, ray counts by kind, denoiser history and rejection figures, ReSTIR confidence, grain before and after denoising, the share not traced, brightness histograms, and the reference's sample count and error. `lighting_rays()` totals the lighting's rays |

```rust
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
```

## For engine crates

Engine crates depend on the layer directly, `renzora_solari_api = { path = "../api/renzora_solari_api" }`, and write `renzora_solari_api::SolariGi` and so on. Most rendering crates only need the markers in `renzora_render_api` and should not link this layer. See [The renzora Namespace](/docs/r1-alpha9/api/namespace).
