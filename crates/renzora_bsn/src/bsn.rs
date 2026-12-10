//! The interim BSN text format + the [`SceneSerializer`] seam.
//!
//! ## Format (interim, Renzora-owned)
//!
//! A scene is a flat list of `entity` blocks (hierarchy is carried by the
//! reflected `ChildOf` component and remapped on load, exactly as the old RON
//! `DynamicScene` did — there is no explicit `[children]` nesting):
//!
//! ```text
//! // renzora interim bsn v1
//! entity 4294967295 {
//!     bevy_transform::components::transform::Transform: (translation:(x:0,y:1,z:0),rotation:(0,0,0,1),scale:(x:1,y:1,z:1)),
//!     bevy_ecs::name::Name: ("Player"),
//! }
//! resource my::Res: (field:1),
//! ```
//!
//! The id after `entity` is `Entity::to_bits()`, which is **not** a plain
//! index — an `EntityIndex` is a `NonMaxU32` stored as `!index`, so index 0
//! serializes as `4294967295` and index 1 as `4294967294`, with the generation
//! in the high 32 bits. Hand-writing a scene means writing those, not `0` and
//! `1`; ids that don't decode are rejected with `invalid entity id bits` rather
//! than silently loading the wrong entity.
//!
//! Each component/resource is `<fully::qualified::TypePath>: <RON value>,` where
//! the RON value is produced by `bevy_reflect`'s [`TypedReflectSerializer`] and
//! read back by [`TypedReflectDeserializer`] — i.e. we own the *container*
//! grammar but defer the *value* encoding to bevy's reflection serde (the
//! reliable, type-complete part). When a first-party runtime BSN loader lands
//! (bevy#23576), only the [`SceneSerializer`] impl swaps; callers are unchanged.

use crate::{DynamicEntity, DynamicScene, RawComponent, RawField, RawSchema};
use bevy::reflect::serde::{TypedReflectDeserializer, TypedReflectSerializer};
use bevy::reflect::{PartialReflect, TypeRegistration, TypeRegistry};
use bevy::ecs::entity::Entity;
use serde::de::DeserializeSeed;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{OnceLock, RwLock};

const HEADER: &str = "// renzora interim bsn v1";

/// Errors raised while (de)serializing a scene in the interim BSN format.
#[derive(thiserror::Error, Debug)]
pub enum BsnError {
    /// A component/resource value failed to serialize through reflection.
    #[error("failed to serialize `{type_path}`: {source}")]
    Serialize {
        /// The offending type path.
        type_path: String,
        /// The underlying RON error.
        source: ron::Error,
    },
    /// A component/resource value failed to deserialize through reflection.
    #[error("failed to deserialize `{type_path}`: {message}")]
    Deserialize {
        /// The offending type path.
        type_path: String,
        /// A human-readable reason.
        message: String,
    },
    /// A type path referenced in the file is not in the registry.
    #[error("unregistered type `{type_path}` at byte {offset}")]
    UnregisteredType {
        /// The type path that wasn't found.
        type_path: String,
        /// Byte offset into the source for diagnostics.
        offset: usize,
    },
    /// The text was not valid in the interim BSN grammar.
    #[error("parse error at byte {offset}: {message}")]
    Parse {
        /// Byte offset into the source.
        offset: usize,
        /// What was expected / went wrong.
        message: String,
    },
}

/// The format seam. Swappable for a first-party BSN (de)serializer later.
pub trait SceneSerializer {
    /// Serialize a [`DynamicScene`] to text.
    fn serialize(&self, scene: &DynamicScene, registry: &TypeRegistry) -> Result<String, BsnError>;
    /// Parse text back into a [`DynamicScene`], failing on the first unregistered
    /// or un-deserializable component.
    fn deserialize(&self, text: &str, registry: &TypeRegistry) -> Result<DynamicScene, BsnError>;
    /// Like [`deserialize`](Self::deserialize), but **skips** components whose
    /// type is unregistered or that fail to reflect-deserialize, returning the
    /// sorted list of skipped type paths alongside the scene. Used by the editor
    /// load path so a scene authored with a now-absent plugin still opens.
    fn deserialize_lossy(
        &self,
        text: &str,
        registry: &TypeRegistry,
    ) -> Result<(DynamicScene, Vec<String>), BsnError>;
}

/// The interim Renzora BSN (de)serializer (see the module docs).
#[derive(Default, Clone, Copy)]
pub struct BsnSerializer;

impl SceneSerializer for BsnSerializer {
    fn serialize(&self, scene: &DynamicScene, registry: &TypeRegistry) -> Result<String, BsnError> {
        let mut out = String::new();
        let _ = writeln!(out, "{HEADER}");

        // Schemas first so a reader meets a type's layout before its bytes, and
        // once per file rather than once per instance.
        for schema in &scene.raw_schemas {
            out.push('\n');
            let _ = writeln!(out, "raw_schema {} size {} {{", schema.type_path, schema.size);
            for f in &schema.fields {
                let _ = writeln!(out, "    {} {} {},", f.name, f.kind, f.offset);
            }
            let _ = writeln!(out, "}}");
        }

        for entity in &scene.entities {
            // A blank line + the entity's `Name` (if any) as a comment make the
            // opaque numeric id navigable. Both are trivia the parser skips.
            out.push('\n');
            if let Some(name) = entity_name(entity, registry) {
                let _ = writeln!(out, "// {name}");
            }
            let _ = writeln!(out, "entity {} {{", entity.entity.to_bits());
            for component in &entity.components {
                write_value(&mut out, "    ", component.as_ref(), registry)?;
            }
            for raw in &entity.raw {
                let _ = writeln!(out, "    raw {} {},", raw.type_path, hex(&raw.bytes));
            }
            let _ = writeln!(out, "}}");
        }

        for resource in &scene.resources {
            out.push('\n');
            out.push_str("resource ");
            write_value(&mut out, "", resource.as_ref(), registry)?;
        }

        for raw in &scene.raw_resources {
            out.push('\n');
            let _ = writeln!(out, "raw_resource {} {},", raw.type_path, hex(&raw.bytes));
        }

        Ok(out)
    }

