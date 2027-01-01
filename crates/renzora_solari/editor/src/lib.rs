//! Editor-only half of `renzora_solari`: the "Add Component" inspector entry
//! for [`SolariGi`], and the Ray Tracing debug panel (`panel.rs`).
//!
//! `renzora_solari` compiles lean (no `editor` feature). This crate holds the
//! inspector, registered `renzora::add!(SolariEditorPlugin, Editor)` and linked
//! only by the editor bundle. The entry is registered even when GPU ray tracing
//! is unavailable, so the component stays discoverable and serializable; the
//! runtime plugin's systems simply don't run in that case.

mod dlss_install;
mod panel;

use bevy::prelude::*;
use bevy::solari::realtime::SolariLighting;
use renzora_platform_api::dlss_runtime::DlssInstall;
use renzora_editor_api::{bool_field, AppEditorExt, FieldDef, FieldType, FieldValue, InspectorEntry};
use renzora_solari_api::{
    DlssMode, DlssSupport, SolariDenoiser, SolariGi, SolariQuality, SolariResolution,
};

/// Whether DLSS Ray Reconstruction is what actually denoises `gi` on this run,
/// given what this build and GPU support: the same decision `renzora_solari`'s
/// `dlss.rs` makes.
fn dlss_running(world: &World, gi: &SolariGi) -> bool {
    let support = world.get_resource::<DlssSupport>().copied().unwrap_or_default();
    gi.denoiser_choice().wants_dlss() && support.ray_reconstruction
}

/// Why DLSS Ray Reconstruction cannot denoise on this run, or `None` when it
/// can. Worded to match anti-aliasing's DLSS warnings, plus what runs instead.
fn dlss_unavailable(world: &World) -> Option<String> {
    let support = world.get_resource::<DlssSupport>().copied().unwrap_or_default();
    if support.ray_reconstruction {
        None
    } else if !support.compiled {
        Some(
            "This build has no DLSS, so the built-in denoiser is running. Build with the \
             DLSS SDK to use it."
                .to_string(),
        )
    } else if dlss_install::install_offered(world) {
        Some(
            "NVIDIA's DLSS libraries are not installed, so the built-in denoiser is \
             running. Press Install DLSS to download them."
                .to_string(),
        )
    } else {
        Some(
            "DLSS needs an NVIDIA RTX GPU on the Vulkan renderer, so the built-in denoiser \
             is running."
                .to_string(),
        )
    }
}

