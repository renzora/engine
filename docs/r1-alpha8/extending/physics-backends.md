# Physics backends

Physics is one crate, `renzora_physics`: **Renzora Physics**, the engine's own
physics engine (see [below](#renzora-physics)), simulating both the 3D and the
2D world, and everything that connects it to scenes, scripts and vehicles. The
two meet through a Rust trait, the way a mixer or a scripting language does
(see [Audio backends](./audio-backends.md) and
[Script backends](./script-backends.md), whose shape this mirrors). The trait
is public, so a plugin can bring a different engine and a project can pick it
per world in Project Settings > Physics.

Avian was the engine's backend until 2026-12-01, when it was removed in favour
of Renzora Physics. A project whose settings still name `avian3d` or `avian2d`
runs on Renzora Physics, and the Console says so once.

Physics stays removable: a lean export of a project with no physics leaves the
whole crate out. Renzora Physics ships whenever physics does, including in a
game whose Project Settings pick a plugin's engine.

## Renzora Physics

Renzora Physics is a rigid-body physics engine written for the engine, with its
own collision detection and its own solver and no third-party physics library
underneath. It is `renzora_physics::engine`, in two layers:

| Layer | What it is |
|---|---|
| `engine` (`World`, `Shape`, `BodyDesc`, ...) | plain Rust over `glam`, which never touches the ECS: a `World` runs on its own, in a server, a tool or a test |
| `engine::backend` | the physics backend `renzora`: keeps one world per dimension in step with the scene. `PhysicsPlugin` installs it |

What it does:

- **Shapes**: sphere, capsule, box, cylinder, cone, convex hull, triangle mesh,
  heightfields (as triangles) and endless floors (half-spaces). In 2D:
  rectangle, circle, capsule, polygon (concave ones split into convex pieces),
  and lines and line chains for drawn ground.
- **Broad phase**: a dynamic bounding-volume tree. Only colliders that moved
  look for new pairs, so a level of ten thousand static colliders costs nothing
  per step, and every ray, sweep and overlap searches the same tree.
- **Collision**: separating-axis tests with face clipping for flat-sided
  shapes, so a box resting on the floor is held at its four corners; exact
  tests for spheres against spheres and boxes; GJK for the rest of the round
  shapes; mesh triangles found through a bounding-volume tree, with internal
  edges smoothed so a body sliding across a mesh floor does not catch on the
  seams between its triangles.
- **Solver**: soft contacts and joints with substeps and relaxation, warm
  started from the last step, with friction, restitution and rolling
  resistance. Friction acts once per contact manifold, at the centre of its
  points, held within a round cone of the manifold's whole load, and also
  resists twist about the contact normal through the contact patch's reach (a
  lone point counts as a 1 cm patch), so a box spun flat on the floor or a
  ball spun in place slows on friction alone. Contacts are made slightly
  before shapes touch, so a fast body is caught on the step it would have
  landed. Large steps are coloured and
  solved on several threads; contacts are built on several threads too, each
  pair updating its own points in place.
- **Contact recycling**: a pair whose two shapes have barely moved relative
  to each other since its points were built keeps them, measuring only their
  separations again (Erin Catto's technique from Box2D v3 and Box3D). Most of
  a settling heap's contacts skip collision entirely, and carried points do
  not jitter, which is what lets a heap come to rest and sleep.
  `WorldSettings::recycle_contacts` turns it off; a world with a contact hook
  never recycles, so the hook still sees every contact every step.
  Contacts run at 45 Hz (capped at a quarter of the substep rate), stiff
  enough for a 50-box tower to stand and sleep.
- **Gyroscopic term**: a spinning body keeps its angular momentum, so a thrown
  box wobbles, a spun plate precesses and a body spun about its middle axis
  tumbles (the tennis racket effect). It is one implicit Newton step per
  substep, stable at any spin speed.
- **Joints**: fixed, ball (with swing cone and twist limits), hinge (with
  angle limits and a motor), slider (with distance limits and a motor), and
  rope or rod. Anchors are projected back together every substep, so a long
  chain under a hard swing does not stretch.
- **Continuous collision**: a body with `ccd` set is swept from where it was
  to where it went each step and stopped at the first thing in between, so a
  bullet stops at a thin wall.
- **Sleep**: bodies that come to rest sleep island by island (joined by
  contacts or joints), and wake when something touches them or what they rest
  on moves or goes away. A body can be kept awake (`never_sleep`), or put to
  sleep or woken on command.
- **Mass**: from each collider's volume times its `density`, or a given mass
  shared out between colliders by density. The centre of mass and the
  principal moments of inertia can each be overridden, the inertia carried to
  a moved centre by the parallel-axis theorem.
- **Body limits**: a top linear and angular speed, and `dominance`: in a
  contact between two moving bodies the higher one is not pushed at all, as in
  Rapier's dominance groups.
- **Materials**: friction and restitution combine per pair by rule (average,
  geometric mean, min, multiply, max), the stronger rule winning when two
  colliders disagree, in the order PhysX and Avian use.
- **Forces**: through the centre of mass or at any point in the world, where
  they turn the body too.
- **Queries**: rays, shape casts and overlaps, including sweeping an entity's
  own collider for `move_controller`.
- **Determinism and snapshots**: the same world stepped the same way gives
  bit-identical results, on any number of threads. `World::snapshot` and
  `restore` take the whole simulation and put it back, for rollback.
- **Contact hooks**: a `ContactHook` on the core world sees every contact
  before it is solved and can drop it, change its friction or bounce, or give
  the surface a speed (a conveyor belt).
- **2D**: the same engine with every body locked to the plane. Bodies collide
  whatever their sprites' draw depth. One-way platforms are supported.

It claims `DIM_3D`, `DIM_2D`, `TRIMESH`, `JOINTS`, `CCD`,
`ROLLING_RESISTANCE`, `MASS_PROPERTIES`, `DOMINANCE`, `SPEED_LIMITS` and
`COMBINE_RULES`, and passes the whole conformance suite
([Testing a backend](#testing-a-backend)) with nothing skipped.

Cones, half-spaces, 2D lines, joint motors and contact hooks are in the engine
but not yet in the engine's collider and joint data (`CollisionShapeData`,
`PhysicsJoint`), so a scene cannot ask for them until those grow the fields.

### How accurate it is

`tests/accuracy.rs` holds the engine to the closed-form answers of classical
mechanics, each with a tolerance taken from the integrator's known error
rather than from what the code happened to produce. Run it with
`cargo test --profile dist -p renzora_physics --test accuracy --
--nocapture` to see every measurement next to its expected value.

| Case | Textbook answer | Off by |
|---|---|---|
| free fall, 1 s | y = y₀ − ½gt², less the g·h·t/2 that semi-implicit Euler predicts | matches the predicted error to 1 mm |
| projectile at 45° | range v² sin 2θ / g | 0.3% |
| elastic collision, masses 1 and 3 | v₁′ = −v/2, v₂′ = v/2, momentum and energy kept | 0.000% |
| dead collision, equal masses | both at v/2 | 0.000% |
| box on a 20° slope, μ 0.5 | holds (tan θ < μ) | 0 mm moved |
| box on a 40° slope, μ 0.5 | slides at g(sin θ − μ cos θ) | 0.2% |
| bounce, restitution 0.5 | rebounds to e²h | 2.5% |
| pendulum, 2 m, 5° swing | T = 2π√(I/mgL)(1 + θ₀²/16) | 0.002% |
| box spinning freely near its middle axis | keeps angular momentum and energy, and tumbles | 1.5% and 1.9% |
| rolling ball | 5/7 of the push, then decays at the damping × 2/7 | under 2% (shared suite) |
| rolling resistance 0.05 | slows at 0.05 g / 1.4 | under 15% (shared suite) |
| 50-box tower | stands and sleeps | top sinks 0.3 m (soft contacts under load) and leans 1 cm |

The integrator is the same symplectic (semi-implicit) Euler over substeps that
Box2D, Box3D, Rapier and avian use; the solver is Box2D v3's soft step (Erin
Catto, *Solver2D*, 2024, and *Soft Step*, GDC 2023); the gyroscopic step is
Catto's from *Numerical Methods* (GDC 2015), the one Bullet ships.

One known issue is kept as an ignored test (`a_frictionless_stack_gains_no_sideways_energy`):
ten boxes stacked with no friction slowly gain sideways and spin energy that no
force accounts for. Solving a manifold's points in alternating order cut it by
well over an order of magnitude, and tall stacks with friction sleep before it
shows, but its source is not yet found.

### How fast it is

The shared benchmark scenes, whole frames through the engine, against avian
on the same machine (December 2026, just before avian was removed):

| Scene | Renzora | avian |
|---|---|---|
| pyramid, 210 boxes | 0.49 ms (top moved 11 mm) | 0.69 ms (13 mm) |
| pyramid, 820 boxes | 1.26 ms (49 mm) | 1.15 ms (60 mm) |
| pile, 1000 spheres and boxes | 6.0 ms | 5.0 ms |
| chain, 60 ball joints | 0.53 ms (end 29.1 m out of 30) | 0.85 ms (14.7 m) |
| 2000 rays a frame | 1.08 ms | 1.16 ms |

Run them with `cargo run --profile dist -p renzora_physics --example
physics_bench`, and the engine alone with `--example core_bench`, which also
splits a step's time between the broad phase, the narrow phase (building
and matching points, in place), dropping pairs no longer close, and the
solver's setup, substeps and write-back (`World::timings`, which also counts
the pairs recycled). `core_bench -- --settle` runs a 4000-body heap for half a
minute and reports how much of it is asleep, still, rolling or moving (add
`--no-recycle` to compare without contact recycling). Add `-- --stress` for
the load tests. The tables below predate the contact store (see the list
after them). The step column is the engine's own share of
the frame (`PhysicsStats::step_ms`), the rest being the sync with the scene:

| Scene | Renzora, frame | of which the step | avian (Dec 2026) |
|---|---|---|---|
| tower, 50 boxes | 0.34 ms, stands and sleeps | 0.05 ms | 0.57 ms |
| pyramid, 5050 boxes | 12.2 ms (worst 76) | 8.0 ms | 15.4 ms (worst 122) |
| pile, 4000 bodies | 19.9 ms | 15.3 ms | 23.1 ms |
| pile, 10000 bodies | 66.2 ms (worst 155) | 55.0 ms | 78.6 ms (worst 195) |
| pile, 19200 bodies | 128 ms (worst 282) | 105 ms | 169 ms (worst 693) |

Neither loses a body through the floor in any of them; the largest piles
spread past the edge of their floor on both. About 2000 bodies all moving at
once fit a 60 Hz step; bodies at rest cost nothing once their island sleeps,
and a world entirely at rest skips its step.

What made it this fast, measured on the 4000-body pile:

- **Resident worker threads** (`engine::pool`, a rayon pool of its own of up
  to eight): the narrow phase and the solver used to start OS threads every
  step, which cost more than the work they shared on a 1000-body pile.
- **One L3 cache** (`engine::affinity`): on a CPU with several (a Ryzen 9
  has one per eight-core die), the pool's threads are kept to the largest,
  and a world of 100 or more movable bodies runs its whole step on one of
  them. The solver hands every body between threads many times a step, and
  across two dies each handover is a trip between them: on a 5950X a
  1000-body pile went from about 2.2 ms a step to 1.3, and a 4000-body pile
  from about 7 ms to 2.9. A CPU with one L3 for every core is left alone.
  With the threads sharing a cache, a step shares its substeps out from 800
  contact points rather than 2048, which took the 1000-body pile (around
  2000 points as it settles) on to 1.03 ms.
