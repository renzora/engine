//! The engine's resolved shapes as Renzora Physics shapes.
//!
//! One resolved shape can become several solids: a concave 2D polygon is
//! split into convex pieces. Each comes with its placement in the entity's
//! own frame, its offset and turn already applied, and the entity's scale
//! already in its size, so the caller only has to put the whole set where the
//! entity is.

use bevy::prelude::*;
use renzora_physics_api::physics::{ResolvedCollider, ResolvedShape};
use crate::engine::{planar, Iso, Shape};

/// A solid and its placement in the entity's frame.
pub type Part = (Shape, Iso);

/// The turn about Z, the only one a 2D body has.
pub fn z_angle(rotation: Quat) -> f32 {
    rotation.to_euler(EulerRot::ZYX).0
}

/// A placement flattened onto the XY plane: Z dropped, turn kept about Z only.
pub fn flatten(iso: Iso) -> Iso {
    Iso::new(iso.pos.truncate().extend(0.0), Quat::from_rotation_z(z_angle(iso.rot)))
}

/// The parts of a 3D shape scaled by `scale`. `None` for a 2D shape.
pub fn parts_3d(shape: &ResolvedShape, scale: Vec3) -> Option<Vec<Part>> {
    let s = match shape {
        ResolvedShape::Cuboid { half_extents } => Shape::cuboid(*half_extents),
        ResolvedShape::Sphere { radius } => Shape::sphere(*radius),
        ResolvedShape::Capsule { radius, half_height } => Shape::capsule(*radius, *half_height),
        ResolvedShape::Cylinder { radius, half_height } => Shape::cylinder(*radius, *half_height),
        ResolvedShape::TriMesh(mesh) => Shape::trimesh(mesh.vertices.clone(), mesh.indices.clone()),
        ResolvedShape::Heightfield(field) => {
            if field.columns < 2 || field.rows < 2 || field.heights.len() != field.columns * field.rows {
                return Some(Vec::new());
            }
            let mesh = field.triangles();
            Shape::trimesh(mesh.vertices, mesh.indices)
        }
        ResolvedShape::Rectangle { .. }
        | ResolvedShape::Circle { .. }
        | ResolvedShape::Capsule2d { .. }
        | ResolvedShape::Polygon2d(_) => return None,
    };
    Some(vec![(s.scaled(scale), Iso::IDENTITY)])
}

/// The parts of a 2D shape scaled by `scale`'s XY. `None` for a 3D shape.
pub fn parts_2d(shape: &ResolvedShape, scale: Vec3) -> Option<Vec<Part>> {
    let s = scale.truncate().abs();
    let round = s.max_element();
    Some(match shape {
        ResolvedShape::Rectangle { half_extents } => vec![planar::rectangle(*half_extents * s)],
        ResolvedShape::Circle { radius } => vec![planar::circle(radius * round)],
        ResolvedShape::Capsule2d { radius, half_height } => vec![planar::capsule(radius * s.x, half_height * s.y)],
        ResolvedShape::Polygon2d(points) => planar::polygon(&points.iter().map(|p| *p * s).collect::<Vec<_>>()),
        _ => return None,
    })
}

/// A resolved collider's parts in its entity's frame: shape, scale, offset
/// and turn all applied.
pub fn collider_parts(resolved: &ResolvedCollider, scale: Vec3, planar_world: bool) -> Vec<Part> {
    let parts = if planar_world { parts_2d(&resolved.shape, scale) } else { parts_3d(&resolved.shape, scale) };
    let Some(parts) = parts else { return Vec::new() };
    let offset = if planar_world {
        Iso::new((resolved.offset * scale).truncate().extend(0.0), Quat::from_rotation_z(z_angle(resolved.rotation)))
    } else {
        Iso::new(resolved.offset * scale, resolved.rotation)
    };
    parts.into_iter().map(|(shape, local)| (shape, offset.mul(&local))).collect()
}

/// A query's shape (unscaled) as parts, for the world `planar_world` says.
pub fn query_parts(shape: &ResolvedShape, planar_world: bool) -> Vec<Part> {
    let parts = if planar_world { parts_2d(shape, Vec3::ONE) } else { parts_3d(shape, Vec3::ONE) };
    parts.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_scaled_box_keeps_its_offset_in_scaled_units() {
        let mut r = ResolvedCollider::new(ResolvedShape::Cuboid { half_extents: Vec3::splat(0.5) });
        r.offset = Vec3::new(1.0, 0.0, 0.0);
        let parts = collider_parts(&r, Vec3::splat(2.0), false);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].1.pos, Vec3::new(2.0, 0.0, 0.0));
        match &parts[0].0 {
            Shape::Cuboid { half_extents, .. } => assert_eq!(*half_extents, Vec3::ONE),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_2d_shape_never_builds_in_the_3d_world() {
        assert!(collider_parts(&ResolvedCollider::new(ResolvedShape::Circle { radius: 1.0 }), Vec3::ONE, false).is_empty());
        let poly = ResolvedShape::Polygon2d(Arc::new(vec![Vec2::ZERO, Vec2::X, Vec2::Y]));
        assert_eq!(collider_parts(&ResolvedCollider::new(poly), Vec3::ONE, true).len(), 1);
    }
}
