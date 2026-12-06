//! Palette, geometry and the small shared helpers of the splash dashboard.
//!
//! The theme is light over a deep violet sky (`waves.wesl`): every surface is
//! frosted glass rather than a dark panel, text is white at a few strengths,
//! and the one solid colour is the white pill of a primary action. The ribbon
//! colours below are the same four the backdrop draws with, so an icon tile or
//! a progress fill picks up the light behind it.
//!
//! Public (re-exported as `renzora_splash::style`) because pages registered
//! from other crates sit on the same backdrop and have to match it, and a
//! palette copied into each of them drifts on the first change.

use bevy::prelude::*;
use bevy::text::Font;
use bevy::ui::{BackgroundGradient, ColorStop, Gradient, LinearGradient};

/// A list shown a screen at a time with page buttons, or scrolled with a
/// launcher-coloured scrollbar: see `pager`.
pub use super::fields::BareField;
pub use super::pager::{paged, scrolled};

use renzora_ember::reactive::Rx;
use renzora_ember::UiInteraction;

// ── Palette ──────────────────────────────────────────────────────────────────

pub fn c(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}
pub fn ca(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::srgba_u8(r, g, b, a)
}

/// The ribbon colours, as `icon_text` takes them.
pub const CYAN: (u8, u8, u8) = (94, 240, 255);
pub const VIOLET: (u8, u8, u8) = (154, 124, 255);
pub const PINK: (u8, u8, u8) = (255, 95, 203);
pub const AMBER: (u8, u8, u8) = (255, 184, 107);

pub fn rgb(t: (u8, u8, u8)) -> Color {
    c(t.0, t.1, t.2)
}

/// The sky's base colour: what shows for the frame before the backdrop's
/// material attaches.
pub fn window_bg() -> Color {
    c(18, 8, 48)
}
/// The deep ink of text on a white pill.
pub fn ink() -> Color {
    c(26, 11, 61)
}

// Nothing here is white at a partial alpha. Over the violet sky that mixes to
// a flat grey, which is the one colour the launcher should never show: quiet
// text is lavender, and glass is tinted violet, so everything stays in the
// sky's own hue.

/// A card: dark, and still translucent enough for the ribbons to glow
/// through it. A [`Frosted`] card blurs what is behind it first, so it can be
/// this clear without the ribbons' detail fighting the text on it.
pub fn surface() -> Color {
    ca(8, 3, 24, 160)
}
/// A glass tile or chip sitting directly on the sky.
pub fn glass() -> Color {
    ca(154, 124, 255, 30)
}
pub fn panel_hover() -> Color {
    ca(154, 124, 255, 58)
}
/// A card's edge: a faint violet line, darker than the card's content.
pub fn border_soft() -> Color {
    ca(150, 120, 255, 40)
}
/// The edge of an outline button or a chip that can be pressed.
pub fn line() -> Color {
    ca(190, 170, 255, 96)
}
/// Selected row or the active tab: the brightest glass.
pub fn glass_strong() -> Color {
    ca(170, 145, 255, 64)
}
pub fn btn_dark() -> Color {
    ca(154, 124, 255, 24)
}
pub fn btn_dark_hover() -> Color {
    ca(154, 124, 255, 54)
}
pub fn text() -> Color {
    Color::WHITE
}
/// Body text that is not the headline: a description, a note.
pub fn text_soft() -> Color {
    c(230, 224, 255)
}
pub fn text_muted() -> Color {
    c(204, 194, 255)
}
/// Captions and fine print: a step quieter than [`text_muted`].
pub fn text_faint() -> Color {
    c(166, 152, 230)
}
pub fn accent() -> Color {
    rgb(CYAN)
}
pub fn accent_hover() -> Color {
    c(160, 246, 255)
}
pub fn success() -> Color {
    c(110, 231, 183)
}
pub fn error_color() -> Color {
    c(255, 120, 140)
}
pub fn white() -> Color {
    Color::WHITE
}

/// Icon colours, as the `(u8, u8, u8)` triple `icon_text` takes. Muted is
/// [`text_muted`]'s lavender.
pub const ICON_MUTED: (u8, u8, u8) = (204, 194, 255);
pub const ICON_TEXT: (u8, u8, u8) = (255, 255, 255);
pub const ICON_ACCENT: (u8, u8, u8) = CYAN;

