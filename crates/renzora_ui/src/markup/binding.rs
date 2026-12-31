//! Reactive data binding for markup text — `{{ Component.field }}`.
//!
//! A `<text>` whose content contains a `{{ ... }}` token gets a [`TextBinding`]
//! stamped by the loader (see `loader::apply_xnode_to`). Each frame,
//! [`update_text_bindings`] re-resolves every binding against the live ECS via
//! reflection and rewrites the `Text` when the rendered string changes.
//!
//! Path grammar (first segment decides the entity):
//!   * `{{ Sun.azimuth }}`            — `Sun` is a registered component →
//!     read the component on the **host entity** (the one holding the
//!     `HtmlTemplatePath` this tree was built from).
//!   * `{{ Environment.Sun.azimuth }}` — `Environment` is **not** a component
//!     type → treat it as an entity `Name`, then `Sun.azimuth` on that entity.
//!
//! No Lua, no view-model store: the binding reads whatever a normal Bevy
//! system / physics / script last wrote into the component.

use bevy::ecs::entity::EntityHashMap;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::reflect::{GetPath, PartialReflect, TypeRegistry};
use bevy::ui::Display;

/// Overrides which entity a built template resolves its `{{ }}` bindings
/// against, when that entity is NOT the one the markup is built on.
///
/// Normally the binding host IS the `HtmlTemplatePath` holder (a screen canvas
/// resolves against itself). A **world-space canvas** is a 3D object, so its
/// template is built on a generated offscreen UI root instead — but the script
/// lives on the canvas. Tagging that root with `MarkupBindingHost(canvas)` makes
/// `finalize_pending_templates` pass the canvas as the build host, so
/// `{{ health }}` / `fill="health"` resolve against the canvas's `ScriptComponent`
/// just like a screen canvas. Without it they'd resolve against the empty root.
#[derive(Component, Clone, Copy)]
pub struct MarkupBindingHost(pub Entity);

/// Attached to a `<text>` entity whose content holds `{{ ... }}` tokens.
#[derive(Component)]
pub struct TextBinding {
    /// The text template with `{{ path }}` tokens still in place,
    /// e.g. `"Azimuth: {{ Sun.azimuth }}"`.
    template: String,
    /// Entity whose components bare (component-first) paths resolve against.
    source: Entity,
    /// Last rendered string — skip the `Text` write when unchanged.
    last: String,
}

impl TextBinding {
    pub fn new(template: String, source: Entity) -> Self {
        Self {
            template,
            source,
            last: String::new(),
        }
    }
}

/// Re-render every text binding each frame. Exclusive system because it needs
/// reflection reads of arbitrary components (immutable world) followed by
/// `Text` writes (mutable world).
pub fn update_text_bindings(world: &mut World) {
    // Snapshot the bindings up front so we're not holding a query borrow while
    // doing reflection reads + writes.
    let mut binding_q = world.query::<(Entity, &TextBinding)>();
    let bindings: Vec<(Entity, String, Entity)> = binding_q
        .iter(world)
        .map(|(e, b)| (e, b.template.clone(), b.source))
        .collect();
    if bindings.is_empty() {
        return;
    }

    // Clone the registry handle (Arc) so its read-guard doesn't borrow `world`
    // — leaves us free to read entities reflectively in the same scope.
    let type_registry = world.resource::<AppTypeRegistry>().clone();

    let mut updates: Vec<(Entity, String)> = Vec::new();
    {
        let registry = type_registry.read();
        // Cross-entity name map (`{{ Environment.Sun.x }}`) — cached, not rebuilt.
        let names = &world.resource::<MarkupNameIndex>().map;
        for (text_ent, template, source) in &bindings {
            let rendered = render_template(world, &registry, names, *source, template);
            updates.push((*text_ent, rendered));
        }
    }

    for (text_ent, rendered) in updates {
        // Skip the write when nothing changed (also updates `last`).
        let changed = match world.get_mut::<TextBinding>(text_ent) {
            Some(mut b) if b.last != rendered => {
                b.last = rendered.clone();
                true
            }
            Some(_) => false,
            None => false,
        };
        if changed {
            if let Some(mut text) = world.get_mut::<Text>(text_ent) {
                text.0 = rendered;
            }
        }
    }
}

