# Particles

Fire, smoke, sparks, magic, confetti: anything made of many small moving pieces is a particle effect. In Renzora an effect is a `.vfx` file in your project. You build it in the **Particles** workspace, then place it in a scene as many times as you like. Every copy plays the same file, so improving the file improves every fire in your game at once.

Effects work in 3D and 2D scenes, play in the editor while you work, and play the same way in your exported game.

## Place a ready-made effect

The quickest way to see particles is the built-in campfire:

1. Open the **Add Entity** menu and choose **Effects > Particle System**.
2. A new entity called **Particle System** appears, already playing a campfire.
3. Move it where you want it, like any other object.

The effect has no solid shape to click, so the viewport draws a small orange sparkle icon at its origin. Click the icon to select it. While it is selected, the viewport also outlines where its particles are born (a sphere, cone or box) and anything they bounce off.

## Make your own effect

1. In the **Assets** panel, open the create menu and choose **Particle Effect**.
2. A gallery of starting points opens. Pick one.
3. Renzora writes a new `.vfx` file into the folder you have open in the Assets panel (or into `effects/` if none is open), and switches to the **Particles** workspace with it ready to edit.

![The New Particle Effect gallery with its template cards](/docs/r1-alpha9/images/particles-gallery.png)

The templates in the gallery:

| Template | Group | What it is |
|---|---|---|
| Blank 3D | Start | One emitter spraying soft dots from a small sphere |
| Blank 2D | Start | One emitter for a 2D scene, measured in pixels |
| Campfire | 3D | Bright flames with embers drifting off them |
| Realistic Fire | 3D | A log fire in five layers: flame tongues, smoke, embers and glowing coals |
| Water | 3D | A jet filling an invisible tank, whose particles push on each other like a liquid |
| Pouring Water | 3D | A jet of the same liquid that lands on your level and runs downhill |
| Gas Fire | 3D | Fire simulated as gas, with flames that lick and break off; see **Gas** in the emitter settings |
| Gas Smoke | 3D | A column of thick smoke simulated as gas, shaded by the sun and by itself |
| Wind Dust | 3D | Dust and leaves that go where the scene's Wind blows them |
| Sparks Burst | 3D | A single burst of stretched sparks falling under gravity |
| Smoke | 3D | Slow, swirling puffs that grow and fade |
| Confetti | 2D | Spinning paper that bursts up and tumbles down |
| Magic Sparkles | 2D | Twinkling stars around a point |
| GPU Stress | GPU | 200,000 sparks at once, to show what the graphics card can carry |

Pick the one closest to what you want and change it, rather than starting blank. It is faster to turn smoke into steam than to build steam from nothing.

To put your effect in a scene, drag the `.vfx` file from the Assets panel into the viewport. You get a new entity playing it, standing on the ground in a 3D scene or on the plane in a 2D one.

## The Particle System component

Select an effect in the scene and the Inspector shows its **Particle System** component.

| Field | What it does |
|---|---|
| Effect | Which `.vfx` file this entity plays. Drag a different one onto the slot to swap it. |
| Pencil button | Opens the effect in the Particles workspace. For a built-in effect such as the default campfire, it opens the template gallery instead, so you get your own copy to change. |
| Playback | **Play**, **Pause**, **Stop** (clears every particle) and **Restart**, with the current state beside them. |
| Speed | How fast the effect runs. `0.5` is slow motion, `2` is double speed. |
| When Finished | What happens when an effect that does not loop reaches its end: **Keep** it, **Deactivate** it, or **Despawn** the entity. Despawn is the right choice for an explosion that should clean itself up. |

## The Particles workspace

Double-click a `.vfx` in the Assets panel, or press the pencil button in the Inspector. The editor switches to the **Particles** workspace, which has three panels:

- **Effect Preview** (top left): the effect playing on its own, away from your scene.
- **Emitter Settings** (below it): the effect as a whole and the emitter you are editing.
- **Effect Graph** (the large area on the right): what the particles do, as a node graph.

![The Particles workspace with Realistic Fire open: Effect Preview top left, Emitter Settings below, the Effect Graph on the right](/docs/r1-alpha9/images/particles-workspace.png)

Every change shows up straight away in the preview and in every scene entity using the file, before you save. Press `Ctrl+S` to save the file. Edits go on the undo history, so `Ctrl+Z` takes them back.

### Effect Preview

The bar over the preview has:

- **Backdrop**: what the effect is shown against, so you can check it on dark and light backgrounds.
- **Speed**: slow the preview down to study fast effects like sparks.
- **Move**: moves the emitter around, to check how trails and smoke react to a moving source (a torch carried by a character, for example).
- **Restart**: plays the effect from the beginning.
- The **...** button: **Loop** the preview, and **Restart on Edit** so each change replays from the start.

