//! Bevy-native (ember) sign-in modal. Three views (Sign In / Create Account /
//! Reset Password) with their fields, links, status/error messages and async
//! API calls (reusing `spawn_auth_request` / `poll_auth_result`).

use bevy::prelude::*;
use bevy::ecs::world::CommandQueue;

use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::Rx;
use renzora_ember::UiInteraction;
use renzora_ember::font::{icon_text, ui_font, EmberFonts};
use renzora_ember::theme::{accent, border, divider, popup_bg, rgb, text_muted, text_primary};
use renzora_ember::widgets::{
    bind_text_input, password_input, text_input, EmberForm, EmberTextInput, OverlaySurface,
};

use super::{api, spawn_auth_request, AuthResult, AuthSession, AuthState, AuthView};

const GREEN: (u8, u8, u8) = (34, 197, 94);
const RED: (u8, u8, u8) = (239, 68, 68);

#[derive(Component)]
struct AuthBackdrop;
#[derive(Component)]
struct AuthContent {
    sig: Option<u64>,
}
#[derive(Component)]
struct AuthSubmit;
#[derive(Component)]
struct AuthLink(AuthView);
#[derive(Component)]
struct AuthFirstField;
/// The header's X.
#[derive(Component)]
struct AuthClose;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        Update,
        (
            // A result can only arrive for a request that set `loading`, and
            // only the result clears it. Ungated this exclusive system also
            // took `AuthSession` out and put it back every frame, which flagged
            // the session as changed on every frame for everything watching it.
            native_auth_poll.run_if(|auth: Option<Res<AuthState>>| auth.is_some_and(|a| a.loading)),
            // The rest is the modal: spawning, rebuilding and dismissing it, and
            // its clicks. All of it is idle unless the window is wanted open or a
            // modal is still on screen to be torn down.
            (
                manage_auth_modal,
                rebuild_auth_modal,
                focus_auth_field,
                auth_submit_click,
                auth_link_click,
                auth_backdrop_click,
                auth_close_click,
                auth_escape,
            )
                .run_if(modal_live),
        ),
    );
}

/// Run condition for the modal's systems: the window is open (so it may need
/// spawning, rebuilding or closing on Escape), or a backdrop is still up (so it
/// may need despawning).
fn modal_live(auth: Option<Res<AuthState>>, backdrops: Query<(), With<AuthBackdrop>>) -> bool {
    auth.is_some_and(|a| a.window_open) || !backdrops.is_empty()
}

// ── Async result polling ─────────────────────────────────────────────────────

fn native_auth_poll(world: &mut World) {
    let mut auth = world.remove_resource::<AuthState>();
    let mut session = world.remove_resource::<AuthSession>();
    let mut signed = false;
    if let (Some(a), Some(s)) = (&mut auth, &mut session) {
        super::poll_auth_result(a, s);
        if a.just_signed_in {
            a.just_signed_in = false;
            signed = true;
        }
    }
    if let Some(a) = auth {
        world.insert_resource(a);
    }
    if let Some(s) = session {
        world.insert_resource(s);
    }
    if signed {
        world.insert_resource(renzora_platform_api::AuthJustSignedIn);
    }
}

// ── Modal lifecycle ──────────────────────────────────────────────────────────

fn modal_wanted(world: &Rx) -> bool {
    let open = world.get_resource::<AuthState>().is_some_and(|a| a.window_open);
    let signed = world.get_resource::<AuthSession>().is_some_and(|s| s.is_signed_in());
    open && !signed
}

fn manage_auth_modal(world: &mut World) {
    // Signed in while open → close (mirrors the egui guard).
    let open = world.get_resource::<AuthState>().is_some_and(|a| a.window_open);
    let signed = world.get_resource::<AuthSession>().is_some_and(|s| s.is_signed_in());
    if signed && open {
        if let Some(mut a) = world.get_resource_mut::<AuthState>() {
            a.window_open = false;
        }
    }

    let want = modal_wanted(&Rx::new(&*world));
    let mut q = world.query_filtered::<Entity, With<AuthBackdrop>>();
    let existing: Vec<Entity> = q.iter(world).collect();

    if want && existing.is_empty() {
        let skin = Skin::for_world(world);
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, world);
            spawn_modal(&mut commands, &skin);
        }
        queue.apply(world);
    } else if !want && !existing.is_empty() {
        for e in existing {
            world.entity_mut(e).despawn();
        }
    }
}

