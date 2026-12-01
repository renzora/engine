//! Guide lines in the 2D view: drag one out of a ruler, drag it to move it,
//! drag it back onto the ruler to remove it.
//!
//! The top ruler makes horizontal guides and the left one vertical guides, the
//! way the rulers read. `Shift` while dragging snaps a guide to the grid.
//! Moved sprites snap to guides (`renzora_gizmo`'s smart snap reads
//! [`Guides2d`]), which is what they are for: lining a row of props up with a
//! wall, keeping a margin.
//!
//! Guides are the project's, saved in `~/.renzora/settings.toml` under their own
//! section keyed by project path. Not in the project's own editor-state section:
//! that one is written whole by the tab restore, which would drop them.

use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use renzora_project_api::{settings_file, CurrentProject, PlayModeState};
use renzora_viewport_api::{GuideHover2d, Guides2d, ViewportSettings, ViewportState, ViewportView};

use crate::overlay_2d::RULER;

/// Screen pixels within which the pointer grabs a guide.
const GRAB_PX: f32 = 4.0;

const GUIDE: Color = Color::srgba(0.35, 0.8, 1.0, 0.8);

/// The settings-file section guides live in, keyed by project path.
const SECTION: &str = "guides_2d";

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    /// A vertical line, at an x.
    Vertical,
    /// A horizontal line, at a y.
    Horizontal,
}

/// A guide being dragged: which list it is in and where.
#[derive(Clone, Copy)]
struct Dragging {
    axis: Axis,
    index: usize,
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<Guides2d>().init_resource::<GuideHover2d>().add_systems(
        Update,
        (
            load_guides.run_if(resource_exists_and_changed::<CurrentProject>),
            (drag_guides, draw_guides).chain().after(renzora_viewport_api::Camera2dControlSystems),
            save_guides.run_if(resource_changed::<Guides2d>),
        )
            .chain()
            .run_if(in_state(renzora_editor_framework::SplashState::Editor)),
    );
}

fn project_key(project: &CurrentProject) -> String {
    project.path.to_string_lossy().replace('\\', "/")
}

fn load_guides(project: Res<CurrentProject>, mut guides: ResMut<Guides2d>) {
    let saved = settings_file::load_section::<BTreeMap<String, Guides2d>>(SECTION)
        .and_then(|mut all| all.remove(&project_key(&project)))
        .unwrap_or_default();
    if *guides != saved {
        *guides = saved;
    }
}

fn save_guides(project: Option<Res<CurrentProject>>, guides: Res<Guides2d>) {
    let Some(project) = project else { return };
    let mut all = settings_file::load_section::<BTreeMap<String, Guides2d>>(SECTION).unwrap_or_default();
    let key = project_key(&project);
    if all.get(&key) == Some(&*guides) {
        return;
    }
    if guides.vertical.is_empty() && guides.horizontal.is_empty() {
        all.remove(&key);
    } else {
        all.insert(key, guides.clone());
    }
    if let Err(e) = settings_file::save_section(SECTION, &all) {
        warn!("[guides] could not save: {e}");
    }
}

