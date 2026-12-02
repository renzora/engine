# Physics

Add rigid bodies, colliders, joints and forces to your game through the `renzora_physics` API: one set of components for **3D** scenes and **sprite (2D)** scenes alike, simulated by whichever physics engine the project picks.

## Physics engines

Physics is one crate, `renzora_physics`: the API below and **Renzora Physics**, the engine's own physics engine, which simulates both the 3D world and the 2D one. `PhysicsPlugin` is part of the engine's foundation (installed by `add_engine_plugins`) and brings Renzora Physics with it, so physics is available in the editor, in a shipped game, and on the headless server. The two worlds coexist in one app and never touch each other's bodies.

- In the **editor**, the companion `renzora_physics_editor` pauses the simulation at startup so your scene sits still until you press play (both worlds pause and resume together).
- In a **shipped game** the simulation runs immediately.

Another engine can install as a plugin; pick one for each world in **Project Settings > Physics**. Everything on this page works the same on any engine, and the console says which one runs each world once the project has loaded (`3D physics: renzora, 2D physics: renzora`). Avian, the engine's physics until 2026-12-01, was removed; a project that picked it runs on Renzora Physics. Writing your own engine's backend is covered in [Physics backends](../extending/physics-backends.md).

### Which world does an entity go to?

You never pick a world by hand: each entity is routed **once**, when its physics components are first wired up.

- It's a **2D entity** if it has a `Sprite`, sits anywhere under a `Node2d`, or carries the explicit `Physics2d` marker component. Painted tiles and 2D props all hit these rules naturally.
- **Everything else** goes to the 3D world.

`Physics2d` is for the rare 2D physics entity with no visual of its own: an invisible trigger area, or the merged colliders a [tilemap layer generates](/docs/r1-alpha8/editor/tilemap). The 2D world maps the shared shape data onto the plane: **Box** → rectangle (from `half_extents` X/Y), **Sphere** → circle, **Capsule** → 2D capsule, **Cylinder** → circle; a **Mesh** shape has no 2D source geometry and falls back to the fitted box. Of the axis locks, `lock_rotation_z` is the one that matters in 2D (it locks *the* rotation); use it on characters so collisions don't tip them over. Gravity, time scale and substeps from the [world physics settings](#world-physics-settings) apply to the 2D world too (2D gravity is the vector's X/Y).

## Physics components

You author physics with **two serializable, engine-independent components**. They save to scenes as plain data, and the selected physics engine builds its own bodies and colliders from them when the entity becomes active.

- `PhysicsBodyData`: how the body moves (mass, damping, gravity, axis locks, CCD).
- `CollisionShapeData`: the collision geometry, surface properties and layers.

An entity can have either or both. A `RuntimePhysics` marker is added once it is wired up; changing the data at runtime re-applies it, and removing it takes the entity out of the simulation.

### Rigid body: `PhysicsBodyData`

| Body type (editor label) | Behavior |
|---|---|
| **Rigid Body** | Affected by gravity and forces. Has mass, falls, bounces, gets pushed. |
| **Static Body** | Never moves. Floors, walls, immovable scenery. |
| **Kinematic Body** | Code-controlled. Pushes dynamic bodies but ignores forces. Moving platforms, characters. |

