# Physics Backends

Physics is one crate, `renzora_physics`. It holds **Renzora Physics**, the engine's own rigid-body engine, which simulates both the 3D and the 2D world, and everything that connects physics to scenes, scripts and vehicles. The two halves meet through a Rust trait, `renzora::physics::PhysicsBackend`, on the contract layer `renzora_physics_api`. The trait is public, so a plugin can bring a different physics engine and a project can pick it per world.

Physics stays removable: a lean export of a project with no physics leaves the whole crate out (the runtime's `physics_3d` and `physics_2d` features).

## Renzora Physics

Renzora Physics is `renzora_physics::engine`, in two layers:

| Layer | What it is |
|---|---|
| `engine` (`World`, `Shape`, `BodyDesc`, ...) | plain Rust over `glam` that never touches the ECS, so a `World` runs on its own in a server, a tool or a test |
| `engine::backend` | the physics backend named `renzora`: keeps one world per dimension in step with the scene. `PhysicsPlugin` installs it |

It claims every capability (`DIM_3D`, `DIM_2D`, `TRIMESH`, `JOINTS`, `CCD`, `ROLLING_RESISTANCE`, `MASS_PROPERTIES`, `DOMINANCE`, `SPEED_LIMITS`, `COMBINE_RULES`) and steps in `FixedPostUpdate`. It puts no components of its own on entities: its state lives in a resource keyed by entity, so nothing of it is saved in a scene.

In outline: primitive, convex hull, triangle mesh and heightfield shapes (rectangle, circle, capsule, polygon and line shapes in 2D); a dynamic bounding-volume tree broad phase in which only moved colliders look for pairs; soft-step contacts and joints with substeps, warm starting, friction, restitution and rolling resistance; fixed, ball, hinge, slider and distance joints; continuous collision for bodies with `ccd`; sleeping by island; and rays, shape casts and overlaps. The same world stepped the same way gives identical results on any number of threads.

`tests/accuracy.rs` holds it to the closed-form answers of classical mechanics (free fall, projectiles, collisions, slopes, pendulums, rolling), each with a tolerance derived from the integrator's known error:

```sh
cargo test --profile dist -p renzora_physics --test accuracy -- --nocapture
```

`cargo run --profile dist -p renzora_physics --example physics_bench` runs the shared benchmark scenes through whatever backend is installed (add `-- --stress` for the load tests), and `--example core_bench` times the engine alone, phase by phase.

### Projects that named Avian

Avian was removed from the engine. A project whose settings still name `avian3d` or `avian2d` runs on Renzora Physics, and the Console says so once: "this project picked `avian3d`, which was removed from the engine; it runs on Renzora Physics instead".

## What each side owns

| | |
|---|---|
| **The engine** (`renzora_physics` + `renzora::physics`) | the components scenes save, routing each entity to the 2D or 3D world, building collider geometry (including reading mesh assets), script actions, the read-back state scripts see, collision events, world settings, collide-and-slide, and scene queries |
| **The backend** | bodies, colliders, joints, the solver and its clock, contacts, and answering casts and overlaps |

A backend never reads a mesh asset, never decides what a cylinder means in 2D, never decides when a collision "starts", and never implements a character controller. Every backend would otherwise repeat that work and get its edge cases wrong in its own way.

### Renzora components say what exists; the backend owns motion

That rule is what lets very different engines sit behind one contract. An engine built on Bevy can keep its state as components and map Renzora's onto its own; an engine with its own world keeps a map from `Entity` to its handles. From above they look the same.

What the engine writes and a backend reads:

| Component | Meaning |
|---|---|
| `RuntimePhysics` | the entity is wired up for physics: mirror it |
| `RuntimePhysics2d` | it belongs to the 2D world (decided once, from its ancestry) |
| `PhysicsBodyData` | the body: type, mass, gravity scale, damping, axis locks, `ccd`. Watch `Changed<PhysicsBodyData>` |
| `ResolvedCollider` | the collider, already built: a `ResolvedShape` plus offset, rotation, friction, restitution, rolling resistance, sensor flag and `CollisionLayers`. Watch `Changed<ResolvedCollider>` |
| `PhysicsJoint` | a joint (`JointKind`) on an entity of its own, between `body1` and `body2`. Watch `Changed<PhysicsJoint>` |

What removals mean (the engine's bookkeeping makes these the only cases a backend sees):

| Removed | Do |
|---|---|
| `RuntimePhysics` | drop everything of the entity's |
| `PhysicsBodyData`, entity still wired | drop the body; keep its collider as fixed scenery |
| `ResolvedCollider` | drop the collider |
| `PhysicsJoint` | drop the joint; despawning a joint's entity is how it breaks |

What a backend writes and the engine reads:

| Component | Meaning |
|---|---|
| `BodyVelocity` | linear and angular velocity in world space. The engine inserts it on every body; the backend fills it in |
| `PhysicsContacts` | what the body touches right now, as `Contact`s, rewritten every frame |
| `BodyAsleep` | optional: present while the backend has the body asleep. Only the viewport's physics debugging reads it |
| `PhysicsStats` (resource) | optional: the backend's step time and any lines of its own. The engine fills the counts (bodies, colliders, joints, touching pairs) for every backend, but only while `PhysicsStatsWanted` exists, since counting walks every body |

Because they read only these, the viewport's physics debug views and the Physics Stats panel work the same on every backend. Every cast goes through `PhysicsBackends::cast`, which records it in the `CastLog` while the viewport's query debugging is on, so a backend never logs its own queries.

Contacts are **state**, not enter and exit events, on purpose: a backend that missed one event would leave a body "touching" forever, and a set rewritten every frame cannot drift. The engine diffs it every frame and triggers `CollisionStarted` and `CollisionEnded`, so those mean the same on every backend.

### Shapes, layers and heightfields

`ResolvedShape` is `Cuboid`, `Sphere`, `Capsule`, `Cylinder`, `TriMesh` or `Heightfield` in 3D, and `Rectangle`, `Circle` or `Capsule2d` in 2D. A backend builds it at the entity's world scale, placed at the collider's offset and rotation (2D reads only the turn about Z).

A `Heightfield` (`HeightfieldData`) is a grid of heights; terrain chunks collide as one, which builds and queries far faster than the same ground as a triangle mesh. A backend without a native heightfield can use `HeightfieldData::triangles()`, the same surface. A mesh collider whose entity carries a `HeightfieldSource` is resolved from it rather than from its mesh.

`CollisionLayers` is a pair: the layers a collider is on (`memberships`) and the layers it collides with (`filters`). Two colliders touch only when each one's memberships meet the other's filters.

A joint can arrive before its bodies are built (a scene that spawns both in one frame). Keep it pending and build it when they exist.

### When things happen

A backend adds ordinary systems to the `PhysicsSet`s. The step itself is the backend's business; these happen between steps.

| Set | Schedule | Who | What |
|---|---|---|---|
| `Prepare` | `Update` | engine | route new entities, resolve colliders, handle removed data |
| `Sync` | `Update` | backend | create, update and drop bodies, colliders and joints |
| `Writeback` | `Update` | backend | write `BodyVelocity` and `PhysicsContacts` |
| `Read` | `Update` | engine | fill the state scripts read, trigger collision events |
| `Commands` | `PostUpdate`, and `FixedUpdate` | backend | apply `PhysicsCommands` |

Commands are applied in `PostUpdate` because scripts run in `Update` in no fixed order against these sets, and applying earlier would let a force pushed by a late script miss the next step. The set also runs in `FixedUpdate`, after the fixed-update script pass, so what a fixed hook pushes reaches the step that follows that tick. In `PostUpdate` a backend first drops every force it applied last frame (so a force pushed every frame is steady); inside a fixed tick it resets only the bodies that tick gives a new force, or a force set from `on_update` on another body would stall.

### Commands and settings

Scripts and engine crates push `PhysicsCommand`s into the `PhysicsCommands` resource; every backend acts on the entities in its own world, and the engine empties the queue afterwards. The commands are `AddForce`, `AddTorque`, `AddImpulse`, `AddAngularImpulse`, `SetLinearVelocity`, `SetAngularVelocity`, `AddForceAtPoint`, `AddImpulseAtPoint`, `Sleep`, `Wake` and `Strip` (drop the body and collider while the entity keeps its data, which is how terrain streams far chunks out).

`PhysicsSettings` (gravity, time scale, substeps, paused) belongs to the engine; every backend applies it.

### Queries

Two, both batched and both answered with read-only access to the world:

- **`cast`** answers `Cast`s: a ray, a `ResolvedShape`, or an entity's own collider, swept along a direction, with exclusions, a layer filter and choices about sensors and initial overlaps. Build one with `Cast::ray` / `Cast::shape`.
- **`overlap`** answers `Overlap`s: which colliders a shape held still at a pose touches. Its default finds nothing, so a backend can leave it for later.

Callers use `PhysicsBackends::cast`, `cast_one` and `overlap`, which route each query to the backend simulating its world. Read-only is deliberate: a character controller asks what it hit between sweeps, and holding other queries open across its casts works only because a cast takes no `&mut`. Collide-and-slide is `renzora::slide::collide_and_slide`, a pure function over a sweep closure, so a plugin moving its own character reuses the engine's algorithm.

### Scene saving

A backend that keeps components on entities lists their type-path prefixes in `runtime_type_prefixes` (`"my_engine::"`). Scene saving leaves those out, since they are rebuilt from Renzora's data on load and a scene carrying them would load only where that backend is installed. Data on an entity marked `RuntimeOnlyPhysics` (generated bodies) is left out too.

## Writing one

```rust
use bevy::prelude::*;
use renzora::physics::*;

struct MyEngine;

impl PhysicsBackend for MyEngine {
    fn name(&self) -> &str {
        "my_engine"
    }
    fn caps(&self) -> Caps {
        Caps::DIM_3D.union(Caps::TRIMESH).union(Caps::JOINTS)
    }
    fn cast(&self, world: &World, batch: &mut CastBatch) {
        // answer the casts for the worlds you simulate
    }
    fn detach(&self, world: &mut World, dim: PhysicsDim) {
        // drop your whole world for `dim` and stop its clock
    }
}

pub struct MyPhysicsPlugin;

impl Plugin for MyPhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.add_physics_backend(MyEngine);
        let active = physics_backend_selected("my_engine", PhysicsDim::D3);
        app.add_systems(Update, sync.in_set(PhysicsSet::Sync).run_if(active.clone()));
        app.add_systems(Update, writeback.in_set(PhysicsSet::Writeback).run_if(active.clone()));
        app.add_systems(PostUpdate, apply_commands.in_set(PhysicsSet::Commands).run_if(active));
        // and your own step, wherever your engine wants it
    }
}

renzora::plugin!(MyPhysicsPlugin, Runtime);
```

`name`, `caps` and `cast` are required; `overlap`, `runtime_type_prefixes` and `detach` have defaults. Gate every system on `physics_backend_selected`, so an unselected backend costs nothing, and implement `detach` so it lets go of its world when the project moves to another. Answer `caps` honestly: the engine and the conformance suite hold you only to what you claim.

A backend with a world of its own (as Renzora Physics has) must also get three things right:

- **Tell teleports from its own writes.** Record the transform last written to each body; a `Transform` that changed and does not match was moved by the editor or a script, and the body is placed there.
- **Place new entities from their local transforms**, composed up the hierarchy, not from `GlobalTransform`, which is only propagated in `PostUpdate` and still reads identity for something spawned this frame.
- **Write a child body relative to its parent's new pose**, or a chain of bodies parented to each other lags a step per level.

### Testing a backend

`crates/renzora_physics/tests/conformance/` holds the contract as test cases, written only against Renzora's components, actions and commands, so any backend can be held to the same behaviour. Each case is a function taking an `install`; `main.rs` runs every one against Renzora Physics. To hold another engine to them, run the cases with an `install` that adds your backend and selects it:

```rust
fn my_engine(app: &mut bevy::prelude::App) {
    app.add_plugins(MyPhysicsPlugin);
}

crate::conformance_suite!(my_engine);
```

Each case becomes its own test. A case that needs a capability your backend does not claim returns early and says why; run with `--nocapture` to see what was skipped. `bench.rs` beside them has the benchmark scenes, taking the same kind of `install`.

The suite asks whether a backend does what the engine expects, not whether its physics is right; `tests/accuracy.rs` asks that for Renzora Physics, and its cases can be copied.

## Several register; the project picks one per world

Unlike audio or HTTP, where a second backend would fight the first over one device or one session, every registered physics backend is kept: two engines conflict only if both run. `add_physics_backend` refuses only a duplicate name. The 3D and 2D worlds are chosen independently in the project settings, which write `project.toml`:

```toml
[physics]
backend_3d = "my_engine"   # leave it out for the default
backend_2d = "renzora"
```

The default for each world is the first backend registered for it, which is Renzora Physics on any build that has it. A name with no installed backend logs a warning and keeps the default, so a project opened on a machine without the plugin still has physics. The log then says which engine runs each world: ``[Physics] running 3D on `my_engine`, 2D on `renzora` ``.

**Switching a live world** is `renzora_physics::switch_backend(world, dim, name)`, which the editor calls the moment the setting changes: the old backend's `detach` throws away its world, every entity of that world loses its wiring, and the next frame routes each one to the new backend as if the scene had just loaded. The engine marks `PhysicsSettings` changed on every switch, and removes every component whose type path starts with one of the old backend's `runtime_type_prefixes`. The play-mode game is its own process, so it reads the choice from `project.toml` when it starts.

## See also

- [Physics](/docs/r1-alpha8/gameplay/physics): using physics in a game
- [Plugin Bus](/docs/r1-alpha8/extending/plugin-bus): for a physics plugin that offers more than the contract covers