// ── Skin ─────────────────────────────────────────────────────────────────────

/// The modal's colours and type. It opens from two places with two looks: the
/// editor's Marketplace, in the editor theme, and the launcher's account pill,
/// over the launcher's violet sky, where the editor's grey panel and blue
/// button read as a dialog from another program. The layout is the same; only
/// this changes.
struct Skin {
    launcher: bool,
    backdrop: Color,
    panel: Color,
    edge: Color,
    title: Color,
    muted: Color,
    link: Color,
    rule: Color,
    glyph: (u8, u8, u8),
}

impl Skin {
    /// The launcher's skin while the launcher is what is on screen, the
    /// editor's otherwise.
    fn for_world(world: &World) -> Self {
        let on_launcher = world
            .get_resource::<State<renzora_project_api::SplashState>>()
            .is_some_and(|s| *s.get() == renzora_project_api::SplashState::Splash);
        if on_launcher {
            use renzora_splash::style as splash;
            Self {
                launcher: true,
                backdrop: splash::ca(6, 2, 18, 170),
                panel: splash::ca(18, 9, 46, 246),
                edge: splash::ca(170, 145, 255, 70),
                title: Color::WHITE,
                muted: splash::text_muted(),
                link: splash::rgb(splash::CYAN),
                rule: splash::ca(170, 145, 255, 40),
                glyph: splash::CYAN,
            }
        } else {
            Self {
                launcher: false,
                backdrop: Color::srgba(0.0, 0.0, 0.0, 0.47),
                panel: rgb(popup_bg()),
                edge: rgb(border()),
                title: rgb(text_primary()),
                muted: rgb(text_muted()),
                link: rgb(accent()),
                rule: rgb(divider()),
                glyph: accent(),
            }
        }
    }

    /// Text in this skin's face: Inter at its real weights on the launcher,
    /// ember's UI font in the editor.
    fn font(&self, fonts: &EmberFonts, size: f32, bold: bool) -> TextFont {
        if self.launcher {
            use renzora_splash::style::{self as splash, Face};
            splash::font(fonts, if bold { Face::SemiBold } else { Face::Regular }, size)
        } else {
            ui_font(&fonts.ui, size)
        }
    }
}

fn spawn_modal(commands: &mut Commands, skin: &Skin) {
    let backdrop = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(skin.backdrop),
            GlobalZIndex(9400),
            BLOCK,
            UiInteraction::default(),
            renzora_ember::UiCursor::default(),
            OverlaySurface,
            AuthBackdrop,
            Name::new("auth-modal"),
        ))
        .id();
    let panel = commands
        .spawn((
            Node {
                width: Val::Px(if skin.launcher { 420.0 } else { 392.0 }),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(if skin.launcher { 34.0 } else { 28.0 })),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(if skin.launcher { 26.0 } else { 12.0 })),
                ..default()
            },
            BackgroundColor(skin.panel),
            BorderColor::all(skin.edge),
            BLOCK,
            Name::new("auth-panel"),
        ))
        .id();
    if skin.launcher {
        // A violet wash down the panel, the sky's own colours, so it reads as
        // a piece of the launcher rather than a flat slab on top of it.
        use renzora_splash::style as splash;
        commands.entity(panel).insert(bevy::ui::BackgroundGradient(vec![bevy::ui::Gradient::Linear(
            bevy::ui::LinearGradient::new(
                std::f32::consts::PI,
                vec![
                    bevy::ui::ColorStop::auto(splash::ca(46, 24, 110, 250)),
                    bevy::ui::ColorStop::auto(splash::ca(16, 8, 40, 250)),
                ],
            ),
        )]));
    }
    let content = commands
        .spawn((Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(14.0), ..default() }, AuthContent { sig: None }))
        .id();
    commands.entity(panel).add_child(content);
    commands.entity(backdrop).add_child(panel);
}