| Field | Default | Meaning |
|---|---|---|
| `mass` | `1.0` | Heavier bodies push lighter ones. `0` weighs the body by its colliders' volume times their `density`. |
| `gravity_scale` | `1.0` | `0` = floats, `1` = normal, `2` = double gravity. |
| `linear_damping` | `0.0` | Resists linear motion (drag). |
| `angular_damping` | `0.05` | Resists spin. |
| `lock_rotation_x/y/z` | `false` | Freeze rotation on an axis. |
| `lock_translation_x/y/z` | `false` | Freeze movement on an axis. |
| `ccd` | `false` | **Continuous (CCD)** in the inspector. Sweeps the body between steps so a fast one (a bullet, a thrown ball) can't pass through a thin wall in one step. Costs a little per step, so leave it off for ordinary bodies. |
| `dominance` | `0` | **Dominance** in the inspector, from -127 to 127. When two moving bodies meet, the higher one is not pushed at all, as if infinitely heavy: a player at `1` walks through crates at `0` without slowing. Equal values are ordinary physics. Joints ignore it. |
| `max_linear_speed` | `0` | **Max Speed**: the fastest the body may move, in units a second. `0` is no limit. |
| `max_angular_speed` | `0` | **Max Spin**: the fastest it may turn, in radians a second. `0` is no limit. |
| `never_sleep` | `false` | **Never Sleep**: keep the body (and whatever it rests on or is jointed to) awake when still. For a body a script reads every frame, or a trap that must react the moment something nears it. |
| `center_of_mass` | none | **Custom Center** in the inspector: where the body balances, in its own frame, in place of the centre its colliders give. Low on a car, so it does not roll over in a turn. |
| `inertia` | none | **Custom Inertia**: the principal moments of inertia about the centre of mass, along the body's own axes. Higher turns more sluggishly; a zero moment is left to the colliders. |

A physics engine installed as a plugin may not support the last six; Renzora Physics does.

### Collider: `CollisionShapeData`