// ── Type ─────────────────────────────────────────────────────────────────────

/// The weights of Inter the design is drawn in. Ember embeds only Regular, and
/// that file is static (no variation axes), so asking it for `FontWeight::BOLD`
/// draws Regular: the greeting, the tile names and every button label came out
/// at one weight. The other faces ship here, in the one crate that wants them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Face {
    Light,
    Regular,
    SemiBold,
    Bold,
    /// The editor's monospace font, for versions, paths and hashes.
    Mono,
}

/// Fixed ids rather than `Assets::add`, so a page built in another crate can
/// name a face without a resource to fetch it from. Inserted at startup by
/// [`load_faces`].
const LIGHT: Handle<Font> = bevy::asset::uuid_handle!("6c1f0a52-3d4e-4c55-9f0b-5a2d8e6b71a1");
const SEMIBOLD: Handle<Font> = bevy::asset::uuid_handle!("6c1f0a52-3d4e-4c55-9f0b-5a2d8e6b71a2");
const BOLD: Handle<Font> = bevy::asset::uuid_handle!("6c1f0a52-3d4e-4c55-9f0b-5a2d8e6b71a3");

/// Register the three extra Inter faces. SIL Open Font License, see
/// `fonts/Inter-LICENSE.txt`.
pub(crate) fn load_faces(mut fonts: ResMut<Assets<Font>>) {
    for (handle, bytes) in [
        (LIGHT, include_bytes!("../../fonts/Inter-Light.ttf").as_slice()),
        (SEMIBOLD, include_bytes!("../../fonts/Inter-SemiBold.ttf").as_slice()),
        (BOLD, include_bytes!("../../fonts/Inter-Bold.ttf").as_slice()),
    ] {
        if fonts.insert(handle.id(), Font::from_bytes(bytes.to_vec())).is_err() {
            warn!("[splash] could not register a launcher font face");
        }
    }
}

/// A `TextFont` in `face` at exactly `px` (times the user's font-size setting).
///
/// Bypasses ember's size ladder on purpose. The ladder exists for the editor,
/// which draws thousands of labels and must keep them on a handful of sizes;
/// the launcher draws a few dozen, and the design's 13 / 15 / 20 / 28 / 44 are
/// what make its hierarchy read. Snapped, 15 and 13 became the same size.
pub fn font(fonts: &renzora_ember::font::EmberFonts, face: Face, px: f32) -> TextFont {
    let source = match face {
        Face::Regular => fonts.ui.clone(),
        Face::Mono => fonts.mono.clone(),
        Face::Light => bevy::text::FontSource::Handle(LIGHT),
        Face::SemiBold => bevy::text::FontSource::Handle(SEMIBOLD),
        Face::Bold => bevy::text::FontSource::Handle(BOLD),
    };
    TextFont {
        font: source,
        font_size: bevy::text::FontSize::Px(px * renzora_ember::font::ui_font_scale()),
        ..default()
    }
}

/// A text node: the common case, so a page reads as a list of words.
pub fn label(
    commands: &mut Commands,
    fonts: &renzora_ember::font::EmberFonts,
    s: impl Into<String>,
    face: Face,
    px: f32,
    color: Color,
) -> Entity {
    commands
        .spawn((
            Text::new(s.into()),
            font(fonts, face, px),
            TextColor(color),
            renzora_ember::interaction::PASS_THROUGH,
        ))
        .id()
}

// ── Geometry ─────────────────────────────────────────────────────────────────

/// Height of the top bar: the mark, the page tabs, the account and the window
/// buttons. Also the window's drag handle.
pub const TITLEBAR_H: f32 = 64.0;
/// Height of the strip along the bottom.
pub const STATUSBAR_H: f32 = 44.0;
/// Horizontal margin of everything between the two bars.
pub const PAGE_PAD: f32 = 56.0;
/// Horizontal padding of the top bar and the bottom strip: tighter than the
/// page's, so the chrome frames the content rather than lining up with it.
pub const BAR_PAD: f32 = 28.0;
/// Space above a page's caption.
pub const PAGE_TOP: f32 = 36.0;
/// Corner radius of a card.
pub const CARD_RADIUS: f32 = 20.0;

