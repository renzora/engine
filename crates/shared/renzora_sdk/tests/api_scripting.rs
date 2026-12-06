//! Every path and example on docs/r1-alpha8/api/scripting.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;
use renzora::bevy;

// Rust scripts.
use renzora::{script, ScriptCtx, ScriptHook};
use renzora::script_ctx::Painter;

// Script variables and the Scripts component.
use renzora::{ScriptValue, ScriptVariableDefinition, ScriptVariables};
use renzora::component::{ScriptComponent, ScriptEntry, ScriptRuntimeState};

// Input actions.
use renzora::{
    ActionData, ActionKind, ActionState, CharacterCommand, CharacterCommandQueue, InputAction,
    InputBinding, InputMap, RebindError, ScriptInput,
};
use renzora::input_map::default_actions;

// Actions and game events.
use renzora::{GameEvent, GameEventQueue, PropertyValue, ScriptAction, ScriptActionValue};

// Declaring script functions.
use renzora::script_extension::{
    substitute, Bind, Binding, BindingKind, Param, ParamKind, ScriptExtension, ScriptExtensions,
};

// Reflection.
use renzora::reflection::{
    capture_component, get_all_component_fields, get_entity_component_names,
    get_reflected_f32_vec, get_reflected_field, insert_component_reflected,
    list_animatable_fields, set_reflected_field, AnimFieldKind, AnimatableField,
};

// Language backends.
use renzora::{AppScriptBackendExt, FileReader, ScriptBackend, ANY_HOOK};
use renzora::backend::PendingScriptBackends;
use renzora::{GamepadSnapshot, ScriptContext, GAMEPAD_BUTTON_NAMES};
use renzora::context::{
    ChildChange, ChildNodeInfo, RaycastHit, ScriptTime, ScriptTransform, TouchSnapshot,
    TouchState, TAP_MAX_SECONDS, TAP_MAX_TRAVEL,
};
use renzora::ScriptCommand;
use renzora::command::ScriptCommand as CommandScriptCommand;
use renzora::command::{
    CharacterCommand as C1, CharacterCommandQueue as C2, PropertyValue as C3,
    ScriptActionValue as C4,
};

// Inboxes.
use renzora::{
    AnimEvent, DrawCmd, IncomingRpc, NetPlayerEvent, NetworkBridge, SceneEvent,
    ScriptAnimEventInbox, ScriptDrawBuffer, ScriptDrawSurfaces, ScriptNetLifecycleInbox,
    ScriptRpcInbox, ScriptSceneInbox, ScriptUiInbox, UiCallback,
};

// Synchronous reads.
use renzora::get_handler::{
    call_asset_progress, call_get, call_get_component, call_get_components, call_scene_load,
    clear_get_handler, set_asset_progress, set_get_component_handler, set_get_components_handler,
    set_get_handler, set_scene_load, AssetProgressBridge, AssetProgressSnapshot, SceneLoadBridge,
    SceneLoadSnapshot,
};

// Syntax colouring.
use renzora::{AppCodeSyntaxExt, CodeSyntax, CodeSyntaxes};

// Other paths.
use renzora::core::{input_actions, reflection, script_bridge};
use renzora::input_actions as root_input_actions;
use renzora::script_bridge as root_script_bridge;

// ---- Rust scripts example ----
use renzora::bevy::prelude::*;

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

// ---- Scripts component example ----
mod spawn_turret_example {
    use super::renzora;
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
}

// ---- Input example ----
mod input_example {
    use super::renzora;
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
}

// ---- Actions and events example ----
mod events_example {
    use super::renzora;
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
}

// ---- Script extension example ----
mod extension_example {
    use super::renzora;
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
}

// ---- Reflection example ----
mod reflection_example {
    use super::renzora;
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
}

// ---- Commands example ----
mod commands_example {
    use super::renzora;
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
}

// ---- Syntax example ----
mod syntax_example {
    use super::renzora;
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
}