    fn deserialize(&self, text: &str, registry: &TypeRegistry) -> Result<DynamicScene, BsnError> {
        let mut skipped = None;
        parse(text, registry, &mut skipped)
    }

    fn deserialize_lossy(
        &self,
        text: &str,
        registry: &TypeRegistry,
    ) -> Result<(DynamicScene, Vec<String>), BsnError> {
        let mut skipped = Some(Vec::new());
        let scene = parse(text, registry, &mut skipped)?;
        let mut skipped = skipped.unwrap();
        skipped.sort();
        skipped.dedup();
        Ok((scene, skipped))
    }
}

/// Shared parse core. When `skipped` is `Some`, components that are unregistered
/// or fail to reflect-deserialize are dropped (their type paths pushed into the
/// list) instead of aborting; when `None`, the first such failure is an error.
fn parse(
    text: &str,
    registry: &TypeRegistry,
    skipped: &mut Option<Vec<String>>,
) -> Result<DynamicScene, BsnError> {
    let mut parser = Parser::new(text);
    let mut scene = DynamicScene::default();

    loop {
        parser.skip_trivia();
        if parser.at_end() {
            break;
        }
        if parser.eat_keyword("entity") {
            let bits = parser.parse_u64()?;
            // Don't panic on a corrupt id (`from_bits` would) — surface a parse error.
            let entity = Entity::try_from_bits(bits)
                .ok_or_else(|| parser.err("invalid entity id bits"))?;
            parser.expect('{')?;
            let mut components = Vec::new();
            let mut raw = Vec::new();
            loop {
                parser.skip_trivia();
                if parser.eat('}') {
                    break;
                }
                if parser.at_end() {
                    return Err(parser.err("unterminated `entity` block (missing `}`)"));
                }
                // Checked before `parse_component`, which would otherwise read
                // `raw` as the start of a type path and then fail looking for a
                // `:`.
                if parser.eat_keyword("raw") {
                    raw.push(parser.parse_raw()?);
                    continue;
                }
                if let Some(component) = parser.parse_component(registry, skipped)? {
                    components.push(component);
                }
            }
            scene.entities.push(DynamicEntity {
                entity,
                components,
                raw,
            });
        } else if parser.eat_keyword("raw_schema") {
            scene.raw_schemas.push(parser.parse_raw_schema()?);
        } else if parser.eat_keyword("raw_resource") {
            scene.raw_resources.push(parser.parse_raw()?);
        } else if parser.eat_keyword("resource") {
            if let Some(resource) = parser.parse_component(registry, skipped)? {
                scene.resources.push(resource);
            }
        } else {
            return Err(parser.err("expected `entity`, `resource`, `raw_schema` or `raw_resource`"));
        }
    }

    Ok(scene)
}

/// Lowercase hex, no separators.
///
/// Hex rather than base64 so a scene file stays diffable and greppable — a
/// changed `f32` shows as a changed run of eight characters at a predictable
/// offset, which matters because these blobs are otherwise opaque.
fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Best-effort `Name` of an entity, for the serialization comment above its
/// block. Returns `None` if the entity has no `Name` (or it won't serialize).
fn entity_name(entity: &DynamicEntity, registry: &TypeRegistry) -> Option<String> {
    let component = entity
        .components
        .iter()
        .find(|c| c.reflect_type_path() == "bevy_ecs::name::Name")?;
    let serializer = TypedReflectSerializer::new(component.as_ref(), registry);
    let s = ron::ser::to_string(&serializer).ok()?;
    // `Name` serializes as a bare RON string (`"Cube"`); strip the quotes and
    // flatten any newline so the `//` comment stays single-line.
    let name = s.trim().trim_matches('"').replace('\n', " ");
    (!name.is_empty()).then_some(name)
}

/// Emit one `type_path: <ron value>,` line at the given indent.
fn write_value(
    out: &mut String,
    indent: &str,
    value: &dyn PartialReflect,
    registry: &TypeRegistry,
) -> Result<(), BsnError> {
    let type_path = value.reflect_type_path().to_string();
    let serializer = TypedReflectSerializer::new(value, registry);
    let ron_value = ron::ser::to_string(&serializer).map_err(|source| BsnError::Serialize {
        type_path: type_path.clone(),
        source,
    })?;
    let _ = writeln!(out, "{indent}{type_path}: {ron_value},");
    Ok(())
}

/// Process-global migration aliases: `old type-path/name` → `current short name
/// or full path`. Consulted by [`resolve_registration`] when a serialized
/// type-path no longer resolves. See [`register_component_alias`].
fn component_aliases() -> &'static RwLock<HashMap<String, String>> {
    static ALIASES: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();
    ALIASES.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Register a migration alias so scenes that recorded an **old** component