// ── Content (rebuilt on view / status / error / loading change) ───────────────

fn content_sig(a: &AuthState) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (a.view as u8).hash(&mut h);
    a.status.hash(&mut h);
    a.error.hash(&mut h);
    a.loading.hash(&mut h);
    h.finish()
}

fn rebuild_auth_modal(world: &mut World) {
    if !modal_wanted(&Rx::new(&*world)) {
        return;
    }
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else { return };
    let (view, status, error, loading, sig) = {
        let Some(a) = world.get_resource::<AuthState>() else { return };
        (a.view, a.status.clone(), a.error.clone(), a.loading, content_sig(a))
    };

    let mut q = world.query::<(Entity, &AuthContent)>();
    let Some((container, old_sig)) = q.iter(world).map(|(e, c)| (e, c.sig)).next() else { return };
    if old_sig == Some(sig) {
        return;
    }

    let existing: Vec<Entity> = world.get::<Children>(container).map(|c| c.iter().collect()).unwrap_or_default();
    let skin = Skin::for_world(world);
    let mut queue = CommandQueue::default();
    {
        let mut commands = Commands::new(&mut queue, world);
        for ch in existing {
            commands.entity(ch).despawn();
        }
        let state = ViewState { view, status: status.as_deref(), error: error.as_deref(), loading };
        build_content(&mut commands, &fonts, &skin, container, state);
    }
    queue.apply(world);
    if let Some(mut c) = world.get_mut::<AuthContent>(container) {
        c.sig = Some(sig);
    }
}

/// What the content is built from: the view and its messages.
struct ViewState<'a> {
    view: AuthView,
    status: Option<&'a str>,
    error: Option<&'a str>,
    loading: bool,
}

fn build_content(commands: &mut Commands, fonts: &EmberFonts, skin: &Skin, container: Entity, state: ViewState) {
    let ViewState { view, status, error, loading } = state;
    // Each view says what it is *and* what it gets you. A modal that only says
    // "Sign In" over two boxes leaves the obvious question unanswered, which is
    // why anyone is being asked at all. The subtitle is the answer, and it is
    // also what stops the panel reading as a bare form.
    let (title, subtitle, glyph) = match view {
        AuthView::SignIn => (
            "Sign In",
            "Sign in to install, publish and manage marketplace content.",
            "user-circle",
        ),
        AuthView::Register => (
            "Create Account",
            "A renzora.com account is free, and is only needed for the marketplace.",
            "user-plus",
        ),
        AuthView::ForgotPassword => (
            "Reset Password",
            "Enter your email and we'll send you a link to set a new password.",
            "key",
        ),
    };
    let mut kids: Vec<Entity> = vec![header(commands, fonts, skin, title, subtitle, glyph)];

    if let Some(msg) = status {
        kids.push(banner(commands, fonts, skin, msg, GREEN));
    }
    if let Some(err) = error {
        kids.push(banner(commands, fonts, skin, err, RED));
    }

    // The fields as one block with their own tighter rhythm, so the gap between
    // Email and Password reads as smaller than the gap between the block and the
    // button: the grouping does the work a heavier border would.
    let fields = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(12.0),
            ..default()
        })
        .id();
    let submit;
    let mut field_kids: Vec<Entity> = Vec::new();
    let mut footer: Vec<Entity> = Vec::new();
    match view {
        AuthView::SignIn => {
            field_kids.push(field(commands, fonts, skin, "Email", "you@example.com", g_email, s_email, false, true));
            field_kids.push(field(commands, fonts, skin, "Password", "Password", g_password, s_password, true, false));
            field_kids.push(link_row(commands, fonts, skin, None, "Forgot password?", AuthView::ForgotPassword, true));
            submit = submit_button(commands, fonts, skin, if loading { "Signing in..." } else { "Sign In" }, loading);
            footer.push(link_row(commands, fonts, skin, Some("Don't have an account?"), "Register", AuthView::Register, false));
        }
        AuthView::Register => {
            field_kids.push(field(commands, fonts, skin, "Username", "Username", g_username, s_username, false, true));
            field_kids.push(field(commands, fonts, skin, "Email", "you@example.com", g_email, s_email, false, false));
            field_kids.push(field(commands, fonts, skin, "Password", "Password", g_password, s_password, true, false));
            field_kids.push(field(commands, fonts, skin, "Confirm Password", "Confirm password", g_confirm, s_confirm, true, false));
            submit = submit_button(commands, fonts, skin, if loading { "Creating account..." } else { "Create Account" }, loading);
            footer.push(link_row(commands, fonts, skin, Some("Already have an account?"), "Sign In", AuthView::SignIn, false));
        }
        AuthView::ForgotPassword => {
            field_kids.push(field(commands, fonts, skin, "Email", "you@example.com", g_email, s_email, false, true));
            submit = submit_button(commands, fonts, skin, if loading { "Sending..." } else { "Send Reset Link" }, loading);
            footer.push(link_row(commands, fonts, skin, None, "Back to Sign In", AuthView::SignIn, false));
        }
    }
    commands.entity(fields).add_children(&field_kids);
    kids.push(fields);
    kids.push(submit);
    if !footer.is_empty() {
        kids.push(rule(commands, skin));
        kids.extend(footer);
    }

    // Tab cycles the fields; Enter in any of them presses the submit button.
    commands.entity(container).insert(EmberForm { submit });
    commands.entity(container).add_children(&kids);
}

