//! A probe for UI fill cost: which nodes paint how much of the window.
//!
//! The GPU's UI pass shades every pixel of every quad it is handed, whether
//! or not anything above covers it, and Bevy's border quad covers the node's
//! whole rectangle with the inside discarded, so a panel with a background, a
//! border and a shadow is three full layers of fragments before its content
//! starts. The profiler shows the total (the `ui` pass's fragment count over
//! the window's pixels); this names the nodes behind it.
//!
//! Off unless `RENZORA_UI_OVERDRAW` is set when the app starts. Its value is a
//! file path; every two seconds the report there is rewritten. A file, not
//! the Console, so a headless bench run can be read afterwards.

use std::fmt::Write as _;
use std::time::Duration;

use bevy::math::{Affine2, Rect};
use bevy::prelude::*;
use bevy::ui::{CalculatedClip, ComputedNode, UiGlobalTransform};
use bevy::window::PrimaryWindow;

pub(crate) fn plugin(app: &mut App) {
    let Some(path) = std::env::var_os("RENZORA_UI_OVERDRAW") else {
        return;
    };
    app.insert_resource(ReportPath(path.into()))
        .add_systems(Last, report);
}

#[derive(Resource)]
struct ReportPath(std::path::PathBuf);

/// Rows in the per-node table.
const ROWS: usize = 40;

/// The layers a node hands the UI pass, each a quad over its whole rectangle.
#[derive(Default, Clone, Copy)]
struct Layers {
    background: f64,
    border: f64,
    shadow: f64,
    image: f64,
    gradient: f64,
}

impl Layers {
    fn total(&self) -> f64 {
        self.background + self.border + self.shadow + self.image + self.gradient
    }
    fn add(&mut self, other: &Layers) {
        self.background += other.background;
        self.border += other.border;
        self.shadow += other.shadow;
        self.image += other.image;
        self.gradient += other.gradient;
    }
}

type NodeData = (
    Entity,
    &'static ComputedNode,
    &'static UiGlobalTransform,
    &'static InheritedVisibility,
    Option<&'static CalculatedClip>,
    Option<&'static BackgroundColor>,
    Option<&'static BorderColor>,
    Option<&'static BoxShadow>,
    Option<&'static ImageNode>,
    Option<&'static BackgroundGradient>,
);

#[allow(clippy::too_many_arguments)]
fn report(
    time: Res<Time<Real>>,
    path: Res<ReportPath>,
    window: Query<&Window, With<PrimaryWindow>>,
    nodes: Query<NodeData>,
    names: Query<(Option<&Name>, Option<&ChildOf>)>,
    mut since: Local<Duration>,
) {
    *since += time.delta();
    if *since < Duration::from_secs(2) {
        return;
    }
    *since = Duration::ZERO;
    let Ok(window) = window.single() else {
        return;
    };
    let screen = Rect::new(0.0, 0.0, window.physical_width() as f32, window.physical_height() as f32);
    let screen_area = (screen.width() * screen.height()) as f64;
    if screen_area <= 0.0 {
        return;
    }

    let mut total = Layers::default();
    let mut rows: Vec<(Entity, Layers, Vec2)> = Vec::new();
    for (entity, computed, transform, visible, clip, bg, border, shadow, image, gradient) in &nodes {
        if !visible.get() {
            continue;
        }
        let size = computed.size();
        if size.x <= 0.0 || size.y <= 0.0 {
            continue;
        }
        let center = transform.translation;
        let Some(area) = visible_area(Rect::from_center_size(center, size), clip, screen) else {
            continue;
        };
        let opaque = |c: Color| c.alpha() > 0.0;
        let mut layers = Layers::default();
        if bg.is_some_and(|b| opaque(b.0)) {
            layers.background = area;
        }
        if computed.border() != bevy::sprite::BorderRect::ZERO
            && border.is_some_and(|b| [b.left, b.top, b.right, b.bottom].into_iter().any(opaque))
        {
            layers.border = area;
        }
        if shadow.is_some_and(|s| s.0.iter().any(|s| opaque(s.color))) {
            // A lower bound: the shadow quad is larger than the node by its
            // blur and spread, and all of it is shaded.
            layers.shadow = area;
        }
        if image.is_some_and(|i| opaque(i.color)) {
            layers.image = area;
        }
        if gradient.is_some_and(|g| !g.0.is_empty()) {
            layers.gradient = area;
        }
        if layers.total() > 0.0 {
            total.add(&layers);
            rows.push((entity, layers, size));
        }
    }
    rows.sort_by(|a, b| b.1.total().total_cmp(&a.1.total()));

    let x = |v: f64| v / screen_area;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "window {}x{}: {:.2} layers over every pixel (background {:.2}, border {:.2}, shadow {:.2}, image {:.2}, gradient {:.2}); text and material nodes not counted",
        screen.width(),
        screen.height(),
        x(total.total()),
        x(total.background),
        x(total.border),
        x(total.shadow),
        x(total.image),
        x(total.gradient),
    );
    let _ = writeln!(out, "{} painting nodes; the largest, in windows' worth of pixels:", rows.len());
    let _ = writeln!(out, "  total    bg  border shadow image  grad  size        node");
    for (entity, l, size) in rows.iter().take(ROWS) {
        let _ = writeln!(
            out,
            "  {:.3} {:.3} {:.3}  {:.3}  {:.3} {:.3}  {:>4}x{:<4}  {}",
            x(l.total()),
            x(l.background),
            x(l.border),
            x(l.shadow),
            x(l.image),
            x(l.gradient),
            size.x as u32,
            size.y as u32,
            name_path(*entity, &names),
        );
    }
    if let Err(e) = std::fs::write(&path.0, out) {
        warn!("[ui-overdraw] could not write {}: {e}", path.0.display());
    }
}

/// The part of `rect` (world space) inside the screen and every clip rect, as
/// an area. Clip rects live in their clipping node's local space; ember's
/// chrome never rotates, so the bounds of the mapped corners are exact.
fn visible_area(rect: Rect, clip: Option<&CalculatedClip>, screen: Rect) -> Option<f64> {
    let mut visible = rect.intersect(screen);
    if let Some(clip) = clip {
        for r in clip.rects()? {
            let local = map_rect(r.world_to_clip_local, visible).intersect(r.rect);
            if local.is_empty() {
                return None;
            }
            visible = map_rect(r.world_to_clip_local.inverse(), local);
        }
    }
    (!visible.is_empty()).then(|| (visible.width() * visible.height()) as f64)
}

fn map_rect(t: Affine2, r: Rect) -> Rect {
    let a = t.transform_point2(r.min);
    let b = t.transform_point2(r.max);
    Rect::from_corners(a, b)
}

/// The node's name and its nearest named ancestors, outermost first.
fn name_path(entity: Entity, names: &Query<(Option<&Name>, Option<&ChildOf>)>) -> String {
    let mut parts = Vec::new();
    let mut at = Some(entity);
    let mut steps = 0;
    while let Some(e) = at {
        let Ok((name, parent)) = names.get(e) else { break };
        if let Some(name) = name {
            parts.push(name.as_str().to_string());
        } else if steps == 0 {
            parts.push(format!("{e}"));
        }
        at = parent.map(|p| p.parent());
        steps += 1;
        if parts.len() >= 4 || steps > 40 {
            break;
        }
    }
    parts.reverse();
    parts.join(" > ")
}
