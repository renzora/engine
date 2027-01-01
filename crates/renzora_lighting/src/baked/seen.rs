//! Which casters can throw a shadow into the picture.
//!
//! A cascade's box is square, faces the sun and is sized for the camera's slice
//! of the view turned any way at all, so that its shadows do not crawl. Most of
//! what is in it stands beside or behind the view, and only some of that has a
//! shadow long enough, in the right direction, to matter.

use bevy::camera::primitives::Frustum;
use bevy::shape::ViewFrustum;
use bevy::prelude::*;

use super::casters::Caster;

/// How far outside the view a shadow still counts, in metres: soft shadows
/// spread, and surfaces look their shadow up a little off themselves.
const MARGIN: f32 = 1.0;
/// The same in texels of the shadow map, whose filter is that wide.
const MARGIN_TEXELS: f32 = 8.0;
/// Bounds of a posed mesh can be those of its rest pose. A soldier with an arm
/// out reaches past them.
const POSED_SLACK: f32 = 2.0;

/// The part of the view one cascade shades: the camera's four sides, and the
/// distances the cascade serves.
#[derive(Clone, Copy)]
pub(super) struct Seen {
    /// Facing inward, as `normal, distance`, moved out by the margin.
    planes: [Vec4; 6],
    /// The way the sun shines.
    light: Vec3,
    /// How far along that the slice goes. A shadow is followed to here and no
    /// further: without an end it would cross any plane that leans its way at
    /// all, somewhere underground, and next to nothing would be left out.
    end: f32,
}

impl Seen {
    pub fn new(
        eye: &GlobalTransform,
        projection: &Projection,
        near: f32,
        far: f32,
        light: Vec3,
        texel_size: f32,
    ) -> Self {
        let clip_from_world = projection.get_clip_from_view() * eye.to_matrix().inverse();
        let sides = Frustum(ViewFrustum::from_clip_from_world(&clip_from_world));
        let ahead = Vec3::from(eye.forward());
        let along = ahead.dot(eye.translation());
        let mut all = [Vec4::ZERO; 6];
        for (plane, side) in all.iter_mut().zip(&sides.half_spaces[..ViewFrustum::NEAR_PLANE_IDX]) {
            *plane = side.normal_d();
        }
        all[4] = ahead.extend(-(along + near));
        all[5] = (-ahead).extend(along + far);
        let margin = MARGIN + MARGIN_TEXELS * texel_size;
        let end = projection
            .get_frustum_corners(-near, -far)
            .iter()
            .map(|c| eye.transform_point((*c).into()).dot(light))
            .fold(f32::NEG_INFINITY, f32::max);
        Self { planes: all.map(|p| p + Vec4::W * margin), light, end: end + margin }
    }

    pub fn is_shaded_by(&self, caster: &Caster) -> bool {
        let radius = caster.radius * if caster.posed { POSED_SLACK } else { 1.0 };
        caster.everywhere || self.is_reached_from(caster.center, radius)
    }

    fn is_reached_from(&self, center: Vec3, radius: f32) -> bool {
        if radius.is_infinite() {
            return true;
        }
        let length = self.end - center.dot(self.light) + radius;
        // Wholly outside one plane, at its start and at its end, is outside.
        length >= 0.0
            && self.planes.iter().all(|p| {
                let inward = p.truncate().dot(self.light).max(0.0);
                p.dot(center.extend(1.0)) + inward * length + radius >= 0.0
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEAR: f32 = 5.0;
    const FAR: f32 = 40.0;

    fn eye() -> GlobalTransform {
        Transform::from_xyz(3.0, 2.0, 1.0).looking_to(Vec3::new(0.3, -0.1, -1.0), Vec3::Y).into()
    }

    fn seen(light: Vec3) -> Seen {
        Seen::new(&eye(), &Projection::default(), NEAR, FAR, light, 0.05)
    }

    /// No shadow in the picture may go missing: whatever point in the slice is
    /// looked at, anything on the line from it to the sun must be kept.
    #[test]
    fn whatever_shades_a_point_in_view_is_kept() {
        let corners = Projection::default().get_frustum_corners(-NEAR, -FAR);
        for light in [Vec3::NEG_Y, Vec3::new(0.9, -0.2, 0.1), Vec3::new(-0.3, -0.4, -1.0), Vec3::new(0.1, -0.3, 1.0)] {
            let light = light.normalize();
            let seen = seen(light);
            for n in 0..4096_u32 {
                // A mix of the corners, which is anywhere in the slice.
                let share = |i: u32| (n.wrapping_mul(2_654_435_761).rotate_left(i * 4) & 255) as f32 + 0.01;
                let total: f32 = (0..8).map(share).sum();
                let local: Vec3 = (0..8).map(|i| Vec3::from(corners[i as usize]) * share(i) / total).sum();
                let point = eye().transform_point(local);
                for back in [0.0, 1.0, 30.0, 500.0] {
                    assert!(seen.is_reached_from(point - light * back, 0.0), "{light} {point} {back}");
                }
            }
            for corner in corners {
                assert!(seen.is_reached_from(eye().transform_point(corner.into()) - light * 50.0, 0.0));
            }
        }
    }

    #[test]
    fn what_cannot_reach_the_view_is_left_out() {
        let noon = seen(Vec3::NEG_Y);
        let (right, ahead) = (Vec3::from(eye().right()), Vec3::from(eye().forward()));
        let middle = eye().translation() + ahead * 20.0;
        assert!(noon.is_reached_from(middle, 0.5));
        assert!(!noon.is_reached_from(eye().translation() - ahead * 10.0, 0.5), "behind the camera");
        assert!(!noon.is_reached_from(middle + right * 60.0, 0.5), "off to the side");
        assert!(noon.is_reached_from(middle + right * 60.0, 60.0), "but large enough to reach");
        assert!(!noon.is_reached_from(middle + ahead * 60.0, 0.5), "past what this cascade serves");
        assert!(noon.is_reached_from(middle + right * 1e4, f32::INFINITY), "bounds not known yet");
        // A low sun behind the camera throws shadows forward into the view.
        let low = seen((ahead + Vec3::NEG_Y * 0.1).normalize());
        assert!(low.is_reached_from(eye().translation() - ahead * 10.0, 0.5));
    }
}
