//! Design tokens: a project's colours, sizes and named attribute sets, kept in
//! one file, `ui/tokens.toml`, and used from any UI attribute.
//!
//! ```toml
//! accent = "#7C3AED"
//! radius = "12px"
//!
//! [space]
//! sm = "8px"
//! md = "16px"
//!
//! # `text_style="$type.h1"`
//! [type.h1]
//! font_size = "32"
//! font_weight = "700"
//!
//! # `class="card"`
//! [class.card]
//! padding = "$space.md"
//! background = "#11151C"
//! border_radius = "$radius"
//!
//! # A widget's skin (see `markup::skin`).
//! [widget]
//! accent = "$accent"
//!
//! # Wins over the above while the game's UI theme is `Light`.
//! [theme.Light]
//! accent = "#5B21B6"
//! ```
//!
//! A value is a token: `background="$accent"`, `padding="$space.sm $space.md"`.
//! A table whose entries are all values is also an attribute set, which
//! `class="card"` (several names, separated by spaces) and
//! `text_style="$type.h1"` apply. An element's own attributes win over a set's.
//!
//! The file is read once per project and again when it is saved, into one
//! process-wide table ([`current`]). The builders read that table rather than
//! a resource, so no build system needed a new parameter for it: a new
//! resource on an existing system changes what the scheduler may run beside
//! it, and the engine has had a load-time GPU hang that came and went with
//! exactly that kind of change.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use bevy::prelude::*;
use renzora_project_api::project_files::ProjectFileChanged;
use renzora_project_api::{CurrentProject, VirtualFileReader};

/// Where a project keeps its tokens, relative to the project.
pub const TOKENS_PATH: &str = "ui/tokens.toml";

/// How deep a token may refer to other tokens before it is taken to be a loop.
const MAX_DEPTH: usize = 8;

/// A project's tokens, with the active theme's overrides already applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiTokens {
    /// Every value by its dotted name: `accent`, `space.md`, `widget.accent`.
    values: BTreeMap<String, String>,
    /// Every table of plain values by its dotted name, as `(attribute, value)`
    /// pairs: `class.card`, `type.h1`, `widget`.
    sets: BTreeMap<String, Vec<(String, String)>>,
}

impl UiTokens {
    /// Read `toml`, applying `[theme.<theme>]` over the rest. Theme names
    /// match without regard to case, as the theme menu shows them.
    pub fn parse(toml: &str, theme: &str) -> Result<Self, String> {
        let table: toml::Table = toml.parse().map_err(|e: toml::de::Error| e.to_string())?;
        let mut out = Self::default();
        let mut overrides = None;
        for (key, value) in &table {
            if key == "theme" {
                if let toml::Value::Table(themes) = value {
                    overrides = themes
                        .iter()
                        .find(|(name, _)| name.eq_ignore_ascii_case(theme))
                        .and_then(|(_, t)| t.as_table().cloned());
                }
                continue;
            }
            out.add(key, value);
        }
        if let Some(theme) = overrides {
            for (key, value) in &theme {
                out.add(key, value);
            }
        }
        Ok(out)
    }

    fn add(&mut self, name: &str, value: &toml::Value) {
        match value {
            toml::Value::Table(t) => {
                let mut set = Vec::new();
                for (k, v) in t {
                    let path = format!("{name}.{k}");
                    match leaf(v) {
                        Some(s) => {
                            set.push((k.clone(), s.clone()));
                            self.values.insert(path, s);
                        }
                        None => self.add(&path, v),
                    }
                }
                if !set.is_empty() {
                    // A theme's override of a set replaces only the entries
                    // it names; the rest of the set stays.
                    let entry = self.sets.entry(name.to_string()).or_default();
                    for (k, v) in set {
                        match entry.iter_mut().find(|(ek, _)| *ek == k) {
                            Some(e) => e.1 = v,
                            None => entry.push((k, v)),
                        }
                    }
                }
            }
            other => {
                if let Some(s) = leaf(other) {
                    self.values.insert(name.to_string(), s);
                }
            }
        }
    }

    /// Whether the file had anything in it.
    pub fn is_empty(&self) -> bool {
        self.values.is_empty() && self.sets.is_empty()
    }

    /// The value of the token `name` (no `$`), with any tokens inside it
    /// resolved.
    pub fn value(&self, name: &str) -> Option<String> {
        self.values.get(name).map(|v| self.resolve(v))
    }