/// Replace every `{{ path }}` token in `template` with its resolved value.
/// Unresolved tokens are left verbatim so authors can see what failed to bind.
fn render_template(
    world: &World,
    registry: &TypeRegistry,
    names: &HashMap<String, Entity>,
    host: Entity,
    template: &str,
) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            // No closing — emit the rest verbatim and stop.
            out.push_str("{{");
            rest = after;
            continue;
        };
        let path = after[..end].trim();
        // `{{ t("menu.play") }}`: a translated string. Bindings re-render every
        // frame and write only on a change, so this follows a language switch
        // with no event to listen for.
        if let Some(key) = translation_key(path) {
            out.push_str(&renzora_lang_api::t(key));
            rest = &after[end + 2..];
            continue;
        }
        match resolve_path(world, registry, names, host, path) {
            Some(v) => out.push_str(&v),
            None => {
                // Leave the literal token visible for debugging.
                out.push_str("{{ ");
                out.push_str(path);
                out.push_str(" }}");
            }
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// The key in a `t("key")` / `t('key')` token, or `None` for any other token.
/// Quoted, so a translation call is never mistaken for a script variable that
/// happens to be named `t`.
fn translation_key(token: &str) -> Option<&str> {
    let inner = token.strip_prefix('t')?.trim_start().strip_prefix('(')?.strip_suffix(')')?.trim();
    let quote = inner.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let key = inner.strip_prefix(quote)?.strip_suffix(quote)?;
    (!key.is_empty()).then_some(key)
}

/// Resolve one `Component.field…` or `Entity.Component.field…` path to a
/// display string, reading the live component via reflection.
fn resolve_path(
    world: &World,
    registry: &TypeRegistry,
    names: &HashMap<String, Entity>,
    host: Entity,
    path: &str,
) -> Option<String> {
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return None;
    }

    // Bare single segment.
    if segments.len() == 1 {
        // `{{ Name }}` (or `{{ name }}`) → the host entity's Bevy `Name`.
        if segments[0].eq_ignore_ascii_case("name") {
            if let Some(n) = read_name(world, host) {
                return Some(n);
            }
        }
        // Otherwise a script variable on the host.
        return resolve_script_var(world, host, segments[0]);
    }

    // Decide whether segment 0 is a component type (→ host entity) or an
    // entity name (→ that entity, with segment 1 as the member).
    let first_is_component = registry
        .get_with_short_type_path(segments[0])
        .and_then(|r| r.data::<ReflectComponent>())
        .is_some();

    let (entity, member, field_segments): (Entity, &str, &[&str]) = if first_is_component {
        (host, segments[0], &segments[1..])
    } else {
        (*names.get(segments[0])?, segments[1], &segments[2..])
    };

    // `{{ SomeEntity.Name }}` — read the named entity's Bevy `Name` directly
    // (the `Name` component reflects to an ugly debug string otherwise).
    if member.eq_ignore_ascii_case("name") && field_segments.is_empty() {
        if let Some(n) = read_name(world, entity) {
            return Some(n);
        }
    }

    // `member` is either a component type (→ reflect its field) or, failing
    // that, a script variable on the entity. Components win.
    if let Some(reflect_component) = registry
        .get_with_short_type_path(member)
        .and_then(|r| r.data::<ReflectComponent>())
    {
        // For a bare component path (`{{ Sun.azimuth }}`) resolve against
        // `entity`, walking UP the `ChildOf` chain if it doesn't have the
        // component — so a UI subtree under a game entity reads its ancestor's
        // component. Named-entity paths don't walk (the author named it).
        let mut current = entity;
        let reflected = loop {
            if let Ok(entity_ref) = world.get_entity(current) {
                if let Some(r) = reflect_component.reflect(entity_ref) {
                    break Some(r);
                }
            }
            if !first_is_component {
                break None;
            }
            match world.get::<ChildOf>(current) {
                Some(parent) => current = parent.parent(),
                None => break None,
            }
        };
        let reflected = reflected?;
        let value: &dyn PartialReflect = if field_segments.is_empty() {
            reflected.as_partial_reflect()
        } else {
            reflected
                .reflect_path(format!(".{}", field_segments.join(".")).as_str())
                .ok()?
        };
        return Some(format_reflect(value));
    }

    // Not a component — try `member` as a script variable on the entity.
    resolve_script_var(world, entity, member)
}

