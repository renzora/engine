//! `animate="..."`: movement an element plays on its own, with no script.
//!
//! ```html
//! <text animate="slide_in_left 0.6s 0.2s">NEON RIFT</text>
//! <button animate="pulse 1.4s infinite" hover:animate="wiggle">PLAY</button>
//! <node animate="drift 12s 80px, breathe 4s 30%" />
//! ```
//!
//! The value names a preset, then optional settings in any order, CSS style:
//! the first time is the duration, the second the delay; `infinite` or a
//! count repeats it; `alternate` plays every other cycle backwards; an easing
//! name (`ease_out`, `back_out`, ...) shapes it; and a `px`, `deg`, `x` or `%`
//! value sets how far it goes. Each preset has sensible defaults for all of
//! them, so `animate="float"` alone works. Several animations, separated by
//! commas, play together.
//!
//! `hover:animate` and `pressed:animate` play only while the element (or the
//! button it is inside) is hovered or pressed, from the start each time.
//!
//! Animations write the animation layer of the element's [`Motion`], which
//! `motion.rs` combines with its own attributes and hover styles. They play in
//! the editor too, so what you see while designing is what the game shows.

use bevy::curve::{Curve, EaseFunction};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use crate::markup::motion::{Motion, Pose};
use crate::UiInteraction;

/// A ready-made movement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    FadeIn,
    FadeOut,
    SlideInLeft,
    SlideInRight,
    SlideInUp,
    SlideInDown,
    PopIn,
    ZoomIn,
    Pulse,
    Heartbeat,
    Breathe,
    Blink,
    Twinkle,
    Float,
    Bounce,
    Sway,
    Drift,
    DriftY,
    Spin,
    Wiggle,
    Shake,
    GlowPulse,
    GradientSpin,
}

/// Every preset by the name written in markup, for parsing and for the docs.
pub const PRESETS: &[(&str, Preset)] = &[
    ("fade_in", Preset::FadeIn),
    ("fade_out", Preset::FadeOut),
    ("slide_in_left", Preset::SlideInLeft),
    ("slide_in_right", Preset::SlideInRight),
    ("slide_in_up", Preset::SlideInUp),
    ("slide_in_down", Preset::SlideInDown),
    ("pop_in", Preset::PopIn),
    ("zoom_in", Preset::ZoomIn),
    ("pulse", Preset::Pulse),
    ("heartbeat", Preset::Heartbeat),
    ("breathe", Preset::Breathe),
    ("blink", Preset::Blink),
    ("twinkle", Preset::Twinkle),
    ("float", Preset::Float),
    ("bounce", Preset::Bounce),
    ("sway", Preset::Sway),
    ("drift", Preset::Drift),
    ("drift_y", Preset::DriftY),
    ("spin", Preset::Spin),
    ("wiggle", Preset::Wiggle),
    ("shake", Preset::Shake),
    ("glow_pulse", Preset::GlowPulse),
    ("gradient_spin", Preset::GradientSpin),
];

/// What a preset does when nothing else is said: duration, easing, how many
/// times (`None` forever), whether it swings back and forth, and how far.
struct Defaults {
    duration: f32,
    ease: EaseFunction,
    repeat: Option<u32>,
    alternate: bool,
    amount: f32,
}

