//! HSV color picker — a saturation/value square + hue strip (painted by a
//! `UiMaterial`) with draggable handles and a live preview swatch.

use bevy::asset::Asset;
use bevy::prelude::*;
use bevy::reflect::TypePath;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;
use crate::UiCursor;
use bevy::ui_render::prelude::{MaterialNode, UiMaterial};
use bevy::ui_render::UiMaterialPlugin;
use bevy::window::SystemCursorIcon;

use crate::interaction::PASS_THROUGH;
use crate::reactive::Rx;
use crate::theme::*;
use crate::UiInteraction;

pub(crate) mod editor;
pub use editor::{color_editor, color_editor_rgba};

pub(crate) struct ColorPickerPlugin;

impl Plugin for ColorPickerPlugin {
    fn build(&self, app: &mut App) {
        bevy::asset::embedded_asset!(app, "colorpicker.wesl");
        app.add_plugins(UiMaterialPlugin::<PickerMaterial>::default());
        // All three work on a picker's own entities: idle without one.
        app.add_systems(
            Update,
            (picker_attach, picker_sync, hsv_drag).run_if(any_with_component::<PickerData>),
        );
        app.init_resource::<editor::RecentColors>();
        app.add_systems(
            Update,
            (
                editor::color_popup_changed.run_if(any_with_component::<editor::ColorPanel>),
                (editor::hex_edit, editor::channel_edit, editor::color_actions)
                    .run_if(any_with_component::<editor::ColorEditor>),
                editor::eyedropper.run_if(any_with_component::<editor::EyedropperOverlay>),
            ),
        );
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub(crate) struct PickerMaterial {
    #[uniform(0)]
    pub(crate) params: Vec4,
}

impl UiMaterial for PickerMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://renzora_ui/widgets/colorpicker/colorpicker.wesl".into()
    }
}

#[derive(Component)]
pub(crate) struct PickerData {
    mode: f32,
    hue: f32,
}

#[derive(Component)]
pub(crate) struct PickerSquare {
    root: Entity,
}

#[derive(Component)]
pub(crate) struct PickerHue {
    root: Entity,
}

#[derive(Component)]
pub(crate) struct HsvPicker {
    hue: f32,
    s: f32,
    v: f32,
    sv: Entity,
    sv_handle: Entity,
    hue_handle: Entity,
    preview: Entity,
}

/// An HSV color picker (sat/val square + hue strip + preview). `hue/s/v` in 0..1.
pub fn hsv_picker(commands: &mut Commands, hue: f32, s: f32, v: f32) -> Entity {
    hsv_picker_parts(commands, hue, s, v).0
}

/// [`hsv_picker`], also returning the column the preview swatch sits in, which
/// has room under the swatch for a caller's own buttons.
fn hsv_picker_parts(commands: &mut Commands, hue: f32, s: f32, v: f32) -> (Entity, Entity) {
    let root = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexStart,
                column_gap: Val::Px(8.0),
                ..default()
            },
            Name::new("hsv-picker"),
        ))
        .id();
    let sv = commands
        .spawn((
            Node {
                width: Val::Px(120.0),
                height: Val::Px(120.0),
                position_type: PositionType::Relative,
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            PickerData { mode: 0.0, hue },
            PickerSquare { root },
            UiInteraction::default(),
            UiCursor::default(),
            crate::cursor_icon::HoverCursor(SystemCursorIcon::Crosshair),
            Name::new("sv-square"),
        ))
        .id();
    let sv_handle = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(s * 100.0),
                top: Val::Percent((1.0 - v) * 100.0),
                margin: UiRect::all(Val::Px(-5.0)),
                width: Val::Px(10.0),
                height: Val::Px(10.0),
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(5.0)),
                ..default()
            },
            BorderColor::all(rgb(text_primary())),
            PASS_THROUGH,
            Name::new("sv-handle"),
        ))
        .id();
    commands.entity(sv).add_child(sv_handle);
    let hue_node = commands
        .spawn((
            Node {
                width: Val::Px(16.0),
                height: Val::Px(120.0),
                position_type: PositionType::Relative,
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            PickerData { mode: 1.0, hue: 0.0 },
            PickerHue { root },
            UiInteraction::default(),
            UiCursor::default(),
            crate::cursor_icon::HoverCursor(SystemCursorIcon::Crosshair),
            Name::new("hue-strip"),
        ))
        .id();
    let hue_handle = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Percent(hue * 100.0),
                margin: UiRect::top(Val::Px(-1.5)),
                width: Val::Percent(100.0),
                height: Val::Px(3.0),
                ..default()
            },
            BackgroundColor(rgb(text_primary())),
            PASS_THROUGH,
            Name::new("hue-handle"),
        ))
        .id();
    commands.entity(hue_node).add_child(hue_handle);
    let preview = commands
        .spawn((
            Node {
                width: Val::Px(28.0),
                height: Val::Px(28.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                ..default()
            },
            BackgroundColor(Color::hsv(hue * 360.0, s, v)),
            BorderColor::all(rgb(border())),
            Name::new("color-preview"),
        ))
        .id();
    let side = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(5.0),
                ..default()
            },
            Name::new("hsv-picker-side"),
        ))
        .id();
    commands.entity(side).add_child(preview);
    commands.entity(root).add_children(&[sv, hue_node, side]);
    commands.entity(root).insert(HsvPicker {
        hue,
        s,
        v,
        sv,
        sv_handle,
        hue_handle,
        preview,
    });
    (root, side)
}