/// type-path or name still load after a *rename*. `old` is the string as it
/// appears in existing scene files (full path or short name); `current` is the
/// present short name (or full path).
///
/// Module/crate **moves** need no alias — they're absorbed automatically by the
/// short-name fallback in [`resolve_registration`]. Use this only for genuine
/// renames (the one case short-name matching can't bridge). Idempotent.
pub fn register_component_alias(old: impl Into<String>, current: impl Into<String>) {
    if let Ok(mut map) = component_aliases().write() {
        map.insert(old.into(), current.into());
    }
}

/// The trailing `Ident` of a fully-qualified type-path (what bevy registers as
/// the *short* type path). Returns `None` for generic / tuple / array paths
/// (those contain `<`, `(`, `[`), whose short form bevy computes structurally —
/// we don't reconstruct it, the exact-path lookup already covers them.
fn short_name_of(type_path: &str) -> Option<&str> {
    if type_path.contains(['<', '(', '[', ' ', '&', ';']) {
        return None;
    }
    type_path.rsplit("::").next().filter(|s| !s.is_empty())
}

/// Crates that were renamed, as `(old, current)`. The UI framework was
/// `renzora_ember` until 2026-12-10.
const RENAMED_CRATES: &[(&str, &str)] =
    &[("renzora_ember_editor", "renzora_ui_editor"), ("renzora_ember", "renzora_ui")];

/// `type_path` under its crate's current name, if that crate was renamed.
fn renamed_crate_path(type_path: &str) -> Option<String> {
    let (krate, rest) = type_path.split_once("::")?;
    let (_, current) = RENAMED_CRATES.iter().find(|(old, _)| *old == krate)?;
    Some(format!("{current}::{rest}"))
}

/// Resolve a serialized component type-path to a live registration, tolerant of
/// the type having **moved modules/crates** or been **renamed** since the scene
/// was saved. Three tiers, most-precise first:
///
/// 1. **Exact path** — the common case; nothing moved.
/// 2. **Short-name fallback** — match by trailing `Ident` via
///    [`TypeRegistry::get_with_short_type_path`], which bevy keeps *unambiguous*
///    (colliding short names are dropped, so this never resolves to the wrong
///    type). This makes module/crate reorganizations non-breaking for free.
/// 3. **Alias map** — an explicit `old → current` entry for genuine renames.
///
/// Before the short name is tried, a path under a crate that was renamed
/// ([`RENAMED_CRATES`]) is looked up under the crate's new name. Scenes hold
/// thousands of these (every UI box saved its `UiInteraction`), and the short
/// name only finds them while no other crate registers a type of the same
/// name, which nothing guarantees.
///
/// Returns `None` only when every tier misses (truly unknown / unregistered),
/// in which case the component is skipped exactly as before.
fn resolve_registration<'r>(
    type_path: &str,
    registry: &'r TypeRegistry,
) -> Option<&'r TypeRegistration> {
    if let Some(reg) = registry.get_with_type_path(type_path) {
        return Some(reg);
    }
    if let Some(reg) = renamed_crate_path(type_path).and_then(|p| registry.get_with_type_path(&p)) {
        return Some(reg);
    }
    // Short-name fallback (handles moves). Skipped for ambiguous short names
    // because bevy returns `None` for them — we never guess.
    if let Some(short) = short_name_of(type_path)
        && let Some(reg) = registry.get_with_short_type_path(short)
    {
        return Some(reg);
    }
    // Alias map (handles renames). Keyed by the full path or its short name.
    if let Ok(map) = component_aliases().read() {
        let target = map
            .get(type_path)
            .or_else(|| short_name_of(type_path).and_then(|s| map.get(s)));
        if let Some(target) = target
            && let Some(reg) = registry
                .get_with_type_path(target)
                .or_else(|| registry.get_with_short_type_path(target))
        {
            return Some(reg);
        }
    }
    None
}

/// Look up `type_path` in the registry and reflect-deserialize `value_str`
/// (a RON value) into a boxed component. Resolution is refactor-tolerant — see
/// [`resolve_registration`] (moved/renamed types still load).
fn reflect_component_value(
    type_path: &str,
    value_str: &str,
    registry: &TypeRegistry,
    offset: usize,
) -> Result<Box<dyn PartialReflect>, BsnError> {
    let registration =
        resolve_registration(type_path, registry).ok_or_else(|| BsnError::UnregisteredType {
            type_path: type_path.to_string(),
            offset,
        })?;
    let value_str = rename_legacy_variants(value_str);
    let mut legacy = LegacyEntityBits;
    let seed = TypedReflectDeserializer::with_processor(registration, registry, &mut legacy);
    let mut ron_de =
        ron::Deserializer::from_str(&value_str).map_err(|e| BsnError::Deserialize {
            type_path: type_path.to_string(),
            message: e.to_string(),
        })?;
    seed.deserialize(&mut ron_de).map_err(|e| BsnError::Deserialize {
        type_path: type_path.to_string(),
        message: e.to_string(),
    })
}

