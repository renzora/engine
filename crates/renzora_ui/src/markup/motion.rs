//! Where an element's movement, fade and glow come together.
//!
//! Three things move a box: the attributes it was written with (`rotate`,
//! `scale`, `opacity`, `glow`), its hover and press styles (`hover:scale`,
//! `pressed:opacity`, see `transitions.rs`) and its animations (`animate`, see
//! `animate.rs`). Each writes its own [`Pose`] layer on [`Motion`], and
//! [`compose_motion`] combines them into the one `UiTransform`, glow and
//! gradient angle the box shows. Written separately they would overwrite each
//! other: a pulsing button would lose its hover lift on every frame of the
//! pulse.
//!
//! Opacity is the one effect Bevy's UI has no notion of, so [`apply_fade`]
//! does it by hand: it scales the alpha of every colour in the box and in
//! everything inside it. It remembers each colour as it was before fading, and
//! notices when something else has since written a new one (a hover colour, a
//! binding), so fading never compounds and never fights another system.
//!
//! Only elements that use one of these attributes get a [`Motion`]; the
//! editor's own interface, built from the same markup, pays nothing.

use bevy::prelude::*;
use bevy::ui::{BackgroundGradient, BorderGradient, BoxShadow, Gradient, ShadowStyle};

use crate::markup::shape::BoxShape;

/// One layer of movement. Layers combine by adding offsets and turns and by
/// multiplying scales, opacities and glow strengths.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Logical px; +y is down.
    pub translate: Vec2,
    /// Degrees, clockwise.
    pub rotate: f32,
    pub scale: Vec2,
    /// 0 to 1.
    pub opacity: f32,
    /// Multiplies the glow's alpha.
    pub glow: f32,
    /// Degrees added to a gradient's angle.
    pub turn: f32,
}

impl Pose {
    pub const NEUTRAL: Pose = Pose {
        translate: Vec2::ZERO,
        rotate: 0.0,
        scale: Vec2::ONE,
        opacity: 1.0,
        glow: 1.0,
        turn: 0.0,
    };

    pub fn then(self, o: Pose) -> Pose {
        Pose {
            translate: self.translate + o.translate,
            rotate: self.rotate + o.rotate,
            scale: self.scale * o.scale,
            opacity: self.opacity * o.opacity,
            glow: self.glow * o.glow,
            turn: self.turn + o.turn,
        }
    }
}

impl Default for Pose {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

/// What [`compose_motion`] last wrote, so it writes again only on a change and
/// leaves the box alone while another tool (the editor's rotate handle, say)
/// is moving it.
#[derive(Clone, Debug, PartialEq)]
struct Written {
    transform: (Vec2, f32, Vec2),
    glow: Option<(f32, Color)>,
    turn: f32,
}

#[derive(Component, Clone, Debug)]
pub struct Motion {
    /// From the element's own attributes.
    pub base: Pose,
    /// Written by hover and press styles.
    pub hover: Pose,
    /// Written by animations, every frame one runs.
    pub anim: Pose,
    /// The `glow` attribute.
    pub base_glow: Option<(f32, Color)>,
    /// A hover or press glow, eased; `None` shows the base glow.
    pub hover_glow: Option<(f32, Color)>,
    /// The `shadow` attribute's shadows, which the glow is added after.
    pub shadows: Vec<ShadowStyle>,
    /// A shaped box's paint layer is sized for its glow when it is made, so a
    /// glow on one always keeps this reach and changes only its colour.
    pub shape_glow_reach: Option<f32>,
    /// The linear gradient's angle as written, for `gradient_spin`.
    pub base_gradient_angle: Option<f32>,
    /// The opacity last applied to this box and what it holds.
    pub(crate) applied_fade: f32,
    written: Option<Written>,
}

impl Motion {
    pub fn new(base: Pose) -> Self {
        Self {
            base,
            hover: Pose::NEUTRAL,
            anim: Pose::NEUTRAL,
            base_glow: None,
            hover_glow: None,
            shadows: Vec::new(),
            shape_glow_reach: None,
            base_gradient_angle: None,
            applied_fade: 1.0,
            written: None,
        }
    }

