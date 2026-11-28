//! The engine's audio **API**. There is no audio in it.
//!
//! This crate owns the bus graph, the components scenes serialize, the command
//! queue, the timeline and the emitter bookkeeping. What makes sound is a
//! separate crate implementing [`renzora_audio_api::audio_backend::Backend`]:
//! `renzora_audio_backend`, which is linked in beside this one under the same
//! `audio` feature, so a build either has both or neither.
//!
//! That split is why nothing here links a device, a decoder or any DSP.
//! [`link`] is the one module that knows a backend exists at all, and it
//! answers harmlessly when none is registered. That is not merely defensive:
//! the backend is reached through a trait rather than by name, so an installed
//! plugin can supply one, and a build with the `audio` feature off has this API
//! and no mixer behind it.
//!
//! On wasm the same API is linked against a WebAudio backend instead, because
//! cpal cannot capture in a browser. Neither backend knows the other exists.

// `fx_bridge` and `link` compile on every platform — they are data types and a
// function pointer, with no audio in them. Other UI crates depend on these
// regardless of platform, so they stay outside the cfg gate.
pub mod fx_bridge;

/// A PCM decoder for waveform drawing. Behind the `decode` feature — see the
/// module doc for why the runtime deliberately does not have one.
#[cfg(feature = "decode")]
pub mod decode;

/// The engine side of the audio boundary lives in the contract crate now
/// (`renzora_audio_api::audio`), re-exported here so `renzora_audio::AudioLink` keeps
/// resolving.
///
/// It moved because playing a sound is something any plugin should be able to
/// do, and a native plugin reaches only `bevy`, `renzora` and `renzora_ember`.
/// The move cost nothing: `link.rs` had zero references to the rest of this
/// crate — it was already a self-contained boundary — and the request
/// vocabulary it speaks went with it.
///
/// What stayed here is everything that is a *policy* rather than a boundary:
/// the mixer, emitters, the timeline and its scheduler, autoplay, and decoding.
pub use renzora_audio_api::audio::{self as link, AudioLink, CaptureId, SoundId, VoiceId};

/// The request vocabulary, re-exported.
///
/// A caller of this API should not have to name the contract crate to ask for a
/// sound. Which crate the types happen to be declared in is an implementation
/// detail of where the boundary sits.
pub use renzora_audio_api::audio_backend::{
    BackendInfo, Caps, EmitterState, ListenerState, PlayRequest, StopRequest, StopTarget,
};

cfg_if::cfg_if! {
    if #[cfg(not(target_arch = "wasm32"))] {
        pub mod autoplay;
        pub mod commands;
        pub mod components;
        pub mod mixer;
        mod preload;
        pub mod preview;
        pub mod runtime;
        pub mod script_actions;
        pub mod systems;
        pub mod timeline;
        pub mod timeline_scheduler;

        pub use commands::{AudioCommand, AudioCommandQueue};
        pub use components::{AudioPlayer, RolloffType};
        pub use mixer::{
            rename_custom_bus, Bus, ChannelStrip, MixerState, BUILTIN_BUSES, BUS_COLORS,
        };
        pub use preview::AudioPreviewState;
        pub use runtime::{ActiveVoices, SoundCache};
        pub use systems::{AudioListener, AudioSet, MusicVoice};
        pub use timeline::{
            ClipId, TimelineClip, TimelineState, TimelineTrack, TrackId, Transport, TransportState,
        };
        pub use timeline_scheduler::ActiveClips;
    }
}

use bevy::prelude::*;

pub use fx_bridge::{
    BusInsertsSummary, FxSlotSummary, MixerFxCommand, MixerFxOp, PluginCatalog, PluginCatalogEntry,
};