// ── Helpers ──────────────────────────────────────────────────────────────────

/// A vertical (top → bottom) two-stop background gradient.
pub fn card_gradient(top: Color, bot: Color) -> BackgroundGradient {
    BackgroundGradient(vec![Gradient::Linear(LinearGradient::new(
        std::f32::consts::PI, // 180° → top to bottom
        vec![ColorStop::auto(top), ColorStop::auto(bot)],
    ))])
}

/// A diagonal (top-left → bottom-right) gradient through `stops`, the way the
/// theme fills an icon tile or a focused project.
pub fn diagonal(stops: &[Color]) -> BackgroundGradient {
    BackgroundGradient(vec![Gradient::Linear(LinearGradient::new(
        std::f32::consts::FRAC_PI_4 * 3.0, // 135°
        stops.iter().map(|c| ColorStop::auto(*c)).collect(),
    ))])
}

/// Two ribbon colours picked from a name, so a project keeps its colours from
/// one launch to the next without anything having to store them.
pub fn name_colors(name: &str) -> (Color, Color) {
    type Rgb = (u8, u8, u8);
    const PAIRS: [(Rgb, Rgb); 6] = [
        (PINK, (122, 60, 255)),
        (AMBER, (255, 95, 126)),
        (VIOLET, (59, 91, 255)),
        (CYAN, (46, 123, 255)),
        ((125, 240, 168), (31, 166, 184)),
        ((201, 184, 255), (110, 91, 255)),
    ];
    // FNV-1a: stable across runs and platforms, unlike `DefaultHasher`.
    let mut h: u32 = 0x811c_9dc5;
    for b in name.bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    let (a, b) = PAIRS[(h as usize) % PAIRS.len()];
    (rgb(a), rgb(b))
}

pub fn is_hovered(w: &Rx, e: Entity) -> bool {
    matches!(
        w.get::<UiInteraction>(e),
        Some(UiInteraction::Hovered) | Some(UiInteraction::Pressed)
    )
}

/// Shorten a path from the left, keeping the tail: the end of a path is the
/// part that identifies the project.
pub fn elide_path(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let tail: String = s.chars().rev().take(max).collect::<Vec<_>>().into_iter().rev().collect();
        format!("…{tail}")
    } else {
        s.to_string()
    }
}

/// Shorten from the right, keeping the head: for a name, where the beginning is
/// what identifies it.
///
/// Counts `char`s rather than bytes: these are user-entered names that routinely
/// carry accents, CJK or emoji, and slicing a `String` by byte index in the
/// middle of one of those panics.
pub fn elide(s: &str, max: usize) -> String {
    if s.chars().count() > max {
        let head: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{head}…")
    } else {
        s.to_string()
    }
}

/// The head every page opens with: a spaced-out caption over a large light
/// heading, so that switching tabs does not also switch layouts. `caption`
/// says what the page is for in a line; `title` is the page's name.
///
/// Returns `(row, right)`: `right` is an empty slot at the heading's baseline
/// end, for the one control a page keeps beside its title (a search box, an
/// "All releases" link).
pub fn page_header(
    commands: &mut Commands,
    fonts: &renzora_ember::font::EmberFonts,
    caption_text: &str,
    title: &str,
) -> (Entity, Entity) {
    use renzora_ember::interaction::PASS_THROUGH;

    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexEnd,
                column_gap: Val::Px(16.0),
                flex_shrink: 0.0,
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let col = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                flex_grow: 1.0,
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let cap = caption(commands, fonts, caption_text);
    let h = heading(commands, fonts, title, None);
    commands.entity(col).add_children(&[cap, h]);
    let right = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    commands.entity(row).add_children(&[col, right]);
    (row, right)
}