| Shape (editor label) | Notes |
|---|---|
| **Box** | Sized by `half_extents` (a `Vec3`). Crates, walls, platforms. |
| **Sphere** | Sized by `radius`. Balls, projectiles. |
| **Capsule** | `radius` + `half_height`. Characters. |
| **Cylinder** | `radius` + `half_height`. Columns, barrels. |
| **Mesh** | Trimesh built from the entity's `Mesh3d` once the mesh asset loads. On an entity with no mesh of its own, such as an imported model's root, every mesh under it is merged into one trimesh, so a whole level is made solid by one component that saves with the scene. Size fields don't apply. |
| **Polygon** | A 2D outline of any shape, concave ones included, from `points` (a list of `Vec2`, relative to `offset`). Solid inside, not just its edge. Switching a shape to Polygon starts it as its box. Edited in the 2D view (see [The 2D View](/docs/r1-alpha8/editor/2d-view#colliders)). In a 3D world it collides as the thin box around the outline. Fewer than three points collide as the box. |

| Field | Default | Meaning |
|---|---|---|
| `offset` | `0,0,0` | Local offset of the shape from the entity origin. |
| `rotation` | none | Turn of the shape about its offset point (shown in degrees in the inspector). A capsule lying along a bone, or a box set at an angle, without a child entity to hold the turn. Not used by Mesh shapes. |
| `friction` | `0.5` | `0.0` (ice) to high (grippy). |
| `restitution` | `0.0` | Bounciness: `0.0` (no bounce) to `1.0` (full bounce). |
| `rolling_resistance` | `0.02` | **Rolling Resistance** in the inspector. How much the surface resists rolling, and a ball twisting in place on it (a spun coin): a ball on it slows by about this times gravity (divided by 1.4 for a solid ball), so the default `0.02` stops one rolling at 2 m/s in about fourteen seconds and `0.05` in about six. At `0.0` only damping slows a ball and it rolls far longer than a real one would, and one still rolling against a pile keeps the whole pile awake (and costing a full step). A pair uses the larger value of the two. Colliders saved before this default existed read as `0.0`, so old scenes behave as they did. A plugin's physics engine may ignore it. |
| `density` | `1.0` | Mass per unit volume. Weighs a body whose `mass` is `0`; with a mass set, shares it between the body's colliders, so a hammer's dense head is the heavy end. |
| `friction_combine` | Average | **Friction Combine**: how this collider's friction meets another's: Average, Geometric Mean, Min, Multiply or Max. When two colliders disagree the one later in that list wins, so ice set to Min stays slippery against anything. |
| `restitution_combine` | Average | **Restitution Combine**: the same for bounce. A trampoline set to Max bounces whatever lands on it. |
| `is_sensor` | `false` | Pass-through trigger: detects overlap without blocking. |
| `one_way` | `false` | **One-Way (2D)** in the inspector. A platform you jump up through and land on: it only blocks what comes down onto it from the side its entity's up points to. Turn the entity to change that side. 2D only; a 3D collider ignores it. |
| `collision_layers` | layer 0 | **Layers** in the inspector. The layers this collider is on, one bit per layer (32 of them). |
| `collides_with` | all | **Collides With** in the inspector. The layers it collides with. |

> A **Mesh** collider is a concave trimesh and is best used on **static** geometry. For moving bodies prefer a primitive shape (box/sphere/capsule/cylinder).

#### Collision layers

Two colliders touch only when **each** is on a layer the other collides with, so either side can opt out. Put the player on layer 1 and pickups on layer 2, then untick layer 1 from a ghost wall's **Collides With** to let the player through while everything else still bumps into it. The inspector shows layers 0 to 7 as checkboxes; the other 24 are there for code to use and survive editing.

## Joints

A **joint** ties two bodies together. It lives on an entity of its own (`PhysicsJoint`), so a body can have any number of them, and despawning the joint's entity is how a joint breaks. Joints are built at runtime by code (a ragdoll, a door, a rope), not saved in scenes.

| Kind | What the bodies can do |
|---|---|
| `Fixed` | Nothing: welded together. |
| `Spherical` | Turn any way about the anchor (a ball and socket), optionally within a cone (`swing_limit`) and a twist limit. 3D only. |
| `Revolute` | Turn about one axis only (a hinge), optionally between two angles. In 2D it turns about Z. |
| `Prismatic` | Slide along one axis only, optionally between two distances. |
| `Distance` | Stay between `min` and `max` apart (a rope or a rod), otherwise free. |

Each joint has an anchor on each body (in that body's local space), a `compliance` (0 = rigid; higher bends further while the anchors stay together), and `collide_connected` (whether the two bodies still collide with each other).

```rust
use renzora::physics::{JointKind, PhysicsJoint};

// A lamp hanging from a ceiling hook on a 2 m chain.
commands.spawn(
    PhysicsJoint::new(hook, lamp, JointKind::Distance { min: 0.0, max: 2.0 })
        .with_collide_connected(false),
);
```

[Ragdolls](/docs/r1-alpha8/scripting/ragdoll) build their skeletons out of spherical joints this way.

## Vehicles

A **Vehicle** turns a model into a car the physics engine drives. Each wheel casts down to the ground and pushes on the body: its suspension (a spring and a damper) holds the car up, and its tyre pushes it along, brakes it and grips sideways, never harder than the wheel is pressed down. Everything else comes from the physics engine: the car pitches over a crest, tips off an edge, flies, lands and can roll over. No script is needed.

To make one:

1. Give the model a **Physics Body** (Rigid Body, with its real mass, and **no** rotation locks) and a Box **Collision Shape** around the body. Keep the box's bottom above the axles, like a real car's floor: the wheels hold the car up, and a box reaching down to the tyres catches on every bump.
2. If each axle's two wheels are one part, right-click each axle in the Hierarchy and choose **Separate Parts** (see [Assets](/docs/r1-alpha8/editor/assets)).
3. Add a **Vehicle** and pick the **Front Axle** and **Rear Axle**. The lists show the parts whose wheels were separated.

In the Vehicle card the forces, speeds and steering are in an **Engine** group, and the suspension, grip and wheel radius in **Suspension**.

| Field | Default | Meaning |
|---|---|---|
| **Front Axle** / **Rear Axle** | none | The axles' names. Their wheels are the parts named `<axle>_part1`, `<axle>_part2`, ...; a part named just `<axle>` is one wheel. The front wheels steer. |
| **Drive** | Rear | Which wheels the engine turns: Front, Rear or All. |
| **Engine Force** | 12000 N | The engine's push at full throttle, shared by the driven wheels. |
| **Brake Force** | 15000 N | The brakes' push at full pedal, shared by every wheel. |
| **Top Speed** / **Reverse Speed** | 50 / 12 m/s | |
| **Steering** | 32° | Full lock. Less at speed. |
| **Suspension Travel** | 0.2 m | How far each wheel moves up and down from where the model puts it. |
| **Stiffness** | 0 (auto) | Spring stiffness in N/m. Zero works it out from the mass so the car sits with its wheels where the model put them. |
| **Damping** | 0.5 | 0 is bouncy, 1 settles without bouncing at all. |
| **Grip** | 1.2 | The tyres' friction. Lower slides more. |
| **Wheel Radius** | 0 (auto) | Zero measures it from the wheels. |
| **Drive With Input** | on | Drive it from the input actions. |

With **Drive With Input** on, `move` drives it (W/S or the arrows for throttle, brake and reverse, A/D, the arrows or the left stick to steer), and the `accelerate` and `brake` actions add the gamepad triggers, as far as they are squeezed. Hold brake when stopped to reverse.

Turn it off to drive the car from a script. A Rust script writes `renzora::vehicle::VehicleControls` (`throttle` and `brake` 0 to 1, `steer` -1 to 1) on the vehicle's entity, and reads `VehicleState` (`speed` in m/s, negative in reverse, and how many wheels are on the ground).

The wheels steer, spin and move with their suspension by themselves. Each spins about its own axle and centre, measured from the surface of its tyre and rim (by area, so a simplified mesh measures the same as the full detail), so a wheel the model poses slightly turned or tilted, or whose origin is off its axle, rolls true. The measured size is the tyre's too, unless **Wheel Radius** is set. Every wheel starts pointing straight ahead, even when the model poses its front wheels turned. A wheel follows the ground while its tyre grips; throttle spins a driven wheel up when the tyre slips or the car is stuck or in the air, and the brakes lock it. A piece of a wheel part that sits off its axle, such as a brake caliper, steers and rides the suspension with the wheel but does not spin.

## Adding physics in the editor

Select an entity, then in the **Inspector** use **Add Component**:

1. Add a **Physics Body** (inserts `PhysicsBodyData`). This also drops in a default **Collision Shape** automatically, auto-fitted to the entity's mesh bounds, unless the entity (or one of its children) already has one, so compound bodies built from child shapes are left alone.
2. Optionally adjust the **Collision Shape** (`CollisionShapeData`): pick a different shape from its dropdown, turn it, set its layers, or add more shapes on child entities for a compound body.

The collision-shape card has an **Edit** toggle (collider edit mode) that hides the transform gizmo so you can resize/move the collider directly. In the **2D viewport** the same toggle shows a green collider frame with eight drag handles: drag a handle to resize (boxes resize from the grabbed edge; circle and capsule radii resize about the centre), drag inside the shape to move its offset, for example to shrink a tree object's collider down to its trunk base. Each gesture is one undo step. While the toggle is on, clicks edit the collider instead of selecting/moving sprites; toggle it off to get the normal picker back.

## World physics settings

Global simulation settings live in `PhysicsPropertiesState`, edited from the editor's physics controls. They are world-level (not per-entity) and are **not** exposed to scripts.

| Setting | Default | Notes |
|---|---|---|
| Gravity preset | **Earth** | Earth `-9.81`, Moon `-1.62`, Mars `-3.72`, Jupiter `-24.79`, Zero-G `0`, or Custom (m/s² on Y). |
| Gravity vector | `0, -9.81, 0` | Set directly for arbitrary directions; switches the preset to Custom. |
| Time scale | `1.0` | Slows or speeds the whole simulation. |
| Substeps | `6` | Solver substeps per step (higher = more stable, more cost). |

## Scripting physics

Physics script helpers don't talk to a physics engine directly: they push `ScriptAction`/`ScriptCommand` events that `renzora_physics` turns into commands for whichever engine simulates the **script's own entity**. The named helpers are sugar over those verbs.

### Forces and velocity

| Function | Effect |
|---|---|
| `apply_force(x, y, z)` | Applies a force for the current frame (cleared every frame: call it each `on_update`, or each `on_fixed_update`, for a sustained push). |
| `apply_torque(x, y, z)` | The same for spin: a torque about each world axis for the current frame. |
| `apply_impulse(x, y, z)` | Sets the body's linear velocity to this value, as a kick. (Kept as it always was, so existing scripts behave the same; it is not a true impulse.) |
| `apply_angular_impulse(x, y, z)` | Spins the body by an instantaneous angular impulse. |
| `set_velocity(x, y, z)` | Directly sets the linear velocity. |
| `set_linear_velocity(x, y, z)` | Alias for `set_velocity` (registered by the physics extension). |
| `set_angular_velocity(x, y, z)` | Directly sets the spin, in radians per second about each world axis. |
| `set_gravity_scale(scale)` | Adjusts this body's gravity scale at runtime. |
| `move_controller(x, y, z)` | Kinematic collide-and-slide move (see below). |

```lua
-- thruster.lua (Dynamic rigid body)
function on_update()
    -- continuous upward push while held; re-applied every frame
    if is_key_pressed("Space") then
        apply_force(0.0, 50.0, 0.0)
    end

    -- instantaneous velocity change (a "jump kick")
    if is_key_just_pressed("E") then
        apply_impulse(0.0, 10.0, 0.0)
    end

    -- spin like a top
    if is_key_just_pressed("R") then
        set_angular_velocity(0.0, 10.0, 0.0)
    end
end
```

Physics steps on a fixed clock, so a push that must not depend on the frame rate belongs in `on_fixed_update`. It is applied before the step that follows it:

```lua
-- hover.lua (Dynamic rigid body)
function on_fixed_update()
    -- the same lift every step, at any frame rate
    if is_key_pressed("Space") then
        apply_force(0.0, 50.0, 0.0)
    end
end
```

Read held keys there, not `is_key_just_pressed`: input is sampled once per frame, so an edge can land in two steps or none. See [Every frame, or every fixed step](/docs/r1-alpha8/scripting/overview#every-frame-or-every-fixed-step).

Bodies are drawn where the last physics step put them; they are not yet interpolated between steps, so on a display faster than the physics rate (60 Hz by default) fast motion can look slightly stepped.

> **2D bodies:** the force and velocity functions route to the entity's own world automatically. On a 2D body they apply the X/Y of a linear vector and the Z of a spin, so the same script works on a sprite. `move_controller` is 3D-only for now; drive 2D characters with `set_velocity` (lock rotation on the body so collisions don't spin it).

### Kinematic character movement

For a **Kinematic Body** character, use `move_controller(dx, dy, dz)` (Lua). It performs a **collide-and-slide** sweep of the collider by that delta, stops at walls, slides along them, and updates the grounded state. Under the hood it fires the `kinematic_slide` action.

```lua
-- character.lua (Kinematic Body with a capsule collider)
function props()
    return {
        speed   = { value = 5.0, hint = "Move speed (units/s)" },
        gravity = { value = 18.0, hint = "Fall acceleration" },
        _vy     = { value = 0.0,  hint = "Internal: vertical velocity" },
    }
end

function on_update()
    -- horizontal from input axes
    local dx = input_x * speed * delta
    local dz = input_y * speed * delta

    -- simple gravity / ground handling
    local grounded = get("PhysicsReadState.grounded")
    if grounded then
        _vy = 0.0
        if is_key_just_pressed("Space") then
            _vy = 7.0
        end
    else
        _vy = _vy - gravity * delta
    end

    move_controller(dx, _vy * delta, dz)
end
```

The slide accepts an optional `max_slope` (degrees, default `55`) when called as a raw action:

```lua
action("kinematic_slide", { x = dx, y = dy, z = dz, max_slope = 45.0 })
```

### Reading physics state

Per-entity physics is mirrored into a reflect-readable `PhysicsReadState` component, refreshed every frame. Read it with `get("PhysicsReadState.<field>")`.

| Read | Type | Meaning |
|---|---|---|
| `get("PhysicsReadState.grounded")` | bool | Standing on ground. For a kinematic body moved with `move_controller`: a downward sweep found ground this frame (within `max_slope`). For a rigid body: something is holding it up from below at 45° or flatter. |
| `get("PhysicsReadState.velocity")` | vec3 | Linear velocity (world space). |
| `get("PhysicsReadState.speed")` | float | Magnitude of `velocity`. |
| `get("PhysicsReadState.ground_normal")` | vec3 | Contact normal of the last ground hit (`0,1,0` when airborne). |

For touch/overlap, the `is_colliding` context global is `true` whenever the entity has any active collision this frame:

```lua
function on_update()
    if is_colliding then
        print_log("touching something")
    end
end
```

`CollisionReadState` (`entered`, `exited`, `entered_name`, `exited_name`, `colliding`) reports the frame a contact began or ended. A text script reads it like any other reflected component, for example `get("CollisionReadState.entered")`, and checks it each frame in `on_update`.

> On a kinematic body `grounded` and `ground_normal` are written by the kinematic slide, so they change only for entities you drive with `move_controller`. On a rigid body they come from its contacts every frame, on any physics engine, and stay true while it sleeps on the floor.

### Collision events in Rust

Engine code and Rust scripts can observe collisions directly. The engine triggers `CollisionStarted` and `CollisionEnded` on each body as contacts begin and end, whichever engine is simulating. A start carries the first contact: where it is, the normal pointing at the body, and how hard the two met (the normal impulse, which spikes on a landing; useful for impact sounds).

```rust
use renzora::physics::{CollisionStarted, PhysicsContacts};

app.add_observer(|hit: On<CollisionStarted>| {
    let c = hit.contact;
    if c.impulse > 5.0 {
        info!("{:?} hit {:?} hard at {}", hit.entity, hit.other, c.point);
    }
});
```

`PhysicsContacts` on a body lists everything it touches right now, with the same detail.

### Casting and overlap queries from Rust

`PhysicsBackends::cast` / `cast_one` sweep a ray, a shape, or an entity's own collider through the world, and `PhysicsBackends::overlap` asks which colliders a shape touches where it stands. Both take `&World`, so an exclusive system or a command closure can call them, and both go to whichever engine simulates the world you ask about.

```rust
use renzora::physics::{Cast, PhysicsBackends, PhysicsDim};

let hit = PhysicsBackends::cast_one(
    world,
    Cast::ray(PhysicsDim::D3, eye, Vec3::NEG_Y, 10.0).excluding([me]),
);
if let Some(h) = hit {
    info!("ground {} below, normal {}", h.distance, h.normal);
}
```

### What is *not* a script function

These appear in older docs or the internal `ScriptCommand` enum but have **no named text-script binding**. Don't call them, they won't resolve:

- `raycast`, `raycast_down`: there is no raycast text function (cast from Rust instead, above).
- `apply_impulse_to`, `find_entity_by_name`: no such helpers.
- `collisions_entered`, `collisions_exited`, `active_collisions`: these counters don't exist; use the `is_colliding` global or `CollisionReadState`.
- `on_collision`: there is **no collision lifecycle hook** for text scripts. Text scripts poll `CollisionReadState` (`entered` / `exited`) instead; collision *events* exist only for Rust, as `CollisionStarted` / `CollisionEnded`.

## Related

- [Parkour & Traversal](/docs/r1-alpha8/scripting/parkour): a character controller that owns movement outright, adding vaults, mantles, ledge hangs, ladders, wall runs and swings on top of the same collide-and-slide primitive
- [Ragdoll](/docs/r1-alpha8/scripting/ragdoll): skeletons built from bodies and spherical joints
- [Scripting Overview](/docs/r1-alpha8/scripting/overview): how scripts attach and run
- [Physics backends](/docs/r1-alpha8/extending/physics-backends): plugging in another physics engine