/// Title block: the view's icon inline beside its name, a close button on the
/// right of that row, and a line underneath saying what the view is for.
///
/// The icon used to sit in a tinted rounded badge on its own line above the
/// title. It made the header three rows tall for two pieces of information, and
/// the badge was decoration standing in for a product mark it was not. Inline it
/// reads as one heading.
fn header(commands: &mut Commands, fonts: &EmberFonts, skin: &Skin, title: &str, subtitle: &str, glyph: &str) -> Entity {
    let col = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(if skin.launcher { 8.0 } else { 6.0 }),
            margin: UiRect::bottom(Val::Px(if skin.launcher { 8.0 } else { 2.0 })),
            ..default()
        })
        .id();
    let row = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            ..default()
        })
        .id();
    let ic = icon_text(commands, &fonts.phosphor, glyph, skin.glyph, if skin.launcher { 26.0 } else { 22.0 });
    let t = commands
        .spawn((
            Text::new(title.to_string()),
            skin.font(fonts, if skin.launcher { 26.0 } else { 21.0 }, true),
            TextColor(skin.title),
        ))
        .id();
    let spacer = commands.spawn(Node { flex_grow: 1.0, ..default() }).id();
    // Escape and a backdrop click already close this (`auth_escape`,
    // `auth_backdrop_click`), but neither is visible. A modal with no way out you
    // can see reads as one you are stuck in.
    let close = if skin.launcher {
        launcher_close(commands, fonts)
    } else {
        renzora_ember::widgets::close_button(commands, fonts)
    };
    commands.entity(close).insert((AuthClose, Name::new("auth-close")));
    commands.entity(row).add_children(&[ic, t, spacer, close]);
    let s = commands
        .spawn((
            Text::new(subtitle.to_string()),
            skin.font(fonts, if skin.launcher { 13.5 } else { 12.5 }, false),
            TextColor(skin.muted),
        ))
        .id();
    commands.entity(col).add_children(&[row, s]);
    col
}

/// A status or error message as a tinted, rounded strip rather than a loose line
/// of coloured text: at this size a bare sentence reads as body copy, and an
/// error has to be the thing you see first.
fn banner(commands: &mut Commands, fonts: &EmberFonts, skin: &Skin, msg: &str, color: (u8, u8, u8)) -> Entity {
    let (r, g, b) = color;
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(11.0), Val::Px(9.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(if skin.launcher { 12.0 } else { 7.0 })),
                ..default()
            },
            BackgroundColor(Color::srgba_u8(r, g, b, 30)),
            BorderColor::all(Color::srgba_u8(r, g, b, 90)),
        ))
        .id();
    let t = text_node(commands, fonts, skin, msg, 12.0, rgb(color));
    commands.entity(row).add_child(t);
    row
}

/// A hairline between the form and the "switch to the other view" footer.
fn rule(commands: &mut Commands, skin: &Skin) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(1.0),
                margin: UiRect::vertical(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(skin.rule),
        ))
        .id()
}