// ---- Every method and field the tables name ----
fn ctx_methods(ctx: &mut ScriptCtx, other: Entity) {
    let _: Entity = ctx.entity();
    let _: &mut World = ctx.world();
    let _: f32 = ctx.elapsed();
    let _: Option<&Transform> = ctx.get::<Transform>();
    let _: bool = ctx.has::<Transform>();
    ctx.insert(Name::new("x"));
    ctx.remove::<Name>();
    let _ = ctx.get_on::<Transform>(other);
    let _ = ctx.get_mut_on::<Transform>(other);
    let _ = ctx.get_resource::<Time>();
    let _: Vec<Entity> = ctx.children();
    let _: Option<Entity> = ctx.parent();
    let _: Option<Vec2> = ctx.surface_size();
    let mut g: Painter = ctx.painter();
    let c = [1.0; 4];
    g.line(0.0, 0.0, 1.0, 1.0, c, 1.0);
    g.arc(0.0, 0.0, 1.0, 0.0, 90.0, c, 1.0);
    g.circle(0.0, 0.0, 1.0, c);
    g.rect_outline(0.0, 0.0, 1.0, 1.0, c, 1.0);
    g.triangle(0.0, 0.0, 1.0, 0.0, 0.0, 1.0, c);
    g.poly(&[(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)], c);
}

fn hook_variants(hook: &ScriptHook, world: &mut World, e: Entity) {
    let _: &str = hook.name();
    let _: bool = hook.is_broadcast();
    match hook {
        ScriptHook::Ready => {}
        ScriptHook::FixedUpdate { delta } => {}
        ScriptHook::Draw { width, height } => {}
        ScriptHook::Ui { name, args, source } => {}
        ScriptHook::Event { name, args, from } => {}
        ScriptHook::SceneLoaded { path, error } => {}
        ScriptHook::Rpc { name, args, from } => {}
        ScriptHook::AnimationEvent { name, source } => {}
        ScriptHook::Http { callback, status, body } => {}
        ScriptHook::PlayerJoined { id } => {}
        ScriptHook::PlayerLeft { id } => {}
        _ => {}
    }
    let _ = ScriptCtx::new(world, e);
}

fn variables() {
    let v = ScriptValue::Vec2(Vec2::ZERO);
    let _: &str = v.type_name();
    let _ = [
        ScriptValue::Float(0.0),
        ScriptValue::Int(0),
        ScriptValue::Bool(true),
        ScriptValue::String(String::new()),
        ScriptValue::Entity(String::new()),
        ScriptValue::Vec3(Vec3::ZERO),
        ScriptValue::Color(Vec4::ZERO),
    ];
    let mut vars = ScriptVariables::default();
    vars.set("a", ScriptValue::Int(1));
    let _ = (vars.get("a"), vars.get_float("a"), vars.get_int("a"), vars.get_bool("a"));
    let _ = (vars.get_string("a"), vars.get_vec3("a"), vars.iter_all().count());
    let def = ScriptVariableDefinition::new("speed", ScriptValue::Float(1.0))
        .with_display_name("Speed")
        .with_hint("units per second")
        .with_tab("Movement");
    let _ = (&def.name, &def.display_name, &def.default_value, &def.hint, &def.tab);
    let mut comp = ScriptComponent::new();
    let _: u32 = comp.add_script("builtin");
    let _: u32 = comp.add_file_script("scripts/a.rs".into());
    comp.remove_script(0);
    let _ = ScriptComponent::with_script("builtin");
    let entry: &ScriptEntry = &comp.scripts[0];
    let _ = (entry.id, &entry.script_id, &entry.script_path, entry.enabled, &entry.variables, entry.preview);
    let _: bool = entry.is_file_script();
    let s: &ScriptRuntimeState = &entry.runtime_state;
    let _ = (s.initialized, s.last_frame, s.has_error, s.fixed_has_error, s.last_script_modified);
}

