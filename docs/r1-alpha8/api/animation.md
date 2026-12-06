# Animation API

This layer is the shared vocabulary of animation: the `.anim` clip format with its bone, blend shape and property tracks, requests to an entity's animator (play, crossfade, set a state-machine parameter), multi-sheet sprites for 2D animation, and how skeletons are drawn. Rust scripts use it to drive animators and read clips; plugins and tools use it to build, edit and save clips. For working with animation in the editor, see [Animating](/docs/r1-alpha8/animation/animating), [The Animator](/docs/r1-alpha8/animation/animator) and [Sprite Animation](/docs/r1-alpha8/animation/sprite-animation).

**Crate:** `renzora_animation_api` · **Plugins and scripts:** at the root of `renzora` (`renzora::AnimClip`, `renzora::AnimationCommand`, ...), except `renzora::bone_style`, which stays a module

Every name on this page is also reachable under `renzora::core` (`renzora::core::AnimClip`, `renzora::core::bone_style`), the path older code used.

## Driving an animator

Requests to an entity's skeletal animator (its `AnimatorComponent`). Push a command onto the queue and the animation system carries it out that frame, so a plugin or script can drive an animator without linking the animation crate.

| Name | Kind | What it is |
|---|---|---|
| `renzora::AnimationCommandQueue` | resource | Commands collected this frame. Field `commands`; `push(command)` adds one |
| `renzora::AnimationCommand` | enum | One request, each naming its `entity`: `Play { name, looping, speed }`, `Stop`, `Pause`, `Resume`, `SetSpeed { speed }`, `Seek { time }` (absolute seconds), `Crossfade { name, duration, looping }`, `SetParam { name, value: f32 }` and `SetBoolParam { name, value: bool }` (state-machine parameters), `Trigger { name }` (fire a trigger parameter), `SetLayerWeight { layer_name, weight }`, `PlayOnLayer { layer_name, name }` (crossfades from what the layer played), `StopLayer { layer_name }` (fades the layer out, leaving the layers below) |

```rust
use renzora::bevy::prelude::*;
use renzora::{AnimationCommand, AnimationCommandQueue};

fn start_running(world: &mut World, character: Entity) {
    let mut queue = world.get_resource_or_insert_with(AnimationCommandQueue::default);
    queue.push(AnimationCommand::Crossfade {
        entity: character,
        name: "run".into(),
        duration: 0.25,
        looping: true,
    });
    queue.push(AnimationCommand::SetParam { entity: character, name: "speed".into(), value: 4.0 });
}
```

## Clips

An `.anim` file is an `AnimClip` written as RON. A clip can hold bone tracks (a skeleton), blend shape tracks (a face), property tracks (any reflected component field) and named markers.

| Name | Kind | What it is |
|---|---|---|
| `renzora::AnimClip` | struct | One clip. Fields `name`, `duration` (seconds), `tracks` (bone tracks), `property_tracks`, `markers`, `morph_tracks`. Implements `Default`, so build one with `..Default::default()` and keep compiling when the format gains a field |
| `renzora::AnimMarker` | struct | A named event on the timeline: `time`, `name`. When playback crosses one, scripts' `on_animation_event` hook fires with the name |
| `renzora::write_anim_file` | fn | `write_anim_file(&AnimClip, &Path) -> Result<(), String>`: writes a clip as a `.anim` file, creating folders as needed |
| `renzora::SkeletonRestPose` | struct | The rest pose of the skeleton a set of clips was keyed on, saved as a `.skel` file beside them. Needed to play a clip on a rig whose bones rest differently. Fields `bones` and `clips` (the `.anim` file names extracted from the same model) |
| `renzora::RestBone` | struct | One bone of a rest pose: `name` (as the clips spell it, such as `mixamorig:Hips`), `parent`, and its local `translation`, `rotation` (quaternion `xyzw`), `scale` |
| `renzora::write_skeleton_file` | fn | `write_skeleton_file(&SkeletonRestPose, &Path) -> Result<(), String>`: writes a `.skel` file |