### Emitters

An effect is made of one or more **emitters**. Each emitter is one layer of the effect: in Realistic Fire, the flames, the smoke, the embers and the coals are separate emitters, each with its own look and behaviour.

The emitters appear as tabs along the top of the graph. Click a tab to edit that emitter. Click **+ Emitter** to add another. Right-click a tab to **Rename**, **Duplicate** or **Delete** it.

### Emitter Settings

The Emitter Settings panel is split into sections.

**Effect** applies to the whole file:

| Setting | What it does |
|---|---|
| Name | The effect's name |
| Dimension | **3D** or **2D**. 2D effects are measured in pixels. |
| Duration | How long one run of the effect lasts, in seconds |
| Looping | Start again when it reaches the end. Turn this off for one-off effects like explosions. |

**Emitter** applies to the tab you are on:

| Setting | What it does |
|---|---|
| Enabled | Switch this layer off without deleting it |
| Capacity | The most particles this emitter can have alive at once |
| Backend | **Auto**, **CPU** or **GPU**. Auto picks for you; large emitters run much faster on the GPU. **Running On** shows which one is actually in use. |
| Space | **Local** particles move with the entity. **World** particles stay where they were born, so a moving torch leaves a trail of smoke behind it. |
| Seed | Changes the random pattern while keeping the same look |

**Fluid** makes the particles push on each other like a liquid, so they pour, splash and fill a space instead of falling through each other. It works in 3D effects and needs the GPU. The liquid is drawn as one smooth surface you can see through, in the particles' colour. Turn **Liquid Surface** off to see the particles themselves.

| Setting | What it does |
|---|---|
| Enabled | Turn the liquid on |
| Particle Radius | How much room each particle takes. Halving it needs eight times the particles to fill the same space. |
| Stiffness | How firmly the liquid resists being squashed. Lower is springier. |
| Viscosity | How thick it is: near 0 for water, near 1 for honey |
| Surface Tension | How strongly it holds together in drops and strands |
| Iterations | Higher keeps a deep pool from squashing, and costs more |
| Substeps | Higher keeps fast or small liquids steady, and costs more |
| Liquid Surface | Draw the liquid as one surface instead of as particles |
| Clarity | How deep you can see into it, in metres, before it takes on its own colour |
| Cloudiness | 0 for clean water, 1 for milk, mud or paint |
| Refraction | How much things behind it bend. 1 is water. |
| Roughness | How blurred its reflections are |
| Smoothing | How much the particles are blended together. Too little looks lumpy, too much loses small drops. |

Give the liquid something to land on with a **Collide** node in the graph. **Collide Scene** makes it run over your level: anything with a collider that does not move, within 48 metres of the emitter. It passes through things that move, such as crates and characters. A Plane gives it a flat floor, and a Box set to **Inside** gives it a tank. Set the emitter's **Space** to **World** if the tank will turn or move: the liquid then sloshes and stays level like water in a container, while in **Local** space it is fixed to the tank and gravity turns with it. The preview does not show your level, so a liquid with Collide Scene lands on a flat floor there.

**Render** decides what each particle looks like: a **Texture** (with **Sheet Columns** and **Sheet Rows** for a flipbook animation), how it **Blends** with what is behind it (**Additive** for glowing fire and magic, **Alpha** for smoke and dust), which way it **Faces** (towards the camera, along its direction of travel, or as a **Ribbon** trail), and whether it **Casts Shadows**. A particle can also be a small 3D model instead of a flat sprite, for debris or leaves.

**Light** makes the effect light up the scene around it: **Off**, one light **Per Emitter**, or lights on the **Brightest Particles**. A campfire that actually lights the ground looks far more convincing.

**Sub-Emitters** start another emitter from this one's particles: **On Birth**, **On Death** or **Every Interval**. Fireworks are the classic use: a rocket particle that bursts into sparks when it dies.

### Effect Graph

The graph says how each particle is born, how it moves and how it changes over its life. Every emitter ends in a **Particle Output** node, and the nodes you connect into it decide the particle's position, speed, size, colour and lifetime.

To add a node, click **+ Add Node** or right-click empty space in the graph, then type to search. Drag from a node's output to another node's input to connect them. If something is wrong, the node with the problem gets a red warning icon that tells you why.

The nodes come in groups:

| Group | Use it for |
|---|---|
| Shape, Shape 2D | Where particles are born: a sphere, cone, box or rectangle |
| Input | Facts about the particle, such as its age or how far through its life it is |
| Random | Random directions, colours and values, so particles are not identical |
| Curve | Changes over the particle's life, such as shrinking or fading out |
| Force | Drag, wind, speed limits, gravity wells, attractors and orbits |
| Collision | Making particles bounce off a floor, a box or a sphere |
| Math | Combining values when you need more control |

