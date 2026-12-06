//! Every path and example on docs/r1-alpha8/api/animation.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::{AnimationCommand, AnimationCommandQueue};
use renzora::{write_anim_file, write_skeleton_file, AnimClip, AnimMarker, RestBone, SkeletonRestPose};
use renzora::{hermite, BoneKeyCurves, BoneTrack, ChannelSpline, KeyCurve, KeyMode, MorphTrack};
use renzora::{sample_property_track, Interp, PropertyKey, PropertyTrack, TrackValue};
use renzora::{
    cache_euler_deg, euler_deg_to_quat, euler_slope_of_quat_tangent, quat_tangent_of_euler_slope,
    quat_to_euler_deg, rotation_euler_deg, wrap_deg_near, EditorEulerCache,
};
use renzora::{TransformWrite, TransformWriteQueue};
use renzora::SpriteImages;
use renzora::bone_style::{
    bone_colour, bone_side, ring_radius, BoneSide, BONE_CENTRE, BONE_HOVERED, BONE_LEFT,
    BONE_RIGHT, BONE_SELECTED,
};
use renzora::core::AnimClip as CoreAnimClip;
use renzora::core::bone_style as core_bone_style;

mod driving {
    use renzora_sdk as renzora;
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
}

mod clips {
    use renzora_sdk as renzora;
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
}

mod tracks {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{BoneTrack, KeyCurve, MorphTrack};

    fn key_a_pose(track: &mut BoneTrack, jaw: &mut MorphTrack) -> Vec3 {
        // Channel 0 is translation.
        track.upsert_key(0, 0.0, Vec4::new(0.0, 1.0, 0.0, 0.0), KeyCurve::AUTO, 1.0 / 120.0);
        track.upsert_key(0, 1.0, Vec4::new(0.0, 1.2, 0.0, 0.0), KeyCurve::AUTO, 1.0 / 120.0);
        jaw.upsert_key(0.5, 1.0, KeyCurve::LINEAR, 1.0 / 120.0);
        track.channel_spline(0).sample_vec3(0.5)
    }
}

mod properties {
    use renzora_sdk as renzora;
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
}

mod euler {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::{euler_deg_to_quat, quat_to_euler_deg};

    fn tilt() -> Vec3 {
        let q = euler_deg_to_quat(Vec3::new(30.0, 45.0, 0.0));
        quat_to_euler_deg(q)
    }
}

mod sprites {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::SpriteImages;

    fn show_run_sheet(mut sprites: Query<&mut SpriteImages>) {
        for mut sheets in &mut sprites {
            if let Some(i) = sheets.images.iter().position(|p| p.ends_with("Run.png")) {
                sheets.index = i as u32;
            }
        }
    }
}

mod bones {
    use renzora_sdk as renzora;
    use renzora::bone_style::{bone_colour, bone_side, BoneSide};

    fn is_left_arm(name: &str) -> bool {
        let colour = bone_colour(name, false, false);
        bone_side(name) == BoneSide::Left
    }
}

fn examples(world: &mut renzora::bevy::prelude::World, e: renzora::bevy::prelude::Entity, mut track: BoneTrack, mut morph: MorphTrack) {
    use renzora::bevy::prelude::*;
    let q = AnimationCommandQueue::default();
    let _ = q.commands;
    let _ = [
        AnimationCommand::Play { entity: e, name: String::new(), looping: true, speed: 1.0 },
        AnimationCommand::Stop { entity: e },
        AnimationCommand::Pause { entity: e },
        AnimationCommand::Resume { entity: e },
        AnimationCommand::SetSpeed { entity: e, speed: 1.0 },
        AnimationCommand::Seek { entity: e, time: 0.0 },
        AnimationCommand::SetBoolParam { entity: e, name: String::new(), value: true },
        AnimationCommand::Trigger { entity: e, name: String::new() },
        AnimationCommand::SetLayerWeight { entity: e, layer_name: String::new(), weight: 1.0 },
        AnimationCommand::PlayOnLayer { entity: e, layer_name: String::new(), name: String::new() },
        AnimationCommand::StopLayer { entity: e, layer_name: String::new() },
    ];
    let clip = AnimClip::default();
    let _ = (clip.property_tracks, clip.morph_tracks, clip.tracks, clip.duration);
    let pose = SkeletonRestPose { bones: vec![RestBone { name: "Hips".into(), parent: None, translation: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3] }], clips: vec![] };
    let _ = write_skeleton_file(&pose, std::path::Path::new("x.skel"));
    let _ = (track.key_count(1), track.channel_keys(1), track.key_time(1, 0), track.key_curve(1, 0), track.muted);
    track.set_key_curve(1, 0, KeyCurve::new(KeyMode::Broken));
    track.set_key_time(1, 0, 0.2);
    track.sort_channel(1);
    track.remove_key(1, 0);
    let _ = track.curves_mut(2);
    let c: &BoneKeyCurves = &track.curves;
    let _ = (c.channel(0), c.is_empty(), &c.translations, &c.rotations, &c.scales);
    let m = MorphTrack::new("Face", 3, "jawOpen");
    let _ = (m.label(), m.sample(0.1), m.key_time(0), m.key_curve(0), m.spline(), &m.target, m.index, &m.keys);
    morph.set_key_curve(0, KeyCurve::LINEAR);
    morph.set_key_time(0, 0.1);
    morph.sort();
    morph.remove_key(0);
    let _ = morph.curves_mut();
    let _ = (KeyMode::ALL, KeyMode::Free.is_smooth(), KeyMode::Free.is_hand_set(), KeyMode::Auto.label());
    let kc = KeyCurve::default();
    let _ = (kc.mode, kc.in_tan, kc.out_tan);
    let s = ChannelSpline::new(&[(0.0, Vec4::ZERO)], &[KeyCurve::LINEAR], true);
    let _ = (s.sample(0.0), s.sample_quat(0.0), s.times(), s.tangents(0), s.len(), s.is_empty(), s.all_linear());
    let _ = hermite(Vec4::ZERO, Vec4::ZERO, Vec4::ONE, Vec4::ZERO, 0.5);
    let _ = (TrackValue::Vec3([0.0; 3]), TrackValue::Quat([0.0; 4]), TrackValue::Color([0.0; 4]), TrackValue::Bool(true), Interp::Stepped.ease(0.5));
    let tv = TrackValue::lerp(&TrackValue::Float(0.0), &TrackValue::Float(1.0), 0.5);
    let _ = tv.to_property_value().and_then(|pv| TrackValue::from_property_value(&pv));
    let _ = (wrap_deg_near(-179.0, 179.0), euler_slope_of_quat_tangent(Vec4::ZERO, Vec4::ZERO), quat_tangent_of_euler_slope(Vec4::ZERO, Vec3::ZERO));
    let mut cache = EditorEulerCache::default();
    let _ = (cache.degrees_for("rotation", Quat::IDENTITY), cache.store("rotation", Vec3::ZERO));
    let _ = rotation_euler_deg(Quat::IDENTITY, Some(&cache), "rotation");
    let _ = cache_euler_deg(world, e, "rotation", Vec3::ZERO);
    let w = TransformWrite { entity: e, new_position: None, new_rotation: None, translation: None, rotation_delta: None, new_scale: None, look_at: None };
    let _ = TransformWriteQueue::default().writes;
    let _ = SpriteImages::default().active_path();
    let _ = (ring_radius(1.0, 10.0), BONE_LEFT, BONE_RIGHT, BONE_CENTRE, BONE_SELECTED, BONE_HOVERED, BoneSide::Centre, BoneSide::Right);
}

#[test]
fn every_documented_path_resolves() {}