    /// The attribute set `name` (no `$`), its values resolved.
    pub fn set(&self, name: &str) -> Option<Vec<(String, String)>> {
        self.sets
            .get(name)
            .map(|set| set.iter().map(|(k, v)| (k.clone(), self.resolve(v))).collect())
    }

    /// `value` with every `$name` in it replaced by that token. A name with no
    /// token is left as written and reported once.
    pub fn resolve(&self, value: &str) -> String {
        self.resolve_depth(value, 0)
    }

    fn resolve_depth(&self, value: &str, depth: usize) -> String {
        if !value.contains('$') {
            return value.to_string();
        }
        let mut out = String::with_capacity(value.len());
        let mut rest = value;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            let len = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.'))
                .unwrap_or(after.len());
            // A trailing dot ends a sentence, not a name.
            let name = after[..len].trim_end_matches('.');
            if name.is_empty() {
                out.push('$');
                rest = after;
                continue;
            }
            match self.values.get(name) {
                Some(v) if depth < MAX_DEPTH => out.push_str(&self.resolve_depth(v, depth + 1)),
                Some(_) => {
                    crate::markup::report::warn_once(format!(
                        "The design token `${name}` refers to itself in a loop; check {TOKENS_PATH}"
                    ));
                    out.push('$');
                    out.push_str(name);
                }
                None => {
                    crate::markup::report::warn_once(unknown_token_message(self, name));
                    out.push('$');
                    out.push_str(name);
                }
            }
            rest = &after[name.len()..];
        }
        out.push_str(rest);
        out
    }

    /// Every attribute set an element names: its `class` (several names,
    /// separated by spaces) and its `text_style`, in that order, so a text
    /// style wins over a class.
    pub fn sets_for(&self, class: Option<&str>, text_style: Option<&str>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for name in class.unwrap_or("").split_whitespace() {
            match self.set(&format!("class.{name}")) {
                Some(set) => out.extend(set),
                None => crate::markup::report::warn_once(format!(
                    "class=\"{name}\" has no [class.{name}] in {TOKENS_PATH}"
                )),
            }
        }
        if let Some(style) = text_style.map(str::trim).filter(|s| !s.is_empty()) {
            let name = style.trim_start_matches('$');
            match self.set(name) {
                Some(set) => out.extend(set),
                None => crate::markup::report::warn_once(format!(
                    "text_style=\"{style}\" has no [{name}] in {TOKENS_PATH}"
                )),
            }
        }
        out
    }
}

/// A plain TOML value as an attribute value. Numbers are written as numbers;
/// `true`/`false` as words.
fn leaf(v: &toml::Value) -> Option<String> {
    match v {
        toml::Value::String(s) => Some(s.clone()),
        toml::Value::Integer(i) => Some(i.to_string()),
        toml::Value::Float(f) => Some(f.to_string()),
        toml::Value::Boolean(b) => Some(b.to_string()),
        _ => None,
    }
}

fn unknown_token_message(tokens: &UiTokens, name: &str) -> String {
    let close = crate::markup::report::closest(name, tokens.values.keys().map(String::as_str));
    match close {
        Some(meant) => format!("There is no design token `${name}`. Did you mean `${meant}`?"),
        None if tokens.is_empty() => {
            format!("There is no design token `${name}`: the project has no {TOKENS_PATH}")
        }
        None => format!("There is no design token `${name}` in {TOKENS_PATH}"),
    }
}

static ACTIVE: RwLock<Option<Arc<UiTokens>>> = RwLock::new(None);

/// The project's tokens as they are now. Empty when it has none.
pub fn current() -> Arc<UiTokens> {
    ACTIVE.read().ok().and_then(|t| t.clone()).unwrap_or_default()
}

/// Replace the tokens. Whether they changed.
fn set_current(tokens: UiTokens) -> bool {
    let Ok(mut slot) = ACTIVE.write() else { return false };
    // No file is the same as never having read one: a project without tokens
    // must not rebuild its whole UI each time it opens.
    let before = slot.as_deref().cloned().unwrap_or_default();
    if before == tokens {
        return false;
    }
    *slot = Some(Arc::new(tokens));
    true
}

/// Put `tokens` in place, for a test that builds UI with them.
#[cfg(test)]
pub(crate) fn install_for_test(tokens: UiTokens) {
    set_current(tokens);
}

/// The file's text: from the project folder, or from the packed archive in a
/// shipped game.
fn read_tokens(project: &CurrentProject, reader: Option<&VirtualFileReader>) -> Option<String> {
    match reader.filter(|r| !r.is_disk()) {
        Some(packed) => packed.read_string(TOKENS_PATH),
        None => std::fs::read_to_string(project.path.join(TOKENS_PATH)).ok(),
    }
}

