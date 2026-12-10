//! Interaction transitions: make `hover:` / `pressed:` style overrides work,
//! with an optional smooth tween (`delay` / `duration`).
//!
//! Two kinds, both eased toward the state's target each frame:
//!
//! - [`Interactive`]: colours. `background`, `border_color` and `font_color`.
//! - [`HoverFx`]: movement. `scale`, `rotate`, `translate` (or `lift`),
//!   `opacity` and `glow`, written into the hover layer of the element's
//!   [`Motion`] so they combine with its animations instead of fighting them.
//!
//! An element inside a button follows the button: a label with
//! `hover:font_color` lights up when the pointer is anywhere on the button,
//! not only over the letters.
//!
//! Each keeps the colour or pose it is showing itself, rather than reading it
//! back from the components: an `opacity` fade rewrites those colours, and
//! easing from a faded colour would never arrive.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use crate::markup::motion::{Motion, Pose};
use crate::UiInteraction;

/// Easing time for movement when no `duration` is given. Colours snap by
/// default (as they always have); a scale or lift that snaps looks broken.
const DEFAULT_FX_SECONDS: f32 = 0.14;

/// State-dependent colors for an interactive element. Missing states fall back:
/// pressed → hover → base, hover → base.
#[derive(Component, Default)]
pub struct Interactive {
    pub base_bg: Option<Color>,
    pub hover_bg: Option<Color>,
    pub pressed_bg: Option<Color>,
    pub base_border: Option<Color>,
    pub hover_border: Option<Color>,
    pub pressed_border: Option<Color>,
    pub base_text: Option<Color>,
    pub hover_text: Option<Color>,
    pub pressed_text: Option<Color>,
    /// Tween time in seconds; 0 = snap instantly.
    pub duration: f32,
    /// What is showing now. Leave these at their default; the system fills
    /// them in from the base colours on its first run.
    pub cur_bg: Option<Color>,
    pub cur_border: Option<Color>,
    pub cur_text: Option<Color>,
}

fn pick(s: UiInteraction, base: Option<Color>, hover: Option<Color>, pressed: Option<Color>) -> Option<Color> {
    match s {
        UiInteraction::Pressed => pressed.or(hover).or(base),
        UiInteraction::Hovered => hover.or(base),
        UiInteraction::None => base,
    }
}

/// The state an element's hover styles follow: its own, or that of the
/// button it sits in.
pub(crate) fn interaction_of(
    e: Entity,
    interactions: &Query<&UiInteraction>,
    buttons: &Query<(), With<crate::game_ui::components::UiButton>>,
    parents: &Query<&ChildOf>,
) -> UiInteraction {
    if buttons.contains(e) {
        if let Ok(i) = interactions.get(e) {
            return *i;
        }
    }
    let mut up = e;
    for _ in 0..8 {
        let Ok(p) = parents.get(up) else { break };
        up = p.parent();
        if buttons.contains(up) {
            return interactions.get(up).copied().unwrap_or_default();
        }
    }
    interactions.get(e).copied().unwrap_or_default()
}

/// Frame-rate-independent ease toward `b`. `t` is the per-frame fraction.
fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let a = a.to_linear();
    let b = b.to_linear();
    LinearRgba::new(
        a.red + (b.red - a.red) * t,
        a.green + (b.green - a.green) * t,
        a.blue + (b.blue - a.blue) * t,
        a.alpha + (b.alpha - a.alpha) * t,
    )
    .into()
}

/// Ease the colour being shown toward `target`, returning the new one when it
/// moved. Close enough counts as arrived, so a finished ease stops writing.
fn ease(cur: &mut Option<Color>, target: Option<Color>, factor: f32) -> Option<Option<Color>> {
    let next = match (target, *cur) {
        (Some(t), Some(c)) => {
            let n = lerp_color(c, t, factor);
            let close = n.to_linear().to_vec4().distance(t.to_linear().to_vec4()) < 1e-3;
            Some(if close { t } else { n })
        }
        (Some(t), None) => Some(t),
        (None, _) => None,
    };
    if next == *cur {
        return None;
    }
    *cur = next;
    Some(next)
}

fn factor(duration: f32, dt: f32) -> f32 {
    if duration <= 0.0 {
        1.0
    } else {
        (dt / duration).clamp(0.0, 1.0)
    }
}

/// Every interactive box, with whichever of its paint slots it has.
type InteractivePaint<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Interactive,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut BorderColor>,
        Option<&'static mut TextColor>,
        Option<&'static mut crate::markup::shape::BoxShape>,
    ),
>;

