# Scripting API

Everything scripts, language plugins and the engine have to agree on: what a Rust script receives, the events it can react to, script variables, named input actions, the events and actions scripts send each other, the way a plugin declares new script functions, and the contract a language backend implements. Game developers writing Rust scripts mostly need the first four sections; plugin authors adding script functions or a whole language need the rest.

**Crate:** `renzora_scripting_api` · **Plugins and scripts:** at the root of `renzora` (`renzora::ScriptCtx`, `renzora::script!`), with the larger groups as modules (`renzora::script_extension`, `renzora::reflection`, `renzora::context`, ...)

The crate's root is glob re-exported onto the root of `renzora`, so every module below is also a module of `renzora`, and the commonly used names are lifted to the root as well. For a tutorial, see [Scripting with Rust](/docs/r1-alpha8/gameplay/rust-scripts).

## Rust scripts

A Rust script is a file in the project's `scripts/` folder, attached to an entity through its **Scripts** component like any other script. It is compiled as a native plugin and called once per frame for every entity it is attached to, with full `&mut World` access.

| Name | Kind | What it is |
|---|---|---|
| `renzora::script!` | macro | Declares a script's entry points. `script!(update)` for a per-frame function only; `script!(update, hooks = hooks)` to also receive lifecycle events. Takes paths, so the functions can have any name and live in any module |
| `renzora::ScriptCtx` | struct | What a script function receives: its own entity plus the world. Methods below |
| `renzora::ScriptHook` | enum | A lifecycle event delivered to the `hooks` function. Variants below |
| `renzora::script_ctx::Painter` | struct | Immediate-mode drawing onto the entity's canvas, from `ScriptCtx::painter()` |

`ScriptCtx` methods. Those without an entity argument act on the script's own entity:

| Method | What it does |
|---|---|
| `entity()` | The entity this script is attached to |
| `world()` | The whole `&mut World`. Not a last resort: spawning, querying and asset access all go through it |
| `delta()` / `elapsed()` | Seconds since the last frame / since startup |
| `get::<T>()` / `get_mut::<T>()` / `has::<T>()` | A component on this entity |
| `insert(bundle)` / `remove::<T>()` | Add or remove components. Silently does nothing if the entity was despawned earlier this frame, so you need not check first |
| `name()` | This entity's `Name`, if it has one |
| `get_on::<T>(entity)` / `get_mut_on::<T>(entity)` | A component on another entity |
| `get_resource::<T>()` / `get_resource_mut::<T>()` | A resource, or `None` if it does not exist (an export may have stripped it), instead of a panic |
| `children()` / `parent()` | This entity's children and parent |
| `painter()` | A `Painter` for this entity's draw surface. The first painter taken in a frame clears the previous picture |
| `surface_size()` | The draw surface's size in pixels, if the entity has one. `ScriptHook::Draw` already carries it |
| `ScriptCtx::new(world, entity)` | Builds a context. The script entry points do this for you |

`ScriptHook` variants. The enum is `#[non_exhaustive]`, so a `match` on it needs a `_ => {}` arm:

| Variant | When |
|---|---|
| `Ready` | Once, on the first frame this script runs on this entity, before its first `update` |
| `FixedUpdate { delta }` | Every fixed timestep tick (zero, one or several times a frame, always the same `delta`). The place for forces and velocities |
| `Draw { width, height }` | Time to repaint this entity's canvas. Only for entities named by a `<canvas>` node in the game UI markup |
| `Ui { name, args, source }` | A UI markup callback fired (`on_press="start_game"`). `source` is the UI node |
| `Event { name, args, from }` | A broadcast game event (see `GameEvent` below). `from` is the emitting script's entity, or `None` |
| `SceneLoaded { path, error }` | A scene finished loading (`error` is `None`) or failed. Only scripts the load did not destroy hear it, in practice those in a global (autoload) scene, which is what makes a loading screen possible |
| `Rpc { name, args, from }` | A networked RPC arrived. `from` is the sender's peer id; 0 is the server or a local call |
| `AnimationEvent { name, source }` | Animation playback crossed a clip marker. `source` is the animator entity |
| `Http { callback, status, body }` | A background HTTP request completed |
| `PlayerJoined { id }` / `PlayerLeft { id }` | A peer connected or disconnected. Only the host sees these |

`ScriptHook::name()` gives a short name for logs (`"scene_loaded"`); `is_broadcast()` is `false` for `Ready`, `FixedUpdate` and `Draw`, which are aimed at one entity, and `true` for the rest.