/// Enum variants Bevy renamed, as `(field, old, new)`.
///
/// Bevy main renamed `Default` to `Normal` on `AlignItems`, `JustifyItems`,
/// `AlignContent` and `JustifyContent`, with no serde alias. A UI `Node`
/// deserializes itself whole through serde, so reflection never reaches these
/// fields to translate them: an old `align_items:Default` failed the whole
/// `Node`, the loader skipped it, and the next save wrote the entity without
/// its layout. Rewriting the text before it is parsed is the one place that
/// sees the field. Saving writes the new name, so a scene converts on its
/// first save.
const RENAMED_VARIANTS: [(&str, &str, &str); 4] = [
    ("align_items", "Default", "Normal"),
    ("justify_items", "Default", "Normal"),
    ("align_content", "Default", "Normal"),
    ("justify_content", "Default", "Normal"),
];

/// Components Bevy deleted, which old scenes still carry.
///
/// They held nothing a scene needs any more (`FocusPolicy` went with Bevy's
/// focus system, replaced by picking), so they are dropped quietly rather than
/// reported as skipped on every load. Only consulted once the type has failed
/// to resolve, so a game's own type that happens to share a name still loads.
const RETIRED_BY_BEVY: [&str; 3] = [
    "bevy_ui::focus::FocusPolicy",
    "bevy_ui::focus::Interaction",
    "bevy_ui::focus::RelativeCursorPosition",
];

/// Rewrite `field: Old` to `field: New` for every [`RENAMED_VARIANTS`] entry.
///
/// Matches the field name as a whole word followed by a single `:` (not the
/// `::` of a path) and the variant as a whole word, so `self_align_items` and
/// `DefaultSomething` are left alone. Borrows when there is nothing to change,
/// which is every scene saved after the rename.
fn rename_legacy_variants(value: &str) -> std::borrow::Cow<'_, str> {
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out: Option<String> = None;
    for (field, old, new) in RENAMED_VARIANTS {
        let src = out.as_deref().unwrap_or(value);
        let bytes = src.as_bytes();
        let mut edits: Vec<(usize, usize)> = Vec::new();
        let mut from = 0;
        while let Some(at) = src[from..].find(field) {
            let start = from + at;
            from = start + field.len();
            if start > 0 && is_ident(bytes[start - 1]) {
                continue;
            }
            let mut i = from;
            while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
                i += 1;
            }
            if bytes.get(i) != Some(&b':') || bytes.get(i + 1) == Some(&b':') {
                continue;
            }
            i += 1;
            while bytes.get(i).is_some_and(|b| b.is_ascii_whitespace()) {
                i += 1;
            }
            if src[i..].starts_with(old) && !bytes.get(i + old.len()).is_some_and(|&b| is_ident(b)) {
                edits.push((i, i + old.len()));
            }
        }
        if edits.is_empty() {
            continue;
        }
        let mut rewritten = String::with_capacity(src.len());
        let mut last = 0;
        for (a, b) in edits {
            rewritten.push_str(&src[last..a]);
            rewritten.push_str(new);
            last = b;
        }
        rewritten.push_str(&src[last..]);
        out = Some(rewritten);
    }
    match out {
        Some(s) => std::borrow::Cow::Owned(s),
        None => std::borrow::Cow::Borrowed(value),
    }
}

/// Reads an [`Entity`] in either of the forms a scene has stored it in.
///
/// Bevy used to write an entity inside a component value (a `ChildOf`, a
/// joint's bodies) as its raw bits, `21474832900`, and now writes its display
/// form, `"4004v0"`, and reads only that from a text format. Every scene saved
/// before the change would otherwise lose every entity reference on load: each
/// `ChildOf` was skipped, the whole hierarchy came in flat, and a terrain whose
/// chunks were no longer its children built a second set beside them. Saving
/// writes the new form, so a scene converts the first time it is saved.
struct LegacyEntityBits;

impl bevy::reflect::serde::ReflectDeserializerProcessor for LegacyEntityBits {
    fn try_deserialize<'de, D>(
        &mut self,
        registration: &TypeRegistration,
        _registry: &TypeRegistry,
        deserializer: D,
    ) -> Result<Result<Box<dyn PartialReflect>, D>, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct EitherForm;

        impl serde::de::Visitor<'_> for EitherForm {
            type Value = Entity;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an entity as `{index}v{generation}` or as its raw bits")
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Entity, E> {
                v.parse().map_err(E::custom)
            }

            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Entity, E> {
                Entity::try_from_bits(v).ok_or_else(|| E::custom(format!("invalid entity id bits {v}")))
            }

            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Entity, E> {
                u64::try_from(v)
                    .map_err(|_| E::custom(format!("invalid entity id bits {v}")))
                    .and_then(|v| self.visit_u64(v))
            }
        }

        /// The one field of a newtype around an entity.
        struct Newtype;

        impl<'de> serde::de::Visitor<'de> for Newtype {
            type Value = Entity;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a newtype around an entity")
            }

            fn visit_newtype_struct<D: serde::Deserializer<'de>>(self, d: D) -> Result<Entity, D::Error> {
                d.deserialize_any(EitherForm)
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Entity, A::Error> {
                struct Field;
                impl<'de> serde::de::DeserializeSeed<'de> for Field {
                    type Value = Entity;
                    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Entity, D::Error> {
                        d.deserialize_any(EitherForm)
                    }
                }
                seq.next_element_seed(Field)?
                    .ok_or_else(|| serde::de::Error::invalid_length(0, &self))
            }
        }

        if registration.type_id() == std::any::TypeId::of::<Entity>() {
            let entity = deserializer.deserialize_any(EitherForm)?;
            return Ok(Ok(Box::new(entity)));
        }

        // `ChildOf` and its kind reflect with their own serde `Deserialize`, so
        // reflection hands the whole value to serde and never reaches the
        // entity inside. Read the field here instead and give back the value as
        // a dynamic tuple struct, which reflection turns into the real type.
        let bevy::reflect::TypeInfo::TupleStruct(info) = registration.type_info() else {
            return Ok(Err(deserializer));
        };
        let wraps_entity = info.field_len() == 1 && info.field_at(0).is_some_and(|f| f.is::<Entity>());
        if !wraps_entity || registration.data::<bevy::reflect::ReflectDeserialize>().is_none() {
            return Ok(Err(deserializer));
        }
        let name = info.type_path_table().ident().unwrap_or("Entity");
        let entity = deserializer.deserialize_newtype_struct(name, Newtype)?;
        let mut value = bevy::reflect::tuple_struct::DynamicTupleStruct::default();
        value.set_represented_type(Some(registration.type_info()));
        value.insert(entity);
        Ok(Ok(Box::new(value)))
    }
}