/// Read an entity's Bevy `Name` as a plain string.
fn read_name(world: &World, entity: Entity) -> Option<String> {
    world
        .get_entity(entity)
        .ok()?
        .get::<Name>()
        .map(|n| n.as_str().to_string())
}

/// Read a live script variable off an entity's `ScriptComponent`. Scans every
/// attached script's variables (read back from the Lua VM each frame), so a
/// `props()`-declared value like `_time` shows its current runtime value.
fn resolve_script_var(world: &World, entity: Entity, name: &str) -> Option<String> {
    let sc = world.get::<renzora_scripting::ScriptComponent>(entity)?;
    for entry in &sc.scripts {
        if let Some(value) = entry.variables.get(name) {
            return Some(format_script_value(value));
        }
    }
    None
}

/// Display formatting for a script variable value.
fn format_script_value(value: &renzora_scripting::ScriptValue) -> String {
    use renzora_scripting::ScriptValue as V;
    match value {
        V::Float(f) => trim_float(*f as f64),
        V::Int(i) => i.to_string(),
        V::Bool(b) => b.to_string(),
        V::String(s) => s.clone(),
        V::Entity(e) => e.clone(),
        V::Vec2(v) => format!("{}, {}", trim_float(v.x as f64), trim_float(v.y as f64)),
        V::Vec3(v) => format!(
            "{}, {}, {}",
            trim_float(v.x as f64),
            trim_float(v.y as f64),
            trim_float(v.z as f64)
        ),
        V::Color(c) => format!(
            "{}, {}, {}, {}",
            trim_float(c.x as f64),
            trim_float(c.y as f64),
            trim_float(c.z as f64),
            trim_float(c.w as f64)
        ),
    }
}

/// Format a reflected scalar for display. Floats are trimmed of trailing
/// zeros; everything else falls back to its `Debug`.
fn format_reflect(value: &dyn PartialReflect) -> String {
    if let Some(v) = value.try_downcast_ref::<f32>() {
        return trim_float(*v as f64);
    }
    if let Some(v) = value.try_downcast_ref::<f64>() {
        return trim_float(*v);
    }
    if let Some(v) = value.try_downcast_ref::<i32>() {
        return v.to_string();
    }
    if let Some(v) = value.try_downcast_ref::<i64>() {
        return v.to_string();
    }
    if let Some(v) = value.try_downcast_ref::<u32>() {
        return v.to_string();
    }
    if let Some(v) = value.try_downcast_ref::<u64>() {
        return v.to_string();
    }
    if let Some(v) = value.try_downcast_ref::<usize>() {
        return v.to_string();
    }
    if let Some(v) = value.try_downcast_ref::<bool>() {
        return v.to_string();
    }
    if let Some(v) = value.try_downcast_ref::<String>() {
        return v.clone();
    }
    if let Some(v) = value.try_downcast_ref::<&'static str>() {
        return v.to_string();
    }
    // Fallback: best-effort debug of the dynamic value.
    format!("{value:?}")
}

