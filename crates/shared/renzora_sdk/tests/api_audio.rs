//! Every path and example on docs/r1-alpha8/api/audio.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::audio::settings::{
    bus, bus_muted, bus_mut, bus_volume, clamp_volume, default_config, effective, master_volume,
    set_bus_muted, set_bus_volume, set_master_volume, AudioConfig, BusConfig, BUILTIN_BUSES,
    BUS_COLORS, MASTER_COLOR, MAX_BUS_VOLUME,
};
use renzora::audio::{settings, AudioLink, CaptureId, SoundId, VoiceId};
use renzora::audio_backend::{
    AppAudioBackendExt, AudioBackend, Backend, BackendInfo, BusState, Caps, CaptureInfo,
    ClipInfo, DeviceList, EmitterState, ListenerState, PlayRequest, StopRequest, StopTarget,
    UpdateReply, UpdateRequest,
};
use renzora::{AudioConfig as RootAudioConfig, BusConfig as RootBusConfig};

mod volume {
    use renzora_sdk as renzora;
    use renzora::audio::settings;
    use renzora::{CurrentProject, ScriptCtx};

    fn update(ctx: &mut ScriptCtx) {
        let wanted = 0.5;
        let current = ctx
            .get_resource::<CurrentProject>()
            .and_then(|p| settings::bus_volume(&p.config.audio, "Music"));
        // Only write when the value changes: writing marks the project as changed.
        if current != Some(wanted) {
            if let Some(mut project) = ctx.get_resource_mut::<CurrentProject>() {
                settings::set_bus_volume(&mut project.config.audio, "Music", wanted);
            }
        }
    }
}

mod link {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::audio::AudioLink;

    fn pick_output(world: &mut World) {
        let mut link = world.resource_mut::<AudioLink>();
        let outputs = link.list_devices().outputs; // device names, for a dropdown
        if let Some(first) = outputs.first() {
            if let Err(e) = link.set_output_device(Some(first.as_str())) {
                warn!("could not switch output: {e}");
            }
        }
        link.set_output_device(None).ok(); // back to the system default
    }

    fn play_tone(mut link: ResMut<AudioLink>) {
        if !link.supports(renzora::audio_backend::Caps::FEEDS) {
            return;
        }
        let samples: Vec<f32> = (0..960).map(|i| ((i as f32) * 0.05).sin() * 0.2).collect();
        link.push_frames("Sfx", &samples);
    }
}

mod backend {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::audio_backend::*;

    struct SilentMixer;

    impl Backend for SilentMixer {
        fn name(&self) -> &str { "silent" }
        fn init(&mut self) -> Result<BackendInfo, String> {
            Ok(BackendInfo { sample_rate: 48_000, caps: Caps::default(), device: "none".into() })
        }
        fn load_clip(&mut self, clip: u64, extension: &str, bytes: &[u8]) -> Result<ClipInfo, String> {
            Ok(ClipInfo { duration: 0.0, sample_rate: 48_000 })
        }
        fn play(&mut self, request: &PlayRequest) -> Result<(), String> { Ok(()) }
        fn update(&mut self, request: &UpdateRequest) -> UpdateReply { UpdateReply::default() }
    }

    fn build(app: &mut App) {
        app.add_audio_backend(SilentMixer);
    }
}

fn examples(link: &mut AudioLink, mut config: AudioConfig, play: PlayRequest, stop: StopRequest, update: UpdateRequest) {
    let _ = (link.is_active(), link.name(), link.info(), link.wanted_output_device());
    let s: SoundId = link.next_sound();
    let v: VoiceId = link.next_voice();
    let c: CaptureId = link.next_capture();
    let _ = link.load_clip(s, "ogg", &[]);
    let _: Option<SoundId> = link.load_bytes("wav", &[]);
    link.unload_clip(s);
    let _ = link.play(&play);
    link.stop(&stop);
    link.set_paused(v, true);
    let _: Result<UpdateReply, String> = link.update(&update);
    let _ = link.open_capture(c, None);
    let _: Vec<f32> = link.read_capture(c);
    link.close_capture(c);
    let _ = (bus(&config, "Master").map(|b: &BusConfig| b.key.clone()), bus_muted(&config, "Sfx"), master_volume(&config));
    let _ = (set_bus_muted(&mut config, "Sfx", true), clamp_volume(f64::NAN), effective(&config), default_config());
    set_master_volume(&mut config, 0.5);
    let _ = bus_mut(&mut config, "Music");
    let _ = (BUILTIN_BUSES, BUS_COLORS, MASTER_COLOR, MAX_BUS_VOLUME);
    let _ = (Caps::CAPTURE.union(Caps::SPATIAL).contains(Caps::DEVICE_LIST), StopTarget::All, StopTarget::Bus(String::new()), StopTarget::Voice(1));
    let _ = AudioBackend::default();
    let _ = (stop.target, stop.fade, update.listener, update.moved, update.paused);
    let _ = (play.emitter, play.looping, play.bus);
    let _ = (DeviceList::default().inputs, std::mem::size_of::<BusState>(), std::mem::size_of::<EmitterState>(), std::mem::size_of::<ListenerState>(), std::mem::size_of::<CaptureInfo>());
}

#[test]
fn every_documented_path_resolves() {}