/// The 44px light heading, with an optional bold tail ("A new build is
/// **ready**", "Good morning, **name**"). One `Text` with a span rather than two
/// nodes side by side: two nodes wrap independently, which is how the greeting
/// once broke over two lines with the name on its own.
pub fn heading(
    commands: &mut Commands,
    fonts: &renzora_ember::font::EmberFonts,
    light: &str,
    bold: Option<&str>,
) -> Entity {
    use renzora_ember::interaction::PASS_THROUGH;
    let h = commands
        .spawn((
            Text::new(light.to_string()),
            font(fonts, Face::Light, 44.0),
            TextColor(text()),
            bevy::text::TextLayout::no_wrap(),
            PASS_THROUGH,
        ))
        .id();
    if let Some(bold) = bold {
        let span = commands
            .spawn((
                bevy::text::TextSpan::new(bold.to_string()),
                font(fonts, Face::Bold, 44.0),
                TextColor(text()),
            ))
            .id();
        commands.entity(h).add_child(span);
    }
    h
}

/// An uppercase, letter-spaced caption above a heading, as the date sits over
/// the greeting.
pub fn caption(commands: &mut Commands, fonts: &renzora_ember::font::EmberFonts, s: &str) -> Entity {
    let e = label(commands, fonts, s.to_uppercase(), Face::Regular, 13.0, text_muted());
    commands.entity(e).insert(bevy::text::LetterSpacing::Px(1.8));
    e
}

/// A small rounded tag: "3D", "Free", "Nightly", "feat".
pub fn chip(
    commands: &mut Commands,
    fonts: &renzora_ember::font::EmberFonts,
    s: &str,
    fg: Color,
    bg: Color,
) -> Entity {
    use renzora_ember::interaction::PASS_THROUGH;
    let chip = commands
        .spawn((
            Node {
                padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(bg),
            PASS_THROUGH,
        ))
        .id();
    let t = label(commands, fonts, s, Face::SemiBold, 11.0, fg);
    commands.entity(chip).add_child(t);
    chip
}

/// A text-only link: muted, white under the pointer. For the strip's links and
/// the quieter actions a page keeps out of its buttons. Returns the clickable
/// node; give it a marker.
pub fn text_link(
    commands: &mut Commands,
    fonts: &renzora_ember::font::EmberFonts,
    icon: Option<&str>,
    s: &str,
) -> Entity {
    link_in(commands, fonts, icon, s, 13.0, text_muted(), white())
}

/// [`text_link`] at a size and in colours of its own.
pub fn link_in(
    commands: &mut Commands,
    fonts: &renzora_ember::font::EmberFonts,
    icon: Option<&str>,
    s: &str,
    px: f32,
    rest: Color,
    hover: Color,
) -> Entity {
    use bevy::window::SystemCursorIcon;
    use renzora_ember::cursor_icon::HoverCursor;
    use renzora_ember::font::icon_text;
    use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
    use renzora_ember::reactive::tracked::bind_text_color;

    let link = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                flex_shrink: 0.0,
                ..default()
            },
            UiInteraction::default(),
            BLOCK,
            HoverCursor(SystemCursorIcon::Pointer),
        ))
        .id();
    let mut kids = Vec::new();
    if let Some(icon) = icon {
        let ic = icon_text(commands, &fonts.phosphor, icon, ICON_TEXT, px);
        commands.entity(ic).insert((PASS_THROUGH, TextColor(rest)));
        bind_text_color(commands, ic, move |w| if is_hovered(w, link) { hover } else { rest });
        kids.push(ic);
    }
    let t = label(commands, fonts, s, Face::Regular, px, rest);
    bind_text_color(commands, t, move |w| if is_hovered(w, link) { hover } else { rest });
    kids.push(t);
    commands.entity(link).add_children(&kids);
    link
}

/// Put on a card to blur the backdrop behind it.
pub use crate::waves::Frosted;

/// A glass card: the frosted panel every page's content sits in.
pub fn glass_card(commands: &mut Commands) -> Entity {
    use renzora_ember::interaction::PASS_THROUGH;
    commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(22.0)),
                row_gap: Val::Px(14.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(CARD_RADIUS)),
                ..default()
            },
            BackgroundColor(surface()),
            BorderColor::all(border_soft()),
            Frosted,
            PASS_THROUGH,
        ))
        .id()
}