- **A contact store** (`world::pairs`): every tracked pair in one dense
  array, judged and updated in place on every thread at once, with a key map
  used only to find a pair the broad phase meets again. Pairs used to live in a
  hash map walked bucket by bucket, their new points merged into the old ones
  on one thread with fresh lists every step, and the solver wrote impulses
  back through a hash lookup per contact. On the 4000-body pile (core only)
  the step went from 14.0 ms to 8.5 ms: matching points 2.3 ms to 0.1, the
  write-back 0.9 to 0.3, the broad phase 2.7 to 1.7. The pair tests read one
  compact array per collider rather than each side's collider, tree node and
  body.
- **Sleeping pairs skipped**: a pair whose two sides are both asleep (or one
  asleep and one fixed) is marked dormant by the broad phase, and the solver,
  island waking and sleep passes skip it on that one flag. Waking an island
  walks the sleeping links only on the step something actually touches one;
  it used to build a map of every link in the world every step. A 4000-body
  heap with about 100 bodies still awake went from 1.75 ms a step to 0.8.
  `World::timings` reports the island passes as `islands`.
- **Colours kept between steps**: a contact keeps its solver colour for as
  long as neither body has given that colour to another contact, and only new
  contacts look for one. Contacts are laid out colour by colour, a pair's in
  one run, so building the constraints before the substeps, writing impulses
  back after them and writing the bodies back all run on every thread, a pair
  or a body per task. On the 4000-body pile (core only) setup went from about
  2.2 ms to 1.2 and the write-back from 0.85 to 0.35. Every step is solved in
  colour order, threaded or not, so a step's result never depends on whether
  it was big enough to share out.