/// Make, move and remove guides with the left button.
#[allow(clippy::too_many_arguments)]
fn drag_guides(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    viewport: Option<Res<ViewportState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &Transform), With<renzora_scene_api::EditorCamera2d>>,
    mut guides: ResMut<Guides2d>,
    mut hover: ResMut<GuideHover2d>,
    mut dragging: Local<Option<Dragging>>,
) {
    let set_hover = |hover: &mut GuideHover2d, v: bool| {
        if hover.0 != v {
            hover.0 = v;
        }
    };
    let Some(settings) = settings else { return };
    let usable = settings.viewport_view == ViewportView::Two
        && settings.show_guides_2d
        && !play.is_some_and(|p| p.is_in_play_mode());
    let (Some(vs), Ok(window), Ok((camera, cam_tf))) = (viewport, windows.single(), cameras.single()) else {
        return;
    };
    let Some(cursor) = window.cursor_position().filter(|_| usable) else {
        *dragging = None;
        set_hover(&mut hover, false);
        return;
    };
    let cam_gt = GlobalTransform::from(*cam_tf);
    let image = vs.current_size.as_vec2();
    if image.x <= 0.0 || vs.screen_size.x <= 0.0 {
        return;
    }
    let to_world = |p: Vec2| camera.viewport_to_world_2d(&cam_gt, (p - vs.screen_position) * image / vs.screen_size).ok();
    let Some(world) = to_world(cursor) else { return };
    // World units one screen pixel covers, for the grab distance.
    let per_px = to_world(cursor + Vec2::X).map_or(1.0, |w| (w.x - world.x).abs().max(1e-4));
    let local = cursor - vs.screen_position;
    let inside = local.cmpge(Vec2::ZERO).all() && local.cmplt(vs.screen_size).all();
    // No rulers are drawn while the grid is isometric (see `overlay_2d`), so
    // there is nothing there to pull a guide out of.
    let rulers = settings.show_rulers_2d && settings.grid_shape_2d != renzora_scene_api::grid::GridShape::Isometric;
    let on_top_ruler = rulers && inside && local.y < RULER;
    let on_left_ruler = rulers && inside && local.x < RULER;

    if let Some(d) = *dragging {
        let snap = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        let cell = settings.grid_size_2d.max(1.0);
        let at = |v: f32| if snap { (v / cell).round() * cell } else { v.round() };
        let list = match d.axis {
            Axis::Vertical => &mut guides.vertical,
            Axis::Horizontal => &mut guides.horizontal,
        };
        if mouse.pressed(MouseButton::Left) {
            let value = at(if d.axis == Axis::Vertical { world.x } else { world.y });
            if let Some(slot) = list.get_mut(d.index) {
                if *slot != value {
                    *slot = value;
                }
            }
        } else {
            // Dropped back on a ruler, or outside the view: gone.
            if (on_top_ruler || on_left_ruler || !inside) && d.index < list.len() {
                list.remove(d.index);
            }
            *dragging = None;
        }
        set_hover(&mut hover, true);
        return;
    }

    let near = |v: f32, w: f32| (v - w).abs() / per_px <= GRAB_PX;
    let grab = guides
        .vertical
        .iter()
        .position(|&x| near(x, world.x))
        .map(|i| (Axis::Vertical, i))
        .or_else(|| guides.horizontal.iter().position(|&y| near(y, world.y)).map(|i| (Axis::Horizontal, i)));
    let over = inside && vs.hovered && (on_top_ruler || on_left_ruler || grab.is_some());
    set_hover(&mut hover, over);
    if !over || !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    *dragging = Some(match (on_top_ruler, on_left_ruler, grab) {
        // The corner where the rulers meet makes nothing.
        (true, true, _) => return,
        (true, false, _) => {
            guides.horizontal.push(world.y.round());
            Dragging { axis: Axis::Horizontal, index: guides.horizontal.len() - 1 }
        }
        (false, true, _) => {
            guides.vertical.push(world.x.round());
            Dragging { axis: Axis::Vertical, index: guides.vertical.len() - 1 }
        }
        (false, false, Some((axis, index))) => Dragging { axis, index },
        (false, false, None) => return,
    });
}

/// Each guide as a line across the whole visible area.
fn draw_guides(
    settings: Option<Res<ViewportSettings>>,
    play: Option<Res<PlayModeState>>,
    guides: Res<Guides2d>,
    viewport: Option<Res<ViewportState>>,
    cameras: Query<(&Camera, &Transform), With<renzora_scene_api::EditorCamera2d>>,
    mut gizmos: Gizmos,
) {
    let show = settings.is_some_and(|s| s.viewport_view == ViewportView::Two && s.show_guides_2d)
        && !play.is_some_and(|p| p.is_in_play_mode());
    if !show || (guides.vertical.is_empty() && guides.horizontal.is_empty()) {
        return;
    }
    let (Some(vs), Ok((camera, cam_tf))) = (viewport, cameras.single()) else { return };
    let cam_gt = GlobalTransform::from(*cam_tf);
    let (Ok(a), Ok(b)) = (
        camera.viewport_to_world_2d(&cam_gt, Vec2::ZERO),
        camera.viewport_to_world_2d(&cam_gt, vs.current_size.as_vec2()),
    ) else {
        return;
    };
    let (min, max) = (a.min(b), a.max(b));
    for &x in &guides.vertical {
        gizmos.line_2d(Vec2::new(x, min.y), Vec2::new(x, max.y), GUIDE);
    }
    for &y in &guides.horizontal {
        gizmos.line_2d(Vec2::new(min.x, y), Vec2::new(max.x, y), GUIDE);
    }
}