fn text_node(commands: &mut Commands, fonts: &EmberFonts, skin: &Skin, text: &str, size: f32, color: Color) -> Entity {
    commands.spawn((Text::new(text.to_string()), skin.font(fonts, size, false), TextColor(color))).id()
}

/// The launcher's close button: a 34px round glass button, the size of the
/// launcher's other icon buttons. The editor's 22px square one was sized for a
/// dense dialog title bar and was a speck beside the 26px heading.
fn launcher_close(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    use renzora_splash::style as splash;
    let close = commands
        .spawn((
            Node {
                width: Val::Px(34.0),
                height: Val::Px(34.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(17.0)),
                ..default()
            },
            BackgroundColor(splash::glass()),
            BorderColor::all(splash::line()),
            UiInteraction::default(),
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    renzora_ember::reactive::tracked::bind_bg(commands, close, move |w| {
        if matches!(w.get::<UiInteraction>(close), Some(UiInteraction::Hovered | UiInteraction::Pressed)) {
            splash::glass_strong()
        } else {
            splash::glass()
        }
    });
    let icon = icon_text(commands, &fonts.phosphor, "x", splash::ICON_MUTED, 16.0);
    commands.entity(icon).insert(renzora_ember::interaction::PASS_THROUGH);
    commands.entity(close).add_child(icon);
    close
}

/// How much further in than `PAD_X` a launcher field's text starts, to clear
/// the 12px corner radius.
const LAUNCHER_FIELD_LEAD: f32 = 8.0;

#[allow(clippy::too_many_arguments)]
fn field(
    commands: &mut Commands,
    fonts: &EmberFonts,
    skin: &Skin,
    label: &str,
    placeholder: &str,
    get: fn(&Rx) -> String,
    set: fn(&mut World, String),
    password: bool,
    first: bool,
) -> Entity {
    let col = commands.spawn(Node { width: Val::Percent(100.0), flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), ..default() }).id();
    let lbl = text_node(commands, fonts, skin, label, 12.0, skin.muted);
    let input = if password {
        password_input(commands, &fonts.ui, placeholder, "")
    } else {
        text_input(commands, &fonts.ui, placeholder, "")
    };
    // Replacing the widget's own `Node` wholesale, which is why every property it
    // set is restated here: the shared input is sized for a dense inspector row,
    // and this is a standalone form where a 28px box looks cramped.
    //
    // The horizontal padding must stay `PAD_X`. The caret and the click-to-caret
    // math measure from that constant rather than from the box's real padding,
    // so widening it here drew the caret to the left of the first character and
    // put every click a couple of characters off.
    //
    // On the launcher the field's colours come from the launcher's own pass
    // (`renzora_splash`'s fields module), which takes every text box there off
    // the editor theme; only the shape is set here.
    //
    // A wider inset on the launcher's rounder box goes through the input's
    // `lead`, which the caret and click math add to `PAD_X`, so the text moves
    // in without leaving the caret behind.
    let lead = if skin.launcher { LAUNCHER_FIELD_LEAD } else { 0.0 };
    if lead > 0.0 {
        commands.entity(input).queue(move |mut e: EntityWorldMut| {
            if let Some(mut inp) = e.get_mut::<EmberTextInput>() {
                inp.lead = lead;
            }
        });
    }
    commands.entity(input).insert(Node {
        width: Val::Percent(100.0),
        height: Val::Px(if skin.launcher { 44.0 } else { 38.0 }),
        align_items: AlignItems::Center,
        padding: UiRect {
            left: Val::Px(renzora_ember::widgets::PAD_X + lead),
            right: Val::Px(renzora_ember::widgets::PAD_X + lead),
            ..default()
        },
        border: UiRect::all(Val::Px(1.0)),
        border_radius: BorderRadius::all(Val::Px(if skin.launcher { 12.0 } else { 7.0 })),
        overflow: bevy::ui::Overflow::clip(),
        ..default()
    });
    if first {
        commands.entity(input).insert(AuthFirstField);
    }
    bind_text_input(commands, input, get, set);
    commands.entity(col).add_children(&[lbl, input]);
    col
}

/// The primary action. Dimmed while a request is in flight, so "Signing in..."
/// looks like a button that is busy rather than one you should press again.
///
/// On the launcher it is the launcher's accent pill, the cyan-to-violet
/// gradient with ink text, as New project is: the one action on the panel.
fn submit_button(commands: &mut Commands, fonts: &EmberFonts, skin: &Skin, text: &str, loading: bool) -> Entity {
    let (r, g, b) = accent();
    let fill = if loading {
        Color::srgba_u8(r, g, b, 150)
    } else {
        rgb(accent())
    };
    let btn = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(if skin.launcher { 46.0 } else { 42.0 }),
                margin: UiRect::top(Val::Px(if skin.launcher { 4.0 } else { 0.0 })),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(if skin.launcher { 23.0 } else { 8.0 })),
                ..default()
            },
            BackgroundColor(fill),
            UiInteraction::default(),
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            AuthSubmit,
            Name::new("auth-submit"),
        ))
        .id();
    let mut ink = Color::WHITE;
    if skin.launcher {
        use renzora_splash::style as splash;
        let alpha = if loading { 0.6 } else { 1.0 };
        commands.entity(btn).insert((
            BackgroundColor(Color::NONE),
            bevy::ui::BackgroundGradient(vec![bevy::ui::Gradient::Linear(bevy::ui::LinearGradient::new(
                std::f32::consts::FRAC_PI_2,
                vec![
                    bevy::ui::ColorStop::auto(splash::rgb(splash::CYAN).with_alpha(alpha)),
                    bevy::ui::ColorStop::auto(splash::rgb(splash::VIOLET).with_alpha(alpha)),
                ],
            ))]),
        ));
        ink = splash::ink();
    }
    let t = commands
        .spawn((Text::new(text.to_string()), skin.font(fonts, 14.5, true), TextColor(ink), PASS_THROUGH))
        .id();
    commands.entity(btn).add_child(t);
    btn
}