fn picker_attach(
    mut commands: Commands,
    mut materials: ResMut<Assets<PickerMaterial>>,
    surfaces: Query<(Entity, &PickerData), Without<MaterialNode<PickerMaterial>>>,
) {
    for (e, d) in &surfaces {
        let handle = materials.add(PickerMaterial {
            params: Vec4::new(d.mode, d.hue, 0.0, 0.0),
        });
        // `try_insert`: the surface entity can be despawned the same frame this
        // command is applied (e.g. an inspector/settings panel holding the
        // picker is torn down on a play-mode transition), and a plain `insert`
        // onto a dead entity panics under Bevy 0.18's strict command handler.
        commands.entity(e).try_insert(MaterialNode(handle));
    }
}

fn picker_sync(
    mut materials: ResMut<Assets<PickerMaterial>>,
    surfaces: Query<(&PickerData, &MaterialNode<PickerMaterial>), Changed<PickerData>>,
) {
    for (d, mat) in &surfaces {
        if let Some(mut m) = materials.get_mut(&mat.0) {
            m.params = Vec4::new(d.mode, d.hue, 0.0, 0.0);
        }
    }
}

fn apply_picker(
    p: &HsvPicker,
    nodes: &mut Query<&mut Node>,
    bgs: &mut Query<&mut BackgroundColor>,
) {
    if let Ok(mut n) = nodes.get_mut(p.sv_handle) {
        n.left = Val::Percent(p.s * 100.0);
        n.top = Val::Percent((1.0 - p.v) * 100.0);
    }
    if let Ok(mut n) = nodes.get_mut(p.hue_handle) {
        n.top = Val::Percent(p.hue * 100.0);
    }
    if let Ok(mut bg) = bgs.get_mut(p.preview) {
        bg.0 = Color::hsv(p.hue * 360.0, p.s, p.v);
    }
}

fn hsv_drag(
    squares: Query<(&UiInteraction, &UiCursor, &PickerSquare)>,
    hues: Query<(&UiInteraction, &UiCursor, &PickerHue)>,
    mut pickers: Query<&mut HsvPicker>,
    mut datas: Query<&mut PickerData>,
    mut nodes: Query<&mut Node>,
    mut bgs: Query<&mut BackgroundColor>,
) {
    for (interaction, rcp, sq) in &squares {
        if *interaction == UiInteraction::Pressed {
            if let (Some(n), Ok(mut p)) = (rcp.normalized, pickers.get_mut(sq.root)) {
                p.s = (n.x + 0.5).clamp(0.0, 1.0);
                p.v = (0.5 - n.y).clamp(0.0, 1.0);
                apply_picker(&p, &mut nodes, &mut bgs);
            }
        }
    }
    for (interaction, rcp, hu) in &hues {
        if *interaction == UiInteraction::Pressed {
            if let (Some(n), Ok(mut p)) = (rcp.normalized, pickers.get_mut(hu.root)) {
                p.hue = (n.y + 0.5).clamp(0.0, 1.0);
                if let Ok(mut d) = datas.get_mut(p.sv) {
                    d.hue = p.hue;
                }
                apply_picker(&p, &mut nodes, &mut bgs);
            }
        }
    }
}