/// `12.0` → `"12"`, `12.34` → `"12.34"`. Two decimals max, no trailing zeros.
fn trim_float(n: f64) -> String {
    if (n.fract()).abs() < f64::EPSILON {
        format!("{}", n as i64)
    } else {
        let s = format!("{n:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

// ── Conditional visibility — `show="{{ cond }}"` ────────────────────────────

/// Attached to an entity with a `show="..."` attribute. Toggles the node's
/// `Display` between its authored value and `Display::None` based on whether
/// the (possibly `{{ }}`-bound) condition is truthy.
#[derive(Component)]
pub struct ShowBinding {
    /// Raw attribute value, e.g. `"{{ Player.Stats.is_admin }}"` or `"true"`.
    expr: String,
    /// Host entity for bare component paths inside `{{ }}`.
    source: Entity,
    /// The node's `Display` when shown (its authored value), restored on true.
    display_when_shown: Display,
    /// Last applied state — skip the write when unchanged.
    last: Option<bool>,
}

impl ShowBinding {
    pub fn new(expr: String, source: Entity, display_when_shown: Display) -> Self {
        Self {
            expr,
            source,
            display_when_shown,
            last: None,
        }
    }
}

/// A rendered condition string is truthy unless it's empty, `false`, or a
/// number equal to zero. Covers bound bools (`true`/`false`), numbers
/// (`0` → false), and plain strings (non-empty → true).
fn truthy(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("false") {
        return false;
    }
    if let Ok(n) = t.parse::<f64>() {
        return n != 0.0;
    }
    true
}

/// A token in a `show=` condition expression.
#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// A bare word fragment — path segment, number, `true`/`false`. Consecutive
    /// words rejoin with spaces so entity names like `World Environment` survive.
    Word(String),
    /// A `"quoted"` string literal (quotes stripped).
    Str(String),
    /// A comparison operator: `<` `>` `<=` `>=` `==` `!=`.
    Op(String),
    And,
    Or,
    Not,
    LParen,
    RParen,
}

/// Tokenize a condition expression. Whitespace separates words but is NOT a
/// token; `and`/`or`/`not` (case-insensitive) become keyword tokens.
fn tokenize_condition(s: &str) -> Vec<Tok> {
    let bytes = s.as_bytes();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            b'(' => {
                toks.push(Tok::LParen);
                i += 1;
            }
            b')' => {
                toks.push(Tok::RParen);
                i += 1;
            }
            b'"' => {
                let start = i + 1;
                let mut j = start;
                while j < bytes.len() && bytes[j] != b'"' {
                    j += 1;
                }
                toks.push(Tok::Str(s[start..j].to_string()));
                i = if j < bytes.len() { j + 1 } else { j };
            }
            b'<' | b'>' | b'=' | b'!' => {
                let two = if i + 1 < bytes.len() { &s[i..i + 2] } else { "" };
                if matches!(two, "<=" | ">=" | "==" | "!=") {
                    toks.push(Tok::Op(two.to_string()));
                    i += 2;
                } else if c == b'!' {
                    toks.push(Tok::Not); // `!x` == `not x`
                    i += 1;
                } else if c == b'=' {
                    toks.push(Tok::Op("==".to_string())); // be forgiving: `=` → `==`
                    i += 1;
                } else {
                    toks.push(Tok::Op((c as char).to_string()));
                    i += 1;
                }
            }
            _ => {
                let start = i;
                while i < bytes.len()
                    && !matches!(
                        bytes[i],
                        b' ' | b'\t' | b'\n' | b'\r' | b'(' | b')' | b'"' | b'<' | b'>' | b'=' | b'!'
                    )
                {
                    i += 1;
                }
                let w = &s[start..i];
                match w.to_ascii_lowercase().as_str() {
                    "and" => toks.push(Tok::And),
                    "or" => toks.push(Tok::Or),
                    "not" => toks.push(Tok::Not),
                    _ => toks.push(Tok::Word(w.to_string())),
                }
            }
        }
    }
    toks
}

/// Recursive-descent evaluator for a tokenized condition. Precedence:
/// `or` < `and` < `not` < comparison. Supports parentheses.
struct CondEval<'a> {
    toks: &'a [Tok],
    pos: usize,
    world: &'a World,
    registry: &'a TypeRegistry,
    names: &'a HashMap<String, Entity>,
    host: Entity,
}