```rust
use renzora::{write_anim_file, AnimClip, AnimMarker, BoneTrack};

fn save_wave(path: &std::path::Path) -> Result<(), String> {
    let mut arm = BoneTrack::new("mixamorig:RightArm");
    arm.rotations = vec![(0.0, [0.0, 0.0, 0.0, 1.0]), (0.5, [0.0, 0.0, 0.38, 0.92])];
    let clip = AnimClip {
        name: "wave".into(),
        duration: 1.0,
        tracks: vec![arm],
        markers: vec![AnimMarker { time: 0.5, name: "wave_peak".into() }],
        ..Default::default()
    };
    write_anim_file(&clip, path)
}
```

## Bone and blend shape tracks

Channels on a bone track are numbered **0 translation, 1 rotation, 2 scale**. Every key has a `KeyCurve` beside it, index for index with the keys; a key without one plays linearly, as older files always did. Methods that add, remove or reorder keys keep the two lists in step, so prefer them over editing the vectors by hand.

| Name | Kind | What it is |
|---|---|---|
| `renzora::BoneTrack` | struct | Curves for one bone, bound by name: `bone_name`, `translations` and `scales` (`(time, [x, y, z])`), `rotations` (`(time, [x, y, z, w])`), `muted` (keys kept but not played), `curves`. `BoneTrack::new(name)` makes an empty one |
| `renzora::BoneKeyCurves` | struct | Per-key curves of a bone track: `translations`, `rotations`, `scales`. `channel(n)`, `channel_mut(n)`, `is_empty()` |
| `renzora::MorphTrack` | struct | The keyed weight of one blend shape: `target` (the mesh node's name), `index` (which of its shapes), `name` (the shape's own name, display only), `keys` (`(time, weight)`), `curves`, `muted`. `MorphTrack::new(target, index, name)`; `label()` is what the timeline shows |
| `renzora::KeyMode` | enum | How a key moves on to the next. `Linear` (the default), `Constant` (hold), and four smooth modes: `Auto` (tangents from the neighbours, never overshooting; what a new pose key gets), `Flat` (level tangents), `Free` (one hand-set tangent for both sides), `Broken` (hand-set, independent sides). `ALL` lists them; `is_smooth()`, `is_hand_set()`, `label()` |
| `renzora::KeyCurve` | struct | One key's `mode`, `in_tan` and `out_tan`. Tangents are slopes in value units per second, read only by `Free` (`out_tan`) and `Broken`. Constants `KeyCurve::LINEAR` and `KeyCurve::AUTO`; `KeyCurve::new(mode)` |
| `renzora::ChannelSpline` | struct | One channel ready to sample, with tangents resolved and rotations aligned. Built with `ChannelSpline::new(keys, curves, rotation)`, or from a track with `channel_spline(n)` / `spline()`. `sample(t)` (held at the first and last key; rotations normalised), `sample_vec3`, `sample_quat`, `times`, `tangents(i)`, `len`, `is_empty`, `all_linear` |
| `renzora::hermite` | fn | The cubic Hermite step between two values, with tangents already scaled by the segment's length |

Editing methods, on `BoneTrack` (each taking the channel number first) and on `MorphTrack` (no channel):

- `key_count(channel)` (bone only), `channel_keys(channel)` (bone only; keys as `(time, Vec4)`), `key_time(i)`, `key_curve(i)`.
- `upsert_key(time, value, curve, same)`: sets the value at `time`. A key within `same` seconds takes the value and keeps its curve; otherwise a new key is inserted in time order. Returns the key's index. A bone value is a `Vec4` (position or scale in `xyz`, rotation as `xyzw`); a morph value is the weight.
- `set_key_curve(i, curve)`, `curves_mut()` (the curves, padded or trimmed to the keys first).
- `set_key_time(i, time)` leaves the keys unsorted, so a drag can pass neighbours; call `sort_channel(channel)` (bone) or `sort()` (morph) once at the end.
- `remove_key(i)`: removes the key and its curve together.
- `MorphTrack::sample(t)`: the weight at `t`, or `None` with no keys.

