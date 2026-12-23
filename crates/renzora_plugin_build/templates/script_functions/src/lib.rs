//! My Plugin: functions that scripts can call, in every scripting language the
//! project uses. From Lua, `my_plugin_push(0, 1, 0)` moves the script's entity.

use bevy::prelude::*;
use renzora::script_extension::{Bind, Binding, ScriptExtension, ScriptExtensions};
use renzora::{ScriptAction, ScriptActionValue};

struct Functions;

impl ScriptExtension for Functions {
    fn name(&self) -> &str {
        "my_plugin"
    }

    /// What there is to call. This only declares: the work is in `on_action`.
    fn bindings(&self) -> Vec<Binding> {
        vec![Bind::action("my_plugin_push", "my_plugin_push")
            // Three numbers: x, y and z. For others, `.arg("speed", ParamKind::Float)`.
            .xyz()
            .doc("Move the script's entity by this much.")
            .build()]
    }
}

/// Runs when a script calls one of the functions above. Every plugin sees every
/// call, so check the name first.
fn on_action(call: On<ScriptAction>, mut transforms: Query<&mut Transform>) {
    if call.name != "my_plugin_push" {
        return;
    }
    let number = |name: &str| match call.args.get(name) {
        Some(ScriptActionValue::Float(v)) => *v,
        Some(ScriptActionValue::Int(v)) => *v as f32,
        _ => 0.0,
    };
    if let Ok(mut transform) = transforms.get_mut(call.entity) {
        transform.translation += Vec3::new(number("x"), number("y"), number("z"));
    }
}

#[derive(Default)]
pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn build(&self, app: &mut App) {
        app.world_mut().get_resource_or_insert_with(ScriptExtensions::default).register(Functions);
        app.add_observer(on_action);
    }
}

renzora::plugin!(MyPlugin, Runtime);