`Painter` draws in surface pixels with a **top-left origin and y down**, like the UI. Colours are sRGB `[r, g, b, a]` from 0 to 1. Methods: `line(x1, y1, x2, y2, color, thickness)`, `arc(cx, cy, r, start, end, color, thickness)` (degrees, 0 is +x, clockwise), `circle(cx, cy, r, color)`, `rect(x, y, w, h, color)`, `rect_outline(x, y, w, h, color, thickness)`, `triangle(x1, y1, x2, y2, x3, y3, color)`, `poly(&points, color)` (a filled convex polygon; fewer than three points draws nothing) and `text(x, y, text, size, color)` (baseline at `y`, centred on `x`). It is immediate mode: draw the whole picture every `Draw`, and anything you stop drawing disappears.

```rust
use renzora::bevy::prelude::*;
use renzora::{ScriptCtx, ScriptHook};

fn update(ctx: &mut ScriptCtx) {
    let dt = ctx.delta();
    if let Some(mut t) = ctx.get_mut::<Transform>() {
        t.rotate_y(dt);
    }
}

fn hooks(ctx: &mut ScriptCtx, hook: &ScriptHook) {
    match hook {
        ScriptHook::Ready => info!("{:?} is ready", ctx.name()),
        ScriptHook::SceneLoaded { path, error: None } => info!("{path} arrived"),
        ScriptHook::Draw { width, height } => {
            let mut g = ctx.painter();
            g.rect(0.0, 0.0, *width, *height, [0.0, 0.0, 0.0, 0.5]);
            g.text(*width * 0.5, 40.0, "Paused", 32.0, [1.0; 4]);
        }
        _ => {}
    }
}

renzora::script!(update, hooks = hooks);
```

## Script variables and the Scripts component

Script variables (props) are the values the Inspector shows for a script, per entity.