```rust
use renzora::bevy::prelude::*;
use renzora::{BoneTrack, KeyCurve, MorphTrack};

fn key_a_pose(track: &mut BoneTrack, jaw: &mut MorphTrack) -> Vec3 {
    // Channel 0 is translation.
    track.upsert_key(0, 0.0, Vec4::new(0.0, 1.0, 0.0, 0.0), KeyCurve::AUTO, 1.0 / 120.0);
    track.upsert_key(0, 1.0, Vec4::new(0.0, 1.2, 0.0, 0.0), KeyCurve::AUTO, 1.0 / 120.0);
    jaw.upsert_key(0.5, 1.0, KeyCurve::LINEAR, 1.0 / 120.0);
    track.channel_spline(0).sample_vec3(0.5)
}
```

## Property tracks

A property track keys one field of one component, for animating anything reflected: a light's brightness, a material value, a transform without a skeleton.

| Name | Kind | What it is |
|---|---|---|
| `renzora::PropertyTrack` | struct | `target` (`""` or `"self"` for the entity that owns the animator, otherwise the `Name` of a descendant), `component` (the short type name, case-insensitive, such as `"transform"` or `"directional_light"`), `field` (a dotted reflection path such as `"translation"` or `"illuminance"`), `keys`, `muted` |
| `renzora::PropertyKey` | struct | One keyframe: `time`, `value`, `interp` (how it moves toward the next key) |
| `renzora::TrackValue` | enum | `Float`, `Vec3`, `Quat`, `Color` (linear RGBA), `Bool`. `Transform::rotation` is keyed as `Vec3` Euler degrees, so a 0 to 360 pair animates a full spin; `Quat` is kept for older clips. `TrackValue::lerp(a, b, t)` (bools snap at the midpoint), `to_property_value()`, `TrackValue::from_property_value(pv)` |
| `renzora::Interp` | enum | `Linear` (the default), `Stepped` (hold until the next key), `Eased(EaseFunction)` (any Bevy easing curve, including overshooting ones such as `BackOut`). `ease(frac)` remaps a `0..=1` fraction |
| `renzora::sample_property_track` | fn | `sample_property_track(&PropertyTrack, t) -> Option<TrackValue>`: the value at `t` seconds, held at the first and last key; `None` for an empty track |

```rust
use renzora::bevy::prelude::*;
use renzora::{sample_property_track, Interp, PropertyKey, PropertyTrack, TrackValue};

fn pulse() -> Option<TrackValue> {
    let track = PropertyTrack {
        target: "self".into(),
        component: "point_light".into(),
        field: "intensity".into(),
        keys: vec![
            PropertyKey { time: 0.0, value: TrackValue::Float(0.0), interp: Interp::Eased(EaseFunction::CubicInOut) },
            PropertyKey { time: 1.0, value: TrackValue::Float(800_000.0), interp: Interp::Linear },
        ],
        muted: false,
    };
    sample_property_track(&track, 0.5)
}
```

## Euler rotations

The editor shows and keys rotations as Euler degrees, applied yaw, then pitch, then roll (`YXZ`), the same order scripting's `set_rotation` uses. These helpers convert consistently with it.

