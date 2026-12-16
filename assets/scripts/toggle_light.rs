//! Toggles a light on and off with a key, by flipping another entity's point
//! light intensity between zero and the brightness it had when it was last
//! switched off. The light is found by name, so it need not be related to this
//! entity.
//!
//! Setup: attach to any entity. The light is the entity named "lamp" with a
//! point light; press F to toggle it.

use bevy::prelude::*;
use renzora::{ScriptCtx, ScriptInput};

const LIGHT_NAME: &str = "lamp";
const TOGGLE_KEY: KeyCode = KeyCode::KeyF;
/// Intensity to switch on to when the lamp started dark. A lamp that was lit
/// comes back at the brightness it was authored with.
const BRIGHTNESS: f32 = 2000.0;

#[derive(Component)]
struct LampSwitch {
    lit: bool,
    /// The lamp's intensity when it was last switched off.
    on_intensity: Option<f32>,
}

fn update(ctx: &mut ScriptCtx) {
    if !ctx.has::<LampSwitch>() {
        ctx.insert(LampSwitch { lit: true, on_intensity: None });
    }
    let pressed = ctx
        .get_resource::<ScriptInput>()
        .is_some_and(|input| input.is_key_just_pressed(TOGGLE_KEY));
    if !pressed {
        return;
    }
    let Some(lamp) = find_named(ctx.world(), LIGHT_NAME) else { return };
    let Some(current) = ctx.get_on::<PointLight>(lamp).map(|l| l.intensity) else { return };
    let Some(mut switch) = ctx.get_mut::<LampSwitch>() else { return };
    switch.lit = !switch.lit;
    let intensity = if switch.lit {
        switch.on_intensity.unwrap_or(BRIGHTNESS)
    } else {
        if current > 0.0 {
            switch.on_intensity = Some(current);
        }
        0.0
    };
    drop(switch);

    if let Some(mut light) = ctx.get_mut_on::<PointLight>(lamp) {
        light.intensity = intensity;
    }
}

/// The entity with this name (its snake_case id), if there is one.
fn find_named(world: &mut World, name: &str) -> Option<Entity> {
    let mut names = world.query::<(Entity, &Name)>();
    names.iter(world).find(|(_, n)| n.as_str() == name).map(|(e, _)| e)
}

renzora::script!(update);