fn apply_interactive(
    time: Res<Time>,
    mut q: InteractivePaint,
    interactions: Query<&UiInteraction>,
    buttons: Query<(), With<crate::game_ui::components::UiButton>>,
    parents: Query<&ChildOf>,
) {
    let dt = time.delta_secs();
    for (e, mut it, bg, border, text, shape) in &mut q {
        let state = interaction_of(e, &interactions, &buttons, &parents);
        let f = factor(it.duration, dt);
        let it = &mut *it;
        if it.cur_bg.is_none() && it.cur_border.is_none() && it.cur_text.is_none() {
            it.cur_bg = it.base_bg;
            it.cur_border = it.base_border;
            it.cur_text = it.base_text;
        }
        let bg_next = ease(&mut it.cur_bg, pick(state, it.base_bg, it.hover_bg, it.pressed_bg), f);
        let border_next = ease(
            &mut it.cur_border,
            pick(state, it.base_border, it.hover_border, it.pressed_border),
            f,
        );
        let text_next = ease(&mut it.cur_text, pick(state, it.base_text, it.hover_text, it.pressed_text), f);

        // A shaped box paints through its shape, so its hover colours go
        // there; written to the box itself they would draw a rectangle.
        if let Some(mut shape) = shape {
            if let Some(c) = bg_next {
                shape.fill = c;
            }
            if let Some(c) = border_next {
                shape.stroke = c;
            }
        } else {
            if let (Some(Some(c)), Some(mut bg)) = (bg_next, bg) {
                bg.0 = c;
            }
            if let (Some(Some(c)), Some(mut border)) = (border_next, border) {
                *border = BorderColor::all(c);
            }
        }
        if let (Some(Some(c)), Some(mut t)) = (text_next, text) {
            t.0 = c;
        }
    }
}

/// One state's movement targets. Unset fields keep the element's own value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FxTarget {
    pub scale: Option<f32>,
    pub rotate: Option<f32>,
    pub translate: Option<Vec2>,
    pub opacity: Option<f32>,
    pub glow: Option<(f32, Color)>,
}