/// Read the tokens when the project or its UI theme changes, or the file is
/// saved, and rebuild the UI that uses them when they changed.
///
/// Runs only on those frames (see [`plugin`]). The rebuild is queued as a
/// command, not done here, so this stays an ordinary system.
fn refresh_tokens(
    project: Option<Res<CurrentProject>>,
    reader: Option<Res<VirtualFileReader>>,
    mut changes: MessageReader<ProjectFileChanged>,
    mut commands: Commands,
) {
    let saved = changes.read().any(|c| c.relative == TOKENS_PATH);
    let Some(project) = project else { return };
    if !saved && !project.is_changed() {
        return;
    }
    let theme = project.config.ui_theme.clone().unwrap_or_else(|| "Dark".to_string());
    let tokens = match read_tokens(&project, reader.as_deref()) {
        Some(text) => match UiTokens::parse(&text, &theme) {
            Ok(t) => t,
            Err(err) => {
                crate::markup::report::console_warn(format!("{TOKENS_PATH} could not be read: {err}"));
                return;
            }
        },
        None => UiTokens::default(),
    };
    if set_current(tokens) {
        commands.queue(rebuild_ui);
    }
}

/// Build every UI again: each template, and each scene element.
fn rebuild_ui(world: &mut World) {
    crate::markup::template::rebuild_all(world);
    let mut nodes = world.query::<&mut crate::game_ui::components::UiMarkup>();
    for mut markup in nodes.iter_mut(world) {
        markup.set_changed();
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        refresh_tokens.run_if(
            resource_exists_and_changed::<CurrentProject>.or_eager(on_message::<ProjectFileChanged>),
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r##"
accent = "#7C3AED"
radius = "12px"
size = 14

[space]
sm = "8px"
md = "16px"

[type.h1]
font_size = "32"
font_weight = "700"

[class.card]
padding = "$space.md"
background = "#11151C"
border_radius = "$radius"

[theme.light]
accent = "#5B21B6"

[theme.light.class.card]
background = "#FFFFFF"
"##;

    #[test]
    fn values_resolve_by_dotted_name_inside_any_attribute() {
        let t = UiTokens::parse(FILE, "Dark").unwrap();
        assert_eq!(t.resolve("$accent"), "#7C3AED");
        assert_eq!(t.resolve("$space.sm $space.md"), "8px 16px");
        assert_eq!(t.resolve("0px 4px 8px $accent"), "0px 4px 8px #7C3AED");
        assert_eq!(t.value("size").as_deref(), Some("14"));
        assert_eq!(t.resolve("no tokens"), "no tokens");
    }

    #[test]
    fn a_missing_token_is_left_as_written() {
        let t = UiTokens::parse(FILE, "Dark").unwrap();
        assert_eq!(t.resolve("$nope"), "$nope");
        assert!(unknown_token_message(&t, "acent").contains("$accent"));
    }

    #[test]
    fn sets_resolve_their_own_tokens_and_text_style_wins_over_class() {
        let t = UiTokens::parse(FILE, "Dark").unwrap();
        let card = t.set("class.card").unwrap();
        assert!(card.contains(&("padding".into(), "16px".into())));
        assert!(card.contains(&("border_radius".into(), "12px".into())));
        let both = t.sets_for(Some("card"), Some("$type.h1"));
        assert_eq!(both.last().map(|(k, _)| k.as_str()), Some("font_weight"));
        assert!(both.contains(&("font_size".into(), "32".into())));
    }

    #[test]
    fn the_active_theme_overrides_values_and_set_entries() {
        let t = UiTokens::parse(FILE, "Light").unwrap();
        assert_eq!(t.resolve("$accent"), "#5B21B6");
        let card = t.set("class.card").unwrap();
        assert!(card.contains(&("background".into(), "#FFFFFF".into())));
        assert!(card.contains(&("padding".into(), "16px".into())), "entries the theme does not name stay");
        let dark = UiTokens::parse(FILE, "Dark").unwrap();
        assert_eq!(dark.resolve("$accent"), "#7C3AED");
    }

    #[test]
    fn a_token_loop_stops() {
        let t = UiTokens::parse("a = \"$b\"\nb = \"$a\"\n", "Dark").unwrap();
        assert!(t.resolve("$a").contains('$'));
    }

    #[test]
    fn bad_toml_is_an_error() {
        assert!(UiTokens::parse("accent = ", "Dark").is_err());
    }
}