fn solari_inspector_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "solari_gi",
        display_name: "Solari Ray-Traced GI",
        icon: "lightning",
        category: "lighting",
        has_fn: |world, entity| world.get::<SolariGi>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(SolariGi::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<SolariGi>();
        }),
        is_enabled_fn: Some(|world, entity| {
            world.get::<SolariGi>(entity).map(|s| s.enabled).unwrap_or(false)
        }),
        set_enabled_fn: Some(|world, entity, val| {
            if let Some(mut s) = world.get_mut::<SolariGi>(entity) {
                s.enabled = val;
            }
        }),
        fields: vec![
            // First, because it is the setting that moves frame rate and noise
            // the most. The labels come from the contract enum so the dropdown
            // and the saved value can't drift apart.
            FieldDef {
                name: "Quality",
                field_type: FieldType::Enum {
                    options: &SolariQuality::LABELS,
                },
                get_fn: |world, entity| {
                    world
                        .get::<SolariGi>(entity)
                        .map(|s| FieldValue::Enum(s.quality.label().to_string()))
                },
                set_fn: |world, entity, value| {
                    if let FieldValue::Enum(label) = value {
                        if let (Some(quality), Some(mut s)) = (
                            SolariQuality::from_label(&label),
                            world.get_mut::<SolariGi>(entity),
                        ) {
                            s.quality = quality;
                            // A preset brings its own ReSTIR setting back.
                            s.restir = None;
                        }
                    }
                },
            },
            // ReSTIR reuses light samples across neighbouring pixels and past
            // frames: far less noise for a few more rays. The quality preset
            // picks it (off on Low); this overrides the preset either way.
            FieldDef {
                name: "ReSTIR",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    world
                        .get::<SolariGi>(entity)
                        .map(|s| FieldValue::Bool(s.restir_enabled()))
                },
                set_fn: |world, entity, value| {
                    if let (FieldValue::Bool(on), Some(mut s)) = (value, world.get_mut::<SolariGi>(entity)) {
                        s.restir = Some(on);
                    }
                },
            },
            // Glass, clear coats and lenses traced so they reflect the scene;
            // off, they reflect only the sky, as before Solari traced them.
            FieldDef {
                name: "Glass Reflections",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    world
                        .get::<SolariGi>(entity)
                        .map(|s| FieldValue::Bool(s.glass_reflections))
                },
                set_fn: |world, entity, value| {
                    if let (FieldValue::Bool(on), Some(mut s)) = (value, world.get_mut::<SolariGi>(entity)) {
                        s.glass_reflections = on;
                    }
                },
            },
            // Particles are no part of the traced scene; a pass of the particle
            // system's adds them to polished surfaces, and this is its switch.
            FieldDef {
                name: "Particle Reflections",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    world
                        .get::<SolariGi>(entity)
                        .map(|s| FieldValue::Bool(s.particle_reflections))
                },
                set_fn: |world, entity, value| {
                    if let (FieldValue::Bool(on), Some(mut s)) = (value, world.get_mut::<SolariGi>(entity)) {
                        s.particle_reflections = on;
                    }
                },
            },
            // Foliage and flags are traced standing still: shadows and
            // reflections, though neither follows the wind.
            FieldDef {
                name: "Trace Swaying Meshes",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    world
                        .get::<SolariGi>(entity)
                        .map(|s| FieldValue::Bool(s.trace_swaying))
                },
                set_fn: |world, entity, value| {
                    if let (FieldValue::Bool(on), Some(mut s)) = (value, world.get_mut::<SolariGi>(entity)) {
                        s.trace_swaying = on;
                    }
                },
            },
            // Characters are traced in the pose they were modelled in: off suits
            // a scene where a stiff shadow looks worse than none.
            FieldDef {
                name: "Trace Characters",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    world
                        .get::<SolariGi>(entity)
                        .map(|s| FieldValue::Bool(s.trace_animated))
                },
                set_fn: |world, entity, value| {
                    if let (FieldValue::Bool(on), Some(mut s)) = (value, world.get_mut::<SolariGi>(entity)) {
                        s.trace_animated = on;
                    }
                },
            },
            // One choice of what removes the noise. DLSS Ray Reconstruction is
            // itself a denoiser, so a DLSS toggle beside a denoiser toggle read
            // as two settings where there was one, and the denoiser toggle did
            // nothing while DLSS ran. "Off" shows the raw estimate in any mode.
            //
            // Checked, so the DLSS choice carries the same amber warning the
            // anti-aliasing dropdown puts on DLSS where it cannot run. The
            // choice is kept rather than refused: the same scene opened on an
            // RTX machine with a DLSS build uses DLSS without anyone touching it.
            FieldDef {
                name: "Denoiser",
                field_type: FieldType::CheckedEnum {
                    options: &SolariDenoiser::LABELS,
                    warning: |world, _entity, i| {
                        if SolariDenoiser::ALL.get(i).copied()? != SolariDenoiser::Auto {
                            return None;
                        }
                        dlss_unavailable(world)
                    },
                },
                get_fn: |world, entity| {
                    world
                        .get::<SolariGi>(entity)
                        .map(|s| FieldValue::Enum(s.denoiser_choice().label().to_string()))
                },
                set_fn: |world, entity, value| {
                    if let FieldValue::Enum(label) = value {
                        if let (Some(choice), Some(mut s)) = (
                            SolariDenoiser::from_label(&label),
                            world.get_mut::<SolariGi>(entity),
                        ) {
                            s.set_denoiser(choice);
                        }
                    }
                },
            },
            // Right under the dropdown it unlocks. Offered only where DLSS
            // would run once installed; see `dlss_install`.
            FieldDef {
                name: "Install DLSS",
                field_type: FieldType::Button { icon: "download-simple" },
                get_fn: |world, _e| {
                    let busy = world.get_resource::<DlssInstall>().is_some_and(|s| {
                        matches!(s, DlssInstall::Downloading { .. } | DlssInstall::Installed)
                    });
                    Some(FieldValue::Bool(!busy && dlss_install::install_offered(world)))
                },
                set_fn: |world, _e, v| {
                    if let FieldValue::Bool(true) = v {
                        dlss_install::start_install(world);
                    }
                },
            },
            // How the install is going, and why it stopped if it did.
            FieldDef {
                name: "DLSS",
                field_type: FieldType::ReadOnly,
                get_fn: |world, _e| {
                    let text = match world.get_resource::<DlssInstall>()? {
                        DlssInstall::Idle => return None,
                        DlssInstall::Downloading { done, total } => format!(
                            "Downloading {}% of {} MB",
                            done * 100 / (*total).max(1),
                            total / 1_000_000
                        ),
                        DlssInstall::Installed => "Installed. Restart the editor to use it.".to_string(),
                        DlssInstall::Failed(why) => format!("Install failed: {why}"),
                    };
                    Some(FieldValue::ReadOnly(text))
                },
                set_fn: |_w, _e, _v| {},
            },
            // Support is decided while the GPU starts, so an install only
            // takes effect in a new process.
            FieldDef {
                name: "Restart Editor",
                field_type: FieldType::Button { icon: "arrow-clockwise" },
                get_fn: |world, _e| {
                    let installed = matches!(world.get_resource::<DlssInstall>(), Some(DlssInstall::Installed));
                    Some(FieldValue::Bool(installed))
                },
                set_fn: |_w, _e, v| {
                    // The web has no process to restart and never installs.
                    #[cfg(not(target_arch = "wasm32"))]
                    if let FieldValue::Bool(true) = v {
                        renzora_shell_api::restart_process();
                    }
                    #[cfg(target_arch = "wasm32")]
                    let _ = v;
                },
            },
            // Only while DLSS is the denoiser actually running: anywhere else
            // the frame renders at full size and the setting does nothing.
            FieldDef {
                name: "DLSS Mode",
                field_type: FieldType::Enum {
                    options: &DlssMode::LABELS,
                },
                get_fn: |world, entity| {
                    let gi = world.get::<SolariGi>(entity)?;
                    dlss_running(world, gi)
                        .then(|| FieldValue::Enum(gi.dlss_mode.label().to_string()))
                },
                set_fn: |world, entity, value| {
                    if let FieldValue::Enum(label) = value {
                        if let (Some(mode), Some(mut s)) =
                            (DlssMode::from_label(&label), world.get_mut::<SolariGi>(entity))
                        {
                            s.dlss_mode = mode;
                        }
                    }
                },
            },
            // The built-in denoiser's counterpart of DLSS Mode: how many pixels
            // the lighting is traced at, the rest upsampled. Shown only while
            // the built-in denoiser is the one running, since under DLSS or
            // with the raw image every pixel is traced whatever this says.
            FieldDef {
                name: "Resolution",
                field_type: FieldType::Enum {
                    options: &SolariResolution::LABELS,
                },
                get_fn: |world, entity| {
                    let gi = world.get::<SolariGi>(entity)?;
                    let built_in = gi.denoiser_choice() != SolariDenoiser::Off && !dlss_running(world, gi);
                    built_in.then(|| FieldValue::Enum(gi.resolution.label().to_string()))
                },
                set_fn: |world, entity, value| {
                    if let FieldValue::Enum(label) = value {
                        if let (Some(resolution), Some(mut s)) =
                            (SolariResolution::from_label(&label), world.get_mut::<SolariGi>(entity))
                        {
                            s.resolution = resolution;
                        }
                    }
                },
            },
            // Solari traces visibility instead of sampling shadow maps, and its
            // camera carries `SkipDeferredLighting`, which removes the only
            // pass that would read one. Every cascade and point-light cubemap is
            // therefore rendered and discarded. Suppression is applied to the
            // EXTRACTED lights in the render world, so toggling this never
            // writes to the user's light components (see `suppress_shadow_maps`
            // in renzora_solari); it is exposed here because keeping raster
            // shadows is a legitimate thing to want while comparing backends.
            //
            // These two are for comparing Solari with the raster path rather
            // than everyday tuning, so they fold away under Advanced.
            FieldDef::group("Advanced", vec![
            bool_field!("Suppress Shadow Maps", SolariGi, suppress_shadow_maps),
            // Solari samples only directional lights and emissive meshes, and
            // its camera's `SkipDeferredLighting` removes the clustered-light
            // pass that would otherwise apply point/spot lights, so without
            // this they contribute nothing whatsoever. Exposed because the
            // stand-in spheres are an approximation (a spot loses its cone), and
            // because seeing Solari's raw behaviour is sometimes the point.
            bool_field!("Point/Spot Light Proxies", SolariGi, light_proxies),
            ]),
            // Solari's realtime component (`SolariLighting`) exposes exactly one
            // runtime knob: `reset`, which clears the temporal history. Surface
            // it as a button, handy after a camera cut or when ghosting/dark
            // trails appear while the estimate re-converges. It pokes every
            // active Solari camera; `clear_solari_reset` flips the flag back off
            // after the frame is extracted (see renzora_solari).
            FieldDef {
                name: "Reset Temporal History",
                field_type: FieldType::Button { icon: "arrow-counter-clockwise" },
                get_fn: |_w, _e| None,
                set_fn: |world, _e, v| {
                    if let FieldValue::Bool(true) = v {
                        let mut q = world.query::<&mut SolariLighting>();
                        for mut s in q.iter_mut(world) {
                            s.reset = true;
                        }
                    }
                },
            },
        ],
    }
}