impl Preset {
    fn defaults(self) -> Defaults {
        use EaseFunction as E;
        let d = |duration, ease, repeat, alternate, amount| Defaults { duration, ease, repeat, alternate, amount };
        match self {
            Preset::FadeIn | Preset::FadeOut => d(0.5, E::CubicOut, Some(1), false, 0.0),
            Preset::SlideInLeft | Preset::SlideInRight | Preset::SlideInUp | Preset::SlideInDown => {
                d(0.6, E::CubicOut, Some(1), false, 40.0)
            }
            Preset::PopIn => d(0.45, E::BackOut, Some(1), false, 0.6),
            Preset::ZoomIn => d(0.6, E::CubicOut, Some(1), false, 1.15),
            Preset::Pulse => d(1.2, E::SineInOut, None, true, 1.06),
            Preset::Heartbeat => d(1.4, E::Linear, None, false, 1.08),
            Preset::Breathe => d(2.0, E::SineInOut, None, true, 0.55),
            Preset::Blink => d(1.0, E::Linear, None, false, 0.25),
            Preset::Twinkle => d(1.8, E::SineInOut, None, true, 0.15),
            Preset::Float => d(3.0, E::SineInOut, None, true, 8.0),
            Preset::Bounce => d(1.0, E::Linear, None, false, 10.0),
            Preset::Sway => d(4.0, E::SineInOut, None, true, 10.0),
            Preset::Drift | Preset::DriftY => d(10.0, E::SineInOut, None, true, 60.0),
            Preset::Spin => d(2.0, E::Linear, None, false, 360.0),
            Preset::Wiggle => d(0.5, E::SineInOut, None, true, 4.0),
            Preset::Shake => d(0.5, E::Linear, Some(1), false, 6.0),
            Preset::GlowPulse => d(1.6, E::SineInOut, None, true, 0.35),
            Preset::GradientSpin => d(6.0, E::Linear, None, false, 360.0),
        }
    }

    /// The pose at eased progress `v` (0 to 1) with strength `a`.
    fn pose(self, v: f32, a: f32) -> Pose {
        let n = Pose::NEUTRAL;
        let swing = |v: f32| -a + 2.0 * a * v;
        match self {
            Preset::FadeIn => Pose { opacity: v, ..n },
            Preset::FadeOut => Pose { opacity: 1.0 - v, ..n },
            Preset::SlideInLeft => Pose { translate: Vec2::new(-a * (1.0 - v), 0.0), opacity: v.min(1.0), ..n },
            Preset::SlideInRight => Pose { translate: Vec2::new(a * (1.0 - v), 0.0), opacity: v.min(1.0), ..n },
            Preset::SlideInUp => Pose { translate: Vec2::new(0.0, a * (1.0 - v)), opacity: v.min(1.0), ..n },
            Preset::SlideInDown => Pose { translate: Vec2::new(0.0, -a * (1.0 - v)), opacity: v.min(1.0), ..n },
            Preset::PopIn => Pose {
                scale: Vec2::splat(a + (1.0 - a) * v),
                opacity: (v * 2.0).clamp(0.0, 1.0),
                ..n
            },
            Preset::ZoomIn => Pose { scale: Vec2::splat(a + (1.0 - a) * v), opacity: v.clamp(0.0, 1.0), ..n },
            Preset::Pulse => Pose { scale: Vec2::splat(1.0 + (a - 1.0) * v), ..n },
            Preset::Heartbeat => {
                // Two quick beats, then rest.
                let bump = |c: f32| (1.0 - ((v - c) / 0.08).abs()).max(0.0);
                let k = bump(0.08).max(bump(0.3) * 0.8);
                Pose { scale: Vec2::splat(1.0 + (a - 1.0) * k), ..n }
            }
            Preset::Breathe => Pose { opacity: 1.0 - (1.0 - a) * v, ..n },
            Preset::Blink => Pose { opacity: if v < 0.5 { 1.0 } else { a }, ..n },
            Preset::Twinkle => Pose {
                opacity: a + (1.0 - a) * v,
                scale: Vec2::splat(0.85 + 0.15 * v),
                ..n
            },
            Preset::Float => Pose { translate: Vec2::new(0.0, -a * v), ..n },
            Preset::Bounce => Pose { translate: Vec2::new(0.0, -a * 4.0 * v * (1.0 - v)), ..n },
            Preset::Sway | Preset::Drift => Pose { translate: Vec2::new(swing(v), 0.0), ..n },
            Preset::DriftY => Pose { translate: Vec2::new(0.0, swing(v)), ..n },
            Preset::Spin => Pose { rotate: a * v, ..n },
            Preset::Wiggle => Pose { rotate: swing(v), ..n },
            Preset::Shake => Pose {
                translate: Vec2::new(a * (v * std::f32::consts::TAU * 3.0).sin() * (1.0 - v), 0.0),
                ..n
            },
            Preset::GlowPulse => Pose { glow: a + (1.0 - a) * v, ..n },
            Preset::GradientSpin => Pose { turn: a * v, ..n },
        }
    }
}