impl<'a> CondEval<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn eval(&mut self) -> bool {
        self.or_expr()
    }
    fn or_expr(&mut self) -> bool {
        let mut v = self.and_expr();
        while matches!(self.peek(), Some(Tok::Or)) {
            self.pos += 1;
            let r = self.and_expr();
            v = v || r;
        }
        v
    }
    fn and_expr(&mut self) -> bool {
        let mut v = self.unary();
        while matches!(self.peek(), Some(Tok::And)) {
            self.pos += 1;
            let r = self.unary();
            v = v && r;
        }
        v
    }
    fn unary(&mut self) -> bool {
        if matches!(self.peek(), Some(Tok::Not)) {
            self.pos += 1;
            return !self.unary();
        }
        if matches!(self.peek(), Some(Tok::LParen)) {
            self.pos += 1;
            let v = self.or_expr();
            if matches!(self.peek(), Some(Tok::RParen)) {
                self.pos += 1;
            }
            return v;
        }
        self.comparison()
    }
    fn comparison(&mut self) -> bool {
        let lhs = self.operand();
        if let Some(Tok::Op(op)) = self.peek() {
            let op = op.clone();
            self.pos += 1;
            let rhs = self.operand();
            return compare(&lhs, &rhs, &op);
        }
        truthy(&lhs)
    }
    /// Consume a run of `Word`s (rejoined with spaces) or a single `Str`, and
    /// resolve to a value string. Stops at operators / keywords / parens.
    fn operand(&mut self) -> String {
        if let Some(Tok::Str(s)) = self.peek() {
            let s = s.clone();
            self.pos += 1;
            return s;
        }
        let mut parts: Vec<String> = Vec::new();
        while let Some(Tok::Word(w)) = self.peek() {
            parts.push(w.clone());
            self.pos += 1;
        }
        let joined = parts.join(" ");
        resolve_operand(self.world, self.registry, self.names, self.host, &joined)
    }
}

/// Evaluate a `show=` condition to a bool. Supports `and`/`or`/`not`,
/// parentheses, comparisons (`< > <= >= == !=`), and bare truthy operands.
/// Operands are binding paths (`Player.Health.current`, `World Environment.Sun.x`),
/// numbers, `true`/`false`, or `"quoted"` strings. A single `{{ }}` wrapper is
/// stripped first so operators aren't mistaken for markup.
fn eval_condition(
    world: &World,
    registry: &TypeRegistry,
    names: &HashMap<String, Entity>,
    host: Entity,
    raw: &str,
) -> bool {
    let inner = strip_binding_wrapper(raw);
    let toks = tokenize_condition(inner);
    if toks.is_empty() {
        return false;
    }
    let mut ev = CondEval {
        toks: &toks,
        pos: 0,
        world,
        registry,
        names,
        host,
    };
    ev.eval()
}

/// Strip a single `{{ ... }}` wrapper, returning the inner expression. If
/// there's no wrapper (a literal like `true`), returns the input unchanged.
fn strip_binding_wrapper(raw: &str) -> &str {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix("{{") {
        if let Some(inner) = rest.strip_suffix("}}") {
            return inner.trim();
        }
    }
    t
}

/// Resolve one operand to a display string: a `"quoted"` literal (quotes
/// stripped), a bare number / `true` / `false` literal (returned as-is), or a
/// component/entity binding path resolved against the world.
fn resolve_operand(
    world: &World,
    registry: &TypeRegistry,
    names: &HashMap<String, Entity>,
    host: Entity,
    operand: &str,
) -> String {
    let o = operand.trim();
    if let Some(inner) = o.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return inner.to_string();
    }
    if o.parse::<f64>().is_ok() || o.eq_ignore_ascii_case("true") || o.eq_ignore_ascii_case("false")
    {
        return o.to_string();
    }
    // Otherwise treat as a binding path; fall back to the literal if unresolved.
    resolve_path(world, registry, names, host, o).unwrap_or_else(|| o.to_string())
}

/// Compare two resolved operand strings. Numeric when both parse as numbers;
/// otherwise string equality for `==`/`!=` (ordering ops require numbers).
fn compare(lhs: &str, rhs: &str, op: &str) -> bool {
    match (lhs.trim().parse::<f64>(), rhs.trim().parse::<f64>()) {
        (Ok(l), Ok(r)) => match op {
            "==" => l == r,
            "!=" => l != r,
            "<" => l < r,
            ">" => l > r,
            "<=" => l <= r,
            ">=" => l >= r,
            _ => false,
        },
        _ => match op {
            "==" => lhs.eq_ignore_ascii_case(rhs),
            "!=" => !lhs.eq_ignore_ascii_case(rhs),
            // Ordering on non-numeric operands isn't meaningful — treat false.
            _ => false,
        },
    }
}