/// Editor-scope companion to `renzora_solari::SolariPlugin`.
#[derive(Default)]
pub struct SolariEditorPlugin;

impl Plugin for SolariEditorPlugin {
    fn build(&self, app: &mut App) {
        use renzora_shell_api::RenzoraShellExt;
        use renzora_ui::panel::RegisterPanelContent;

        info!("[editor] SolariEditorPlugin");
        app.register_inspector(solari_inspector_entry());
        app.init_resource::<DlssInstall>()
            .add_systems(
                Update,
                dlss_install::sync_install_state
                    .run_if(resource_exists::<dlss_install::InstallTask>),
            );

        // The Ray Tracing panel (panel.rs).
        app.init_resource::<renzora_solari_api::SolariDiagnosticsRequest>()
            .init_resource::<panel::PanelVisible>()
            .init_resource::<panel::RayHistory>()
            .register_shell_panel(panel::PANEL, "Ray Tracing", "lightning", "Debug");
        app.register_panel_content(panel::PANEL, true, panel::build)
            .systems(
                Update,
                (
                    panel::mark_visible,
                    panel::reset_reference_pressed,
                    panel::record_ray_history,
                ),
            )
            // Always: it is what turns measuring off once the panel is hidden.
            .always(Last, panel::follow_visibility);
    }
}