- **Four contacts at a time**: within a colour, contacts with one manifold
  and the same number of points are solved in groups of four with SSE, each
  number of the four sitting in one lane (Box3D's layout), and the colours
  with only a few contacts run on one thread instead of costing every thread
  a barrier. On the 4000-body pile the substeps went from about 3.8 ms to
  1.9 (10.7 to 5.4 on one thread) and the whole step from about 10.5 ms to
  7. x86-64 only; elsewhere contacts are solved one at a time as before.
- **A cheaper broad phase**, after Box3D's: a leaf that leaves its fat box
  grows in place with its parents instead of being taken out and put back,
  and the grown part of the tree is rebuilt once a step on one thread while
  the others run the narrow phase. New pairs are looked for around the moved
  leaves on every thread at once, and where two moved leaves meet only one
  of them reports the pair. Existing pairs are judged in the narrow phase's
  own pass rather than a pass of their own. On the 4000-body pile the broad
  phase went from about 2.2 ms to 0.45 and the whole step from about 7 ms to
  5.5.
- **Contacts built once**: a contact solved four at a time is built straight
  into its group of four, restitution runs four at a time too, and the
  write-back reads each pair's results from its lane, so such a contact is
  never laid out as a single constraint at all.
- **Remembered separating faces**: each pair keeps the face (or edge pair)
  that separated or joined its two polyhedra last time (Box3D's SAT cache).
  If that face now shows them apart the test ends there, and if its
  separation moved by less than 1 mm the contact is clipped from it straight
  away, skipping the full search of faces and edge pairs.
- **Islands only when needed**: the sleep pass skips finding islands on a
  step where no awake body has been still long enough to sleep, the waking
  pass skips its walk when nothing is asleep and no kinematic body moves, and
  the two share one list of links when nothing was woken. A collapsing heap
  pays for neither.
- **A lighter sync with the scene**: each frame's contacts are grouped onto
  their entities with a counting sort over lists kept between frames, rather
  than a fresh map and list per entity, and the bodies and colliders the
  scene removed are looked for only on a frame when the counts say something
  was. Together that took about 1 ms off each frame of a collapsing
  4000-body scene in the app (11.0 ms to 10.0) and 7 ms off a 20 000-body one.
- **Fewer passes and barriers**: the substeps skip the barriers after the
  joint passes when there are no joints, after each contact pass when no
  small colour or overflow runs on one thread, and the whole restitution
  pass when nothing in the step can bounce. Colliders are placed once after
  the solve, on every thread, with escaped tree leaves grown in place, and
  the placing before a step skips bodies nothing has moved since. The
  bookkeeping before and after the solve (kinematic targets, spent forces,
  sleep timers, which colliders to place) is one pass over the bodies each
  side instead of several.
- **Contact recycling** (see above): on the settling 4000-body heap with
  rolling resistance 0.02, the narrow phase went from 2.0 ms to 0.4 ms, and
  the heap was asleep (3899 of 4000) after 21 s, where without recycling only
  203 of its bodies were asleep after 30 s.
- **No per-contact allocations**: a manifold's points (at most four) are held
  inline, and the solver keeps its arrays between steps instead of growing
  megabytes of them, page by page, every step.
- **Entity-keyed maps** with Bevy's entity hasher in the sync, rather than SipHash.

A heap of balls and boxes stays awake far longer than one of boxes: an ideal
ball rolls forever, and one still rolling against the heap keeps the whole
island awake. Rolling resistance (see the collider data) brings them to rest.

Still to do: the solver meets at a barrier per colour, so a few hundred bodies
gain little from threads. Finding which pairs to solve and colouring them
still run on one thread (about 0.5 ms on a 4000-body heap). A mostly sleeping
world still walks every pair once a step to judge it (cheap, but
proportional to the whole world rather than its awake part). The four-wide
solve has no ARM (NEON) or WebAssembly version yet. Next: a sleep test that
counts how fast a turning body's surface moves.

It puts no components of its own on entities. Its state lives in the
`RenzoraPhysics` resource, keyed by entity, so nothing of it is ever saved in a
scene, and switching away from it only has to clear that resource.

Everything in the engine that uses physics goes through this API, and nothing
else: the ragdoll and parkour plugins, the navmesh's collider obstacles, `move_controller`,
particle collisions, water buoyancy and the MCP plugin's colliders all work on
whichever backend a project picks. A plugin that wants physics uses
`renzora::physics`.

What it does not do yet, that a game may miss: interpolate a body's drawn
position between fixed steps (a body moves only on each 60 Hz step, so on a
faster display motion can look stepped), split a concave mesh into convex
pieces for a moving body, or run in double precision for very large worlds.

## What each side owns

| | |
|---|---|
| **The engine** (`renzora_physics` + `renzora::physics`) | the components scenes save, routing each entity to the 2D or 3D world, building collider geometry (including reading mesh assets), script actions, the read-back state scripts see, collision events, world settings, collide-and-slide, and the scene queries particles use |
| **The backend** | bodies, colliders, joints, the solver and its clock, contacts, and answering casts and overlaps |

A backend never reads a mesh asset, never decides what a cylinder means in 2D,
never decides when a collision "starts", and never implements a character
controller. Every backend would otherwise repeat that work and get its edge
cases wrong in its own way.

### Renzora components say what exists; the backend owns motion

This is the rule that lets very different engines sit behind one contract. An
engine built on Bevy can keep its state as components and map ours onto its
own; an engine with its own world (Renzora Physics, Rapier, Jolt) keeps a map
from `Entity` to its handles. From above, they look the same.

What the engine writes, and a backend reads:

| Component | Meaning |
|---|---|
| `RuntimePhysics` | the entity is wired up for physics; mirror it |
| `RuntimePhysics2d` | it belongs to the 2D world (decided once, from its ancestry) |
| `PhysicsBodyData` | the body: type, mass, gravity scale, damping, axis locks, `ccd`. Watch `Changed<PhysicsBodyData>` |
| `ResolvedCollider` | the collider, already built: a `ResolvedShape` plus `offset`, `rotation`, friction, restitution, `rolling_resistance`, `sensor` and `layers`. Watch `Changed<ResolvedCollider>`. Honour `rolling_resistance` only if you claim `Caps::ROLLING_RESISTANCE` (a torque of coefficient × load × the rolling body's radius, the larger coefficient of a pair) |
| `PhysicsJoint` | a joint, on an entity of its own, between `body1` and `body2`. Watch `Changed<PhysicsJoint>`; the world is `body1`'s |
| `CollisionShapeData::one_way` | 2D only: keep a contact with this collider only when the other body meets it from the side its entity's up points to. Not part of `ResolvedCollider`; read it from the data |

What removals mean (the engine does the bookkeeping that makes these the only
cases a backend sees):

| Removed | Do |
|---|---|
| `RuntimePhysics` | drop everything of the entity's: body, collider |
| `PhysicsBodyData`, entity still wired | drop the body; its collider stays, as fixed scenery |
| `ResolvedCollider` | drop the collider |
| `PhysicsJoint` | drop the joint. Despawning a joint's entity is how it breaks |

What a backend writes, and the engine reads:

| Component | Meaning |
|---|---|
| `BodyVelocity` | linear and angular velocity, world space. Inserted on every body by the engine; the backend fills it in |
| `PhysicsContacts` | what this body touches right now, as `Contact`s (the other entity, the deepest point, the normal pointing at this body, the normal impulse), rewritten every frame |
| `BodyAsleep` | optional: present while the backend has the body asleep. Only the viewport's physics debugging reads it, to grey sleeping bodies out |
| `PhysicsStats` (resource) | optional: `step_ms` (wall time spent stepping last frame, every fixed step together), `steps`, and `extra`, any lines of your own as label and value. The engine fills the rest of it (backend name, bodies by type, asleep, colliders, joints, touching pairs) for every backend, in `PhysicsSet::Read`, but only while the `PhysicsStatsWanted` resource is present, since counting walks every body each frame. The editor's **Physics Stats** panel inserts it while it is on screen and shows the result, so it reads the same on every engine; anything else that shows the counts inserts it too |

The debug views and the stats panel are shared by every backend because they
read only these: the viewport's Gizmos > Physics switches (contacts,
velocities, simulated shapes, sleeping bodies, queries) draw from
`PhysicsContacts`, `BodyVelocity`, `ResolvedCollider`, `BodyAsleep` and the
`CastLog`, and the panel from `PhysicsStats`. A backend gets all of it by
writing the components above, and never draws or shows anything itself.

Every cast goes through `PhysicsBackends::cast`, which records it in the `CastLog` resource while the viewport's **Queries** debug switch is on, so a backend never logs its own queries.

Contacts are state rather than enter/exit events on purpose: a backend that
missed one event would leave a body "touching" forever, and a set rewritten
every frame cannot drift. The engine diffs it every frame and triggers
`CollisionStarted` and `CollisionEnded` (entity events, with the first
contact on a start), so those mean the same on every backend.

### Collider shapes, layers and rotation

`ResolvedShape` is one of `Cuboid`, `Sphere`, `Capsule` (upright, by radius and
half height), `Cylinder`, `TriMesh` and `Heightfield` in 3D, and `Rectangle`,
`Circle` and `Capsule2d` in 2D. A backend builds it at the entity's world scale,
placed at `offset` and turned by `rotation` relative to the entity (2D reads only
the turn about Z).

`Heightfield` is a grid of heights (`HeightfieldData`: `columns` samples along X
by `rows` along Z, stored row by row, spanning `0..size` from the entity's
origin). Terrain chunks collide as one: it builds and queries far faster than the
same ground as a trimesh. A backend without a native heightfield can build
`HeightfieldData::triangles()` instead, which is the same surface. A mesh
collider whose entity carries a `HeightfieldSource` is resolved from it rather
than from the entity's `Mesh3d`.

`layers` is a `CollisionLayers` pair: the layers a collider is on
(`memberships`) and the ones it collides with (`filters`). Two colliders touch
only when each one's memberships meet the other's filters, which is the rule
most engines use (Rapier's among them), so map it straight across.

### Joints

`JointKind` is `Fixed`, `Spherical` (twist axis, optional swing and twist
limits; 3D only), `Revolute` (axis, optional angle limits), `Prismatic` (axis,
optional distance limits) or `Distance` (min and max). Anchors are in each
body's local space. `compliance` softens the joint's free directions and limits
while the anchors stay pinned; a backend whose joints soften some other way may
leave them rigid. `collide_connected` says whether the two bodies still collide.

A joint can arrive before its bodies are built (a ragdoll spawns them in the
same frame). Keep it pending and build it when they exist.

### When things happen

A backend adds ordinary systems to the `PhysicsSet`s. The step itself is its
own business (Renzora Physics steps in `FixedPostUpdate`); everything here happens
between steps.

| Set | Schedule | Who | What |
|---|---|---|---|
| `Prepare` | `Update` | engine | route new entities, resolve colliders, handle removed data |
| `Sync` | `Update` | backend | create, update and drop bodies, colliders and joints |
| `Writeback` | `Update` | backend | write `BodyVelocity` and `PhysicsContacts` |
| `Read` | `Update` | engine | fill `PhysicsReadState` and `CollisionReadState`, trigger collision events |
| `Commands` | `PostUpdate` | backend | apply `PhysicsCommands` |

Commands are applied in `PostUpdate` because scripts run in `Update` in no fixed
order against these sets. Applying them any earlier would let a force pushed by
a late script miss the next step.

### Commands and settings

Scripts and engine crates push `PhysicsCommand`s into the
`PhysicsCommands` resource. Every backend reads the queue and acts on the
entities in its own world; the engine empties it straight after.

| Command | Meaning |
|---|---|
| `AddForce`, `AddTorque` | act through every step until the next frame's commands land. Pushed every frame it is a steady force at any frame rate; several in one frame add up |
| `AddImpulse`, `AddAngularImpulse` | instantaneous: velocity changes by impulse / mass (or inertia) |
| `SetLinearVelocity`, `SetAngularVelocity` | set outright. A 2D body reads the XY of a linear one and the Z of an angular one |
| `AddForceAtPoint`, `AddImpulseAtPoint` | as `AddForce` and `AddImpulse`, applied at a point in the world, so off the centre of mass they turn the body too |
| `Sleep`, `Wake` | put a body to sleep now (it wakes the usual ways, and at once if what it rests on is still moving), or wake it and what it rests on |
| `Strip` | drop the backend's body and collider while the entity keeps its data. Terrain streams far chunks out this way, and back in by re-inserting their shape |

`PhysicsSettings` (gravity, time scale, substeps, paused) is the engine's, and
every backend applies it in `PreUpdate`. That timing matters: it runs before the
fixed-step loop, so a pause written during one frame stops the very next step,
and the editor never nudges a scene by one tick as it opens.

### Queries

Two, both batched and both answered with read-only access to the world:

- **`cast`** answers `Cast`s: a ray, a `ResolvedShape`, or an entity's own
  collider (placed by the entity's pose; the backend adds the collider's own
  offset and turn), swept along a direction, with an exclusion list, a layer
  filter, a choice about sensors and about shapes already overlapping at the
  start. Build one with `Cast::ray` / `Cast::shape` and the builder methods.
- **`overlap`** answers `Overlap`s: which colliders a shape, held still at a
  pose, touches. It has a default that finds nothing, so a backend can leave it
  for later.

Callers use `PhysicsBackends::cast`, `cast_one` and `overlap`, which route each
query to the backend simulating its world. Read-only (`&World`) is deliberate:
a character controller asks what it hit between sweeps, and holding other
read-only queries open across its casts is only possible because a cast takes
no `&mut`. The engine's own users are collide-and-slide (`move_controller`)
and the particle system's scene queries; the Parkour plugin is the heaviest
user outside it. Collide-and-slide itself is `renzora::slide::collide_and_slide`,
a pure function over a sweep closure, so a plugin moving its own character
reuses the engine's algorithm.

### Scene saving

A backend that keeps components on entities lists their type-path prefixes in
`runtime_type_prefixes` (`"my_engine::"`). Scene saving
leaves them out, since they are rebuilt from the renzora data on load and a
scene carrying them would load only where that backend is installed. Data on an
entity marked `RuntimeOnlyPhysics` (a ragdoll's bones) is left out too, because
it is generated.

## Writing one

```rust
use bevy::prelude::*;
use renzora::physics::*;

struct MyEngine;

impl PhysicsBackend for MyEngine {
    fn name(&self) -> &str { "my_engine" }
    fn caps(&self) -> Caps { Caps::DIM_3D.union(Caps::TRIMESH).union(Caps::JOINTS) }
    fn cast(&self, world: &World, batch: &mut CastBatch) { /* answer the D3 casts */ }
    fn overlap(&self, world: &World, batch: &mut OverlapBatch) { /* optional */ }
    fn detach(&self, world: &mut World, dim: PhysicsDim) { /* drop your whole world */ }
}

pub struct MyPhysicsPlugin;

impl Plugin for MyPhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.add_physics_backend(MyEngine);
        let active = physics_backend_selected("my_engine", PhysicsDim::D3);
        app.add_systems(Update, sync.in_set(PhysicsSet::Sync).run_if(active.clone()));
        app.add_systems(Update, writeback.in_set(PhysicsSet::Writeback).run_if(active.clone()));
        app.add_systems(PostUpdate, apply_commands.in_set(PhysicsSet::Commands).run_if(active));
        // ...and your own step, wherever your engine wants it.
    }
}

renzora::plugin!(MyPhysicsPlugin, Runtime);
```

Gate every system on `physics_backend_selected`, so an unselected backend costs
nothing per frame, and implement `detach` (see below), so it lets go of its world
when the project moves to another. Handle the removals in the table above: an
engine whose state lives on the entity gets most of them for free, and an engine
with its own world does not.

`Caps` is answered honestly, as in audio and networking: `DIM_3D`, `DIM_2D`,
`TRIMESH`, `JOINTS`, `CCD`, `ROLLING_RESISTANCE`, `MASS_PROPERTIES`,
`DOMINANCE`, `SPEED_LIMITS`, `COMBINE_RULES`.

### Testing a backend

`crates/renzora_physics/tests/conformance/` holds the contract as test cases,
written only against renzora's components, actions and commands, so any
backend can be held to the same behaviour. Each case is a
`pub fn name(install: Install)`; `main.rs` runs every one against Renzora
Physics with an `install` that adds nothing, since `PhysicsPlugin` already
brings it. To hold another engine to them, run the cases from an engine
checkout with an `install` that adds your backend and selects it:

```rust
fn my_engine(app: &mut bevy::prelude::App) {
    app.add_plugins(MyPhysicsPlugin);
}

crate::conformance_suite!(my_engine);
```

Each case becomes its own test (`contract::a_falling_body_lands_and_reports_the_contact`,
`bodies::a_dominant_body_is_not_pushed`, ...). A case that needs a cap your
backend does not claim returns early and prints why, so you are held only to
what `caps()` says you do; run with `--nocapture` to see what was skipped.

`bench.rs` beside them has the benchmark scenes (Box2D's pyramid at two sizes,
a 1000-body pile, a 60-link ball-joint chain and 2000 rays a frame), taking the
same kind of `install`.

Each row is the mean and worst time of a whole `app.update()`, the engine's sync
included, plus a stability figure (how far the pyramid's top box moved, how far
the chain stretched), since a fast solver that lets a stack slump has not won
anything. Renzora Physics's are `cargo run --profile dist -p
renzora_physics --example physics_bench`. With `-- --stress` the same
example runs the load
tests instead: a 50-box tower, a 5050-box pyramid and piles of 4000, 10000 and
19200 bodies, each reporting how many bodies fell through the floor (the
solver's failure), how many slid off its edge (a big pile spreading) and how
many are asleep.

The shared suite asks whether a backend does what the engine expects; it does
not ask whether the physics is right. Renzora Physics answers that separately
in `tests/accuracy.rs` ([How accurate it is](#how-accurate-it-is)), and a
plugin engine can copy those cases.

### Several register; the project picks one per world

Unlike audio or networking, where a second mixer would fight the first over one
device, every registered physics backend is kept, because two engines conflict
only if both run. The 3D and 2D worlds are chosen independently, in
**Project Settings > Physics**, which writes `project.toml`:

```toml
[physics]
backend_3d = "my_engine"   # leave it out for the default
backend_2d = "renzora"
```

The default is the first backend registered for that world, which is Renzora
Physics on any build that has it. A name whose plugin is not installed logs a
warning and keeps the default, so a project opened on a machine without the
plugin still has physics. Once the project's choice is applied, the log says
which engine runs each world: `[Physics] running 3D on `my_engine`, 2D on
`renzora``.

**Switching a live world** is `renzora_physics::switch_backend`, and the editor
does it the moment the setting changes: the old backend's `detach` throws away
its bodies, colliders and joints, every entity of that world loses its wiring
markers, every joint is marked changed, and the next frame routes each one to
the new backend as if the scene had just loaded. The play-mode game is its own
process, so it reads the choice from `project.toml` when it starts. One
consequence worth knowing: a terrain chunk that was streamed out is rebuilt by a
switch, and streams out again once the camera is far enough away.

A backend's `detach` must leave nothing running: drop its world and stop its
clock. The engine marks `PhysicsSettings` changed on every switch, which is how
a re-selected backend learns to unpause. After `detach` the engine also removes
every component whose type path starts with one of the old backend's
`runtime_type_prefixes`, from every entity but a resource's, so components a
backend's own types pull in automatically do not stay behind showing stale
numbers in the inspector.

## A backend with a world of its own

An engine that keeps its state outside the ECS, as Renzora Physics does, holds
its world in a resource, maps from `Entity` to body, collider and joint handles,
steps on the fixed clock, and writes dynamic bodies' poses back into their
`Transform`s.
Such a backend needs to get three things right:

- **Teleports are told apart from its own writes.** Record the transform last
  written to each body; a `Transform` that changed and does not match was moved
  by the editor or a script, and the body is placed there.
- **New entities are placed from their local transforms**, composed up the
  hierarchy, not from `GlobalTransform`, which is only propagated in
  `PostUpdate` and still reads identity for a scene spawned this frame.
- **A child body is written relative to its parent's new pose.** A ragdoll's
  bones are each other's children; composing a bone against its parent's
  `GlobalTransform`, which is a step old, would leave every bone a step behind
  the one above it.
