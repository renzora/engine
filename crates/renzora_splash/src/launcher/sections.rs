//! The dashboard's pages, and the registry other crates add pages to.
//!
//! The splash used to be one screen — recents, two buttons, some links — so
//! there was nothing to navigate and nothing to extend. A dashboard has pages,
//! and the moment it does, the question is *who owns them*. It cannot be this
//! crate alone: the marketplace page needs the catalogue client, the installer
//! and the session, all of which live in `renzora_marketplace`, and
//! `renzora_splash` is a dependency of the runtime — pulling the storefront
//! (with the import pipeline, the audio decoder and `rfd` behind it) down here
//! to draw one page would put all of it in the shipped game binary.
//!
//! So the dependency runs the other way. This module owns the top bar's links,
//! the one scrolling column every page is stacked in, and nothing else; a
//! crate that *can* depend on splash calls
//! [`register_splash_section`] from its own `Plugin::build` and hands over a
//! builder. The built-in pages (Projects, Changelog) register through exactly
//! the same door, so there is one path and not a privileged one plus a public
//! one.

use std::sync::Arc;

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;
use bevy::ui::ComputedNode;
use bevy::window::SystemCursorIcon;

use renzora_ember::cursor_icon::HoverCursor;
use renzora_ember::font::EmberFonts;
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::{bind_bg, bind_display, bind_text_color, bind_with};
use renzora_ember::reactive::Rx;
use renzora_ember::UiInteraction;

use super::style::*;

/// Builds a page body. Handed `Commands` and the loaded fonts, it returns the
/// root node the host adopts.
///
/// Called once, when the dashboard is built, so anything live inside must be a
/// reactive binding (`bind_*` / `keyed_list`) rather than a value read at build
/// time; see the recents list in [`super::projects`] for the pattern.
///
/// Every page is given exactly one screen (the box it is built into has a
/// definite height), so a page should fill it (`flex_grow: 1.0`,
/// `min_height: 0`) and put any list that can outgrow it in `style::paged`.
/// Nothing in the launcher scrolls.
pub type SectionBuilder = Arc<dyn Fn(&mut Commands, &EmberFonts) -> Entity + Send + Sync>;

/// One page of the splash dashboard.
pub struct SplashSection {
    /// Stable identity: what [`ActiveSection`] holds, and what a caller passes to
    /// open its own page.
    pub id: &'static str,
    /// Phosphor icon name for the rail row.
    pub icon: &'static str,
    /// Rail label, in English. Only a fallback: [`rail_entries`] prefers
    /// `splash.section.<id>` from the active language pack, because a page
    /// registers from `Plugin::build` and cannot know what language the rail
    /// will end up being drawn in.
    pub label: String,
    /// Rail order, low first. The built-in pages claim 0 and 80, leaving room
    /// for registrations from elsewhere to land between them.
    pub order: i32,
    pub build: SectionBuilder,
}

impl SplashSection {
    pub fn new(
        id: &'static str,
        icon: &'static str,
        label: impl Into<String>,
        order: i32,
        build: impl Fn(&mut Commands, &EmberFonts) -> Entity + Send + Sync + 'static,
    ) -> Self {
        Self { id, icon, label: label.into(), order, build: Arc::new(build) }
    }
}

/// Every registered page, rail order.
#[derive(Resource, Default)]
pub struct SplashSections(Vec<SplashSection>);

