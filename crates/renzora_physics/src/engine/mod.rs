//! # Renzora Physics
//!
//! A rigid-body physics engine written for Renzora: its own collision
//! detection and its own solver, so the engine's physics is not tied to any
//! third-party library.
//!
//! - [`shape`]: spheres, capsules, boxes, cylinders, cones, convex hulls, meshes.
//! - [`contact`]: where two shapes touch (separating axes, face clipping, GJK).
//! - `solver`: soft-step contact solving with substeps and relaxation, and the
//!   implicit gyroscopic term.
//! - [`world`]: bodies, colliders, joints, the broad phase, islands, sleep,
//!   continuous collision, contact hooks and snapshots.
//! - [`bvh`]: the dynamic tree the broad phase and every query search.
//! - [`joint`]: fixed, ball, hinge, slider and distance joints, with limits
//!   and motors, in the same soft solver as contacts.
//! - [`query`]: rays, shape casts and overlaps.
//! - [`planar`]: 2D shapes for a world locked to the XY plane.
//! - `backend`: the physics backend `"renzora"`, which keeps a [`World`] per
//!   dimension in step with the scene. [`PhysicsPlugin`](crate::PhysicsPlugin)
//!   installs it.
//!
//! Everything but `backend` is plain Rust over `glam` and never touches the
//! ECS: the solver keeps its own dense arrays, and a [`World`] runs anywhere,
//! with no `App` (a server, a benchmark, a test):
//!
//! `no_run`: compiled, never run. A doctest built with the workspace's
//! `prefer-dynamic` needs the shared std at run time, which rustdoc does not
//! put on the library path the way cargo does for unit tests; the same check
//! runs as `a_sphere_and_a_capsule_rest_on_the_ground` in `world/tests.rs`.
//!
//! ```no_run
//! use glam::Vec3;
//! use renzora_physics::engine::{BodyDesc, ColliderDesc, Iso, Shape, World, WorldSettings};
//!
//! let mut world = World::new(WorldSettings::default());
//! world.add_collider(ColliderDesc::new(Shape::cuboid(Vec3::new(10.0, 0.5, 10.0))), None);
//! let ball = world.add_body(BodyDesc { iso: Iso::from_pos(Vec3::new(0.0, 3.0, 0.0)), ..Default::default() });
//! world.add_collider(ColliderDesc::new(Shape::sphere(0.5)), Some(ball));
//! for _ in 0..120 {
//!     world.step(1.0 / 60.0);
//! }
//! assert!((world.body(ball).unwrap().iso().pos.y - 1.0).abs() < 0.05);
//! ```

mod affinity;
pub mod bvh;
pub mod contact;
pub mod gjk;
pub mod joint;
mod inline;
pub mod planar;
mod pool;
pub mod query;
pub mod shape;
mod solver;
pub mod trimesh;
pub mod world;

pub mod backend;

pub use joint::{Joint, JointDesc, JointHandle, JointKind, Motor};
pub use query::QueryHit;
pub use shape::{Aabb, Iso, Polyhedron, Shape};
pub use trimesh::TriMesh;
pub use world::{
    Body, BodyDesc, BodyHandle, BodyKind, Collider, ColliderDesc, ColliderHandle, CombineRule, ContactEdit, ContactHook,
    ContactInfo, MassOverride, World, WorldSettings,
};

pub use backend::{body_of, RenzoraPhysics, RenzoraPhysicsPlugin, NAME};
