//! The 2D colour eyedropper: with it up, a click in the 2D view samples the
//! colour on screen there and gives it to the selection.
//!
//! The sample is the finished pixel, lighting and all, read back from the
//! view's render target, because the point is matching what you see: a light
//! tuned to the torch it sits in, a tint matched to the floor beside it. The
//! texture's own pixel would ignore the lighting that made the torch look
//! orange in the first place.
//!
//! The colour goes into each selected entity's first colour field called
//! **Tint** or **Color** (a sprite's tint, a 2D light's colour, a mesh's base
//! colour), through that field's own inspector setter, so it is exactly what
//! typing the colour into the card would do and one undo step for the whole
//! selection. Found through the inspector registry rather than a list of
//! component types, so any card with such a field takes part without this
//! module naming it. The alpha a field already has is kept.
//!
//! One pick and the tool turns itself off, as a colour picker does; `Esc` or
//! the toolbar button puts it away without picking.

use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::window::PrimaryWindow;

use renzora_editor_framework::{EditorSelection, FieldDef, FieldType, FieldValue, InspectorRegistry};
use renzora_project_api::{InputFocusState, PlayModeState};
use renzora_scene_api::HideInHierarchy;
use renzora_viewport_api::{ViewportSettings, ViewportState, ViewportView};

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        eyedropper_click
            .after(renzora_viewport_api::Camera2dControlSystems)
            // Only works while the tool is up. The settings changing covers the
            // frame it goes down, on which the run that resets its `Local`
            // still has to happen. The state test shares the condition so that
            // change is not used up on the splash screen.
            .run_if(in_state(renzora_editor_framework::SplashState::Editor).and_then(
                |s: Option<Res<ViewportSettings>>| s.is_some_and(|s| s.eyedropper_2d || s.is_changed()),
            )),
    );
}

/// On a click while the tool is up, read back the view and sample the pixel
/// under the cursor. The tool is put away on the button's release rather than
/// its press, so the 2D picker, which runs in the same frame, still sees it up
/// and leaves the selection alone.
#[allow(clippy::too_many_arguments)]
fn eyedropper_click(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Option<ResMut<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    focus: Option<Res<InputFocusState>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    guide_hover: Option<Res<renzora_viewport_api::GuideHover2d>>,
    mut picked: Local<bool>,
    mut commands: Commands,
) {
    // Kept as `ResMut` and read through it, so the settings are marked changed
    // only by an actual write. `as_deref_mut` marked them changed every frame.
    let Some(mut settings) = settings else { return };
    if !settings.eyedropper_2d {
        *picked = false;
        return;
    }
    let escape = keys.just_pressed(KeyCode::Escape) && !focus.is_some_and(|f| f.ui_wants_keyboard);
    if settings.viewport_view != ViewportView::Two || play.is_some_and(|p| p.is_in_play_mode()) || escape {
        settings.eyedropper_2d = false;
        return;
    }
    if *picked {
        if !mouse.pressed(MouseButton::Left) {
            settings.eyedropper_2d = false;
            *picked = false;
        }
        return;
    }
    if !mouse.just_pressed(MouseButton::Left) || guide_hover.is_some_and(|g| g.0) {
        return;
    }
    let Some(vs) = viewport.as_deref() else { return };
    let (true, Some(image)) = (vs.hovered, vs.image_handle.clone()) else { return };
    let Some(cursor) = windows.single().ok().and_then(|w| w.cursor_position()) else { return };
    if vs.screen_size.x <= 0.0 || vs.screen_size.y <= 0.0 {
        return;
    }
    // Window pixels to render-target pixels: the target need not be the
    // panel's size (render resolution scaling).
    let local = (cursor - vs.screen_position) / vs.screen_size;
    let size = vs.current_size;
    let px = UVec2::new(
        ((local.x * size.x as f32) as u32).min(size.x.saturating_sub(1)),
        ((local.y * size.y as f32) as u32).min(size.y.saturating_sub(1)),
    );
    *picked = true;
    commands
        .spawn((Screenshot::image(image), HideInHierarchy, Name::new("Eyedropper Sample")))
        .observe(move |captured: On<ScreenshotCaptured>, mut commands: Commands| {
            commands.entity(captured.event_target()).try_despawn();
            match captured.image.get_color_at(px.x, px.y) {
                Ok(color) => {
                    let srgba = color.to_srgba();
                    commands.queue(move |w: &mut World| apply_color(w, srgba));
                }
                Err(e) => renzora_log_api::console_warn("Colour picker", format!("Could not read the view's colour: {e}")),
            }
        });
}

/// A colour field, where it lives, and how to read and write it.
struct ColorField {
    name: &'static str,
    rgba: bool,
    get_fn: fn(&World, Entity) -> Option<FieldValue>,
    set_fn: fn(&mut World, Entity, FieldValue),
}

/// The first field called Tint or Color holding a colour, groups included.
fn find_color_field(fields: &[FieldDef]) -> Option<ColorField> {
    fields.iter().find_map(|f| match &f.field_type {
        FieldType::Group { fields } => find_color_field(fields),
        FieldType::Color | FieldType::ColorRgba if matches!(f.name, "Tint" | "Color") => Some(ColorField {
            name: f.name,
            rgba: matches!(f.field_type, FieldType::ColorRgba),
            get_fn: f.get_fn,
            set_fn: f.set_fn,
        }),
        _ => None,
    })
}

/// Give `color` to every selected entity that has a Tint or Color field, as
/// one undo step, and say in the Console what was picked.
fn apply_color(world: &mut World, color: Srgba) {
    let hex = color.to_hex();
    let selected = world.get_resource::<EditorSelection>().map(|s| s.get_all()).unwrap_or_default();
    let targets: Vec<(Entity, ColorField)> = {
        let Some(registry) = world.get_resource::<InspectorRegistry>() else { return };
        selected
            .iter()
            .filter_map(|&e| {
                registry
                    .iter()
                    .filter(|entry| (entry.has_fn)(world, e))
                    .find_map(|entry| find_color_field(&entry.fields))
                    .map(|field| (e, field))
            })
            .collect()
    };
    if targets.is_empty() {
        renzora_log_api::console_info("Colour picker", format!("Picked {hex}; nothing selected takes a colour"));
        return;
    }
    let mut cmds: Vec<Box<dyn renzora_undo::UndoCommand>> = Vec::new();
    for (entity, field) in targets {
        let old = (field.get_fn)(world, entity);
        let new = if field.rgba {
            let alpha = match old {
                Some(FieldValue::ColorRgba(c)) => c[3],
                _ => 1.0,
            };
            FieldValue::ColorRgba([color.red, color.green, color.blue, alpha])
        } else {
            FieldValue::Color([color.red, color.green, color.blue])
        };
        let set_fn = field.set_fn;
        let writer: renzora_undo::FieldWriter = std::sync::Arc::new(move |w: &mut World, e: Entity, v: FieldValue| set_fn(w, e, v));
        cmds.push(Box::new(renzora_undo::FieldChangeCmd {
            entity,
            field_name: field.name,
            old: old.unwrap_or_else(|| new.clone()),
            new,
            set_fn: writer,
        }));
    }
    let count = cmds.len();
    let ctx = renzora_undo::active_context(world);
    renzora_undo::execute(world, ctx.clone(), Box::new(renzora_undo::CompoundCmd { label: "Pick colour".to_string(), cmds }));
    renzora_undo::seal(world, &ctx);
    renzora_log_api::console_info("Colour picker", format!("Picked {hex} for {count} selected"));
}