// ── Two-way binding to RGB state ─────────────────────────────────────────────

use bevy::color::{Hsva, Srgba};

/// Two-way bind an [`hsv_picker`] (its root entity) to an RGB `[f32; 3]` (0..1)
/// piece of state. Dragging the picker writes the state; external changes update
/// the picker. Greyscale colors keep the picker's current hue so the hue strip
/// doesn't jump.
pub fn bind_hsv_picker(
    commands: &mut Commands,
    picker: Entity,
    get: impl Fn(&Rx) -> [f32; 3] + Send + Sync + 'static,
    set: impl Fn(&mut World, [f32; 3]) + Send + Sync + 'static,
) {
    let mut last: Option<[f32; 3]> = None;
    // Anchored to the picker so it stops running while its pane is a hidden dock
    // tab — see `react_anchored`.
    crate::reactive::react_anchored(commands, picker, move |world: &mut World| {
        if world.get_entity(picker).is_err() {
            return false;
        }
        let Some((h, s, v)) = world.get::<HsvPicker>(picker).map(|p| (p.hue, p.s, p.v)) else {
            return true;
        };
        let rgb_picker = hsv01_to_rgb(h, s, v);
        let rgb_state = get(&Rx::new(&*world));
        match last {
            None => {
                apply_rgb_to_picker(world, picker, rgb_state);
                last = Some(rgb_state);
            }
            Some(l) => {
                if !approx_rgb(rgb_picker, l) {
                    set(world, rgb_picker);
                    last = Some(rgb_picker);
                } else if !approx_rgb(rgb_state, l) {
                    apply_rgb_to_picker(world, picker, rgb_state);
                    last = Some(rgb_state);
                }
            }
        }
        true
    });
}

fn approx_rgb(a: [f32; 3], b: [f32; 3]) -> bool {
    (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3 && (a[2] - b[2]).abs() < 1e-3
}

fn hsv01_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let c = Srgba::from(Hsva::new(h * 360.0, s, v, 1.0));
    [c.red, c.green, c.blue]
}

fn apply_rgb_to_picker(world: &mut World, root: Entity, rgb: [f32; 3]) {
    let hsva = Hsva::from(Srgba::new(rgb[0], rgb[1], rgb[2], 1.0));
    let (h, s, v) = (hsva.hue / 360.0, hsva.saturation, hsva.value);
    let Some((sv, sv_handle, hue_handle, preview)) = world
        .get::<HsvPicker>(root)
        .map(|p| (p.sv, p.sv_handle, p.hue_handle, p.preview))
    else {
        return;
    };
    // Keep the existing hue for greyscale (s≈0), where hue is undefined.
    if let Some(mut p) = world.get_mut::<HsvPicker>(root) {
        p.s = s;
        p.v = v;
        if s > 1e-4 {
            p.hue = h;
        }
    }
    let hue = world.get::<HsvPicker>(root).map(|p| p.hue).unwrap_or(h);
    if let Some(mut d) = world.get_mut::<PickerData>(sv) {
        d.hue = hue;
    }
    if let Some(mut n) = world.get_mut::<Node>(sv_handle) {
        n.left = Val::Percent(s * 100.0);
        n.top = Val::Percent((1.0 - v) * 100.0);
    }
    if let Some(mut n) = world.get_mut::<Node>(hue_handle) {
        n.top = Val::Percent(hue * 100.0);
    }
    if let Some(mut bg) = world.get_mut::<BackgroundColor>(preview) {
        bg.0 = Color::hsv(hue * 360.0, s, v);
    }
}
