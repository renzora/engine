//! Editor-only half of `renzora_distance_fog` — the **Fog** section of the
//! `WorldEnvironment` inspector.
//!
//! Fog is no longer a separately-addable component. It's a section of the one
//! `WorldEnvironment`: the entry shows
//! whenever the selected entity has a `WorldEnvironment`, its enable toggle
//! drives `WorldEnvironment::fog.enabled`, and the native drawer edits the fog
//! sub-section. No add/remove — it's intrinsic to the environment.

use bevy::prelude::*;
use renzora_editor_api::{AppEditorExt, InspectorEntry};
use renzora_world_api::WorldEnvironment;

fn inspector_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "world_env_fog",
        display_name: "Fog",
        icon: "cloud-fog",
        category: "environment",
        has_fn: |world, entity| world.get::<WorldEnvironment>(entity).is_some(),
        // Intrinsic to the WorldEnvironment — not added or removed on its own.
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: Some(|world, entity| {
            world
                .get::<WorldEnvironment>(entity)
                .map(|e| e.fog.enabled)
                .unwrap_or(false)
        }),
        set_enabled_fn: Some(|world, entity, val| {
            if let Some(mut e) = world.get_mut::<WorldEnvironment>(entity) {
                e.fog.enabled = val;
            }
        }),
        fields: vec![],
    }
}

/// Native (bevy_ui) drawer for the fog section: a light-color picker plus bound
/// numeric rows, all editing `WorldEnvironment::fog`.
fn fog_native_ui(world: &mut World, entity: Entity) -> Entity {
    use renzora_ui::inspector::{color_field, inspector_body, inspector_row};
    use renzora_ui::reactive::tracked::{bind_2way, bind_display};
    use renzora_ui::reactive::Rx;
    use renzora_ui::widgets::{drag_value, dropdown, DragRange};

    // Read initial values up front (inspector_body borrows World).
    let Some(e) = world.get::<WorldEnvironment>(entity) else {
        return world.spawn(Node::default()).id();
    };
    let f = &e.fog;
    let (mode, start, end, density, exponent) = (f.mode, f.start, f.end, f.density, f.directional_light_exponent);

    inspector_body(world, move |commands, fonts| {
        let col = commands
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                padding: UiRect::all(Val::Px(2.0)),
                ..default()
            })
            .id();
        let mut kids: Vec<Entity> = Vec::new();

        // In the order `FogSection::mode` numbers them.
        let mode = dropdown(
            commands,
            fonts,
            &["Linear", "Exponential", "Exponential Squared", "Atmospheric"],
            mode as usize,
        );
        bind_2way(
            commands,
            mode,
            move |w| w.get::<WorldEnvironment>(entity).map(|e| e.fog.mode as usize).unwrap_or(0),
            move |w, v: &usize| {
                if let Some(mut e) = w.get_mut::<WorldEnvironment>(entity) {
                    e.fog.mode = *v as u32;
                }
            },
        );
        kids.push(inspector_row(commands, &fonts.ui, "Mode", mode));

        let color = color_field(
            commands,
            move |w| w.get::<WorldEnvironment>(entity).map(|e| e.fog.color).unwrap_or([0.0; 3]),
            move |w, rgb: [f32; 3]| {
                if let Some(mut e) = w.get_mut::<WorldEnvironment>(entity) {
                    e.fog.color = rgb;
                }
            },
        );
        kids.push(inspector_row(commands, &fonts.ui, "Color", color));

        // Density per kilometre. Per metre, as it is stored, a haze over a few
        // kilometres is 0.0005, which shows as 0.001 and cannot be dragged to.
        let dv = drag_value(commands, &fonts.ui, "", (210, 210, 220), density * 1000.0, 0.02);
        commands.entity(dv).insert(DragRange { min: 0.0, max: 1000.0 });
        bind_2way(
            commands,
            dv,
            move |w| w.get::<WorldEnvironment>(entity).map(|e| e.fog.density * 1000.0).unwrap_or(0.0),
            move |w, v: &f32| {
                if let Some(mut e) = w.get_mut::<WorldEnvironment>(entity) {
                    e.fog.density = *v / 1000.0;
                }
            },
        );
        let density = inspector_row(commands, &fonts.ui, "Density (/km)", dv);
        kids.push(density);

        // "Light Color" → HSV picker, two-way bound to the directional-light tint.
        let light_color = color_field(
            commands,
            move |w| {
                w.get::<WorldEnvironment>(entity)
                    .map(|e| e.fog.directional_light_color)
                    .unwrap_or([0.0; 3])
            },
            move |w, rgb: [f32; 3]| {
                if let Some(mut e) = w.get_mut::<WorldEnvironment>(entity) {
                    e.fog.directional_light_color = rgb;
                }
            },
        );
        kids.push(inspector_row(commands, &fonts.ui, "Light Color", light_color));

        // Bound numeric rows (label + scrubbable value).
        macro_rules! frow {
            ($label:expr, $field:ident, $init:expr, $speed:expr, $min:expr, $max:expr) => {{
                let dv = drag_value(commands, &fonts.ui, "", (210, 210, 220), $init, $speed);
                commands.entity(dv).insert(DragRange { min: $min, max: $max });
                bind_2way(
                    commands,
                    dv,
                    move |w| {
                        w.get::<WorldEnvironment>(entity)
                            .map(|e| e.fog.$field)
                            .unwrap_or(0.0)
                    },
                    move |w, v: &f32| {
                        if let Some(mut e) = w.get_mut::<WorldEnvironment>(entity) {
                            e.fog.$field = *v;
                        }
                    },
                );
                inspector_row(commands, &fonts.ui, $label, dv)
            }};
        }
        kids.push(frow!("Light Exponent", directional_light_exponent, exponent, 0.1, 1.0, 64.0));
        let start = frow!("Start", start, start, 0.5, 0.0, 10000.0);
        let end = frow!("End", end, end, 0.5, 0.0, 10000.0);
        kids.extend([start, end]);

        // Linear fog runs from Start to End and every other mode by Density.
        // Showing all three left two of them doing nothing in any mode.
        let linear = move |w: &Rx| w.get::<WorldEnvironment>(entity).is_some_and(|e| e.fog.mode == 0);
        bind_display(commands, start, linear);
        bind_display(commands, end, linear);
        bind_display(commands, density, move |w| !linear(w));

        commands.entity(col).add_children(&kids);
        col
    })
}

/// Editor-scope companion to `renzora_distance_fog::DistanceFogPlugin`.
#[derive(Default)]
pub struct DistanceFogEditorPlugin;

impl Plugin for DistanceFogEditorPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] DistanceFogEditorPlugin");
        app.register_inspector(inspector_entry())
            .inspector_reads::<WorldEnvironment>("world_env_fog");
        app.register_native_inspector_ui("world_env_fog", fog_native_ui);
    }
}