fn input(state: &ActionState, input: &ScriptInput) {
    let _ = (state.pressed("a"), state.just_released("a"), state.axis_1d("a"), state.axis_2d("a"));
    let d: &ActionData = &state.actions["a"];
    let _ = (d.pressed, d.just_pressed, d.just_released, d.axis_1d, d.axis_2d);
    let mut map = InputMap::default();
    let _ = map.get("jump");
    let _ = map.get_mut("jump");
    let _: bool = map.add(InputAction::button("fire", vec![InputBinding::key(KeyCode::Space)]));
    let _: bool = map.remove("fire");
    let _: Result<(), RebindError> = map.rebind("jump", 0, None);
    let _ = InputAction::axis_1d("zoom", vec![], 0.1);
    let a = InputAction::axis_2d("move", vec![], 0.1);
    let _ = (&a.name, a.kind, &a.bindings, a.dead_zone);
    let _ = [ActionKind::Button, ActionKind::Axis1D, ActionKind::Axis2D];
    let _ = InputBinding::mouse(MouseButton::Left);
    let _ = InputBinding::gamepad_button(GamepadButton::South);
    let _ = InputBinding::gamepad_axis(GamepadAxis::LeftStickX);
    let b = InputBinding::composite_2d(KeyCode::KeyW, KeyCode::KeyS, KeyCode::KeyA, KeyCode::KeyD);
    let _: String = b.to_spec();
    let _ = [
        InputBinding::Key(String::new()),
        InputBinding::MouseButton(String::new()),
        InputBinding::GamepadButton(String::new()),
        InputBinding::GamepadAxis(String::new()),
    ];
    let _ = (
        InputBinding::resolve_key("KeyW"),
        InputBinding::resolve_mouse("Left"),
        InputBinding::resolve_gamepad_button("South"),
        InputBinding::resolve_gamepad_axis("LeftZ"),
    );
    let _ = [
        RebindError::UnknownAction(String::new()),
        RebindError::SlotOutOfRange { action: String::new(), slot: 0, len: 0 },
    ];
    let _: Vec<InputAction> = default_actions();
    let _ = (input.is_key_pressed(KeyCode::Space), input.is_key_just_pressed(KeyCode::Space));
    let _ = (input.get_movement_vector(), input.get_gamepad_left_stick(0), input.get_gamepad_right_stick(0));
    let _ = input.get_gamepad_trigger(0, true);
    let _ = input.is_gamepad_button_pressed(0, GamepadButton::South);
    let _ = input.is_gamepad_button_just_pressed(0, GamepadButton::South);
    let _ = (input.gamepad_count(), input.is_gamepad_connected(0), input.first_gamepad());
    let _: &TouchState = &input.touch;
    let q = CharacterCommandQueue::default();
    let _: &Vec<(Entity, CharacterCommand)> = &q.commands;
    let _ = [CharacterCommand::Move(Vec2::ZERO), CharacterCommand::Jump, CharacterCommand::Sprint(true)];
}

fn events(world: &mut World, e: Entity) {
    let a = ScriptAction::new("x", e).on("door");
    let _ = (&a.name, a.entity, &a.target_entity, &a.args);
    let _: ScriptActionValue = 1.0f32.into();
    let _: ScriptActionValue = 1.0f64.into();
    let _: ScriptActionValue = 1i32.into();
    let _: ScriptActionValue = 1i64.into();
    let _: ScriptActionValue = true.into();
    let _: ScriptActionValue = "s".into();
    let _: ScriptActionValue = String::new().into();
    let _: ScriptActionValue = Vec3::ZERO.into();
    let _ = [
        PropertyValue::Float(0.0),
        PropertyValue::Int(0),
        PropertyValue::Bool(true),
        PropertyValue::String(String::new()),
        PropertyValue::Vec3([0.0; 3]),
        PropertyValue::Color([0.0; 4]),
    ];
}

fn extensions(exts: &ScriptExtensions) {
    let _: &[Binding] = exts.bindings();
    let _: u64 = exts.generation();
    let _: &[String] = exts.extension_names();
    let _: Vec<(&str, Vec<&Binding>)> = exts.by_extension();
    let b = Bind::read("get_animation_length", "AnimatorReadState", "clip_lengths[\"{0}\"]")
        .vec3("target")
        .xyz()
        .build();
    let _ = Bind::translate("tr").build();
    let _ = (&b.name, &b.kind, &b.params, &b.doc);
    let p: &Param = &b.params[0];
    let _ = (&p.name, p.kind, p.kind.arity());
    let _ = [
        BindingKind::Action { action: String::new() },
        BindingKind::Read { component: String::new(), field: String::new() },
        BindingKind::Translate,
    ];
    let _ = [ParamKind::Float, ParamKind::Int, ParamKind::Bool, ParamKind::Str, ParamKind::Vec3];
    let _: String = substitute("a.{0}", &["b".to_string()]);
}

fn reflection_fns(world: &mut World, e: Entity) {
    let _ = get_reflected_f32_vec(world, e, "Terrain", "heights");
    let _ = get_all_component_fields(world, e, "Transform");
    let _: Vec<String> = get_entity_component_names(world, e);
    if let Some(snap) = capture_component(world, e, "Transform") {
        let _: bool = insert_component_reflected(world, e, "Transform", snap.as_ref());
    }
    let fields: Vec<AnimatableField> = list_animatable_fields(world, e);
    if let Some(f) = fields.first() {
        let _ = (&f.component, &f.field, f.kind, &f.label);
    }
    let _ = [AnimFieldKind::Float, AnimFieldKind::Vec3, AnimFieldKind::Quat, AnimFieldKind::Color, AnimFieldKind::Bool];
}