    pub fn pose(&self) -> Pose {
        self.base.then(self.hover).then(self.anim)
    }
}

/// `opacity="0.6"` or `opacity="60%"`.
pub fn parse_opacity(v: &str) -> Option<f32> {
    let v = v.trim();
    let n = match v.strip_suffix('%') {
        Some(p) => p.trim().parse::<f32>().ok()? / 100.0,
        None => v.parse::<f32>().ok()?,
    };
    n.is_finite().then_some(n.clamp(0.0, 1.0))
}

fn scaled_alpha(c: Color, k: f32) -> Color {
    let a = c.alpha();
    c.with_alpha((a * k).clamp(0.0, 1.0))
}

type ComposeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Motion,
        Option<&'static mut UiTransform>,
        Option<&'static mut BoxShadow>,
        Option<&'static mut BoxShape>,
        Option<&'static mut BackgroundGradient>,
    ),
>;

/// Combine each box's layers and write what changed.
pub(crate) fn compose_motion(mut q: ComposeQuery) {
    for (mut motion, transform, shadow, shape, gradient) in &mut q {
        let pose = motion.pose();
        let glow = motion.hover_glow.or(motion.base_glow).map(|(r, c)| {
            let r = motion.shape_glow_reach.unwrap_or(r);
            (r, scaled_alpha(c, pose.glow))
        });
        let next = Written {
            transform: (pose.translate, pose.rotate, pose.scale),
            glow,
            turn: pose.turn,
        };
        let last = motion.written.clone();
        if last.as_ref() == Some(&next) {
            continue;
        }

        if last.as_ref().map(|w| w.transform) != Some(next.transform) {
            if let Some(mut t) = transform {
                let (tr, rot, scale) = next.transform;
                *t = UiTransform {
                    translation: Val2::px(tr.x, tr.y),
                    rotation: Rot2::degrees(rot),
                    scale,
                };
            }
        }

        let glow_changed = last.as_ref().map(|w| w.glow) != Some(next.glow);
        let turn_changed = last.as_ref().map(|w| w.turn) != Some(next.turn);
        if let Some(mut shape) = shape {
            if glow_changed && (motion.base_glow.is_some() || motion.shape_glow_reach.is_some()) {
                shape.glow = next.glow;
            }
            if turn_changed {
                if let (Some(base), Some(g)) = (motion.base_gradient_angle, shape.gradient.as_mut()) {
                    g.angle_deg = base + next.turn;
                }
            }
        } else {
            if glow_changed {
                if let Some(mut s) = shadow {
                    let mut all = motion.shadows.clone();
                    if let Some((r, c)) = next.glow {
                        all.push(crate::markup::decor::glow_shadow(r, c));
                    }
                    s.0 = all;
                }
            }
            if turn_changed {
                if let (Some(base), Some(mut g)) = (motion.base_gradient_angle, gradient) {
                    for layer in g.0.iter_mut() {
                        if let Gradient::Linear(l) = layer {
                            l.angle = (base + next.turn).to_radians();
                        }
                    }
                }
            }
        }
        motion.written = Some(next);
    }
}

/// A colour as it was before fading, and as the fade last wrote it.
#[derive(Clone, Debug)]
struct Slot<T> {
    base: T,
    written: T,
}

/// Fade `current` to `k` of its own opacity, re-reading its unfaded value if
/// something other than the fade wrote it since. Returns the value to write,
/// if it differs from what is there.
fn fade_slot<T: Clone + PartialEq>(slot: &mut Option<Slot<T>>, current: &T, k: f32, f: impl Fn(&T, f32) -> T) -> Option<T> {
    let base = match slot {
        Some(s) if &s.written == current => s.base.clone(),
        _ => current.clone(),
    };
    let next = f(&base, k);
    let changed = &next != current;
    *slot = Some(Slot { base, written: next.clone() });
    changed.then_some(next)
}

fn fade_gradients(g: &[Gradient], k: f32) -> Vec<Gradient> {
    g.iter()
        .cloned()
        .map(|mut g| {
            match &mut g {
                Gradient::Linear(l) => l.stops.iter_mut().for_each(|s| s.color = scaled_alpha(s.color, k)),
                Gradient::Radial(r) => r.stops.iter_mut().for_each(|s| s.color = scaled_alpha(s.color, k)),
                Gradient::Conic(c) => c.stops.iter_mut().for_each(|s| s.color = scaled_alpha(s.color, k)),
            }
            g
        })
        .collect()
}