| Name | Kind | What it is |
|---|---|---|
| `renzora::euler_deg_to_quat` | fn | A quaternion from Euler degrees (`YXZ`) |
| `renzora::quat_to_euler_deg` | fn | Euler degrees of a rotation, decomposed `YXZ` |
| `renzora::wrap_deg_near` | fn | `wrap_deg_near(a, near)`: `a` moved by whole turns to within half a turn of `near`, so a curve does not jump from 180 to -180 |
| `renzora::euler_slope_of_quat_tangent` | fn | The Euler slope (degrees per second) a quaternion tangent moves a rotation at |
| `renzora::quat_tangent_of_euler_slope` | fn | The inverse: the quaternion tangent for an Euler slope |
| `renzora::EditorEulerCache` | component | Remembers the Euler degrees typed for an entity's rotations, so the Inspector shows what was entered (and 0 to 360 stays a spin) instead of a decomposed quaternion. Not saved. `degrees_for(key, rotation)`, `store(key, deg)` |
| `renzora::rotation_euler_deg` | fn | `rotation_euler_deg(rotation, cache, key)`: the cached degrees if they still match `rotation`, otherwise decomposed `YXZ` |
| `renzora::cache_euler_deg` | fn | `cache_euler_deg(&mut World, entity, key, deg) -> Quat`: stores degrees in the entity's cache (adding it if absent) and returns the rotation to apply |

```rust
use renzora::bevy::prelude::*;
use renzora::{euler_deg_to_quat, quat_to_euler_deg};

fn tilt() -> Vec3 {
    let q = euler_deg_to_quat(Vec3::new(30.0, 45.0, 0.0));
    quat_to_euler_deg(q)
}
```

## Deferred transform writes

| Name | Kind | What it is |
|---|---|---|
| `renzora::TransformWriteQueue` | resource | Transform changes from scripts, batched and applied by the scripting command processor. Field `writes` |
| `renzora::TransformWrite` | struct | One change to `entity`, every part optional: `new_position`, `new_rotation` (Euler degrees), `translation` (a move by), `rotation_delta`, `new_scale`, `look_at` |

## Multi-sheet sprites

For 2D characters whose actions live in separate sheets (`Idle.png`, `Run.png`). A clip keys `SpriteSheet.frame` for the cell and `SpriteImages.index` for the sheet.

| Name | Kind | What it is |
|---|---|---|
| `renzora::SpriteImages` | component | `images` (asset-relative sheet paths, in a stable order) and `index` (which one is shown; wraps around the list, so a key past the end never blanks the sprite). When present it sets the entity's `Sprite.image`. `active_path()` returns the shown path, or `None` when empty |

```rust
use renzora::bevy::prelude::*;
use renzora::SpriteImages;

fn show_run_sheet(mut sprites: Query<&mut SpriteImages>) {
    for mut sheets in &mut sprites {
        if let Some(i) = sheets.images.iter().position(|p| p.ends_with("Run.png")) {
            sheets.index = i as u32;
        }
    }
}
```

## Drawing skeletons

`renzora::bone_style` is the palette every skeleton view uses, so a bone looks the same everywhere: left is orange, right is teal, the centre line is yellow, the selected bone is blue and the hovered one pale gold.

| Name | Kind | What it is |
|---|---|---|
| `renzora::bone_style::BoneSide` | enum | `Left`, `Right`, `Centre` |
| `renzora::bone_style::bone_side` | fn | The side a bone's name says it is on: `left` or `right` anywhere in it, or a `.L`, `_L`, `.R`, `_R` suffix |
| `renzora::bone_style::bone_colour` | fn | `bone_colour(name, selected, hovered) -> Color` |
| `renzora::bone_style::ring_radius` | fn | `ring_radius(length, camera_distance)`: the radius of the grab ring drawn around a bone, capped so short bones do not swallow their neighbours |
| `renzora::bone_style::{BONE_LEFT, BONE_RIGHT, BONE_CENTRE, BONE_SELECTED, BONE_HOVERED}` | const `Color` | The palette |

```rust
use renzora::bone_style::{bone_colour, bone_side, BoneSide};

fn is_left_arm(name: &str) -> bool {
    let colour = bone_colour(name, false, false);
    bone_side(name) == BoneSide::Left
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_animation_api = { path = "../api/renzora_animation_api" }`, and write `renzora_animation_api::AnimClip`, `renzora_animation_api::bone_style::bone_colour` and so on.
