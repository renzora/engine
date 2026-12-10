//! Guards the Bevy patch that merges axis-aligned UI clip rects.
//!
//! Bevy keeps one clip rect per clipping ancestor, and the UI renderer runs
//! four clipping passes per rect over every quad, every frame. The editor nests
//! deeply enough that most quads were clipped against 7 to 11 rects, which cost
//! about 0.8 ms of the render thread per frame. The patch in
//! `bevy/crates/bevy_ui/src/ui_node.rs` (`CalculatedClip::push_rect`)
//! intersects unrotated rects into one as they are pushed.
//!
//! These tests live here rather than in Bevy because `bevy_ui` is not a
//! workspace member, so its own tests never run. If a Bevy update drops the
//! patch, `clip_rects_of_unrotated_ancestors_merge_into_one` fails: re-apply it.

use bevy::math::{Affine2, Rect, Vec2};
use bevy::ui::CalculatedClip;

/// Clip space centred on `center`, as Bevy's `update_clipping` builds it from
/// an unrotated node's transform.
fn at(center: Vec2) -> Affine2 {
    Affine2::from_translation(center).inverse()
}

fn square(half: f32) -> Rect {
    Rect::from_center_half_size(Vec2::ZERO, Vec2::splat(half))
}

#[test]
fn clip_rects_of_unrotated_ancestors_merge_into_one() {
    let mut clip = CalculatedClip::default();
    clip.push_rect(square(50.), at(Vec2::ZERO));
    clip.push_rect(square(20.), at(Vec2::new(40., 0.)));
    assert_eq!(
        clip.rects().map(<[_]>::len),
        Some(1),
        "the Bevy clip-merge patch is missing; see this file's header"
    );
}

#[test]
fn a_merged_clip_keeps_what_both_rects_kept() {
    let mut clip = CalculatedClip::default();
    clip.push_rect(square(50.), at(Vec2::ZERO));
    clip.push_rect(square(20.), at(Vec2::new(40., 0.)));
    // World x 20..50 and y -20..20 survive both.
    assert!(clip.contains_point(Vec2::new(30., 0.)));
    assert!(!clip.contains_point(Vec2::new(55., 0.)));
    assert!(!clip.contains_point(Vec2::new(10., 0.)));
    assert!(!clip.contains_point(Vec2::new(30., 25.)));
}

/// `Overflow::clip_x` leaves the other axis infinite. Mapping that through the
/// transform's matrix would produce NaN; the merge maps each axis on its own.
#[test]
fn a_clip_unbounded_on_one_axis_merges_without_nan() {
    let mut clip = CalculatedClip::default();
    clip.push_rect(square(50.), at(Vec2::ZERO));
    let only_x = Rect {
        min: Vec2::new(-10., f32::NEG_INFINITY),
        max: Vec2::new(10., f32::INFINITY),
    };
    clip.push_rect(only_x, at(Vec2::new(5., 0.)));
    assert!(clip.contains_point(Vec2::new(0., 45.)));
    assert!(!clip.contains_point(Vec2::new(0., 55.)));
    assert!(!clip.contains_point(Vec2::new(-8., 0.)));
}

#[test]
fn clip_rects_that_do_not_overlap_clip_everything() {
    let mut clip = CalculatedClip::default();
    clip.push_rect(square(10.), at(Vec2::ZERO));
    clip.push_rect(square(10.), at(Vec2::new(100., 0.)));
    assert!(!clip.contains_point(Vec2::ZERO));
    assert!(!clip.contains_point(Vec2::new(100., 0.)));
}

/// The intersection of a rotated rect and an unrotated one is not a rect, so
/// those still stack and are clipped against one at a time.
#[test]
fn a_rotated_clip_still_clips_on_its_own() {
    let mut clip = CalculatedClip::default();
    clip.push_rect(square(50.), at(Vec2::ZERO));
    clip.push_rect(square(20.), Affine2::from_angle(0.5).inverse());
    assert_eq!(clip.rects().map(<[_]>::len), Some(2));
}