/// When an animation plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// From when the element appears.
    Always,
    /// While the element, or the button it is in, is hovered (or pressed).
    Hover,
    /// While it is pressed.
    Press,
}

/// One animation on an element.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub preset: Preset,
    pub duration: f32,
    pub delay: f32,
    pub ease: EaseFunction,
    /// `None` repeats forever.
    pub repeat: Option<u32>,
    pub alternate: bool,
    pub amount: f32,
    pub trigger: Trigger,
}

impl Track {
    /// Eased progress, 0 to 1, `t` seconds after it started.
    pub fn progress(&self, t: f32) -> f32 {
        let t = t - self.delay;
        if t <= 0.0 {
            return self.ease.sample_clamped(0.0);
        }
        let d = self.duration.max(0.001);
        let cycles = t / d;
        let whole = cycles.floor();
        let (cycle, frac) = match self.repeat {
            Some(n) if whole >= n.max(1) as f32 => (n.max(1) as f32 - 1.0, 1.0),
            _ => (whole, cycles - whole),
        };
        let backwards = self.alternate && (cycle as u64) % 2 == 1;
        let p = if backwards { 1.0 - frac } else { frac };
        self.ease.sample_clamped(p)
    }

    pub fn pose(&self, t: f32) -> Pose {
        self.preset.pose(self.progress(t), self.amount)
    }
}

/// An easing by the name written in markup. CSS's names work too.
pub fn parse_ease(name: &str) -> Option<EaseFunction> {
    use EaseFunction as E;
    Some(match name {
        "linear" => E::Linear,
        "ease" | "ease_in_out" | "sine_in_out" => E::SineInOut,
        "ease_in" | "cubic_in" => E::CubicIn,
        "ease_out" | "cubic_out" => E::CubicOut,
        "cubic_in_out" => E::CubicInOut,
        "sine_in" => E::SineIn,
        "sine_out" => E::SineOut,
        "quadratic_in" => E::QuadraticIn,
        "quadratic_out" => E::QuadraticOut,
        "quadratic_in_out" => E::QuadraticInOut,
        "quartic_in" => E::QuarticIn,
        "quartic_out" => E::QuarticOut,
        "quartic_in_out" => E::QuarticInOut,
        "quintic_in" => E::QuinticIn,
        "quintic_out" => E::QuinticOut,
        "quintic_in_out" => E::QuinticInOut,
        "exponential_in" => E::ExponentialIn,
        "exponential_out" => E::ExponentialOut,
        "exponential_in_out" => E::ExponentialInOut,
        "circular_in" => E::CircularIn,
        "circular_out" => E::CircularOut,
        "circular_in_out" => E::CircularInOut,
        "back_in" => E::BackIn,
        "back_out" => E::BackOut,
        "back_in_out" => E::BackInOut,
        "elastic_in" => E::ElasticIn,
        "elastic_out" => E::ElasticOut,
        "elastic_in_out" => E::ElasticInOut,
        "bounce_in" => E::BounceIn,
        "bounce_out" => E::BounceOut,
        "bounce_in_out" => E::BounceInOut,
        _ => return None,
    })
}

fn parse_seconds(tok: &str) -> Option<f32> {
    if let Some(ms) = tok.strip_suffix("ms") {
        return ms.parse::<f32>().ok().map(|v| v / 1000.0);
    }
    tok.strip_suffix('s')?.parse::<f32>().ok()
}