/// A pill button. `primary` is the theme's one solid control, white with ink
/// text; otherwise an outline on glass. Returns the button; give it a marker.
pub fn pill_button(
    commands: &mut Commands,
    fonts: &renzora_ember::font::EmberFonts,
    icon: Option<&str>,
    label: &str,
    primary: bool,
) -> Entity {
    use bevy::window::SystemCursorIcon;
    use renzora_ember::cursor_icon::HoverCursor;
    use renzora_ember::font::icon_text;
    use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
    use renzora_ember::reactive::tracked::bind_bg;

    let btn = commands
        .spawn((
            Node {
                height: Val::Px(44.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::horizontal(Val::Px(if primary { 28.0 } else { 18.0 })),
                border: UiRect::all(Val::Px(if primary { 0.0 } else { 1.0 })),
                border_radius: BorderRadius::all(Val::Px(22.0)),
                ..default()
            },
            BackgroundColor(if primary { white() } else { btn_dark() }),
            BorderColor::all(line()),
            UiInteraction::default(),
            BLOCK,
            HoverCursor(SystemCursorIcon::Pointer),
        ))
        .id();
    bind_bg(commands, btn, move |w| {
        let hov = is_hovered(w, btn);
        match (primary, hov) {
            (true, false) => white(),
            (true, true) => c(232, 236, 255),
            (false, false) => btn_dark(),
            (false, true) => btn_dark_hover(),
        }
    });
    let fg = if primary { (26, 11, 61) } else { ICON_TEXT };
    let mut kids = Vec::new();
    if let Some(icon) = icon {
        let ic = icon_text(commands, &fonts.phosphor, icon, fg, 15.0);
        commands.entity(ic).insert(PASS_THROUGH);
        kids.push(ic);
    }
    let t = commands
        .spawn((
            Text::new(label.to_string()),
            font(fonts, if primary { Face::Bold } else { Face::Regular }, if primary { 14.0 } else { 13.0 }),
            TextColor(if primary { ink() } else { text() }),
            bevy::text::TextLayout::no_wrap(),
            PASS_THROUGH,
        ))
        .id();
    kids.push(t);
    commands.entity(btn).add_children(&kids);
    btn
}

/// A pill button in the cyan-to-violet accent, with ink text: for the one
/// action on a page that starts something, set apart from the white primary
/// (which acts on what is selected) and the outlined ones. Lifts slightly
/// under the pointer. Returns the button; give it a marker.
pub fn accent_button(
    commands: &mut Commands,
    fonts: &renzora_ember::font::EmberFonts,
    icon: Option<&str>,
    label: &str,
) -> Entity {
    use bevy::window::SystemCursorIcon;
    use renzora_ember::cursor_icon::HoverCursor;
    use renzora_ember::font::icon_text;
    use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
    use renzora_ember::reactive::tracked::bind_with;

    let stops = |lift: f32| {
        let (a, b) = (rgb(CYAN), rgb(VIOLET));
        let lighten = |c: Color| c.mix(&Color::WHITE, lift);
        BackgroundGradient(vec![Gradient::Linear(LinearGradient::new(
            std::f32::consts::FRAC_PI_2,
            vec![ColorStop::auto(lighten(a)), ColorStop::auto(lighten(b))],
        ))])
    };
    let btn = commands
        .spawn((
            Node {
                height: Val::Px(44.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::horizontal(Val::Px(24.0)),
                border_radius: BorderRadius::all(Val::Px(22.0)),
                ..default()
            },
            stops(0.0),
            UiInteraction::default(),
            BLOCK,
            HoverCursor(SystemCursorIcon::Pointer),
        ))
        .id();
    bind_with(
        commands,
        btn,
        move |w| is_hovered(w, btn),
        move |w, e, hov: &bool| {
            if let Some(mut g) = w.get_mut::<BackgroundGradient>(e) {
                *g = stops(if *hov { 0.18 } else { 0.0 });
            }
        },
    );
    let fg = (26, 11, 61);
    let mut kids = Vec::new();
    if let Some(icon) = icon {
        let ic = icon_text(commands, &fonts.phosphor, icon, fg, 15.0);
        commands.entity(ic).insert(PASS_THROUGH);
        kids.push(ic);
    }
    let t = commands
        .spawn((
            Text::new(label.to_string()),
            font(fonts, Face::Bold, 14.0),
            TextColor(ink()),
            bevy::text::TextLayout::no_wrap(),
            PASS_THROUGH,
        ))
        .id();
    kids.push(t);
    commands.entity(btn).add_children(&kids);
    btn
}
