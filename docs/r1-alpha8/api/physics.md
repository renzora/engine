# Physics API

The physics layer holds everything a game, a script or a plugin needs to talk to physics without linking the physics engine: the body and collider components scenes save, the state physics writes back each frame (velocity, contacts), the command queue that pushes bodies, ray and shape casts, joints, wheeled vehicles, collide-and-slide, and the `PhysicsBackend` trait a plugin implements to bring its own physics engine. For the Inspector side of physics, see [Physics](/docs/r1-alpha8/gameplay/physics).

**Crate:** `renzora_physics_api` · **Plugins and scripts:** `renzora::physics`, `renzora::vehicle`, `renzora::scene_query`, `renzora::slide`

Nothing from this layer is at the root of `renzora`: always name the module.

## Bodies and colliders

What a scene saves about physics. Add both to an entity to make it a simulated body; a collider alone is a fixed (static) collider.

| Name | Kind | What it is |
|---|---|---|
| `renzora::physics::PhysicsBodyData` | component | A body: its type, mass and how it moves. Saved in scenes |
| `renzora::physics::PhysicsBodyType` | enum | `RigidBody` (default, moved by physics), `StaticBody` (never moves), `KinematicBody` (moved by you, pushes others) |
| `renzora::physics::CollisionShapeData` | component | A collider: its shape, size, surface and layers. Saved in scenes |
| `renzora::physics::CollisionShapeType` | enum | `Box` (default), `Sphere`, `Capsule`, `Cylinder`, `Mesh` (a triangle mesh built from the entity's `Mesh3d`), `Polygon` (a solid 2D outline from `points`) |
| `renzora::physics::CoefficientCombine` | enum | How two colliders' friction or restitution combine: `Average` (default), `GeometricMean`, `Min`, `Multiply`, `Max`. When they disagree, the one later in that list wins. `ALL` lists them, `label()` names one |
| `renzora::physics::DEFAULT_ROLLING_RESISTANCE` | constant | `0.02`, the rolling resistance a new collider starts with |
| `renzora::physics::CollisionLayers` | struct | A `memberships` and a `filters` bit mask (32 layers). Two colliders touch only when each one's memberships meet the other's filters. `DEFAULT` is layer 0 colliding with everything, `ALL` is every layer; `interacts_with(other)` runs the two-sided test |
| `renzora::physics::Physics2d` | component | Forces an entity onto the 2D physics world. Sprites and anything under a 2D node are routed there already; use this for 2D colliders with nothing to draw, such as an invisible trigger |

`PhysicsBodyData` fields: `body_type`, `mass`, `gravity_scale`, `linear_damping`, `angular_damping`, the six `lock_rotation_x/y/z` and `lock_translation_x/y/z` switches, and:

| Field | What it does |
|---|---|
| `ccd` | Continuous collision detection, so a fast body (a bullet) cannot pass through a thin wall in one step. Off by default |
| `center_of_mass` | `Option<Vec3>`: where the body balances in its own frame, instead of where its colliders put it. Low on a car stops it rolling in turns |
| `inertia` | `Option<Vec3>`: principal moments of inertia; a zero moment is left to the colliders |
| `dominance` | In a contact between two moving bodies, the higher one is not pushed at all |
| `max_linear_speed`, `max_angular_speed` | Speed caps in units and radians a second; zero is no limit |
| `never_sleep` | Keep the body (and what it rests on) awake even when still |

`PhysicsBodyData::static_body()` and `PhysicsBodyData::kinematic_body()` build the other two body types with every other field at its default.

`CollisionShapeData` fields: `shape_type`, `offset` and `rotation` (where the shape sits on the entity), `half_extents` (box), `radius` and `half_height` (sphere, capsule, cylinder), `friction`, `restitution`, `is_sensor` (a trigger: reports contacts, never pushes), `collision_layers` and `collides_with` (the two layer masks), `points` (a `Polygon`'s outline), `one_way` (a 2D platform you can jump up through), `rolling_resistance`, `density`, `friction_combine` and `restitution_combine`. Constructors: `sphere(radius)`, `capsule(radius, half_height)`, `cylinder(radius, half_height)`, `cuboid(half_extents)` and `mesh()`. `layers()` returns the pair as a `CollisionLayers`, `box_outline()` the box as a polygon outline, and `world_center(&GlobalTransform)` the shape's centre in the world.

Some fields only do something when the running physics engine supports them (`ccd`, the mass overrides, `dominance`, the speed caps, `rolling_resistance`, the combine rules). The built-in engine supports all of them; see [Capabilities](#writing-a-physics-backend).

```rust
use bevy::prelude::*;
use renzora::physics::{CollisionShapeData, PhysicsBodyData};
use renzora::ScriptCtx;

fn spawn_ball(ctx: &mut ScriptCtx) {
    ctx.world().spawn((
        Name::new("ball"),
        Transform::from_xyz(0.0, 5.0, 0.0),
        PhysicsBodyData { mass: 2.0, ccd: true, ..default() },
        CollisionShapeData::sphere(0.25),
    ));
}
```

Physics data you create at runtime is saved with the scene like anything else. When it is generated by code every time (a ragdoll's bones), add `RuntimeOnlyPhysics` so it is never saved:

| Name | Kind | What it is |
|---|---|---|
| `renzora::physics::RuntimeOnlyPhysics` | component | The physics data on this entity is generated at runtime, so scenes never save its body or collider |
| `renzora::physics::NoDefaultCollider` | component | Spawn a library shape without the static body and collider the editor gives every new shape. Put it on in the same spawn as the `MeshPrimitive`; it is removed once the default is skipped, and never saved |

## Reading what physics did

Physics writes these back every frame. The engine puts them on every body; you only read them.

| Name | Kind | What it is |
|---|---|---|
| `renzora::physics::BodyVelocity` | component | The body's `linear` and `angular` velocity in world space |
| `renzora::physics::PhysicsContacts` | component | Everything this body touches this frame, as a `Vec<Contact>` in `.0`. `entities()` lists the touched entities, `touches(entity)` asks about one |
| `renzora::physics::Contact` | struct | One touch: the touched `entity`, the deepest `point`, the `normal` pushing this body away, and the `impulse` of the hit (a landing reads as a spike) |
| `renzora::physics::CollisionStarted` | entity event | `entity` started touching `other` this frame; carries the first frame's `contact` |
| `renzora::physics::CollisionEnded` | entity event | `entity` stopped touching `other` this frame |
| `renzora::physics::BodyAsleep` | component | On a body its physics engine has put to sleep. Optional for an engine to write; debug views grey such bodies out |

Sensors appear in `PhysicsContacts` too; for a sensor overlap `normal` and `impulse` are zero and `point` is the touching body's position. Collision events are triggered on the entity, so an observer on it hears them, whatever physics engine runs.

```rust
use bevy::prelude::*;
use renzora::physics::{BodyVelocity, CollisionStarted, PhysicsContacts};
use renzora::ScriptCtx;

fn update(ctx: &mut ScriptCtx) {
    let speed = ctx.get::<BodyVelocity>().map_or(0.0, |v| v.linear.length());
    if let Some(contacts) = ctx.get::<PhysicsContacts>() {
        for contact in &contacts.0 {
            if contact.impulse > 2.0 {
                info!("hit {:?} at {speed:.1} m/s", contact.entity);
            }
        }
    }
}

fn listen(ctx: &mut ScriptCtx) {
    let me = ctx.entity();
    ctx.world().entity_mut(me).observe(|hit: On<CollisionStarted>| {
        info!("started touching {:?} at {}", hit.other, hit.contact.point);
    });
}
```

## Pushing bodies

Bodies move through commands you queue on a resource. The physics engine applies them before its next step, and the queue is emptied every frame.

| Name | Kind | What it is |
|---|---|---|
| `renzora::physics::PhysicsCommands` | resource | The frame's queue. `push(command)` adds one |
| `renzora::physics::PhysicsCommand` | enum | One request for one entity (`entity()` returns which) |

`PhysicsCommand` variants:

| Variant | What it does |
|---|---|
| `AddForce { entity, force }` | A world-space force for this frame. Push it every frame for a steady force |
| `AddTorque { entity, torque }` | The same, turning |
| `AddImpulse { entity, impulse }` | A sudden push through the centre of mass, in newton-seconds |
| `AddAngularImpulse { entity, impulse }` | A sudden spin |
| `AddForceAtPoint { entity, force, point }` | A force at a world point, which also turns the body |
| `AddImpulseAtPoint { entity, impulse, point }` | A sudden push at a world point |
| `SetLinearVelocity { entity, velocity }` | Set the velocity outright |
| `SetAngularVelocity { entity, velocity }` | Set the spin outright, radians a second (a 2D body reads only Z) |
| `Sleep { entity }`, `Wake { entity }` | Put to sleep, or wake it and everything resting on or jointed to it |
| `Strip { entity }` | Throw away the engine's body and collider for this entity until its data next changes |

Commands only move **rigid** bodies. Move a kinematic body by writing its `Transform`. Forces pushed from a fixed-update script hook reach the step that follows that tick.

```rust
use bevy::prelude::*;
use renzora::physics::{PhysicsCommand, PhysicsCommands};
use renzora::ScriptCtx;

fn jump(ctx: &mut ScriptCtx) {
    let me = ctx.entity();
    if let Some(mut physics) = ctx.get_resource_mut::<PhysicsCommands>() {
        physics.push(PhysicsCommand::AddImpulse { entity: me, impulse: Vec3::Y * 5.0 });
    }
}
```

## World settings

| Name | Kind | What it is |
|---|---|---|
| `renzora::physics::PhysicsSettings` | resource | `gravity` (default `(0, -9.81, 0)`), `time_scale`, `substeps` (default 6), `paused`, and `loading` (true while a freshly loaded scene is still filling in) |
| `renzora::physics::PhysicsDim` | enum | Which world: `D3` or `D2`. Sprites and 3D props live in different worlds and never collide |

`PhysicsSettings::is_running()` is false while paused or loading. Anything that moves bodies itself, such as a character controller, should check it so it stands still whenever the simulation does.

```rust
use bevy::prelude::*;
use renzora::physics::PhysicsSettings;
use renzora::ScriptCtx;

fn moon_gravity(ctx: &mut ScriptCtx) {
    if let Some(mut settings) = ctx.get_resource_mut::<PhysicsSettings>() {
        settings.gravity = Vec3::new(0.0, -1.6, 0.0);
    }
}
```

## Ray casts, shape casts and overlaps

Every query goes through `PhysicsBackends`, which asks whichever physics engine simulates that world. Queries read the world, they never change it.

| Name | Kind | What it is |
|---|---|---|
| `renzora::physics::Cast` | struct | One sweep: `dim`, `shape`, `origin`, `rotation`, `direction` (unit length), `max_distance`, plus filters `exclude`, `include_sensors`, `ignore_origin_penetration` and `collides_with` (a layer mask) |
| `renzora::physics::CastShape` | enum | What a cast sweeps: `Ray`, `Shape(ResolvedShape)`, or `Collider(entity)` (that entity's own collider) |
| `renzora::physics::CastHit` | struct | The first hit: `distance`, `point`, `normal`, `entity` |
| `renzora::physics::CastBatch` | struct | Many casts at once: `casts`, answered index for index in `hits` |
| `renzora::physics::Overlap` | struct | Which colliders a shape held still at `position` overlaps (an explosion's reach, "is this spot free"). `Overlap::new(dim, shape, position)`; same filter fields as `Cast` |
| `renzora::physics::OverlapBatch` | struct | Many overlap queries: `queries`, answered in `hits` as a list of entities each |
| `renzora::physics::PhysicsBackends::cast_one` | function | `cast_one(&World, Cast) -> Option<CastHit>`: one cast |
| `renzora::physics::PhysicsBackends::cast` | function | `cast(&World, &mut CastBatch)`: a batch, cheaper for many |
| `renzora::physics::PhysicsBackends::overlap` | function | `overlap(&World, &mut OverlapBatch)` |
| `renzora::physics::CastLog` | resource | Records casts for debug views while its `enabled` flag is on, up to `CastLog::CAP` (512) between takes; `take()` returns and clears them |

Build a cast with `Cast::ray(dim, origin, direction, max_distance)` or `Cast::shape(dim, shape, origin, rotation, direction, max_distance)`, then narrow it with `excluding(entities)`, `with_sensors(bool)`, `ignoring_origin_penetration(bool)` and `colliding_with(layers)`. A ray hits only solid colliders unless you ask for sensors. A 2D cast reads only the XY of each vector.

```rust
use bevy::prelude::*;
use renzora::physics::{Cast, CastShape, Overlap, OverlapBatch, PhysicsBackends, PhysicsDim, ResolvedShape};
use renzora::ScriptCtx;

fn probe(ctx: &mut ScriptCtx) {
    let me = ctx.entity();
    let Some(from) = ctx.get::<GlobalTransform>().map(|t| t.translation()) else { return };

    let down = Cast::ray(PhysicsDim::D3, from, Vec3::NEG_Y, 10.0).excluding([me]);
    if let Some(hit) = PhysicsBackends::cast_one(ctx.world(), down) {
        info!("{:.2} above {:?}", hit.distance, hit.entity);
    }

    let ball = CastShape::Shape(ResolvedShape::Sphere { radius: 0.3 });
    let sweep = Cast::shape(PhysicsDim::D3, ball, from, Quat::IDENTITY, Vec3::NEG_Z, 5.0);
    let _ahead = PhysicsBackends::cast_one(ctx.world(), sweep);

    let mut nearby = OverlapBatch {
        queries: vec![Overlap::new(PhysicsDim::D3, ResolvedShape::Sphere { radius: 4.0 }, from)],
        hits: Vec::new(),
    };
    PhysicsBackends::overlap(ctx.world(), &mut nearby);
    info!("{} colliders within 4 m", nearby.hits[0].len());
}
```

## Joints

A joint links two bodies. It is an entity of its own: spawn it to connect them, despawn it to break the joint. Joints are runtime only and never saved in a scene.

| Name | Kind | What it is |
|---|---|---|
| `renzora::physics::PhysicsJoint` | component | `body1`, `body2`, `anchor1` and `anchor2` (in each body's local space), `kind`, `compliance` (softness; 0 is rigid) and `collide_connected` (whether the two still collide; default true) |
| `renzora::physics::JointKind` | enum | `Fixed` (welded), `Spherical { twist_axis, swing_limit, twist_limit }` (ball and socket, 3D only), `Revolute { axis, limits }` (hinge), `Prismatic { axis, limits }` (slider), `Distance { min, max }` (rope or rod) |

`PhysicsJoint::new(body1, body2, kind)` anchors at both origins; chain `with_anchors(a1, a2)`, `with_compliance(c)` and `with_collide_connected(bool)`. Angles are radians and axes are local to `body1`. The joint belongs to `body1`'s world.

```rust
use bevy::prelude::*;
use renzora::physics::{JointKind, PhysicsJoint};

fn hinge(world: &mut World, door: Entity, frame: Entity) -> Entity {
    let kind = JointKind::Revolute { axis: Vec3::Y, limits: Some((-1.5, 1.5)) };
    world
        .spawn(PhysicsJoint::new(door, frame, kind).with_anchors(Vec3::new(-0.5, 0.0, 0.0), Vec3::ZERO))
        .id()
}
```

## Vehicles

`renzora::vehicle` makes a model a wheeled vehicle: put a `Vehicle` on the model's root next to its rigid body. Each wheel casts down, pushes with a spring and damper, and grips with its tyre; everything else (pitching, tipping, flying, rolling over) is ordinary physics. Wheels are found by name: an axle named `front` uses the model's parts `front_part1`, `front_part2`, ..., or a single part named exactly `front`.

| Name | Kind | What it is |
|---|---|---|
| `renzora::vehicle::Vehicle` | component | The car's setup. Saved in scenes |
| `renzora::vehicle::VehicleDrive` | enum | Which wheels are driven: `Front`, `Rear` (default), `All` |
| `renzora::vehicle::VehicleControls` | component | This frame's `throttle` and `brake` (0 to 1) and `steer` (-1 left to 1 right). Not saved |
| `renzora::vehicle::VehicleState` | component | Read back: `speed` along the heading (negative in reverse), `wheels_on_ground`, `wheels` found |

`Vehicle` fields: `front_axle` and `rear_axle` (the axle names in the model; front wheels steer), `drive`, `engine_force` and `brake_force` (newtons), `max_speed` and `max_reverse_speed` (m/s), `max_steer_degrees`, `suspension_travel` (metres), `suspension_stiffness` (N/m; 0 works it out from the mass), `suspension_damping` (0 bouncy to 1 no bounce), `grip` (about 1 on tarmac), `wheel_radius` (0 measures it), and `use_input`. With `use_input` on (the default) the car drives from the `move`, `accelerate` and `brake` input actions; turn it off to drive it from a script through `VehicleControls`.

```rust
use renzora::vehicle::{Vehicle, VehicleControls, VehicleState};
use renzora::ScriptCtx;

fn autopilot(ctx: &mut ScriptCtx) {
    if let Some(mut vehicle) = ctx.get_mut::<Vehicle>() {
        vehicle.use_input = false;
    }
    let speed = ctx.get::<VehicleState>().map_or(0.0, |s| s.speed);
    if let Some(mut controls) = ctx.get_mut::<VehicleControls>() {
        controls.throttle = if speed < 15.0 { 1.0 } else { 0.0 };
        controls.steer = 0.2;
    }
}
```

## Scene queries

`renzora::scene_query` is a lighter way to ask "where does this segment first hit something solid?", for crates and plugins that must work with or without physics in the build (particles colliding with the level use it). Physics installs the `SceneQueries` resource; a build without physics has none, and a caller treats that as an empty scene. Rays are batched, and the service needs the world mutably, so run it from an exclusive system.

| Name | Kind | What it is |
|---|---|---|
| `renzora::scene_query::SceneQueries` | resource | The installed service. `cast(&mut World, &mut SceneQueryBatch)` fills one hit per ray; `SceneQueries::new(query)` wraps an implementation |
| `renzora::scene_query::SceneQuery` | trait | What a crate that owns colliders implements: `cast(&self, &mut World, &mut SceneQueryBatch)`. It must leave one entry per ray and never report sensors |
| `renzora::scene_query::SceneRay` | struct | `origin`, `direction` (unit), `max_distance`, `radius` (above zero sweeps a sphere), `planar` (ask the 2D world, in the XY plane) |
| `renzora::scene_query::SceneHit` | struct | `distance`, `point`, `normal` (facing back toward the caster), `entity` |
| `renzora::scene_query::SceneQueryBatch` | struct | `rays` and their `hits`, index for index. Keep one and `clear()` it each frame so nothing is reallocated |

```rust
use bevy::prelude::*;
use renzora::scene_query::{SceneQueries, SceneQueryBatch, SceneRay};

fn sparks_hit_the_level(world: &mut World) {
    let Some(queries) = world.get_resource::<SceneQueries>().cloned() else { return };
    let mut batch = SceneQueryBatch::default();
    batch.rays.push(SceneRay {
        origin: Vec3::new(0.0, 2.0, 0.0),
        direction: Vec3::NEG_Y,
        max_distance: 10.0,
        radius: 0.05,
        planar: false,
    });
    queries.cast(world, &mut batch);
    if let Some(hit) = batch.hits[0] {
        info!("spark lands at {}", hit.point);
    }
}
```

## Collide and slide

`renzora::slide` is the engine's collide-and-slide algorithm as plain maths, for a plugin that moves its own character. You hand it a sweep function; it moves the shape, slides it along what it hits, and probes for ground. It does not move anything: apply `actual_delta` to the `Transform` yourself.

| Name | Kind | What it is |
|---|---|---|
| `renzora::slide::collide_and_slide` | function | `collide_and_slide(sweep, origin, desired_delta, max_slope_deg) -> SlideResult`. `sweep(origin, direction, max_distance)` must ignore the moving body itself and anything it already overlaps at `origin` |
| `renzora::slide::SweepHit` | struct | What your sweep returns: `distance` travelled and the surface `normal` |
| `renzora::slide::SlideResult` | struct | `actual_delta` (the move to apply), `grounded`, `hit_wall` (touched a surface steeper than `max_slope_deg`), `ground_normal` (`Vec3::Y` when airborne) |

```rust
use bevy::prelude::*;
use renzora::physics::{Cast, CastShape, PhysicsBackends, PhysicsDim};
use renzora::slide::{collide_and_slide, SweepHit};

fn walk(world: &World, me: Entity, from: Vec3, wanted: Vec3) -> Vec3 {
    let sweep = |origin: Vec3, dir: Dir3, max: f32| {
        let cast = Cast::shape(PhysicsDim::D3, CastShape::Collider(me), origin, Quat::IDENTITY, *dir, max)
            .excluding([me])
            .ignoring_origin_penetration(true);
        PhysicsBackends::cast_one(world, cast).map(|hit| SweepHit { distance: hit.distance, normal: hit.normal })
    };
    collide_and_slide(sweep, from, wanted, 45.0).actual_delta
}
```

## Writing a physics backend

A plugin can bring its own physics engine. It implements `PhysicsBackend`, adds its systems to the `PhysicsSet`s gated with `physics_backend_selected`, and registers itself with `add_physics_backend`. The engine owns what exists (the scene's components, turned into a `ResolvedCollider` per collider and a `RuntimePhysics` marker per wired-up entity); the backend owns motion and writes poses, `BodyVelocity` and `PhysicsContacts` back. See [Physics Backends](/docs/r1-alpha8/extending/physics-backends) for the full walkthrough.

| Name | Kind | What it is |
|---|---|---|
| `renzora::physics::PhysicsBackend` | trait | `name()`, `caps()` and `cast(&World, &mut CastBatch)` are required. `overlap` (default: finds nothing), `runtime_type_prefixes` (type path prefixes of components it puts on entities, which scene saving drops) and `detach(&mut World, PhysicsDim)` (tear down a world when another backend takes it over) are optional |
| `renzora::physics::AppPhysicsBackendExt` | trait | `app.add_physics_backend(backend)`. The first backend to claim a dimension simulates it until the project picks another; a second registration under the same name is ignored |
| `renzora::physics::PhysicsBackends` | resource | Every registered backend. `selected(dim)`, `default_for(dim)`, `for_dim(dim)`, `iter()`, `is_selected(name, dim)`, `select(name, dim)` (records the choice only), `is_runtime_type(type_path)`, plus the query functions above |
| `renzora::physics::physics_backend_selected` | function | Run condition: `physics_backend_selected("mine", PhysicsDim::D3)` is true while that backend simulates that world, so an unselected backend costs nothing |
| `renzora::physics::Caps` | struct | A bit set of what a backend can do: `DIM_3D`, `DIM_2D`, `TRIMESH`, `JOINTS`, `CCD`, `ROLLING_RESISTANCE`, `MASS_PROPERTIES`, `DOMINANCE`, `SPEED_LIMITS`, `COMBINE_RULES`. `contains`, `union` and `Caps::dim(dim)` combine them. Must include the dimension(s) simulated |
| `renzora::physics::PhysicsSet` | system set | When physics work runs. In `Update`, in order: `Prepare` (engine routes and resolves colliders), `Sync` (backend builds and updates bodies, colliders and joints), `Writeback` (backend writes velocity and contacts), `Read` (engine turns that into script state). `Commands` runs in `PostUpdate` (and again in `FixedUpdate`), where the backend applies `PhysicsCommands` |
| `renzora::physics::RuntimePhysics` | component | The engine has wired this entity up. A backend mirrors every entity that has it, and drops its state when it is removed |
| `renzora::physics::RuntimePhysics2d` | component | The entity belongs to the 2D world, decided once when it was wired up |
| `renzora::physics::ResolvedCollider` | component | The collider ready to build: `shape`, `offset`, `rotation`, `friction`, `restitution`, `sensor`, `layers`, `rolling_resistance`, `density` and the two combine rules. Replaced, never edited, so `Changed<ResolvedCollider>` is the one signal to watch. `ResolvedCollider::new(shape)` gives an authored collider's defaults; `local_aabb()` its local bounds |
| `renzora::physics::ResolvedShape` | enum | Built geometry in local space: `Cuboid`, `Sphere`, `Capsule`, `Cylinder`, `TriMesh(Arc<TriMeshData>)`, `Heightfield(Arc<HeightfieldData>)`, and in 2D `Rectangle`, `Circle`, `Capsule2d`, `Polygon2d(Arc<Vec<Vec2>>)` |
| `renzora::physics::TriMeshData` | struct | `vertices` and triangle `indices` |
| `renzora::physics::HeightfieldData` | struct | A grid of `heights`, `columns` along X by `rows` along Z (`heights[z * columns + x]`), spread over `size`. `point(x, z)` gives one sample's position, `triangles()` the same surface as a `TriMeshData` |
| `renzora::physics::HeightfieldSource` | component | Ready-made heights for a `Mesh` collider, used instead of reading the entity's mesh (the terrain puts one on each chunk) |
| `renzora::physics::PhysicsStats` | resource | What the physics is doing, per world (`d3`, `d2`, or `world(dim)` / `world_mut(dim)`), for the Physics Stats panel |
| `renzora::physics::WorldStats` | struct | One world's line: `backend`, body counts (`dynamic`, `kinematic`, `fixed`, `asleep`), `colliders`, `joints`, `contacts` (filled by the engine), and `step_ms`, `steps` and `extra` label/value lines (filled by the backend) |
| `renzora::physics::PhysicsStatsWanted` | resource | Present while something shows the counts; the engine only counts then. Insert it if you display `PhysicsStats` |

```rust
use bevy::prelude::*;
use renzora::physics::{
    physics_backend_selected, AppPhysicsBackendExt, CastBatch, Caps, PhysicsBackend, PhysicsDim, PhysicsSet,
};

struct MyPhysics;

impl PhysicsBackend for MyPhysics {
    fn name(&self) -> &str {
        "my_physics"
    }
    fn caps(&self) -> Caps {
        Caps::DIM_3D.union(Caps::JOINTS)
    }
    fn cast(&self, _world: &World, _batch: &mut CastBatch) {
        // Answer each cast whose `dim` is D3 by writing `batch.hits[i]`.
    }
}

fn sync_bodies() {}
fn write_back() {}

fn install(app: &mut App) {
    app.add_physics_backend(MyPhysics).add_systems(
        Update,
        (
            sync_bodies.in_set(PhysicsSet::Sync),
            write_back.in_set(PhysicsSet::Writeback),
        )
            .run_if(physics_backend_selected("my_physics", PhysicsDim::D3)),
    );
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_physics_api = { path = "../api/renzora_physics_api" }`, and write `renzora_physics_api::physics::PhysicsBodyData`, `renzora_physics_api::vehicle::Vehicle` and so on. The module names are the same as under `renzora`. See [The renzora Namespace](/docs/r1-alpha8/api/namespace).