/// Parse one `animate` value into its tracks. Unknown words are reported and
/// skipped rather than dropping the whole animation.
pub fn parse_animate(value: &str, trigger: Trigger) -> Vec<Track> {
    let mut out = Vec::new();
    for part in value.split(',') {
        let mut preset = None;
        let mut times = Vec::new();
        let mut ease = None;
        let mut repeat = None;
        let mut alternate = None;
        let mut amount = None;
        for tok in part.split_whitespace() {
            let low = tok.to_ascii_lowercase();
            let tok = low.as_str();
            if let Some(p) = PRESETS.iter().find(|(n, _)| *n == tok).map(|(_, p)| *p) {
                preset = Some(p);
            } else if let Some(s) = parse_seconds(tok) {
                times.push(s);
            } else if tok == "infinite" {
                repeat = Some(None);
            } else if tok == "alternate" {
                alternate = Some(true);
            } else if tok == "normal" {
                alternate = Some(false);
            } else if let Some(e) = parse_ease(tok) {
                ease = Some(e);
            } else if let Some(v) = tok.strip_suffix("px").or_else(|| tok.strip_suffix("deg")) {
                amount = v.parse::<f32>().ok();
            } else if let Some(v) = tok.strip_suffix('x') {
                amount = v.parse::<f32>().ok();
            } else if let Some(v) = tok.strip_suffix('%') {
                amount = v.parse::<f32>().ok().map(|p| p / 100.0);
            } else if let Ok(n) = tok.parse::<u32>() {
                repeat = Some(Some(n));
            } else {
                warn!("renzora_ember: animate: \"{tok}\" is not a preset, time, easing or amount");
            }
        }
        let Some(preset) = preset else {
            if !part.trim().is_empty() {
                warn!(
                    "renzora_ember: animate=\"{}\" names no animation; expected one of {}",
                    part.trim(),
                    PRESETS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
                );
            }
            continue;
        };
        let d = preset.defaults();
        out.push(Track {
            preset,
            duration: times.first().copied().unwrap_or(d.duration),
            delay: times.get(1).copied().unwrap_or(0.0),
            ease: ease.unwrap_or(d.ease),
            repeat: repeat.unwrap_or(d.repeat),
            alternate: alternate.unwrap_or(d.alternate),
            amount: amount.unwrap_or(d.amount),
            trigger,
        });
    }
    out
}

/// The animations an element plays, and how long each has been playing.
#[derive(Component, Clone, Debug)]
pub struct UiAnimate {
    pub tracks: Vec<Track>,
    clocks: Vec<f32>,
}

impl UiAnimate {
    pub fn new(tracks: Vec<Track>) -> Self {
        let clocks = vec![0.0; tracks.len()];
        Self { tracks, clocks }
    }

    /// `animate`, `hover:animate` and `pressed:animate`, or `None` when the
    /// element has none.
    pub fn from_defs(defs: &HashMap<String, String>) -> Option<Self> {
        let mut tracks = Vec::new();
        for (key, trigger) in [
            ("animate", Trigger::Always),
            ("hover:animate", Trigger::Hover),
            ("pressed:animate", Trigger::Press),
        ] {
            if let Some(v) = defs.get(key) {
                tracks.extend(parse_animate(v, trigger));
            }
        }
        (!tracks.is_empty()).then(|| Self::new(tracks))
    }

    /// Carry on from where `old` had got to, for every track the two share.
    ///
    /// A scene element is rebuilt whenever its markup changes, and moving it
    /// in the viewport changes its `left` / `top`. Starting its clocks again
    /// replayed every entrance on each move: a `pop_in` element vanished and
    /// popped back in under the cursor. An edited track starts over, since
    /// that is the change the designer wants to see.
    pub fn adopt_clocks(&mut self, old: &UiAnimate) {
        for (track, clock) in self.tracks.iter().zip(self.clocks.iter_mut()) {
            if let Some(i) = old.tracks.iter().position(|t| t == track) {
                *clock = old.clocks[i];
            }
        }
    }

