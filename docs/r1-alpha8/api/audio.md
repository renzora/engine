# Audio API

This layer is the code side of the engine's audio: the game's mixer settings (bus volumes and mutes a settings menu changes), `AudioLink` for talking to the mixer directly, and the contract a mixer backend implements. Scripts mostly use the settings helpers; plugins that generate or capture sound use `AudioLink`; platform ports implement the backend. For placing sounds in a scene, see [Audio](/docs/r1-alpha8/world/audio).

**Crate:** `renzora_audio_api` · **Plugins and scripts:** `renzora::audio` (settings and the mixer link) and `renzora::audio_backend` (implementing a mixer)

`renzora::audio` is always present; the old `audio` feature on `renzora` is kept only so manifests that name it still resolve.

## Volume and mute settings

`renzora::audio::settings` reads and changes the game's mix. The mix lives in the project settings, `CurrentProject.config.audio`, which is the one place a bus volume is decided: the editor's mixer panel, script functions and your own settings menu all write it, and the running game applies whatever is there.

These helpers exist because a project with no `[audio]` section has an empty bus list, which means "the default board". Searching that list for `"Master"` would find nothing; every setter here writes the default board out first, so setting a volume works on any project.

| Name | Kind | What it is |
|---|---|---|
| `renzora::audio::settings::bus_volume` | fn | `bus_volume(&AudioConfig, key) -> Option<f64>`: a bus's linear volume, `None` for an unknown bus |
| `renzora::audio::settings::bus_muted` | fn | `Option<bool>`: whether a bus is muted |
| `renzora::audio::settings::master_volume` | fn | `f64`: the Master bus's volume (there is no other master volume) |
| `renzora::audio::settings::set_bus_volume` | fn | `set_bus_volume(&mut AudioConfig, key, volume) -> bool`: sets a volume, clamped to `0..=1.5`. Returns `false` and changes nothing when no bus has that key |
| `renzora::audio::settings::set_bus_muted` | fn | `set_bus_muted(&mut AudioConfig, key, muted) -> bool`: mutes or unmutes a bus |
| `renzora::audio::settings::set_master_volume` | fn | Sets the Master bus's volume |
| `renzora::audio::settings::clamp_volume` | fn | A volume clamped to the fader's range. A NaN becomes `0.0` (silence) rather than reaching the mixer |
| `renzora::audio::settings::bus` | fn | `bus(&AudioConfig, key) -> Option<&BusConfig>`: one bus by key |
| `renzora::audio::settings::bus_mut` | fn | The same for writing. Writes out the default board first if the section is empty |
| `renzora::audio::settings::default_config` | fn | The board a project with no `[audio]` section has: Master, Sfx, Music and Ambient at volume 1, centred |
| `renzora::audio::settings::effective` | fn | What a config means: itself, or the default board when it is empty |
| `renzora::audio::settings::BUILTIN_BUSES` | const | `["Master", "Sfx", "Music", "Ambient"]`. These are routing keys sounds play through, so a custom bus can never take one of these names |
| `renzora::audio::settings::MAX_BUS_VOLUME` | const `f64` | `1.5`, the top of the mixer's fader (about +3.5 dB). A larger value is clamped to this |
| `renzora::audio::settings::BUS_COLORS` | const | The 12 RGB swatches the mixer offers, which new custom buses cycle through |
| `renzora::audio::settings::MASTER_COLOR` | const | The Master bus's tint |
| `renzora::audio::settings::AudioConfig` | struct | The project's bus board: `buses: Vec<BusConfig>`, in mixer order. Empty means the default board. Also at `renzora::AudioConfig` |
| `renzora::audio::settings::BusConfig` | struct | One bus: `key` (the permanent routing key that sounds and scripts name), `name` (the display name, free to change), `volume` (linear, 1.0 is normal), `panning` (-1 left to 1 right), `muted`, `soloed`, `color`, `output` (the bus this one feeds; `None` feeds Master), `reverb_send`, `delay_send` (0 to 1). Also at `renzora::BusConfig` |

Rules worth knowing:

- Bus keys match ignoring case, so `"music"` finds `Music`.
- **Compare before you write.** Borrowing `CurrentProject` mutably marks the whole project as changed, so read the value with `bus_volume` first and only take the mutable borrow when it differs.
- In an exported game a change lasts until the game quits. To remember a player's choice, keep it in your own save data and set it again at startup. See [Saving](/docs/r1-alpha8/gameplay/saving).

```rust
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
```

## The mixer link

`AudioLink` is the resource that holds the mixer backend. Every method answers sensibly when there is no backend (a build with audio stripped, or a platform with no mixer yet): calls are dropped and reads come back empty, so code using it never needs to check first. A backend that panics is disabled for the rest of the session instead of taking the frame down.

| Name | Kind | What it is |
|---|---|---|
| `renzora::audio::AudioLink` | resource | The adopted mixer, or nothing. See its methods below |
| `renzora::audio::SoundId` | struct | `SoundId(u64)`: a handle to a sound the mixer has decoded |
| `renzora::audio::VoiceId` | struct | `VoiceId(u64)`: a handle to a playing voice |
| `renzora::audio::CaptureId` | struct | `CaptureId(u64)`: a handle to an open capture (microphone) stream |
| `renzora::audio::settings` | module | The settings helpers above, also reachable from here |

`AudioLink` methods, grouped:

- **State:** `is_active()` (a backend is loaded and working), `name()`, `info()` (the `BackendInfo` it reported), `supports(caps)`. Check `supports` before using an optional feature: a browser build cannot capture, for example.
- **Output device:** `list_devices()` returns a `DeviceList` of input and output names. `set_output_device(Some(name))` plays through a named output, `None` goes back to the system default; sounds playing at that moment stop, loaded clips stay. A request made before the device has opened is remembered and applied when it opens. `wanted_output_device()` returns what was asked for. The choice is not saved with the project, because a device name only means something on one computer.
- **Clips:** `next_sound()` allocates a handle, `load_clip(sound, extension, bytes)` decodes a whole file you read yourself (the mixer never opens paths), `load_bytes(extension, bytes) -> Option<SoundId>` decodes bytes that did not come from an asset path (a downloaded preview, say), `unload_clip(sound)` drops a clip (voices already playing it finish).
- **Voices:** `next_voice()` allocates a handle, `play(&PlayRequest)`, `stop(&StopRequest)`, `set_paused(voice, paused)`, and `update(&UpdateRequest) -> UpdateReply` for batched per-frame changes. Change several voices in one `update` rather than many single calls.
- **Feeding and capturing sound:** `push_frames(bus, samples)` mixes interleaved samples into a bus (needs `Caps::FEEDS`). `next_capture()`, `open_capture(capture, device)` (needs `Caps::CAPTURE`; returns `Ok(None)` without it), `read_capture(capture)` (interleaved stereo since the last call), `close_capture(capture)`.
- **Engine use:** `adopt`, `adopt_opened`, `detach`, `release`, `init`, `shutdown`, `set_buses`. The engine's audio plugin calls these to install and run the mixer; game code does not.

```rust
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
```

## Implementing a mixer backend

`renzora::audio_backend` is the contract a mixer implements, for a platform with its own audio system. The engine ships one backend, linked into the binary. The engine reads files itself and hands the backend bytes, and allocates every handle itself, so a backend never opens a path. See [Audio Backends](/docs/r1-alpha8/extending/audio-backends) for a full walkthrough.

| Name | Kind | What it is |
|---|---|---|
| `renzora::audio_backend::Backend` | trait | A mixer the engine can drive. Required: `name()`, `init() -> Result<BackendInfo, String>`, `load_clip(clip, extension, bytes) -> Result<ClipInfo, String>` (the extension is only a hint; the bytes are authoritative), `play(&PlayRequest)`, `update(&UpdateRequest) -> UpdateReply`. Optional, with do-nothing defaults: `shutdown`, `set_buses`, `unload_clip`, `stop`, `open_capture`, `close_capture`, `read_capture`, `push_frames`, `list_devices`, `set_output_device`. `Send` but not `Sync` |
| `renzora::audio_backend::AppAudioBackendExt` | trait on `App` | `app.add_audio_backend(backend)`. The first registration wins; a second is refused with an error |
| `renzora::audio_backend::AudioBackend` | resource | The registered mixer, `AudioBackend(Option<Mutex<Box<dyn Backend>>>)`, waiting to be adopted by `AudioLink`. There is only ever one |
| `renzora::audio_backend::Caps` | struct | Capability flags: `CAPTURE` (microphone input), `SPATIAL` (positional audio is applied; without it every voice plays 2D), `FEEDS` (`push_frames` is honoured), `DEVICE_LIST` (devices can be listed; can become true later, after a browser grants permission). `contains`, `union`. The engine relies on these: it never asks for a feature that was not claimed |
| `renzora::audio_backend::BackendInfo` | struct | What `init` returns: `sample_rate`, `caps`, `device` (the output device opened) |
| `renzora::audio_backend::BusState` | struct | One bus as sent to the mixer: `key`, `gain`, `pan`, `muted`, `soloed`, `output`, `reverb_send`, `delay_send`. The whole board is sent on every change; an output that would make a loop feeds Master instead |
| `renzora::audio_backend::PlayRequest` | struct | Start a voice: `voice`, `clip`, `bus`, `gain`, `pan`, `pitch`, `looping` (a loop region in seconds), `fade_in`, `start`, `emitter`, `reverb_send`, `delay_send` |
| `renzora::audio_backend::StopRequest` | struct | `target` and `fade` (seconds; zero still ramps over a short block to avoid a click) |
| `renzora::audio_backend::StopTarget` | enum | `Voice(id)`, `Bus(key)`, `All` |
| `renzora::audio_backend::UpdateRequest` | struct | One frame of changes: `listener`, and lists of `(voice, value)` pairs in `moved`, `gains`, `pitches`, `buses` (a voice moves bus without restarting), `pans`, `emitters`, `paused` |
| `renzora::audio_backend::UpdateReply` | struct | `peaks` (per bus, in the order sent to `set_buses`) and `finished` (voices that ended since the last update) |
| `renzora::audio_backend::EmitterState` | struct | A positioned voice: `position`, `min_distance`, `max_distance`, `rolloff` (`0` logarithmic, `1` linear) |
| `renzora::audio_backend::ListenerState` | struct | The ears: `position`, `right` (unit vector out of the right ear) |
| `renzora::audio_backend::ClipInfo` | struct | What `load_clip` returns: `duration`, `sample_rate` |
| `renzora::audio_backend::CaptureInfo` | struct | What `open_capture` returns: `sample_rate` (the capture device's own rate) and `device` |
| `renzora::audio_backend::DeviceList` | struct | `inputs` and `outputs`, as device names |

```rust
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
```

## For engine crates

Engine crates depend on the layer directly, `renzora_audio_api = { path = "../api/renzora_audio_api" }`, and write `renzora_audio_api::audio::AudioLink`, `renzora_audio_api::settings::set_bus_volume`, `renzora_audio_api::audio_backend::Backend` and so on.