/// Evaluate every `show` condition each frame and toggle `Node.display`.
pub fn update_show_bindings(world: &mut World) {
    let mut binding_q = world.query::<(Entity, &ShowBinding)>();
    let bindings: Vec<(Entity, String, Entity)> = binding_q
        .iter(world)
        .map(|(e, b)| (e, b.expr.clone(), b.source))
        .collect();
    if bindings.is_empty() {
        return;
    }

    let type_registry = world.resource::<AppTypeRegistry>().clone();
    let mut updates: Vec<(Entity, bool)> = Vec::new();
    {
        let registry = type_registry.read();
        let names = &world.resource::<MarkupNameIndex>().map;
        for (ent, expr, source) in &bindings {
            updates.push((*ent, eval_condition(world, &registry, names, *source, expr)));
        }
    }

    for (ent, shown) in updates {
        let (changed, display_shown) = match world.get_mut::<ShowBinding>(ent) {
            Some(mut b) if b.last != Some(shown) => {
                b.last = Some(shown);
                (true, b.display_when_shown)
            }
            _ => (false, Display::Flex),
        };
        if changed {
            if let Some(mut node) = world.get_mut::<Node>(ent) {
                node.display = if shown { display_shown } else { Display::None };
            }
        }
    }
}

/// Read a single binding path to a display string, against `host`. Public so
/// widgets (toggle, etc.) can read the current value of a bound target. Reads
/// the cached [`MarkupNameIndex`] for cross-entity name lookups.
pub fn read_path(world: &World, host: Entity, path: &str) -> Option<String> {
    let registry = world.resource::<AppTypeRegistry>().clone();
    let reg = registry.read();
    let names = &world.resource::<MarkupNameIndex>().map;
    resolve_path(world, &reg, names, host, path)
}

/// Cached `Name -> entity` map for cross-entity binding paths
/// (`{{ Environment.Sun.x }}`). Kept current name by name as they come and go
/// (see [`update_name_index`]); the binding systems read it instead of
/// rebuilding the whole-world map every frame.
///
/// When several entities share a name, the one named last answers to it, and
/// when that one goes the one named before it does again.
#[derive(Resource, Default)]
pub struct MarkupNameIndex {
    pub map: HashMap<String, Entity>,
    /// The name each entity is filed under, to find it by when it is renamed
    /// or gone.
    filed: EntityHashMap<String>,
    /// Entities sharing a name with a later one, in the order they were
    /// named. Only names in use more than once are here.
    shadowed: HashMap<String, Vec<Entity>>,
}

impl MarkupNameIndex {
    fn file(&mut self, entity: Entity, name: &str) {
        if self.filed.get(&entity).is_some_and(|old| old == name) {
            return;
        }
        self.forget(entity);
        self.filed.insert(entity, name.to_string());
        if let Some(before) = self.map.insert(name.to_string(), entity) {
            self.shadowed.entry(name.to_string()).or_default().push(before);
        }
    }

    fn forget(&mut self, entity: Entity) {
        let Some(name) = self.filed.remove(&entity) else {
            return;
        };
        let current = self.map.get(&name) == Some(&entity);
        let Some(others) = self.shadowed.get_mut(&name) else {
            if current {
                self.map.remove(&name);
            }
            return;
        };
        if current {
            if let Some(before) = others.pop() {
                self.map.insert(name.clone(), before);
            }
        } else {
            others.retain(|&e| e != entity);
        }
        if others.is_empty() {
            self.shadowed.remove(&name);
        }
    }
}