    pub fn uses_glow(&self) -> bool {
        self.tracks.iter().any(|t| t.preset == Preset::GlowPulse)
    }

    pub fn uses_gradient(&self) -> bool {
        self.tracks.iter().any(|t| t.preset == Preset::GradientSpin)
    }
}

/// Advance every element's animations and write the pose they add up to.
pub(crate) fn play_animations(
    time: Res<Time>,
    mut q: Query<(Entity, &mut UiAnimate, &mut Motion)>,
    interactions: Query<&UiInteraction>,
    buttons: Query<(), With<crate::game_ui::components::UiButton>>,
    parents: Query<&ChildOf>,
) {
    let dt = time.delta_secs();
    for (e, mut anim, mut motion) in &mut q {
        let state = crate::markup::transitions::interaction_of(e, &interactions, &buttons, &parents);
        let anim = &mut *anim;
        let mut pose = Pose::NEUTRAL;
        for (track, clock) in anim.tracks.iter().zip(anim.clocks.iter_mut()) {
            let active = match track.trigger {
                Trigger::Always => true,
                Trigger::Hover => state != UiInteraction::None,
                Trigger::Press => state == UiInteraction::Pressed,
            };
            if !active {
                *clock = 0.0;
                continue;
            }
            *clock += dt;
            pose = pose.then(track.pose(*clock));
        }
        if motion.anim != pose {
            motion.anim = pose;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shorthand_reads_like_css() {
        let t = parse_animate("float 2s 0.5s infinite alternate ease_out 12px", Trigger::Always);
        assert_eq!(t.len(), 1);
        let t = &t[0];
        assert_eq!(t.preset, Preset::Float);
        assert_eq!(t.duration, 2.0);
        assert_eq!(t.delay, 0.5);
        assert_eq!(t.repeat, None);
        assert!(t.alternate);
        assert_eq!(t.ease, EaseFunction::CubicOut);
        assert_eq!(t.amount, 12.0);
    }

    #[test]
    fn a_rebuild_keeps_the_clock_of_an_unchanged_track_only() {
        let mut old = UiAnimate::new(parse_animate("pop_in 0.5s 0.8s, float 3s", Trigger::Always));
        old.clocks = vec![2.0, 5.0];
        // The entrance is unchanged; the float was edited.
        let mut new = UiAnimate::new(parse_animate("pop_in 0.5s 0.8s, float 4s", Trigger::Always));
        new.adopt_clocks(&old);
        assert_eq!(new.clocks, vec![2.0, 0.0]);
    }

    #[test]
    fn a_bare_preset_takes_its_defaults_and_several_play_together() {
        let t = parse_animate("pulse, fade_in 300ms", Trigger::Always);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].repeat, None);
        assert_eq!(t[1].repeat, Some(1));
        assert!((t[1].duration - 0.3).abs() < 1e-6);
        assert!(parse_animate("wobble", Trigger::Always).is_empty());
    }

    #[test]
    fn a_one_shot_holds_its_last_frame_and_waits_out_its_delay() {
        let t = parse_animate("fade_in 1s 1s linear", Trigger::Always).remove(0);
        assert_eq!(t.pose(0.5).opacity, 0.0);
        assert!((t.pose(1.5).opacity - 0.5).abs() < 1e-5);
        assert_eq!(t.pose(10.0).opacity, 1.0);
    }

    #[test]
    fn alternate_swings_back() {
        let t = parse_animate("float 1s linear infinite alternate 10px", Trigger::Always).remove(0);
        assert!((t.pose(0.5).translate.y + 5.0).abs() < 1e-4);
        assert!((t.pose(1.5).translate.y + 5.0).abs() < 1e-4);
        assert!((t.pose(1.75).translate.y + 2.5).abs() < 1e-4);
    }
}