/// Every colour a box can hold, as it was before the fade.
#[derive(Component, Default, Debug)]
pub struct Faded {
    bg: Option<Slot<Color>>,
    border: Option<Slot<BorderColor>>,
    text: Option<Slot<Color>>,
    image: Option<Slot<Color>>,
    shadow: Option<Slot<Vec<ShadowStyle>>>,
    text_shadow: Option<Slot<Color>>,
    outline: Option<Slot<Color>>,
    gradient: Option<Slot<Vec<Gradient>>>,
    border_gradient: Option<Slot<Vec<Gradient>>>,
}

type Paint<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static mut Faded>,
        Option<&'static mut BackgroundColor>,
        Option<&'static mut BorderColor>,
        Option<&'static mut TextColor>,
        Option<&'static mut ImageNode>,
        Option<&'static mut BoxShadow>,
        Option<&'static mut bevy::ui::widget::TextShadow>,
        Option<&'static mut Outline>,
        Option<&'static mut BackgroundGradient>,
        Option<&'static mut BorderGradient>,
        Option<&'static mut BoxShape>,
    ),
>;

fn fade_entity(e: Entity, k: f32, paint: &mut Paint, commands: &mut Commands) {
    let Ok((faded, bg, border, text, image, shadow, text_shadow, outline, gradient, border_gradient, shape)) =
        paint.get_mut(e)
    else {
        return;
    };
    // Nothing faded here yet and nothing to fade: leave it untouched.
    if faded.is_none() && k >= 1.0 {
        return;
    }
    let mut fresh = Faded::default();
    let had = faded.is_some();
    let mut store = faded;
    let f: &mut Faded = match store.as_deref_mut() {
        Some(f) => f,
        None => &mut fresh,
    };
    let c = |c: &Color, k: f32| scaled_alpha(*c, k);
    if let Some(mut v) = bg {
        if let Some(n) = fade_slot(&mut f.bg, &v.0, k, c) {
            v.0 = n;
        }
    }
    if let Some(mut v) = border {
        let cur = *v;
        if let Some(n) = fade_slot(&mut f.border, &cur, k, |b, k| BorderColor {
            top: scaled_alpha(b.top, k),
            right: scaled_alpha(b.right, k),
            bottom: scaled_alpha(b.bottom, k),
            left: scaled_alpha(b.left, k),
        }) {
            *v = n;
        }
    }
    if let Some(mut v) = text {
        if let Some(n) = fade_slot(&mut f.text, &v.0, k, c) {
            v.0 = n;
        }
    }
    if let Some(mut v) = image {
        let cur = v.color;
        if let Some(n) = fade_slot(&mut f.image, &cur, k, c) {
            v.color = n;
        }
    }
    if let Some(mut v) = shadow {
        let cur = v.0.clone();
        if let Some(n) = fade_slot(&mut f.shadow, &cur, k, |s, k| {
            s.iter()
                .map(|s| ShadowStyle { color: scaled_alpha(s.color, k), ..*s })
                .collect()
        }) {
            v.0 = n;
        }
    }
    if let Some(mut v) = text_shadow {
        let cur = v.color;
        if let Some(n) = fade_slot(&mut f.text_shadow, &cur, k, c) {
            v.color = n;
        }
    }
    if let Some(mut v) = outline {
        let cur = v.color;
        if let Some(n) = fade_slot(&mut f.outline, &cur, k, c) {
            v.color = n;
        }
    }
    if let Some(mut v) = gradient {
        let cur = v.0.clone();
        if let Some(n) = fade_slot(&mut f.gradient, &cur, k, |g, k| fade_gradients(g, k)) {
            v.0 = n;
        }
    }
    if let Some(mut v) = border_gradient {
        let cur = v.0.clone();
        if let Some(n) = fade_slot(&mut f.border_gradient, &cur, k, |g, k| fade_gradients(g, k)) {
            v.0 = n;
        }
    }
    // A shape fades in its own shader, as a whole.
    if let Some(mut s) = shape {
        if s.opacity != k {
            s.opacity = k;
        }
    }
    if !had {
        commands.entity(e).insert(fresh);
    }
}