| Name | Kind | What it is |
|---|---|---|
| `renzora::ScriptValue` | enum | A script variable's value: `Float(f32)`, `Int(i32)`, `Bool`, `String`, `Entity(String)` (an entity by name), `Vec2`, `Vec3`, `Color(Vec4)`. `type_name()` gives `"Float"` and so on. Also the value type of [saved games](/docs/r1-alpha8/api/save) |
| `renzora::ScriptVariables` | struct | One script's variables, kept in name order. `get(name)`, typed reads `get_float`, `get_int`, `get_bool`, `get_string`, `get_vec3` (each `None` if missing or of another type), `set(name, value)`, `iter_all()` |
| `renzora::ScriptVariableDefinition` | struct | A variable a script declares: `name`, `display_name`, `default_value`, `hint`, `tab` (Inspector group; `None` is "General"). Build with `new(name, default)` then `with_display_name`, `with_hint`, `with_tab` |
| `renzora::component::ScriptComponent` | component | The **Scripts** component. Field `scripts: Vec<ScriptEntry>`. `new()`, `from_file(path)`, `with_script(id)`, `add_file_script(path)` and `add_script(id)` (both return the new entry's id), `remove_script(index)`, `with_variable(name, value)` (sets a variable on the last script added) |
| `renzora::component::ScriptEntry` | struct | One attached script: `id`, `script_id` (a registered script's id), `script_path` (a file, relative to the project), `enabled`, `variables`, `preview` (editor only: run this one script in edit mode; never saved), `runtime_state`. `is_file_script()` |
| `renzora::component::ScriptRuntimeState` | struct | Bookkeeping the scripting system keeps per entry, never saved: `initialized`, `last_frame`, `has_error`, `fixed_has_error`, `last_script_modified` |

```rust
use renzora::bevy::prelude::*;
use renzora::component::ScriptComponent;
use renzora::ScriptValue;

fn spawn_turret(mut commands: Commands) {
    commands.spawn((
        Name::new("Turret"),
        ScriptComponent::from_file("scripts/turret.rs".into())
            .with_variable("range", ScriptValue::Float(25.0)),
    ));
}
```

## Input actions

Named actions (`"jump"`, `"move"`) are computed every frame from the project's action map, so scripts read actions rather than keys and players can rebind them. See [Input](/docs/r1-alpha8/gameplay/input).

| Name | Kind | What it is |
|---|---|---|
| `renzora::ActionState` | resource | This frame's actions. `pressed(name)`, `just_pressed(name)`, `just_released(name)`, `axis_1d(name)`, `axis_2d(name)`; an unknown action reads as not pressed and zero. Field `actions: HashMap<String, ActionData>` |
| `renzora::ActionData` | struct | One action this frame: `pressed`, `just_pressed`, `just_released`, `axis_1d`, `axis_2d` |
| `renzora::InputMap` | resource | The action map (field `actions: Vec<InputAction>`). Change it and the game's controls change **from the next frame**. Changing it does not write `input_map.ron`; to keep a player's bindings, save them yourself. Methods: `get(name)`, `get_mut(name)`, `add(action)` (`false` if the name exists), `remove(name)`, `rebind(action, slot, Some(binding) or None)` |
| `renzora::InputAction` | struct | One action: `name`, `kind`, `bindings`, `dead_zone`. Build with `InputAction::button(name, bindings)`, `axis_1d(name, bindings, dead_zone)` or `axis_2d(name, bindings, dead_zone)` |
| `renzora::ActionKind` | enum | `Button`, `Axis1D` (-1 to 1), `Axis2D` (a stick) |
| `renzora::InputBinding` | enum | A physical input, stored as text: `Key("KeyW")`, `MouseButton("Left")`, `GamepadButton("South")`, `GamepadAxis("LeftStickX")`, `Composite2D { up, down, left, right }`. Build from Bevy types with `key`, `mouse`, `gamepad_button`, `gamepad_axis`, `composite_2d`. `to_spec()` and `from_spec()` convert to and from one line of text (`"Key:Space"`, `"Mouse:Left"`, `"Button:South"`, `"Axis:LeftStickX"`, `"Keys:KeyW,KeyS,KeyA,KeyD"`); `from_spec` refuses a name that is not a real input. `resolve_key`, `resolve_mouse`, `resolve_gamepad_button`, `resolve_gamepad_axis` turn the stored text back into Bevy values |
| `renzora::RebindError` | enum | Why `rebind` refused: `UnknownAction(name)`, or `SlotOutOfRange { action, slot, len }` |
| `renzora::input_map::default_actions` | fn | The actions a new project starts with: `move`, `look`, `jump`, `sprint`, `interact`, `primary`, `secondary`, `accelerate`, `brake` |
| `renzora::ScriptInput` | resource | Raw input this frame, for when actions are not enough: keys, mouse buttons, mouse position and delta, scroll, every gamepad by slot id, and `touch` (a `TouchState`, see the backend section). Helpers: `is_key_pressed`, `is_key_just_pressed`, `get_movement_vector` (WASD and arrows, normalized), `get_gamepad_left_stick(id)`, `get_gamepad_right_stick(id)`, `get_gamepad_trigger(id, left)`, `is_gamepad_button_pressed`, `is_gamepad_button_just_pressed`, `gamepad_count`, `is_gamepad_connected(id)`, `first_gamepad()`. Gamepad slot ids are stable: a pad keeps its id until it disconnects |
| `renzora::CharacterCommandQueue` | resource | Requests to the built-in character controller, processed by physics each frame. Field `commands: Vec<(Entity, CharacterCommand)>` |
| `renzora::CharacterCommand` | enum | `Move(Vec2)`, `Jump`, `Sprint(bool)` |

`rebind` slots are positions in an action's binding list ("primary", "alternate"). Writing one past the end appends; clearing a slot with `None` removes it and shifts the rest down; anything further out is an error.

```rust
use renzora::{ActionState, InputBinding, InputMap, ScriptCtx};

fn update(ctx: &mut ScriptCtx) {
    let jumped = ctx
        .get_resource::<ActionState>()
        .is_some_and(|a| a.just_pressed("jump"));
    if jumped {
        // Let the player move jump to F, as a controls menu would.
        if let Some(mut map) = ctx.get_resource_mut::<InputMap>() {
            if let Some(binding) = InputBinding::from_spec("Key:KeyF") {
                let _ = map.rebind("jump", 0, Some(binding));
            }
        }
    }
}
```

## Actions and game events

Two ways for scripts and plugins to talk without linking each other. An **action** names something the engine should do, handled by whichever crate implements it. A **game event** names something that happened, delivered to everyone who listens.

| Name | Kind | What it is |
|---|---|---|
| `renzora::ScriptAction` | event | An action. Fields: `name`, `entity` (the script entity it is sent for), `target_entity` (by name or id), `args`. Build with `ScriptAction::new(name, entity)`, add `.arg(key, value)` and optionally `.on(target)`, then `.send(world)`: every observer handles it before `send` returns. This is how a Rust script calls a script function a plugin declared |
| `renzora::ScriptActionValue` | enum | An action or event argument: `Float(f32)`, `Int(i64)`, `Bool`, `String`, `Vec3([f32; 3])`. Converts from `f32`, `f64`, `i32`, `i64`, `bool`, `&str`, `String` and `Vec3` |
| `renzora::GameEvent` | event | A broadcast event: `name`, `args`, `from` (the emitting script's entity, or `None`). Rust code listens with `app.add_observer(\|ev: On<GameEvent>\| ...)`; scripts get it as `ScriptHook::Event` or Lua's `on_event` |
| `renzora::GameEventQueue` | resource | Events waiting to be delivered. Push a `GameEvent` onto `pending` to emit one from Rust: it reaches observers and every script **on the next frame** |
| `renzora::PropertyValue` | enum | A value written to or read from a component field by name: `Float(f32)`, `Int(i64)`, `Bool`, `String`, `Vec3([f32; 3])`, `Color([f32; 4])` |

```rust
use renzora::bevy::prelude::*;
use renzora::{GameEvent, GameEventQueue, ScriptAction, ScriptCtx};

fn update(ctx: &mut ScriptCtx) {
    let me = ctx.entity();

    // Call a function a plugin declared (in Lua: mysql_query(sql, "on_rows")).
    ScriptAction::new("mysql_query", me)
        .arg("sql", "SELECT 1")
        .arg("callback", "on_rows")
        .send(ctx.world());

    // Tell anyone who cares that the boss died.
    if let Some(mut queue) = ctx.get_resource_mut::<GameEventQueue>() {
        queue.pending.push(GameEvent {
            name: "boss_died".into(),
            args: Default::default(),
            from: Some(me),
        });
    }
}

fn listen(app: &mut App) {
    app.add_observer(|ev: On<GameEvent>| {
        info!("game event {}", ev.name);
    });
}
```

## Declaring script functions

A plugin or engine crate adds functions every script language can call by **declaring** them; each language backend builds them. See [Script Extensions](/docs/r1-alpha8/scripting/script-extensions) for the full guide.

| Name | Kind | What it is |
|---|---|---|
| `renzora::script_extension::ScriptExtension` | trait | Implemented by a crate that adds script functions: `name()` (for logs) and `bindings() -> Vec<Binding>` |
| `renzora::script_extension::ScriptExtensions` | resource | Every registered extension's functions. `register(ext)` adds an extension; a function whose name is already taken is refused with a warning, never shadowed. `bindings()`, `extension_names()`, `by_extension()` (functions grouped by extension) and `generation()` (changes on every `register`, so a backend knows to rebuild) |
| `renzora::script_extension::Bind` | struct | The builder. `Bind::action(name, action)` fires a `ScriptAction`; `Bind::read(name, component, field)` returns a reflected field; `Bind::translate(name)` returns a translated string. Then `.arg(name, kind)`, `.vec3(name)` (three numbers packed into one argument), `.xyz()` (three float arguments `x`, `y`, `z`), `.doc(text)` (shown in autocomplete and the generated reference), `.build()` |
| `renzora::script_extension::Binding` | struct | A declared function: `name`, `kind`, `params`, `doc` |
| `renzora::script_extension::BindingKind` | enum | `Action { action }`, `Read { component, field }`, `Translate` |
| `renzora::script_extension::Param` | struct | One parameter: `name` (its key in the action's arguments) and `kind` |
| `renzora::script_extension::ParamKind` | enum | `Float`, `Int`, `Bool`, `Str`, `Vec3`. `arity()` is how many script arguments it takes (3 for `Vec3`, else 1) |
| `renzora::script_extension::substitute` | fn | `substitute(template, &args)`: fills `{0}`, `{1}` ... in a `Read` path with the call's arguments. A placeholder with no argument is left as written |

In a `Read` binding, `component` and `field` may contain `{0}`, `{1}` placeholders for the call's arguments, and a map entry is written `["key"]`: `Bind::read("get_animation_length", "AnimatorReadState", "clip_lengths[\"{0}\"]")`.

```rust
use renzora::bevy::prelude::*;
use renzora::script_extension::{Bind, Binding, ParamKind, ScriptExtension, ScriptExtensions};

struct CombatFunctions;

impl ScriptExtension for CombatFunctions {
    fn name(&self) -> &str { "combat" }
    fn bindings(&self) -> Vec<Binding> {
        vec![Bind::action("deal_damage", "deal_damage")
            .arg("amount", ParamKind::Float)
            .doc("Damage the entity this script is on.")
            .build()]
    }
}

fn register(app: &mut App) {
    app.world_mut()
        .get_resource_or_insert_with(ScriptExtensions::default)
        .register(CombatFunctions);
}
```

## Reading and writing fields by name

What the script `get` and `set` functions use: a component is named by its short type name, case-insensitively (`"transform"`), and a field by a dotted path (`"translation.x"`, or a tuple index such as `"0"`). A few friendly aliases also work: `Text.content`, `BackgroundColor.color`, `TextColor.color`, `ZIndex.value`. Useful in plugins and tools that address components by name.

| Name | Kind | What it is |
|---|---|---|
| `renzora::reflection::get_reflected_field` | fn | `(world, entity, component, field) -> Option<PropertyValue>` |
| `renzora::reflection::set_reflected_field` | fn | `(world, entity, component, field, &value) -> bool`. Numbers are converted to the field's type (a float is rounded into an integer field). Goes through change detection, so `Changed<T>` systems and the Inspector see it. `false` if the component or field is missing or the value does not fit |
| `renzora::reflection::get_reflected_f32_vec` | fn | Reads a `Vec<f32>` field whole, for large arrays such as heightmaps |
| `renzora::reflection::get_all_component_fields` | fn | Every field of a component as a flat map, nested fields joined with dots (`"color.x"`) |
| `renzora::reflection::get_entity_component_names` | fn | The short names of every reflected component on an entity, sorted |
| `renzora::reflection::capture_component` | fn | A copy of a whole component, by name, as `Box<dyn Reflect>` (an undo snapshot) |
| `renzora::reflection::insert_component_reflected` | fn | Puts a captured component back on an entity |
| `renzora::reflection::list_animatable_fields` | fn | Every field of an entity's components that property animation can animate (`Transform` as translation, rotation in degrees, and scale) |
| `renzora::reflection::AnimatableField` | struct | `component`, `field`, `kind`, `label` (for display, such as `"Base Color"`) |
| `renzora::reflection::AnimFieldKind` | enum | `Float`, `Vec3`, `Quat`, `Color`, `Bool` |

```rust
use renzora::bevy::prelude::*;
use renzora::reflection::{get_reflected_field, set_reflected_field};
use renzora::PropertyValue;

fn raise(world: &mut World, entity: Entity) {
    let y = match get_reflected_field(world, entity, "Transform", "translation") {
        Some(PropertyValue::Vec3([_, y, _])) => y,
        _ => 0.0,
    };
    set_reflected_field(world, entity, "transform", "translation.y", &PropertyValue::Float(y + 1.0));
}
```

## Writing a language backend

A scripting language is a plugin that implements `ScriptBackend` and installs it with `add_script_backend`. The engine routes each script to a backend by file extension, and several languages can coexist in one project. A backend never touches the `World`: it reads a `ScriptContext` and returns `ScriptCommand`s, which the engine applies after the hook. See [Script Backends](/docs/r1-alpha8/scripting/script-backends).

| Name | Kind | What it is |
|---|---|---|
| `renzora::ScriptBackend` | trait | The language contract (methods below) |
| `renzora::AppScriptBackendExt` | trait on `App` | `app.add_script_backend(backend)`: registers a language for the extensions it claims. Works whichever of your plugin and the scripting plugin is added first |
| `renzora::FileReader` | type | `Arc<dyn Fn(&Path) -> Option<String>>`: reads a script by path, from a packed archive in an exported game. A backend tries it before the file system |
| `renzora::ANY_HOOK` | const `&str` | `"*"`, passed to `defines_hook` to ask whether a script defines any hook at all |
| `renzora::backend::PendingScriptBackends` | resource | Backends registered but not yet collected by the scripting system. `add_script_backend` fills it; you do not touch it |

`ScriptBackend` required methods: `name()`, `extensions()` (such as `&["lua"]`), `set_scripts_folder(path)`, `set_file_reader(reader)`, `get_available_scripts()`, `get_script_props(path)` (the script's declared variables), `call_on_ready`, `call_on_update`, `needs_reload(path)`, `reload(path)`, `eval_expression(expr)` (for the Console). Optional methods, each defaulting to doing nothing so an older backend still compiles: `defines_hook(path, hook)` (answer `Some(false)` to let the engine skip building a context it does not need), `call_on_fixed_update`, `call_on_rpc`, `call_on_ui`, `call_on_draw` (returns `DrawCmd`s), `call_on_animation_event`, `call_on_http`, `call_on_player_event`, `call_on_scene_event`, `call_on_event`, and `evict(path, entity)` (drop cached state for a script or entity that has gone; an empty path means every script on the entity, a zero entity every entity running the script). Hooks return `Result<Vec<ScriptCommand>, String>`.

### The context a hook reads

| Name | Kind | What it is |
|---|---|---|
| `renzora::ScriptContext` | struct | Everything a hook can read, and the commands it produces. Inputs: `time`, `transform`, keyboard, mouse, gamepads (`gamepads` holds every pad; the flat `gamepad_*` fields mirror the first), `touch`, named actions (`action_pressed`, `action_axis_2d`, ...), hierarchy (`parent_*`, `children`), the entity (`self_entity`, `self_entity_id`, `self_entity_name`, `found_entities`, `entities_by_tag`), collisions, finished timers, raycast results, health, light and material colour, network status, `project_width`/`project_height`, `camera_ev`. Outputs: the transform and environment fields (`new_position`, `env_fog_color`, ...) and `commands` |
| `renzora::GamepadSnapshot` | struct | One pad this frame: `id`, sticks, triggers, `buttons` and `buttons_just_pressed` (16 each, in `GAMEPAD_BUTTON_NAMES` order) |
| `renzora::GAMEPAD_BUTTON_NAMES` | const | The 16 button names scripts use: `south`, `east`, `west`, `north`, `l1`, `r1`, `l2`, `r2`, `select`, `start`, `l3`, `r3`, `dpad_up`, `dpad_down`, `dpad_left`, `dpad_right` |
| `renzora::context::ScriptTime` | struct | `elapsed`, `delta`, `fixed_delta`, `frame_count` |
| `renzora::context::ScriptTransform` | struct | `position`, `rotation`, `scale`; `from_transform`, `forward`, `right`, `up`, `euler_degrees` |
| `renzora::context::ChildNodeInfo` | struct | A child: `entity`, `name`, `position`, `rotation`, `scale` |
| `renzora::context::ChildChange` | struct | A pending change to a named child: `new_position`, `new_rotation`, `translation` |
| `renzora::context::TouchState` | struct | Every finger (`touches`) plus this frame's two-finger `pinch` (scale change, 0.1 is 10% further apart) and `rotation` (radians, counterclockwise), and `taps` (where taps landed). Gestures are worked out from the touches, so every platform gives the same numbers |
| `renzora::context::TouchSnapshot` | struct | One finger: `id` (stable while it stays down), `position`, `start_position`, `delta`, `just_pressed`, `just_released` (listed for the frame it lifts). Positions are window pixels from the top left, the same as the mouse |
| `renzora::context::TAP_MAX_SECONDS` | const `f64` | 0.3: a press held longer is not a tap |
| `renzora::context::TAP_MAX_TRAVEL` | const `f32` | 12: a press that moves further, in pixels, is a drag |
| `renzora::context::RaycastHit` | struct | `hit`, `entity`, `point`, `normal`, `distance` |

`ScriptContext::new(time, transform)` builds one with everything else empty. `process_command(cmd)` routes a command: transform and environment commands set the matching output field, everything else goes to `commands`. `extensions()` gives the declared script functions during a call; `set_extensions` is `unsafe` and only for the engine's execution system.

### Commands

| Name | Kind | What it is |
|---|---|---|
| `renzora::ScriptCommand` | enum | Everything a script can ask the engine to do (also at `renzora::command::ScriptCommand`). Vectors are `[f32; 3]` and colours `[f32; 4]`. A target `entity_id: Option<u64>` of `None` means the script's own entity |

Variants, by group:

- Own transform: `SetPosition`, `SetRotation`, `SetScale`, `Translate`, `Rotate`, `LookAt`, `GotoCameraPreset`. Parent: `ParentSetPosition`, `ParentSetRotation`, `ParentTranslate`. Child by name: `ChildSetPosition`, `ChildSetRotation`, `ChildTranslate`.
- Environment: `SetSunAngles`, `SetAmbientBrightness`, `SetAmbientColor`, `SetSkyTopColor`, `SetSkyHorizonColor`, `SetFog`, `SetFogColor`, `SetEv100`.
- Entities: `SpawnEntity`, `SpawnPrimitive`, `DespawnEntity`, `DespawnSelf`, `DespawnByPrefix`, `SetEntityName`, `AddTag`, `RemoveTag`.
- Audio: `PlaySound`, `PlaySound3D`, `PlayMusic`, `StopMusic`, `StopAllSounds`, `SetMasterVolume`, `PauseSound`, `PauseSoundEntity`, `ResumeSound`, `ResumeSoundEntity`, `SetSoundVolume`, `SetSoundVolumeEntity`, `SetSoundPitch`, `SetSoundPitchEntity`, `CrossfadeMusic`.
- Debug: `Log`, `DrawLine`, `DrawRay`, `DrawSphere`, `DrawBox`, `DrawPoint`.
- Physics: `ApplyForce`, `ApplyImpulse`, `ApplyTorque`, `SetVelocity`, `SetAngularVelocity`, `SetGravityScale`, `Raycast`. Character controller: `CharacterMove`, `CharacterJump`, `CharacterSprint`.
- Timers: `StartTimer`, `StopTimer`, `PauseTimer`, `ResumeTimer`.
- Scenes: `LoadScene`, `UnloadScene`, `SpawnPrefab`.
- Animation: `PlayAnimation`, `StopAnimation`, `PauseAnimation`, `ResumeAnimation`, `SetAnimationSpeed`, `SeekAnimation`, `CrossfadeAnimation`, `SetAnimationParam`, `SetAnimationBoolParam`, `TriggerAnimation`, `SetAnimationLayerWeight`. Sprites: `PlaySpriteAnimation`, `SetSpriteFrame`.
- Tweens: `Tween`, `TweenPosition`, `TweenRotation`, `TweenScale`.
- Rendering: `SetVisibility`, `SetMaterialColor`, `SetLightIntensity`, `SetLightColor`. Cursor: `LockCursor`, `UnlockCursor`. Camera: `SetCameraTarget`, `SetCameraZoom`, `ScreenShake`, `CameraFollow`, `StopCameraFollow`.
- Health: `SetHealth`, `SetMaxHealth`, `Damage`, `Heal`, `SetInvincible`, `Kill`, `Revive`.
- Particles: `ParticlePlay`, `ParticlePause`, `ParticleStop`, `ParticleReset`, `ParticleBurst`, `ParticleSetRate`, `ParticleSetScale`, `ParticleSetTimeScale`, `ParticleSetTint`.
- Fields: `SetProperty`, `SetComponentField` (any reflected field by short component name and dotted path).
- General: `Action` (fires a `ScriptAction`; what declared bindings compile to), `HttpRequest` (the answer arrives at the `on_http` hook), `Emit` (a `GameEvent`, delivered next frame).

The `renzora::command` module also re-exports `CharacterCommand`, `CharacterCommandQueue`, `PropertyValue` and `ScriptActionValue`.

```rust
use renzora::context::{ScriptTime, ScriptTransform};
use renzora::{ScriptCommand, ScriptContext};

fn hook_result() -> Vec<ScriptCommand> {
    let mut ctx = ScriptContext::new(ScriptTime::default(), ScriptTransform::default());
    ctx.process_command(ScriptCommand::Translate { x: 0.0, y: 1.0, z: 0.0 });
    ctx.process_command(ScriptCommand::PlaySound {
        path: "audio/jump.ogg".into(),
        volume: 1.0,
        looping: false,
        bus: "sfx".into(),
    });
    // The Translate went to ctx.translation; the sound is in ctx.commands.
    ctx.commands
}
```

### Inboxes

Producers (networking, game UI, animation, the scene loader) push plain data into these resources, and the scripting system drains each one once per frame and calls the matching hook on every script. They exist so scripting needs none of those crates. A backend never reads them; a plugin may push into one to deliver an event to scripts.

| Name | Kind | What it is |
|---|---|---|
| `renzora::ScriptRpcInbox` | resource | `pending: Vec<IncomingRpc>`; becomes `on_rpc` / `ScriptHook::Rpc` |
| `renzora::IncomingRpc` | struct | `name`, `args`, `from` (peer id, 0 is server or local) |
| `renzora::ScriptNetLifecycleInbox` | resource | `pending: Vec<NetPlayerEvent>`; becomes `on_player_joined` / `on_player_left` |
| `renzora::NetPlayerEvent` | struct | `id`, `joined` |
| `renzora::NetworkBridge` | resource | Network status for scripts: `is_server`, `is_connected`, `player_count` |
| `renzora::ScriptUiInbox` | resource | `pending: Vec<UiCallback>`; becomes `on_ui` / `ScriptHook::Ui` |
| `renzora::UiCallback` | struct | `name`, `args`, `entity_bits` (the UI node, from `Entity::to_bits`) |
| `renzora::ScriptSceneInbox` | resource | `pending: Vec<SceneEvent>`; becomes `on_scene_loaded` / `on_scene_load_failed` / `ScriptHook::SceneLoaded` |
| `renzora::SceneEvent` | struct | `path`, `error` |
| `renzora::ScriptAnimEventInbox` | resource | `pending: Vec<AnimEvent>`; becomes `on_animation_event` / `ScriptHook::AnimationEvent` |
| `renzora::AnimEvent` | struct | `name` (the marker), `entity_bits` (the animator) |
| `renzora::ScriptDrawBuffer` | resource | `per_entity: HashMap<Entity, Vec<DrawCmd>>`: each entity's drawing this frame, drained by the game UI renderer |
| `renzora::ScriptDrawSurfaces` | resource | `per_entity: HashMap<Entity, Vec2>`: canvas sizes the game UI publishes; only entities listed here get `Draw` |
| `renzora::DrawCmd` | enum | One drawing command: `Line`, `Arc`, `Circle`, `Rect`, `Triangle`, `Text`, with the same coordinates as `Painter` |

### Synchronous reads during a hook

Script functions such as `get("Transform.translation.x")` must answer in the middle of a hook, without a `World`. Before each call the engine installs read handlers on the current thread; a backend calls the `call_*` functions to use them. All in `renzora::get_handler`:

| Name | Kind | What it is |
|---|---|---|
| `call_get` | fn | `(entity_name, component, field) -> Option<PropertyValue>` |
| `call_get_component` | fn | `(entity_name, component) -> Option<HashMap<String, PropertyValue>>` |
| `call_get_components` | fn | `(entity_name) -> Vec<String>`: component names on an entity |
| `call_asset_progress` | fn | `Option<AssetProgressSnapshot>` for this call |
| `call_scene_load` | fn | `Option<SceneLoadSnapshot>` for this call |
| `set_get_handler`, `set_get_component_handler`, `set_get_components_handler`, `set_asset_progress`, `set_scene_load`, `clear_get_handler` | fn | Installed and cleared by the engine around each call |
| `AssetProgressSnapshot` | struct | Model streaming progress: `state` (`"idle"`, `"loading"`, `"done"`), `total_files`, `loaded_files`, `total_bytes`, `loaded_bytes`, `current_path`, `elapsed_secs`, `fraction` |
| `SceneLoadSnapshot` | struct | The scene being spawned: `phase` (`"idle"`, `"loading"`, `"ready"`, `"failed"`), `current_path`, `progress`. A scene can be `ready` while its models still stream |
| `AssetProgressBridge`, `SceneLoadBridge` | resource | Where the engine writes those snapshots each frame (field `snapshot`) |

## Syntax colouring for a language

A language plugin can describe its syntax so the code editor colours its files. In a game there is no editor, and the registration is simply never read.

| Name | Kind | What it is |
|---|---|---|
| `renzora::CodeSyntax` | struct | `name`, `extensions`, `keywords`, `types`, `caps_are_types` (every capitalised word is a type), `line_comment` (also what Ctrl+/ inserts), `block_comment`, `quotes`, `multiline_strings`, `identifier_chars`. Start from `CodeSyntax::new(name, extensions)` and set what differs |
| `renzora::AppCodeSyntaxExt` | trait on `App` | `app.add_code_syntax(syntax)`. A plugin's syntax wins over the editor's built-in one for the same extension |
| `renzora::CodeSyntaxes` | resource | Every registered syntax. `for_extension(ext)` finds one; the newest registration wins |

```rust
use renzora::bevy::prelude::*;
use renzora::{AppCodeSyntaxExt, CodeSyntax};

fn register(app: &mut App) {
    app.add_code_syntax(CodeSyntax {
        keywords: &["function", "return", "if", "else"],
        line_comment: Some("//"),
        block_comment: Some(("/*", "*/")),
        ..CodeSyntax::new("JavaScript", &["js"])
    });
}
```

## Other paths

`renzora::core::input_actions`, `renzora::core::reflection` and `renzora::core::script_bridge` reach the same modules as the paths above, for code written before they moved. `renzora::input_actions` and `renzora::script_bridge` are the modules that hold `ActionState`, `ScriptAction` and the inboxes; their contents are all at the root as well.

## For engine crates

Depend on the layer directly, `renzora_scripting_api = { path = "../api/renzora_scripting_api" }`, and write `renzora_scripting_api::ScriptCtx` and so on. `renzora_scripting` (the scripting system itself) re-exports most of it too.