impl SplashSections {
    /// Add a page, or replace one already registered under the same `id`.
    ///
    /// Replacing rather than appending matters because a plugin may be added to
    /// the `App` more than once across a hot reload, and two rails rows opening
    /// the same page is a worse outcome than the second registration winning.
    pub fn add(&mut self, section: SplashSection) {
        match self.0.iter().position(|s| s.id == section.id) {
            Some(i) => self.0[i] = section,
            None => self.0.push(section),
        }
        self.0.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.label.cmp(&b.label)));
    }

    pub fn iter(&self) -> impl Iterator<Item = &SplashSection> {
        self.0.iter()
    }

    pub fn get(&self, id: &str) -> Option<&SplashSection> {
        self.0.iter().find(|s| s.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Register a dashboard page from a plugin's `build`.
///
/// Order-independent with respect to `SplashPlugin`: both sides `init_resource`,
/// which leaves an existing registry alone, so it does not matter which plugin
/// is added first.
pub fn register_splash_section(app: &mut App, section: SplashSection) {
    app.init_resource::<SplashSections>();
    app.world_mut().resource_mut::<SplashSections>().add(section);
}

/// The section on screen, whose link is lit. Set it to glide to a section.
#[derive(Resource)]
pub struct ActiveSection(pub String);

impl Default for ActiveSection {
    fn default() -> Self {
        Self(super::projects::SECTION_ID.to_string())
    }
}

/// The window-tall box every section is stacked in, one screen each. It glides
/// to the [`ActiveSection`] and does nothing else: there is no scrollbar and
/// the wheel does not move it. `content` is the column the sections go in.
#[derive(Component)]
pub(crate) struct SectionHost {
    content: Entity,
    built: bool,
}

/// Wraps one section in the column, sized to exactly one screen: what a link
/// glides to.
#[derive(Component)]
pub(crate) struct SectionAnchor(&'static str);

/// A top-bar link; pressing it glides to section `0`.
#[derive(Component, Clone)]
pub(crate) struct NavRow(String);

/// How quickly the column glides between sections, per second.
const GLIDE: f32 = 9.0;

// ── Tabs ─────────────────────────────────────────────────────────────────────

/// A tab's contents, read out of the registry before the spawn begins.
///
/// `manage_splash` is exclusive and can see the registry; `spawn_splash` has
/// only `Commands` and cannot. Rather than defer the tabs through another queue,
/// the ids/icons/labels are lifted out first and handed down.
pub(crate) type RailEntry = (&'static str, &'static str, String);

/// Every registered page as a [`RailEntry`], tab order.
///
/// The label is resolved here, not at registration: a page registers from
/// `Plugin::build`, which can run before the language packs are loaded and
/// certainly runs before anyone picks a language. Reading `splash.section.<id>`
/// on every build means the tabs re-localize with the rest of the dashboard,
/// and a page whose id has no key keeps the label it registered.
pub(crate) fn rail_entries(world: &World) -> Vec<RailEntry> {
    world
        .get_resource::<SplashSections>()
        .map(|s| {
            s.iter()
                .map(|s| {
                    let label =
                        renzora_lang_api::t_or(&format!("splash.section.{}", s.id), &s.label);
                    (s.id, s.icon, label)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The page tabs in the top bar: one pill per registered page.
///
/// Built once here rather than through a keyed list, because every
/// registration happens in `Plugin::build`: the registry cannot change after
/// the app has started, so there is nothing for a reactive list to react to.
pub(crate) fn build_tabs(
    commands: &mut Commands,
    fonts: &EmberFonts,
    entries: &[RailEntry],
) -> Entity {
    let strip = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-tabs"),
        ))
        .id();
    let tabs: Vec<Entity> =
        entries.iter().map(|(id, _icon, label)| nav_row(commands, fonts, id, label)).collect();
    commands.entity(strip).add_children(&tabs);
    strip
}

/// One tab: a label in a pill that fills in when its page is open.
///
/// The Updates tab carries a cyan dot while the updater says a newer engine is
/// out, which is the one piece of news worth a glance before opening a project.
pub(crate) fn nav_row(commands: &mut Commands, fonts: &EmberFonts, id: &str, label: &str) -> Entity {
    let row = commands
        .spawn((
            Node {
                height: Val::Px(36.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(14.0)),
                border_radius: BorderRadius::all(Val::Px(18.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            BLOCK,
            NavRow(id.to_string()),
            HoverCursor(SystemCursorIcon::Pointer),
            Name::new("splash-tab"),
        ))
        .id();

    let owned = id.to_string();
    let active_id = owned.clone();
    bind_bg(commands, row, move |w| {
        if is_active(w, &active_id) {
            glass_strong()
        } else if is_hovered(w, row) {
            glass()
        } else {
            Color::NONE
        }
    });

    let txt = super::style::label(commands, fonts, label, Face::Regular, 14.0, text_muted());
    let txt_id = owned.clone();
    bind_text_color(commands, txt, move |w| {
        if is_active(w, &txt_id) || is_hovered(w, row) {
            text()
        } else {
            text_muted()
        }
    });
    // The open page's tab is a weight heavier, as well as filled.
    let fonts_for_weight = fonts.clone();
    bind_with(
        commands,
        txt,
        move |w| is_active(w, &owned),
        move |w, e, active: &bool| {
            let face = if *active { Face::SemiBold } else { Face::Regular };
            if let Some(mut f) = w.get_mut::<TextFont>(e) {
                *f = font(&fonts_for_weight, face, 14.0);
            }
        },
    );
    let mut kids = vec![txt];

    if id == "updates" {
        // A superscript dot at the label's top right, out of the text's flow so
        // the tab keeps its width whether or not there is news.
        let dot = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(8.0),
                    right: Val::Px(6.0),
                    width: Val::Px(6.0),
                    height: Val::Px(6.0),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    ..default()
                },
                BackgroundColor(accent()),
                PASS_THROUGH,
            ))
            .id();
        bind_display(commands, dot, |w| {
            w.get_resource::<renzora_project_api::UpdateAvailable>().is_some()
        });
        kids.push(dot);
    }

    commands.entity(row).add_children(&kids);
    row
}

fn is_active(w: &Rx, id: &str) -> bool {
    w.get_resource::<ActiveSection>().is_some_and(|a| a.0 == id)
}

// ── Page host ────────────────────────────────────────────────────────────────

/// The node the sections are built into: everything between the top bar and the
/// bottom strip. Transparent, so a page stands straight on the sky.
///
/// Every section stacked in order, each exactly one screen tall, and the box
/// gliding down to whichever is active: the dashboard reads as one place you
/// move through, but it never sits between two sections, and there is no
/// scrollbar or wheel scrolling to leave it there. A list longer than its
/// section pages inside it instead (see `pager`).
///
/// **No percentage height, and `min_*: 0` on both axes.** A percentage resolves
/// against the parent's height, which in a flex row is only definite *after* the
/// row has been sized — and a page whose content is taller than the window then
/// sizes the row instead of the other way round. That is not hypothetical: the
/// Changelog page (a dozen releases of notes) pushed the account block, the
/// language picker and the whole status strip off the bottom of the window, and
/// left the page unscrollable because nothing was ever overflowing. Cross-axis
/// stretch gives this node the row's height without asking for it, and the
/// zeroed minimums are what let flexbox shrink it to that height rather than to
/// its content.
pub(crate) fn build_page_host(commands: &mut Commands) -> Entity {
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                padding: UiRect::horizontal(Val::Px(PAGE_PAD)),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-sections"),
        ))
        .id();
    let host = commands
        .spawn((
            Node {
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                // `scroll_y` only so `ScrollPosition` applies. Nothing reads
                // the wheel for this box; [`glide_to_section`] alone moves it.
                overflow: Overflow::scroll_y(),
                ..default()
            },
            ScrollPosition::default(),
            // A page's own background is not a drag handle either.
            BLOCK,
            SectionHost { content, built: false },
            Name::new("splash-page-host"),
        ))
        .id();
    commands.entity(host).add_child(content);
    host
}

/// Build every registered section into the host's column, once.
///
/// Exclusive because building needs the registry (a `World` resource) and the
/// fonts. Every registration happens in `Plugin::build`, so the set cannot
/// change after this has run.
pub(crate) fn rebuild_section(world: &mut World) {
    let mut q = world.query::<(Entity, &SectionHost)>();
    let Some((host, content)) = q.iter(world).find(|(_, h)| !h.built).map(|(e, h)| (e, h.content)) else {
        return;
    };
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else { return };
    let builds: Vec<(&'static str, SectionBuilder)> = world
        .get_resource::<SplashSections>()
        .map(|s| s.iter().map(|s| (s.id, s.build.clone())).collect())
        .unwrap_or_default();

    let mut queue = CommandQueue::default();
    {
        let mut commands = Commands::new(&mut queue, world);
        let anchors: Vec<Entity> = builds
            .iter()
            .map(|(id, build)| {
                let body = build(&mut commands, &fonts);
                // Its height is the view's, set by `glide_to_section`; until
                // then it is the content's. Not clipped: the selected project
                // tile's ring reaches past the left edge, and the host clips
                // to the window anyway.
                let anchor = commands
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Column,
                            ..default()
                        },
                        SectionAnchor(id),
                        PASS_THROUGH,
                        Name::new(format!("splash-section-{id}")),
                    ))
                    .id();
                commands.entity(anchor).add_child(body);
                anchor
            })
            .collect();
        commands.entity(content).add_children(&anchors);
    }
    queue.apply(world);

    if let Some(mut h) = world.get_mut::<SectionHost>(host) {
        h.built = true;
    }
}

pub(crate) fn nav_click(
    q: Query<(&UiInteraction, &NavRow), Changed<UiInteraction>>,
    mut active: ResMut<ActiveSection>,
) {
    for (interaction, row) in &q {
        if *interaction == UiInteraction::Pressed && active.0 != row.0 {
            active.0 = row.0.clone();
        }
    }
}

/// Where the column must sit to show section `index` of a view `view` tall:
/// every section is exactly one view, so the n-th starts n views down.
fn section_offset(index: usize, view: f32) -> f32 {
    index as f32 * view
}

/// Size every section to the view, and glide the column to the active one.
///
/// A change of window size snaps instead of gliding: the sections all resize
/// at once, and easing from the old offset would show a slice of the section
/// above for a moment on every drag of the window's edge.
pub(crate) fn glide_to_section(
    time: Res<Time>,
    active: Res<ActiveSection>,
    mut last_view: Local<f32>,
    mut hosts: Query<(&SectionHost, &ComputedNode, &mut ScrollPosition)>,
    children: Query<&Children>,
    mut anchors: Query<(&SectionAnchor, &mut Node)>,
) {
    let Some((host, view_node, mut position)) = hosts.iter_mut().find(|(h, _, _)| h.built) else { return };
    let view = (view_node.size().y * view_node.inverse_scale_factor()).floor();
    if view <= 0.0 {
        return;
    }
    let mut index = 0;
    if let Ok(kids) = children.get(host.content) {
        for (i, kid) in kids.iter().enumerate() {
            let Ok((anchor, mut node)) = anchors.get_mut(kid) else { continue };
            if anchor.0 == active.0 {
                index = i;
            }
            let want = Val::Px(view);
            if node.height != want {
                node.height = want;
            }
        }
    }
    let goal = section_offset(index, view);
    let resized = (*last_view - view).abs() >= 1.0;
    *last_view = view;
    let next = if resized || (goal - position.y).abs() < 0.5 {
        goal
    } else {
        position.y + (goal - position.y) * (1.0 - (-time.delta_secs() * GLIDE).exp())
    };
    if (position.y - next).abs() > 0.01 {
        position.y = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_section_starts_one_view_below_the_last() {
        assert_eq!(section_offset(0, 640.0), 0.0);
        assert_eq!(section_offset(3, 640.0), 1920.0);
    }
}