/// A row with an optional muted prefix label + a clickable accent link that
/// switches to `target` view. `right` right-aligns it (the "Forgot password?").
fn link_row(commands: &mut Commands, fonts: &EmberFonts, skin: &Skin, prefix: Option<&str>, link: &str, target: AuthView, right: bool) -> Entity {
    let row = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(5.0),
            // The footer's switch to the other view sits centred on the
            // launcher, under the centred submit pill.
            justify_content: if right {
                JustifyContent::FlexEnd
            } else if skin.launcher {
                JustifyContent::Center
            } else {
                JustifyContent::FlexStart
            },
            ..default()
        })
        .id();
    let mut kids = Vec::new();
    if let Some(p) = prefix {
        kids.push(text_node(commands, fonts, skin, p, 12.5, skin.muted));
    }
    let link_e = commands
        .spawn((
            Text::new(link.to_string()),
            skin.font(fonts, 12.5, skin.launcher),
            TextColor(skin.link),
            UiInteraction::default(),
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            AuthLink(target),
            Name::new("auth-link"),
        ))
        .id();
    kids.push(link_e);
    commands.entity(row).add_children(&kids);
    row
}

// ── Field accessors ──────────────────────────────────────────────────────────

fn g_email(w: &Rx) -> String { w.get_resource::<AuthState>().map(|a| a.email.clone()).unwrap_or_default() }
fn s_email(w: &mut World, v: String) { if let Some(mut a) = w.get_resource_mut::<AuthState>() { a.email = v; } }
fn g_password(w: &Rx) -> String { w.get_resource::<AuthState>().map(|a| a.password.clone()).unwrap_or_default() }
fn s_password(w: &mut World, v: String) { if let Some(mut a) = w.get_resource_mut::<AuthState>() { a.password = v; } }
fn g_username(w: &Rx) -> String { w.get_resource::<AuthState>().map(|a| a.username.clone()).unwrap_or_default() }
fn s_username(w: &mut World, v: String) { if let Some(mut a) = w.get_resource_mut::<AuthState>() { a.username = v; } }
fn g_confirm(w: &Rx) -> String { w.get_resource::<AuthState>().map(|a| a.confirm_password.clone()).unwrap_or_default() }
fn s_confirm(w: &mut World, v: String) { if let Some(mut a) = w.get_resource_mut::<AuthState>() { a.confirm_password = v; } }