Hover a node in the search list to read what it does.

### Changing a value over time

Right-click a value field on a node and choose **Animate**. The field turns the accent colour and gets keys on the **Timeline** panel, so the value changes over the effect's duration. Right-click it again for **Remove Animation**. Use this for a fire that flares up and then dies down.

## Pushing smoke and particles aside

Add a **Particle Pusher** component to anything that should shove effects out of its way: a character, a car, a ball. Drag it through a fire and the flames and smoke part round it and close behind; embers, sparks, dust and leaves are swept along. It works while you move things in the editor, too.

| Field | What it does |
|---|---|
| Radius | The size of the sphere, in metres. It grows with the object's scale, and the default fits the built-in sphere shape. |

An effect feels the eight nearest pushers. Hide the object or switch the component off to stop it.

## Controlling effects from a script

A Rust script can play, stop and burst an effect, and spawn new ones. The types live in `renzora::particles`.

Trigger an effect that is already in the scene, for example a muzzle flash on a gun:

```rust
use bevy::prelude::*;
use renzora::particles::ParticlePlayback;
use renzora::ScriptCtx;

fn update(ctx: &mut ScriptCtx) {
    let fire = ctx.world().resource::<ButtonInput<MouseButton>>().just_pressed(MouseButton::Left);
    if fire {
        if let Some(mut playback) = ctx.get_mut::<ParticlePlayback>() {
            playback.restart();
        }
    }
}

renzora::script!(update);
```

Spawn a one-off effect that removes itself when it ends:

```rust
use bevy::prelude::*;
use renzora::particles::{ParticlePlayback, ParticleSystem};

fn spawn_explosion(world: &mut World, at: Vec3) {
    world.spawn((
        Name::new("Explosion"),
        ParticleSystem::from_path("effects/explosion.vfx"),
        ParticlePlayback::one_shot(),
        Transform::from_translation(at),
    ));
}
```

`ParticlePlayback` also has `play`, `pause`, `stop`, `burst(count)` for a handful of extra particles, `seek(seconds)` to jump in time, and a `time_scale` field.

If your graph uses a **Parameter** node, a script can feed it a value by name through the `ParticleParams` component: `set_float`, `set_vec3` or `set_color`. A magic effect can then change colour with the spell, or a fire can grow with a `"strength"` value your game controls.

The settings of a simulated fire or smoke can be set the same way, with no Parameter node: `gas.` and the setting's name.

```rust
use bevy::prelude::*;
use renzora::particles::ParticleParams;

/// `strength` from 0 to 1.
fn feed_fire(world: &mut World, fire: Entity, strength: f32) {
    let mut params = world.get::<ParticleParams>(fire).cloned().unwrap_or_default();
    params.set_float("gas.lift", 4.0 + 8.0 * strength);
    params.set_float("gas.heat", 0.6 + 0.4 * strength);
    params.set_vec3("gas.flame_color", Vec3::new(1.0, 0.5, 0.06));
    world.entity_mut(fire).insert(params);
}
```

In Lua the same is `vfx_set_param("gas.lift", 12)`. Every `vfx_` function has an `_on` form that takes the name of the object with the effect first, as `vfx_pause_on("Campfire")`, and `vfx_spawn("effects/explosion.vfx", x, y, z)` plays an effect anywhere and removes it when it has finished.

See [Rust Scripts](/docs/r1-alpha9/gameplay/rust-scripts) for how scripts are written and attached.

## Older .particle effects

Projects made before the `.vfx` system have `.particle` files. They keep working:

- When you open the project, each `.particle` without a `.vfx` beside it is converted to one with the same name. The Console lists what was converted and anything that did not carry over.
- Scenes that used old effects load with a Particle System pointing at the converted file. Save the scene to keep it that way.
- Double-clicking a `.particle` opens its `.vfx`, and dropping a `.particle` onto an Effect slot converts it.

Your `.particle` files are never changed or deleted, and an existing `.vfx` is never overwritten.

## Tips

- Use a few emitters with simple graphs rather than one emitter doing everything. It is easier to tune "the smoke" than a tangle of nodes.
- Keep **Capacity** as low as the effect allows. A fire that never has more than 200 particles alive does not need room for 5,000.
- Set **When Finished** to **Despawn** on effects your game spawns, so finished explosions do not pile up in the scene.
- Additive blending looks great on dark backgrounds and washes out on bright ones. Check both with the preview's **Backdrop**.