/// A tiny hand-rolled cursor over the interim BSN grammar. The only non-trivial
/// part is reading a balanced RON value (delimiters + string escapes) so we can
/// hand the exact value slice to `TypedReflectDeserializer`.
struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn at_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn err(&self, message: impl Into<String>) -> BsnError {
        BsnError::Parse {
            offset: self.pos,
            message: message.into(),
        }
    }

    /// Skip whitespace and `// line comments`.
    fn skip_trivia(&mut self) {
        loop {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.src[self.pos..].starts_with("//") {
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn eat(&mut self, c: char) -> bool {
        if self.bytes.get(self.pos) == Some(&(c as u8)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, c: char) -> Result<(), BsnError> {
        self.skip_trivia();
        if self.eat(c) {
            Ok(())
        } else {
            Err(self.err(format!("expected `{c}`")))
        }
    }

    /// Consume `kw` only if it appears at the cursor as a whole word.
    fn eat_keyword(&mut self, kw: &str) -> bool {
        if self.src[self.pos..].starts_with(kw) {
            let after = self.pos + kw.len();
            let boundary = self
                .bytes
                .get(after)
                .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_');
            if boundary {
                self.pos = after;
                return true;
            }
        }
        false
    }

    fn parse_u64(&mut self) -> Result<u64, BsnError> {
        self.skip_trivia();
        let start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.err("expected an entity id (u64)"));
        }
        self.src[start..self.pos]
            .parse::<u64>()
            .map_err(|e| self.err(format!("invalid entity id: {e}")))
    }

    /// Read a bare token — anything up to whitespace or a delimiter.
    fn parse_token(&mut self) -> Result<String, BsnError> {
        self.skip_trivia();
        let start = self.pos;
        while let Some(b) = self.bytes.get(self.pos) {
            if b.is_ascii_whitespace() || *b == b',' || *b == b'{' || *b == b'}' {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.err("expected a token"));
        }
        Ok(self.src[start..self.pos].to_string())
    }

    fn parse_usize(&mut self) -> Result<usize, BsnError> {
        let tok = self.parse_token()?;
        tok.parse::<usize>()
            .map_err(|e| self.err(format!("expected a number, got `{tok}`: {e}")))
    }

    /// `raw <type_path> <hex>,`
    fn parse_raw(&mut self) -> Result<RawComponent, BsnError> {
        let type_path = self.parse_token()?;
        let hex = self.parse_token()?;
        let bytes = unhex(&hex)
            .ok_or_else(|| self.err(format!("`{type_path}` has a malformed hex payload")))?;
        self.skip_trivia();
        self.eat(',');
        Ok(RawComponent { type_path, bytes })
    }

    /// `raw_schema <type_path> size <n> { <name> <kind> <offset>, … }`
    fn parse_raw_schema(&mut self) -> Result<RawSchema, BsnError> {
        let type_path = self.parse_token()?;
        // `eat_keyword` matches at the cursor and does not skip leading trivia,
        // so the separating space has to go first.
        self.skip_trivia();
        if !self.eat_keyword("size") {
            return Err(self.err("expected `size` after a raw_schema type path"));
        }
        let size = self.parse_usize()?;
        self.expect('{')?;
        let mut fields = Vec::new();
        loop {
            self.skip_trivia();
            if self.eat('}') {
                break;
            }
            if self.at_end() {
                return Err(self.err("unterminated `raw_schema` block (missing `}`)"));
            }
            let name = self.parse_token()?;
            let kind = self.parse_token()?;
            let offset = self.parse_usize()?;
            self.skip_trivia();
            self.eat(',');
            fields.push(RawField { name, kind, offset });
        }
        Ok(RawSchema {
            type_path,
            size,
            fields,
        })
    }

    /// Parse one `type_path: <ron value>,` slot and reflect-deserialize it.
    ///
    /// Always advances the cursor past the whole slot (even on a reflect
    /// failure), so callers can keep parsing. When `skipped` is `Some`, an
    /// unregistered or un-deserializable component is recorded there and `None`
    /// is returned; when `None`, the failure is propagated as an error.
    fn parse_component(
        &mut self,
        registry: &TypeRegistry,
        skipped: &mut Option<Vec<String>>,
    ) -> Result<Option<Box<dyn PartialReflect>>, BsnError> {
        self.skip_trivia();
        let path_start = self.pos;
        // Read up to the single `:` separator. Type paths contain `::`, so a
        // colon that is part of `::` is skipped — only a lone `:` terminates.
        loop {
            match self.bytes.get(self.pos) {
                None => return Err(self.err("expected `:` after type path")),
                Some(b':') => {
                    if self.bytes.get(self.pos + 1) == Some(&b':') {
                        self.pos += 2; // path separator `::`
                    } else {
                        break; // the `type_path: value` separator
                    }
                }
                Some(_) => self.pos += 1,
            }
        }
        let type_path = self.src[path_start..self.pos].trim().to_string();
        self.pos += 1; // consume the separating ':'
        self.skip_trivia();

        let value_start = self.pos;
        self.skip_balanced_value()?;
        let value_str = self.src[value_start..self.pos].trim_end().to_string();

        // Consume the trailing comma (optional on the last item before `}`).
        self.skip_trivia();
        self.eat(',');

        match reflect_component_value(&type_path, &value_str, registry, path_start) {
            Ok(value) => Ok(Some(value)),
            // Deleted from Bevy: nothing to load, and nothing worth a warning.
            Err(BsnError::UnregisteredType { .. }) if RETIRED_BY_BEVY.contains(&type_path.as_str()) => Ok(None),
            Err(e) => match skipped {
                Some(list) => {
                    list.push(type_path);
                    Ok(None)
                }
                None => Err(e),
            },
        }
    }

    /// Advance the cursor past one balanced value, stopping at the top-level
    /// `,` or `}` that terminates it. Tracks `()[]{}` nesting and string
    /// literals (with `\` escapes) so commas inside the value don't fool us.
    fn skip_balanced_value(&mut self) -> Result<(), BsnError> {
        let mut depth: i32 = 0;
        let mut in_string = false;
        let mut escaped = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
                self.pos += 1;
                continue;
            }
            match b {
                b'"' => in_string = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' => depth -= 1,
                b'}' => {
                    if depth == 0 {
                        // End of the enclosing entity block.
                        break;
                    }
                    depth -= 1;
                }
                b',' if depth == 0 => break,
                _ => {}
            }
            self.pos += 1;
        }
        if depth != 0 {
            return Err(self.err("unbalanced delimiters in value"));
        }
        if self.pos == 0 {
            return Err(self.err("empty value"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DynamicSceneBuilder;
    use bevy::ecs::entity::EntityHashMap;
    use bevy::ecs::reflect::AppTypeRegistry;
    use bevy::prelude::*;

    fn registry() -> AppTypeRegistry {
        let atr = AppTypeRegistry::default();
        {
            let mut w = atr.write();
            // Registering these pulls their reflected field types (Vec3/Quat/…)
            // in via the derive's dependency registration.
            w.register::<Transform>();
            w.register::<Name>();
        }
        atr
    }

    #[test]
    fn round_trips_transform_and_name_through_bsn() {
        let atr = registry();

        // Source world: one entity with a Transform + Name.
        let mut src = World::new();
        src.insert_resource(atr.clone());
        let e = src
            .spawn((Transform::from_xyz(1.0, 2.0, 3.0), Name::new("Player")))
            .id();

        let scene = DynamicSceneBuilder::from_world(&src)
            .extract_entity(e)
            .build();
        assert_eq!(scene.entities.len(), 1);

        // Serialize → text, then parse it back.
        let text = {
            let reg = atr.read();
            BsnSerializer.serialize(&scene, &reg).expect("serialize")
        };
        assert!(text.contains("Transform"), "bsn:\n{text}");
        assert!(text.contains("Player"), "bsn:\n{text}");

        let parsed = {
            let reg = atr.read();
            BsnSerializer.deserialize(&text, &reg).expect("deserialize")
        };
        assert_eq!(parsed.entities.len(), 1);

        // Write into a fresh world and verify the values survived the round trip.
        let mut dst = World::new();
        dst.insert_resource(atr.clone());
        let mut map = EntityHashMap::default();
        parsed
            .write_to_world(&mut dst, &mut map)
            .expect("write_to_world");

        let new_entity = *map.values().next().expect("one mapped entity");
        let t = dst.get::<Transform>(new_entity).expect("Transform present");
        assert_eq!(t.translation, Vec3::new(1.0, 2.0, 3.0));
        let name = dst.get::<Name>(new_entity).expect("Name present");
        assert_eq!(name.as_str(), "Player");
    }

    /// A component whose serialized type-path moved modules (here faked by
    /// rewriting `Transform`'s path) must still load via the short-name fallback
    /// — the exact regression that the `core/mod.rs` split caused for scenes
    /// keyed by `renzora_scene_api::MeshInstanceData`.
    #[test]
    fn moved_type_resolves_by_short_name() {
        let atr = registry();
        let mut src = World::new();
        src.insert_resource(atr.clone());
        let e = src.spawn(Transform::from_xyz(4.0, 5.0, 6.0)).id();
        let scene = DynamicSceneBuilder::from_world(&src).extract_entity(e).build();

        let reg = atr.read();
        let text = BsnSerializer.serialize(&scene, &reg).expect("serialize");
        // Simulate the type having moved to a different module: same short name
        // (`Transform`), different (now non-existent) full path.
        let moved = text.replace(
            "bevy_transform::components::transform::Transform",
            "legacy::core::moved::Transform",
        );
        assert!(moved.contains("legacy::core::moved::Transform"), "{moved}");

        let parsed = BsnSerializer.deserialize(&moved, &reg).expect("deserialize");
        let mut dst = World::new();
        dst.insert_resource(atr.clone());
        let mut map = EntityHashMap::default();
        parsed.write_to_world(&mut dst, &mut map).expect("write");
        let ne = *map.values().next().expect("one entity");
        let t = dst.get::<Transform>(ne).expect("Transform resolved by short name");
        assert_eq!(t.translation, Vec3::new(4.0, 5.0, 6.0));
    }

    /// A genuinely *renamed* type (short name also changed) can't be matched by
    /// short name; an explicit alias bridges it.
    #[test]
    fn renamed_type_resolves_via_alias() {
        let atr = registry();
        let mut src = World::new();
        src.insert_resource(atr.clone());
        let e = src.spawn(Name::new("Bob")).id();
        let scene = DynamicSceneBuilder::from_world(&src).extract_entity(e).build();

        let reg = atr.read();
        let text = BsnSerializer.serialize(&scene, &reg).expect("serialize");
        // Old name has a short name (`OldLabel`) that matches nothing registered,
        // so short-name fallback can't bridge it — only the alias can.
        let renamed = text.replace("bevy_ecs::name::Name", "legacy::OldLabel");

        // Without the alias the type is genuinely unknown (strict deserialize errors).
        assert!(BsnSerializer.deserialize(&renamed, &reg).is_err());

        register_component_alias("legacy::OldLabel", "Name");
        let after = BsnSerializer.deserialize(&renamed, &reg).expect("deserialize");
        let mut dst = World::new();
        dst.insert_resource(atr.clone());
        let mut map = EntityHashMap::default();
        after.write_to_world(&mut dst, &mut map).expect("write");
        let ne = *map.values().next().expect("one entity");
        assert_eq!(dst.get::<Name>(ne).expect("Name via alias").as_str(), "Bob");
    }

    /// A path saved under a renamed crate's old name is read under its new one.
    #[test]
    fn a_renamed_crate_maps_to_its_new_name() {
        assert_eq!(
            renamed_crate_path("renzora_ember::interaction::UiInteraction").as_deref(),
            Some("renzora_ui::interaction::UiInteraction")
        );
        assert_eq!(
            renamed_crate_path("renzora_ember_editor::game_ui::Thing").as_deref(),
            Some("renzora_ui_editor::game_ui::Thing")
        );
        // Only the whole crate name: a crate whose name merely starts the same
        // is someone else's.
        assert_eq!(renamed_crate_path("renzora_ember2::Thing"), None);
        assert_eq!(renamed_crate_path("bevy_ecs::name::Name"), None);
    }

    /// A scene written by hand — from the module docs, not from `serialize` —
    /// has to load.
    ///
    /// Both halves of this are easy to get wrong and fail the same quiet way.
    /// The entity id is `Entity::to_bits()`, where the index is a `NonMaxU32`
    /// stored inverted, so index 0 is `4294967295` and the obvious `0` is
    /// rejected. And the values are bevy's reflection encoding, not a
    /// convenient one: `Name` is a newtype so it is a bare string rather than
    /// `("x")`, and `Vec3` is a tuple rather than `(x:..,y:..,z:..)`.
    ///
    /// Getting either wrong lands in `deserialize_lossy`, which drops the
    /// component and carries on — so the scene loads, missing the pieces, with
    /// only a warning to say so.
    #[test]
    fn a_hand_written_scene_parses() {
        let atr = registry();
        let text = "\
// renzora interim bsn v1
entity 4294967295 {
    bevy_ecs::name::Name: \"Camera 2D\",
    bevy_transform::components::transform::Transform: (translation:(1.0,2.0,3.0),rotation:(0.0,0.0,0.0,1.0),scale:(1.0,1.0,1.0)),
}
";
        let (scene, skipped) = {
            let reg = atr.read();
            BsnSerializer
                .deserialize_lossy(text, &reg)
                .expect("hand-written scene parses")
        };
        assert!(
            skipped.is_empty(),
            "nothing should be skipped, got {skipped:?}"
        );
        assert_eq!(scene.entities.len(), 1);
        assert_eq!(scene.entities[0].components.len(), 2);
    }

    /// A parent written as raw bits (every scene saved before Bevy moved to the
    /// `{index}v{generation}` form) and one written the new way both come back
    /// as the right parent. The bits form used to be skipped, so a whole scene
    /// loaded with its hierarchy flattened and only a warning to say so.
    #[test]
    fn child_of_loads_in_both_entity_forms() {
        let atr = registry();
        atr.write().register::<ChildOf>();
        for parent_ref in ["4294967295", "\"0v0\""] {
            let text = format!(
                "\
// renzora interim bsn v1
entity 4294967295 {{
    bevy_ecs::name::Name: \"parent\",
}}
entity 4294967294 {{
    bevy_ecs::name::Name: \"child\",
    bevy_ecs::hierarchy::ChildOf: ({parent_ref}),
}}
"
            );
            let (scene, skipped) = {
                let reg = atr.read();
                BsnSerializer.deserialize_lossy(&text, &reg).expect("parses")
            };
            assert!(skipped.is_empty(), "{parent_ref}: skipped {skipped:?}");

            let mut dst = World::new();
            dst.insert_resource(atr.clone());
            let mut map = EntityHashMap::default();
            scene.write_to_world(&mut dst, &mut map).expect("write");
            let named = |name: &str| {
                *map.values()
                    .find(|&&e| dst.get::<Name>(e).is_some_and(|n| n.as_str() == name))
                    .expect("entity present")
            };
            let (parent, child) = (named("parent"), named("child"));
            assert_eq!(
                dst.get::<ChildOf>(child).map(ChildOf::parent),
                Some(parent),
                "{parent_ref}: the child should hang off the loaded parent"
            );
        }
    }

    /// The forms that are *nearly* right are the ones a person writes, so pin
    /// that they are rejected rather than half-accepted.
    #[test]
    fn the_plausible_wrong_forms_are_rejected() {
        let atr = registry();

        // A bare index instead of `to_bits()`.
        let bad_id = "// renzora interim bsn v1\nentity 0 {\n}\n";
        let reg = atr.read();
        assert!(BsnSerializer.deserialize_lossy(bad_id, &reg).is_err());

        // `Name` written as a tuple struct, `Vec3` written with field names.
        let bad_values = "\
// renzora interim bsn v1
entity 4294967295 {
    bevy_ecs::name::Name: (\"Camera 2D\"),
    bevy_transform::components::transform::Transform: (translation:(x:1.0,y:2.0,z:3.0),rotation:(0.0,0.0,0.0,1.0),scale:(1.0,1.0,1.0)),
}
";
        let (_, skipped) = BsnSerializer
            .deserialize_lossy(bad_values, &reg)
            .expect("parses, dropping the bad components");
        assert_eq!(skipped.len(), 2, "both bad values should be dropped");
    }

    #[test]
    fn lossy_deserialize_skips_unregistered_component() {
        let atr = registry();

        // Serialize a real entity (valid component encoding), then inject a
        // bogus unregistered component line into its block.
        let mut src = World::new();
        src.insert_resource(atr.clone());
        let e = src.spawn(Name::new("Keep")).id();
        let scene = DynamicSceneBuilder::from_world(&src).extract_entity(e).build();
        let text = {
            let reg = atr.read();
            BsnSerializer.serialize(&scene, &reg).expect("serialize")
        };
        let text = text.replacen("{\n", "{\n    made::up::Type: (),\n", 1);

        let (scene, skipped) = {
            let reg = atr.read();
            BsnSerializer
                .deserialize_lossy(&text, &reg)
                .expect("lossy deserialize")
        };
        assert_eq!(skipped, vec!["made::up::Type".to_string()]);
        assert_eq!(scene.entities.len(), 1);
        // The real `Name` component survived; only the bogus one was skipped.
        assert_eq!(scene.entities[0].components.len(), 1);
    }

    #[test]
    fn renames_only_the_whole_field_and_variant() {
        let old = "(align_items:Default,justify_items: Default,align_content :Default,justify_content:Default,align_self:Auto)";
        assert_eq!(
            rename_legacy_variants(old),
            "(align_items:Normal,justify_items: Normal,align_content :Normal,justify_content:Normal,align_self:Auto)"
        );
        // Lookalikes are left alone: a longer field name, a longer variant, a path.
        for untouched in [
            "(self_align_items:Default)",
            "(align_items:DefaultLike)",
            "(align_items::Default)",
            "(align_items:FlexEnd)",
        ] {
            assert!(
                matches!(rename_legacy_variants(untouched), std::borrow::Cow::Borrowed(_)),
                "{untouched} should not change"
            );
        }
    }

    /// A UI `Node` saved before Bevy renamed `Default` to `Normal` loads, with
    /// the old value read as the new one, instead of being skipped.
    #[test]
    fn loads_a_node_saved_with_default_alignment() {
        let atr = registry();
        atr.write().register::<Node>();
        let old_scene = "\
// renzora interim bsn v1
entity 4294967295 {
    bevy_ui::ui_node::Node: (align_items:Default,justify_items:Default,align_content:Default,justify_content:Default,width:Px(10.0)),
}
";
        let (scene, skipped) = BsnSerializer
            .deserialize_lossy(old_scene, &atr.read())
            .expect("parses");
        assert!(skipped.is_empty(), "nothing should be skipped: {skipped:?}");
        let node = Node::from_reflect(scene.entities[0].components[0].as_ref()).expect("a Node");
        assert_eq!(node.align_items, AlignItems::Normal);
        assert_eq!(node.justify_content, JustifyContent::Normal);
        assert_eq!(node.width, Val::Px(10.0));
    }

    /// `FocusPolicy` is gone from Bevy; an old scene carrying it loads without
    /// reporting it as skipped, and keeps everything else.
    #[test]
    fn drops_components_bevy_deleted_without_reporting_them() {
        let atr = registry();
        let mut src = World::new();
        src.insert_resource(atr.clone());
        let e = src.spawn(Name::new("Button")).id();
        let scene = DynamicSceneBuilder::from_world(&src).extract_entity(e).build();
        let text = BsnSerializer.serialize(&scene, &atr.read()).expect("serialize");
        let old_scene = text.replacen("{\n", "{\n    bevy_ui::focus::FocusPolicy: Block,\n", 1);
        let (scene, skipped) = BsnSerializer
            .deserialize_lossy(&old_scene, &atr.read())
            .expect("parses");
        assert!(skipped.is_empty(), "a retired type is not a skip: {skipped:?}");
        assert_eq!(scene.entities[0].components.len(), 1, "the Name survives");
    }
}
