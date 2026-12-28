//! Export overlay for packaging Renzora projects into distributable builds.
//!
//! Provides a modal overlay with export settings (platform, packaging mode,
//! window config, icon, etc.) and handles packing assets into `.rpak` archives
//! using pre-built runtime templates.

#[cfg(not(target_arch = "wasm32"))]
mod apk_signer;
#[cfg(not(target_arch = "wasm32"))]
mod build;
/// Wrapping a finished export into an `.AppImage` or a `.app`.
///
/// Gated like every other module here. The crate docs in `bundle.rs` explain why
/// it carries no `#[cfg(target_os = ...)]` — the platform it wraps for is the one
/// the user picked, not the host — and that reasoning is untouched: this gate is
/// about the host having no export UI at all. It reaches for `Platform`, `icon`,
/// `build`, `templates` and `renzora_net`, all of which are wasm-gated, so
/// leaving it open meant the crate could not compile for the web at all.
#[cfg(not(target_arch = "wasm32"))]
mod bundle;
#[cfg(not(target_arch = "wasm32"))]
mod capabilities;
/// Play's "on a connected device": build, install and run the open project on an
/// Android phone.
#[cfg(not(target_arch = "wasm32"))]
mod device_play;
#[cfg(not(target_arch = "wasm32"))]
mod docker;
#[cfg(not(target_arch = "wasm32"))]
mod download;
/// The newest glibc a built Linux file needs, for the lean export's warning and
/// the AppImage launcher's check.
#[cfg(not(target_arch = "wasm32"))]
mod glibc;
#[cfg(not(target_arch = "wasm32"))]
mod icon;
#[cfg(not(target_arch = "wasm32"))]
mod dialog;
#[cfg(not(target_arch = "wasm32"))]
mod overlay;
#[cfg(not(target_arch = "wasm32"))]
mod presets;
#[cfg(not(target_arch = "wasm32"))]
mod sign_macos;
/// Running an export in the companion process.
#[cfg(not(target_arch = "wasm32"))]
pub mod remote;
#[cfg(not(target_arch = "wasm32"))]
mod console;
#[cfg(not(target_arch = "wasm32"))]
mod templates;
#[cfg(not(target_arch = "wasm32"))]
mod toolchain;
#[cfg(not(target_arch = "wasm32"))]
mod upx;
/// The web lane's post-build chain (bindgen / `wasm-opt` / host page). Named for
/// the platform it targets, not the one it runs on — like every other module
/// here it is desktop-only, because exporting is a desktop operation.
#[cfg(not(target_arch = "wasm32"))]
mod wasm;

#[cfg(not(target_arch = "wasm32"))]
pub use overlay::ExportOverlayState;
#[cfg(not(target_arch = "wasm32"))]
pub use presets::ExportPreset;
#[cfg(not(target_arch = "wasm32"))]
pub use templates::{ExportTemplate, Platform, TemplateManager};

use bevy::prelude::*;

#[derive(Default)]
pub struct ExportPlugin;

impl Plugin for ExportPlugin {
    fn build(&self, _app: &mut App) {
        info!("[editor] ExportPlugin");
        #[cfg(not(target_arch = "wasm32"))]
        {
            _app.init_resource::<ExportOverlayState>()
                .init_resource::<TemplateManager>()
                .init_resource::<renzora_viewport_api::ViewportHold>()
                .add_systems(
                    Update,
                    (
                        export_open_on_request
                            .run_if(resource_exists::<renzora_project_api::ExportRequested>),
                        // The hold follows `visible` alone, so it only needs a
                        // look when the overlay state changes.
                        overlay::hold_viewport_while_open
                            .run_if(resource_changed::<ExportOverlayState>),
                    ),
                );
            dialog::register(_app);
            device_play::register(_app);
        }
    }
}

/// Backend-agnostic orchestration: open the export modal when the editor menu
/// fires [`ExportRequested`]. The modal in [`dialog`] renders the UI and
/// polls the worker while visible.
#[cfg(not(target_arch = "wasm32"))]
fn export_open_on_request(
    mut requested: Option<ResMut<ExportOverlayState>>,
    marker: Option<Res<renzora_project_api::ExportRequested>>,
    mut commands: Commands,
) {
    if marker.is_some() {
        if let Some(state) = requested.as_mut() {
            state.visible = true;
        }
        commands.remove_resource::<renzora_project_api::ExportRequested>();
    }
}