// ── Interaction ──────────────────────────────────────────────────────────────

fn focus_auth_field(mut q: Query<&mut EmberTextInput, Added<AuthFirstField>>) {
    for mut inp in &mut q {
        inp.focused = true;
    }
}

fn auth_submit_click(q: Query<&UiInteraction, (With<AuthSubmit>, Changed<UiInteraction>)>, mut commands: Commands) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        commands.queue(do_submit);
    }
}

fn do_submit(world: &mut World) {
    // Set when a request actually spawns (not on validation errors): the
    // password fields then clear like a normal form, while email/username stay
    // for a retry.
    let mut clear_passwords = false;
    {
        let Some(mut auth) = world.get_resource_mut::<AuthState>() else { return };
        if auth.loading {
            return;
        }
        match auth.view {
            AuthView::SignIn => {
                let (email, password) = (auth.email.clone(), auth.password.clone());
                spawn_auth_request(&mut auth, move || match api::login(&email, &password) {
                    Ok(r) => AuthResult::Success(r),
                    Err(e) => AuthResult::Error(e),
                });
                clear_passwords = true;
            }
            AuthView::Register => {
                if auth.password != auth.confirm_password {
                    auth.error = Some("Passwords do not match".into());
                } else if auth.password.len() < 8 {
                    auth.error = Some("Password must be at least 8 characters".into());
                } else if auth.username.len() < 3 {
                    auth.error = Some("Username must be at least 3 characters".into());
                } else {
                    let (u, e, p) = (auth.username.clone(), auth.email.clone(), auth.password.clone());
                    spawn_auth_request(&mut auth, move || match api::register(&u, &e, &p) {
                        Ok(r) => AuthResult::Success(r),
                        Err(err) => AuthResult::Error(err),
                    });
                    clear_passwords = true;
                }
            }
            AuthView::ForgotPassword => {
                let email = auth.email.clone();
                spawn_auth_request(&mut auth, move || match api::forgot_password(&email) {
                    Ok(r) => AuthResult::ForgotSuccess(r.message),
                    Err(e) => AuthResult::Error(e),
                });
            }
        }
        if clear_passwords {
            auth.password.clear();
            auth.confirm_password.clear();
        }
    }
    if clear_passwords {
        // Also clear the widgets, not just the state: a focused password field
        // would otherwise push its old value straight back through its binding.
        let mut q = world.query::<&mut EmberTextInput>();
        for mut inp in q.iter_mut(world) {
            if inp.password && !inp.value.is_empty() {
                inp.value.clear();
                inp.caret_index = 0;
            }
        }
    }
}

fn auth_link_click(q: Query<(&UiInteraction, &AuthLink), Changed<UiInteraction>>, mut auth: Option<ResMut<AuthState>>) {
    let Some(auth) = auth.as_mut() else { return };
    for (interaction, link) in &q {
        if *interaction == UiInteraction::Pressed {
            auth.view = link.0;
            auth.error = None;
            auth.status = None;
        }
    }
}

fn auth_backdrop_click(q: Query<&UiInteraction, (With<AuthBackdrop>, Changed<UiInteraction>)>, mut auth: Option<ResMut<AuthState>>) {
    let Some(auth) = auth.as_mut() else { return };
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        auth.window_open = false;
    }
}

/// The header's X closes the modal, the same way Escape does.
fn auth_close_click(
    q: Query<&UiInteraction, (With<AuthClose>, Changed<UiInteraction>)>,
    mut auth: Option<ResMut<AuthState>>,
) {
    let Some(auth) = auth.as_mut() else { return };
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        auth.window_open = false;
    }
}

fn auth_escape(keys: Res<ButtonInput<KeyCode>>, mut auth: Option<ResMut<AuthState>>) {
    let Some(auth) = auth.as_mut() else { return };
    if auth.window_open && keys.just_pressed(KeyCode::Escape) {
        auth.window_open = false;
    }
}