/// Whether a [`Motion`] went away this frame, so [`apply_fade`] still runs
/// once after the last one is gone to restore what it faded.
pub(crate) fn motion_removed(removed: RemovedComponents<Motion>) -> bool {
    !removed.is_empty()
}

/// Fade each box with a [`Motion`], and everything inside it, by its opacity
/// times its ancestors'. A box inside another with its own `Motion` is left to
/// that one, which counts the outer opacity in.
pub(crate) fn apply_fade(
    mut motions: Query<(Entity, &mut Motion)>,
    parents: Query<&ChildOf>,
    children: Query<&Children>,
    mut paint: Paint,
    mut commands: Commands,
    mut removed: RemovedComponents<Motion>,
    mut work: Local<Vec<(Entity, f32)>>,
) {
    work.clear();
    for (e, motion) in &motions {
        let mut k = motion.pose().opacity;
        let mut up = e;
        for _ in 0..64 {
            let Ok(p) = parents.get(up) else { break };
            up = p.parent();
            if let Ok((_, m)) = motions.get(up) {
                k *= m.pose().opacity;
            }
        }
        // Fully opaque and already showing that: nothing to do.
        if k >= 1.0 && motion.applied_fade >= 1.0 {
            continue;
        }
        work.push((e, k.clamp(0.0, 1.0)));
    }

    // A box whose `Motion` went away (its markup was rebuilt without one)
    // may have left faded children behind; restore them.
    for e in removed.read() {
        if !motions.contains(e) {
            work.push((e, 1.0));
        }
    }

    let mut stack = Vec::new();
    for &(root, k) in work.iter() {
        if let Ok((_, mut m)) = motions.get_mut(root) {
            m.applied_fade = k;
        }
        stack.clear();
        stack.push(root);
        while let Some(e) = stack.pop() {
            fade_entity(e, k, &mut paint, &mut commands);
            if let Ok(kids) = children.get(e) {
                for &kid in kids {
                    if !motions.contains(kid) {
                        stack.push(kid);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_add_offsets_and_multiply_scale() {
        let a = Pose { translate: Vec2::new(0.0, -4.0), scale: Vec2::splat(1.1), opacity: 0.5, ..Pose::NEUTRAL };
        let b = Pose { translate: Vec2::new(2.0, 0.0), rotate: 5.0, scale: Vec2::splat(2.0), opacity: 0.5, ..Pose::NEUTRAL };
        let p = a.then(b);
        assert_eq!(p.translate, Vec2::new(2.0, -4.0));
        assert_eq!(p.rotate, 5.0);
        assert!((p.scale.x - 2.2).abs() < 1e-5);
        assert_eq!(p.opacity, 0.25);
    }

    #[test]
    fn fading_twice_does_not_compound_and_a_new_colour_is_taken_up() {
        let mut slot = None;
        let red = Color::srgba(1.0, 0.0, 0.0, 1.0);
        let f = |c: &Color, k: f32| scaled_alpha(*c, k);
        let half = fade_slot(&mut slot, &red, 0.5, f).unwrap();
        assert_eq!(half.alpha(), 0.5);
        // The same frame again: what is there is what the fade wrote.
        assert_eq!(fade_slot(&mut slot, &half, 0.5, f), None);
        // Something else wrote a new colour: it is faded from that.
        let blue = Color::srgba(0.0, 0.0, 1.0, 0.8);
        let next = fade_slot(&mut slot, &blue, 0.5, f).unwrap();
        assert!((next.alpha() - 0.4).abs() < 1e-5);
        // Back to opaque restores the unfaded colour.
        assert_eq!(fade_slot(&mut slot, &next, 1.0, f), Some(blue));
    }

    #[test]
    fn opacity_accepts_a_fraction_or_a_percentage() {
        assert_eq!(parse_opacity("0.6"), Some(0.6));
        assert_eq!(parse_opacity("40%"), Some(0.4));
        assert_eq!(parse_opacity("2"), Some(1.0));
        assert_eq!(parse_opacity("half"), None);
    }
}