/// Keep [`MarkupNameIndex`] current. Only the names that changed are touched:
/// this used to rebuild the whole map on a frame where any did, and a game
/// spawns and despawns something with a name (a tracer, a puff of smoke) on
/// most frames, so four thousand names were copied out again and again, 0.6 ms
/// a frame and up to 4 ms at worst.
fn update_name_index(
    mut index: ResMut<MarkupNameIndex>,
    changed: Query<(Entity, &Name), Changed<Name>>,
    mut removed: RemovedComponents<Name>,
    named: Query<(), With<Name>>,
) {
    for entity in removed.read() {
        // Taken off and put back since: it is among the changed.
        if !named.contains(entity) {
            index.forget(entity);
        }
    }
    for (entity, name) in &changed {
        index.file(entity, name.as_str());
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<MarkupNameIndex>();
    // `update_name_index` first so the binding systems read a current map.
    app.add_systems(
        Update,
        (
            update_name_index,
            // Both are exclusive, so each is a sync point for the schedule even
            // on the frame its own first check finds no binding; that check is
            // the condition instead.
            update_text_bindings.run_if(any_with_component::<TextBinding>),
            update_show_bindings.run_if(any_with_component::<ShowBinding>),
        )
            .chain(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `{{ entity.Component.field }}` reads a named entity's component, and a
    /// text binding renders it.
    #[test]
    fn a_named_entitys_component_field_renders() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.register_type::<Transform>();
        plugin(&mut app);
        app.world_mut()
            .spawn((Name::new("world_environment"), Transform::from_xyz(1.5, 2.0, 3.0)));
        let host = app.world_mut().spawn_empty().id();
        let text = app
            .world_mut()
            .spawn((
                Text::new("x"),
                TextBinding::new("{{ world_environment.Transform.translation.x }}".into(), host),
            ))
            .id();
        app.update();
        assert_eq!(read_path(app.world(), host, "world_environment.Transform.translation.x").as_deref(), Some("1.5"));
        assert_eq!(app.world().get::<Text>(text).map(|t| t.0.as_str()), Some("1.5"));
    }

    /// Spawned, renamed, unnamed, renamed back within a frame, sharing a name
    /// and despawned: the index always holds the names in the world, each
    /// pointing at an entity that has it.
    #[test]
    fn the_name_index_follows_the_world() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        plugin(&mut app);
        let mut alive: Vec<Entity> = Vec::new();
        let mut seed = 7u32;
        let mut random = move |below: usize| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize % below
        };
        for frame in 0..400 {
            for _ in 0..random(6) {
                let name = Name::new(format!("n{}", random(12)));
                if alive.len() < 4 || random(3) == 0 {
                    alive.push(app.world_mut().spawn(name).id());
                    continue;
                }
                let at = random(alive.len());
                match random(4) {
                    0 => {
                        app.world_mut().despawn(alive.swap_remove(at));
                    }
                    1 => {
                        app.world_mut().entity_mut(alive[at]).remove::<Name>();
                    }
                    2 => {
                        app.world_mut().entity_mut(alive[at]).remove::<Name>().insert(name);
                    }
                    _ => {
                        app.world_mut().entity_mut(alive[at]).insert(name);
                    }
                }
            }
            app.update();
            let world = app.world();
            let index = world.resource::<MarkupNameIndex>();
            let named: Vec<(Entity, &Name)> =
                alive.iter().filter_map(|&e| Some((e, world.get::<Name>(e)?))).collect();
            for (name, &entity) in &index.map {
                assert!(named.iter().any(|(e, n)| *e == entity && n.as_str() == name), "frame {frame}: {name}");
            }
            for (_, name) in &named {
                assert!(index.map.contains_key(name.as_str()), "frame {frame}: {name} is missing");
            }
            // Nothing is kept for an entity that lost its name.
            assert_eq!(index.filed.len(), named.len(), "frame {frame}");
            let shadowed: usize = index.shadowed.values().map(Vec::len).sum();
            assert_eq!(shadowed + index.map.len(), named.len(), "frame {frame}");
        }
    }

    #[test]
    fn translation_tokens_are_recognised() {
        assert_eq!(translation_key(r#"t("menu.play")"#), Some("menu.play"));
        assert_eq!(translation_key("t('menu.play')"), Some("menu.play"));
        assert_eq!(translation_key(r#"t ( "menu.play" )"#), Some("menu.play"));
        // A script variable, a component path, and malformed calls are not.
        assert_eq!(translation_key("t"), None);
        assert_eq!(translation_key("title"), None);
        assert_eq!(translation_key("Sun.azimuth"), None);
        assert_eq!(translation_key("t(menu.play)"), None);
        assert_eq!(translation_key(r#"t("")"#), None);
    }

    #[test]
    fn a_translation_token_renders_the_active_string() {
        // A key no other test uses: the table is process-global.
        renzora_lang_api::register_translations("en", [("test.markup.t_token", "Play")]);
        let mut world = World::new();
        let host = world.spawn_empty().id();
        let registry = TypeRegistry::default();
        let names = HashMap::default();
        let out = render_template(&world, &registry, &names, host, r#"[{{ t("test.markup.t_token") }}]"#);
        assert_eq!(out, "[Play]");
    }
}