impl FxTarget {
    fn from_defs(defs: &HashMap<String, String>, prefix: &str) -> Self {
        let get = |k: &str| defs.get(&format!("{prefix}:{k}")).map(|v| v.trim().to_string());
        let px = |v: &str| v.trim().trim_end_matches("px").trim().parse::<f32>().ok();
        let translate = get("translate")
            .and_then(|v| {
                let mut it = v.split_whitespace();
                let x = px(it.next()?)?;
                let y = it.next().and_then(px).unwrap_or(0.0);
                Some(Vec2::new(x, y))
            })
            // `lift="4px"` raises the element: a translate straight up.
            .or_else(|| get("lift").and_then(|v| px(&v)).map(|l| Vec2::new(0.0, -l)));
        Self {
            scale: get("scale").and_then(|v| v.parse().ok()),
            rotate: get("rotate").and_then(|v| v.trim_end_matches("deg").trim().parse().ok()),
            translate,
            opacity: get("opacity").and_then(|v| crate::markup::motion::parse_opacity(&v)),
            glow: get("glow").and_then(|v| crate::markup::shape::parse_glow(&v)),
        }
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// `hover:` and `pressed:` movement for one element.
#[derive(Component, Clone, Debug)]
pub struct HoverFx {
    pub hover: FxTarget,
    pub pressed: FxTarget,
    /// Seconds to ease between states.
    pub duration: f32,
}

impl HoverFx {
    /// `None` when the element has no hover or press movement.
    pub fn from_defs(defs: &HashMap<String, String>, duration: Option<f32>) -> Option<Self> {
        let hover = FxTarget::from_defs(defs, "hover");
        let pressed = FxTarget::from_defs(defs, "pressed");
        if hover.is_empty() && pressed.is_empty() {
            return None;
        }
        Some(Self {
            hover,
            pressed,
            duration: duration.filter(|d| *d > 0.0).unwrap_or(DEFAULT_FX_SECONDS),
        })
    }

    /// The largest glow any state asks for, which a shaped box's paint layer
    /// must be sized for when it is made.
    pub fn max_glow_reach(&self) -> Option<f32> {
        [self.hover.glow, self.pressed.glow]
            .into_iter()
            .flatten()
            .map(|(r, _)| r)
            .reduce(f32::max)
    }

    fn target(&self, s: UiInteraction) -> (Pose, Option<(f32, Color)>) {
        let (h, p) = (&self.hover, &self.pressed);
        let field = |pressed: Option<f32>, hover: Option<f32>| match s {
            UiInteraction::Pressed => pressed.or(hover),
            UiInteraction::Hovered => hover,
            UiInteraction::None => None,
        };
        let translate = match s {
            UiInteraction::Pressed => p.translate.or(h.translate),
            UiInteraction::Hovered => h.translate,
            UiInteraction::None => None,
        };
        let glow = match s {
            UiInteraction::Pressed => p.glow.or(h.glow),
            UiInteraction::Hovered => h.glow,
            UiInteraction::None => None,
        };
        let pose = Pose {
            translate: translate.unwrap_or(Vec2::ZERO),
            rotate: field(p.rotate, h.rotate).unwrap_or(0.0),
            scale: Vec2::splat(field(p.scale, h.scale).unwrap_or(1.0)),
            opacity: field(p.opacity, h.opacity).unwrap_or(1.0),
            ..Pose::NEUTRAL
        };
        (pose, glow)
    }
}

fn lerp_pose(a: Pose, b: Pose, t: f32) -> Pose {
    let close = (a.translate - b.translate).length() < 0.01
        && (a.rotate - b.rotate).abs() < 0.01
        && (a.scale - b.scale).length() < 1e-4
        && (a.opacity - b.opacity).abs() < 1e-3;
    if close {
        return b;
    }
    Pose {
        translate: a.translate.lerp(b.translate, t),
        rotate: a.rotate + (b.rotate - a.rotate) * t,
        scale: a.scale.lerp(b.scale, t),
        opacity: a.opacity + (b.opacity - a.opacity) * t,
        ..b
    }
}

fn apply_hover_fx(
    time: Res<Time>,
    mut q: Query<(Entity, &HoverFx, &mut Motion)>,
    interactions: Query<&UiInteraction>,
    buttons: Query<(), With<crate::game_ui::components::UiButton>>,
    parents: Query<&ChildOf>,
) {
    let dt = time.delta_secs();
    for (e, fx, mut motion) in &mut q {
        let state = interaction_of(e, &interactions, &buttons, &parents);
        let f = factor(fx.duration, dt);
        let (target, glow_target) = fx.target(state);
        let pose = lerp_pose(motion.hover, target, f);
        if motion.hover != pose {
            motion.hover = pose;
        }
        // A glow eases from whatever is showing toward the state's glow, or
        // back to the element's own.
        let shown = motion.hover_glow.or(motion.base_glow);
        let goal = glow_target.or(motion.base_glow);
        let next = match (shown, goal) {
            (Some((r0, c0)), Some((r1, c1))) => {
                let c = lerp_color(c0, c1, f);
                let r = r0 + (r1 - r0) * f;
                let done = (r - r1).abs() < 0.05 && c.to_linear().to_vec4().distance(c1.to_linear().to_vec4()) < 1e-3;
                if done {
                    glow_target
                } else {
                    Some((r, c))
                }
            }
            (None, Some(g)) => Some((g.0, g.1.with_alpha(g.1.alpha() * f))),
            (Some((r, c)), None) => {
                let a = c.alpha() * (1.0 - f);
                (a > 0.002).then_some((r, c.with_alpha(a)))
            }
            (None, None) => None,
        };
        if motion.hover_glow != next {
            motion.hover_glow = next;
        }
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            apply_interactive.run_if(any_with_component::<Interactive>),
            (
                apply_hover_fx.run_if(any_with_component::<HoverFx>),
                crate::markup::animate::play_animations
                    .run_if(any_with_component::<crate::markup::animate::UiAnimate>),
                crate::markup::motion::compose_motion,
                crate::markup::motion::apply_fade,
            )
                .chain()
                .run_if(
                    any_with_component::<Motion>.or_eager(crate::markup::motion::motion_removed),
                ),
        )
            .chain(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn hover_and_press_targets_fall_back_like_colours() {
        let fx = HoverFx::from_defs(
            &defs(&[("hover:scale", "1.05"), ("hover:lift", "3px"), ("pressed:scale", "0.97")]),
            None,
        )
        .unwrap();
        let (hover, _) = fx.target(UiInteraction::Hovered);
        assert_eq!(hover.scale, Vec2::splat(1.05));
        assert_eq!(hover.translate, Vec2::new(0.0, -3.0));
        let (pressed, _) = fx.target(UiInteraction::Pressed);
        assert_eq!(pressed.scale, Vec2::splat(0.97));
        // Pressing keeps the hover lift it did not override.
        assert_eq!(pressed.translate, Vec2::new(0.0, -3.0));
        assert_eq!(fx.target(UiInteraction::None).0, Pose::NEUTRAL);
        assert!(HoverFx::from_defs(&defs(&[("scale", "2")]), None).is_none());
    }

    #[test]
    fn an_ease_arrives_and_then_stops_writing() {
        let red = Color::srgb(1.0, 0.0, 0.0);
        let blue = Color::srgb(0.0, 0.0, 1.0);
        let mut cur = Some(red);
        for _ in 0..2000 {
            ease(&mut cur, Some(blue), 0.1);
        }
        assert_eq!(cur, Some(blue));
        assert_eq!(ease(&mut cur, Some(blue), 0.1), None);
    }
}