/// Device names the loaded backend reports.
///
/// Mirrored into a resource rather than queried on demand because the mixer
/// panel's device menus are built inside a panel-content closure that has no
/// `World` to call the backend from — and enumerating devices is a system call
/// per open, which a menu should not pay for while it is being drawn.
#[derive(Resource, Default, Clone)]
pub struct AudioDevices {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

/// The engine's audio API.
#[derive(Default)]
pub struct AudioPlugin;

impl Plugin for AudioPlugin {
    fn build(&self, _app: &mut App) {
        // Registered on every platform so panels can read them safely whether or
        // not a backend is present.
        _app.init_resource::<BusInsertsSummary>()
            .init_resource::<PluginCatalog>()
            .init_resource::<AudioLink>()
            .init_resource::<AudioDevices>()
            .add_message::<MixerFxCommand>();

        #[cfg(not(target_arch = "wasm32"))]
        {
            use self::{
                commands::AudioCommandQueue, mixer, preview::AudioPreviewState, runtime, systems,
                systems::AudioSet, timeline::TimelineState, timeline_scheduler,
            };

            // Reflection registration is what makes a component serializable:
            // `save_scene` walks `AppTypeRegistry` and silently skips anything
            // absent from it. Both of these were missing, so neither an emitter
            // nor a listener survived a save — `RolloffType` too, because a
            // nested type has to be registered for the field around it to
            // round-trip.
            _app.register_type::<components::AudioPlayer>()
                .register_type::<components::RolloffType>()
                .register_type::<systems::AudioListener>();

            _app.init_resource::<runtime::SoundCache>()
                .init_resource::<runtime::ActiveVoices>()
                .init_resource::<timeline_scheduler::ActiveClips>()
                .init_resource::<systems::MusicVoice>()
                .insert_resource(AudioPreviewState::default())
                .insert_resource(mixer::MixerState::default())
                .insert_resource(AudioCommandQueue::default())
                .insert_resource(script_actions::AudioPlayerRuntime::default())
                .insert_resource(TimelineState::default())
                .configure_sets(
                    Update,
                    (AudioSet::Commands, AudioSet::Sync, AudioSet::Cleanup).chain(),
                )
                // Adopting the backend runs before anything that would talk to
                // it, so a plugin that loaded this frame is usable this frame.
                .add_systems(
                    Update,
                    runtime::adopt_backend.before(AudioSet::Commands),
                )
                // After adoption, so the first frame of a shipped runtime — where
                // the scene is already spawned and the backend arrives the same
                // frame — sees an active link rather than waiting for the next one.
                .add_systems(
                    Update,
                    autoplay::audio_player_autoplay
                        .after(runtime::adopt_backend)
                        .before(AudioSet::Commands),
                )
                .add_systems(
                    Update,
                    systems::process_audio_commands.in_set(AudioSet::Commands),
                )
                .add_systems(Update, systems::sync_spatial_audio.in_set(AudioSet::Sync))
                // After the command pass, so a restart it queues is picked up on
                // the next frame rather than racing this one's playback.
                .add_systems(
                    Update,
                    systems::apply_audio_player_edits.in_set(AudioSet::Sync),
                )
                // Reconcile the board with the settings store before pushing it
                // at the backend, so a volume a script or settings menu set this
                // frame (the command pass above runs first) is heard this frame;
                // persist after, so the editor writes what was just agreed.
                .add_systems(
                    Update,
                    (
                        mixer::sync_mixer_with_settings,
                        runtime::sync_mixer_to_backend,
                        mixer::persist_audio_settings,
                    )
                        .chain()
                        .in_set(AudioSet::Sync),
                )
                // The per-frame conversation last: it collects the meters and the
                // finished voices, which every system above may have added to.
                .add_systems(Update, runtime::audio_update.in_set(AudioSet::Cleanup))
                // After the update that drops finished voices, so the marker
                // clears on the same frame a sound ends rather than a frame late.
                .add_systems(
                    Update,
                    runtime::mark_emitting_entities.after(runtime::audio_update),
                )
                .add_systems(Update, systems::preview_audio_system)
                .add_systems(
                    Update,
                    systems::drop_despawned_voices.in_set(AudioSet::Cleanup),
                )
                .add_systems(Update, sync_audio_devices)
                .add_systems(Update, timeline_scheduler::tick_transport)
                .add_systems(
                    Update,
                    timeline_scheduler::drive_clip_playback
                        .after(timeline_scheduler::tick_transport),
                )
                .add_systems(Update, timeline_scheduler::cache_clip_durations);

            // Consume audio ScriptActions (play_sound/play_music/etc.) emitted by
            // scripts, forwarding them to the command queue.
            _app.add_observer(crate::script_actions::handle_audio_script_actions);

            // Declare the mixer functions to every language backend. Declared
            // here, by the crate that owns the mixer, rather than written into
            // an interpreter, so a second language gets them for nothing.
            _app.world_mut()
                .get_resource_or_insert_with(
                    renzora_scripting_api::script_extension::ScriptExtensions::default,
                )
                .register(script_actions::AudioScriptExtension);

            // Load groups decode sounds up front instead of on first play.
            crate::preload::register(_app);
        }
    }
}

/// Refresh the device list when a backend appears.
///
/// Not per-frame: enumerating devices is a system call, and the list only
/// changes when hardware does. The mixer's menus re-enumerate on open for the
/// mic-plugged-in-after-launch case; this is the baseline they start from.
#[cfg(not(target_arch = "wasm32"))]
fn sync_audio_devices(
    mut link: ResMut<AudioLink>,
    mut devices: ResMut<AudioDevices>,
    mut known: Local<bool>,
) {
    if !link.is_active() {
        *known = false;
        return;
    }
    if *known {
        return;
    }
    *known = true;
    let list = link.list_devices();
    devices.inputs = list.inputs;
    devices.outputs = list.outputs;
}

/// Enumerate input devices. Empty when no backend is loaded, or when the one
/// that is cannot enumerate — a browser cannot before permission is granted.
pub fn list_input_devices(devices: &AudioDevices) -> Vec<String> {
    devices.inputs.clone()
}

/// Enumerate output devices. See [`list_input_devices`].
pub fn list_output_devices(devices: &AudioDevices) -> Vec<String> {
    devices.outputs.clone()
}