fn backend(app: &mut App, b: &dyn ScriptBackend, path: &std::path::Path) {
    let _: &str = ANY_HOOK;
    let _: Option<bool> = b.defines_hook(path, ANY_HOOK);
    let _: &str = b.name();
    let _: &[&str] = b.extensions();
    let _: bool = b.needs_reload(path);
    b.evict(path, 0);
    let _ = PendingScriptBackends::default().0.len();
    let reader: FileReader = std::sync::Arc::new(|_p: &std::path::Path| None);
}

fn context_types(ctx: &ScriptContext) {
    let _ = (&ctx.time, &ctx.transform, &ctx.gamepads, &ctx.touch, &ctx.action_pressed, &ctx.action_axis_2d);
    let _ = (&ctx.children, ctx.self_entity, ctx.self_entity_id, &ctx.self_entity_name);
    let _ = (&ctx.found_entities, &ctx.entities_by_tag, ctx.project_width, ctx.project_height, ctx.camera_ev);
    let _ = (ctx.new_position, ctx.env_fog_color, &ctx.commands, ctx.translation);
    let _ = ctx.extensions();
    let pad = GamepadSnapshot::default();
    let _ = (pad.id, pad.left_stick, pad.right_stick, pad.left_trigger, pad.right_trigger, pad.buttons, pad.buttons_just_pressed);
    let _: [&str; 16] = GAMEPAD_BUTTON_NAMES;
    let t = ScriptTime::default();
    let _ = (t.elapsed, t.delta, t.fixed_delta, t.frame_count);
    let tr = ScriptTransform::from_transform(&Transform::default());
    let _ = (tr.position, tr.rotation, tr.scale, tr.forward(), tr.right(), tr.up(), tr.euler_degrees());
    let ch: Option<&ChildNodeInfo> = ctx.children.first();
    let cc = ChildChange::default();
    let _ = (cc.new_position, cc.new_rotation, cc.translation);
    let touch = TouchState::default();
    let _ = (&touch.touches, touch.pinch, touch.rotation, &touch.taps);
    let f = TouchSnapshot::default();
    let _ = (f.id, f.position, f.start_position, f.delta, f.just_pressed, f.just_released);
    let _: f64 = TAP_MAX_SECONDS;
    let _: f32 = TAP_MAX_TRAVEL;
    let h = RaycastHit::default();
    let _ = (h.hit, h.entity, h.point, h.normal, h.distance);
}

fn inboxes() {
    let _: Vec<IncomingRpc> = ScriptRpcInbox::default().pending;
    let _: Vec<NetPlayerEvent> = ScriptNetLifecycleInbox::default().pending;
    let n = NetworkBridge::default();
    let _ = (n.is_server, n.is_connected, n.player_count);
    let _: Vec<UiCallback> = ScriptUiInbox::default().pending;
    let _: Vec<SceneEvent> = ScriptSceneInbox::default().pending;
    let _: Vec<AnimEvent> = ScriptAnimEventInbox::default().pending;
    let _ = ScriptDrawBuffer::default().per_entity;
    let _ = ScriptDrawSurfaces::default().per_entity;
    let _ = DrawCmd::Circle { cx: 0.0, cy: 0.0, r: 1.0, color: [1.0; 4] };
}

fn get_handlers() {
    let _ = call_get(None, "Transform", "translation.x");
    let _ = call_get_component(None, "Transform");
    let _: Vec<String> = call_get_components(None);
    let _: Option<AssetProgressSnapshot> = call_asset_progress();
    let _: Option<SceneLoadSnapshot> = call_scene_load();
    set_asset_progress(AssetProgressSnapshot::default());
    set_scene_load(SceneLoadSnapshot::default());
    set_get_handler(Box::new(|_, _, _| None));
    set_get_component_handler(Box::new(|_, _| None));
    set_get_components_handler(Box::new(|_| Vec::new()));
    clear_get_handler();
    let _ = AssetProgressBridge::default().snapshot;
    let _ = SceneLoadBridge::default().snapshot;
}

fn syntax(s: &CodeSyntaxes) {
    let _ = s.for_extension("js");
}

#[test]
fn every_documented_path_resolves() {}
