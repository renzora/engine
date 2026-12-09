//! Inspector sections for the markup attributes that have no Bevy component
//! of their own to show: **Typography** on text, and **Effects** (opacity,
//! animation, hover and press movement) on every element.
//!
//! Each field shows the attribute exactly as written and writes it back as
//! typed, so `2px`, `0.1em`, `60%` or `float 3s 12px` stay in the author's
//! own units. Clearing a field removes the attribute, which returns the
//! element to its default rather than writing an empty value that would not
//! parse.

use bevy::prelude::*;
use renzora_editor_api::{AppEditorExt, FieldDef, FieldType, FieldValue, InspectorEntry};
use renzora_ember::game_ui::components::UiMarkup;
use renzora_ember::markup::provenance::MarkupSource;
use renzora_ember::markup::writeback::{read_attr_from_markup, remove_attr_from_markup, write_attr_to_markup};

fn has_markup(world: &World, entity: Entity) -> bool {
    world.get::<MarkupSource>(entity).is_some() || world.get::<UiMarkup>(entity).is_some()
}

fn write_or_clear(world: &mut World, entity: Entity, key: &str, val: FieldValue) {
    let FieldValue::String(v) = val else { return };
    let v = v.trim();
    if v.is_empty() {
        remove_attr_from_markup(world, entity, key);
    } else {
        write_attr_to_markup(world, entity, key, v);
    }
}

/// A text field bound to one attribute. A macro because `FieldDef` takes `fn`
/// pointers, which cannot capture the attribute's name.
macro_rules! attr_field {
    ($label:literal, $key:literal) => {
        FieldDef {
            name: $label,
            field_type: FieldType::String,
            get_fn: |world, entity| {
                Some(FieldValue::String(read_attr_from_markup(world, entity, $key).unwrap_or_default()))
            },
            set_fn: |world, entity, val| write_or_clear(world, entity, $key, val),
        }
    };
}

fn typography_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "hui_typography",
        display_name: "Typography",
        icon: "text-t",
        category: "ui",
        has_fn: |world, entity| has_markup(world, entity) && world.get::<Text>(entity).is_some(),
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            attr_field!("Font", "font"),
            attr_field!("Weight", "font_weight"),
            attr_field!("Style", "font_style"),
            attr_field!("Width", "font_width"),
            attr_field!("Letter Spacing", "letter_spacing"),
            attr_field!("Line Height", "line_height"),
            attr_field!("Case", "text_transform"),
            attr_field!("Align", "text_align"),
            attr_field!("Wrap", "text_wrap"),
            attr_field!("Shadow", "text_shadow"),
        ],
    }
}

fn effects_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "hui_effects",
        display_name: "Effects",
        icon: "sparkle",
        category: "ui",
        has_fn: has_markup,
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            attr_field!("Opacity", "opacity"),
            attr_field!("Glow", "glow"),
            attr_field!("Shadow", "shadow"),
            attr_field!("Animate", "animate"),
            FieldDef::group(
                "Hover",
                vec![
                    attr_field!("Scale", "hover:scale"),
                    attr_field!("Lift", "hover:lift"),
                    attr_field!("Rotate", "hover:rotate"),
                    attr_field!("Opacity", "hover:opacity"),
                    attr_field!("Glow", "hover:glow"),
                    attr_field!("Animate", "hover:animate"),
                ],
            ),
            FieldDef::group(
                "Pressed",
                vec![
                    attr_field!("Scale", "pressed:scale"),
                    attr_field!("Lift", "pressed:lift"),
                    attr_field!("Opacity", "pressed:opacity"),
                    attr_field!("Animate", "pressed:animate"),
                ],
            ),
        ],
    }
}

/// The project-relative form of a dropped path, which is what the runtime
/// loads and what the scene should carry from one machine to the next.
fn project_relative(world: &World, path: &str) -> String {
    let relative = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .filter(|_| std::path::Path::new(path).is_absolute())
        .and_then(|p| p.make_relative(std::path::Path::new(path)));
    relative.unwrap_or_else(|| path.to_string()).replace('\\', "/")
}

/// **Particles**: the effect a UI element plays (`particles`) and how large
/// (`particle_scale`). Shown on elements with an effect, and offered in Add
/// Component for any other, which gets the built-in campfire to start from.
fn particles_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "hui_particles",
        display_name: "Particles",
        icon: "sparkle",
        category: "ui",
        has_fn: |world, entity| has_markup(world, entity) && read_attr_from_markup(world, entity, "particles").is_some(),
        add_fn: Some(|world, entity| {
            if has_markup(world, entity) {
                write_attr_to_markup(world, entity, "particles", renzora_particles_api::DEFAULT_EFFECT);
            }
        }),
        remove_fn: Some(|world, entity| {
            remove_attr_from_markup(world, entity, "particles");
            remove_attr_from_markup(world, entity, "particle_scale");
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Effect",
                field_type: FieldType::Asset { extensions: vec!["vfx".to_string(), "particle".to_string()] },
                get_fn: |world, entity| {
                    Some(FieldValue::Asset(read_attr_from_markup(world, entity, "particles").filter(|p| !p.is_empty())))
                },
                set_fn: |world, entity, val| {
                    let FieldValue::Asset(path) = val else { return };
                    match path.map(|p| project_relative(world, &p)).filter(|p| !p.is_empty()) {
                        Some(p) => write_attr_to_markup(world, entity, "particles", &p),
                        None => remove_attr_from_markup(world, entity, "particles"),
                    }
                },
            },
            FieldDef {
                name: "Scale",
                field_type: FieldType::Float { speed: 0.01, min: 0.05, max: 20.0 },
                get_fn: |world, entity| {
                    let scale = read_attr_from_markup(world, entity, "particle_scale")
                        .and_then(|s| s.trim().parse::<f32>().ok())
                        .unwrap_or(1.0);
                    Some(FieldValue::Float(scale))
                },
                set_fn: |world, entity, val| {
                    let FieldValue::Float(scale) = val else { return };
                    // 1 is the default, so it is left unwritten rather than
                    // spelled out on every element.
                    if (scale - 1.0).abs() < 1e-4 {
                        remove_attr_from_markup(world, entity, "particle_scale");
                    } else {
                        write_attr_to_markup(world, entity, "particle_scale", &format!("{}", (scale * 100.0).round() / 100.0));
                    }
                },
            },
        ],
    }
}

pub(crate) fn register(app: &mut App) {
    app.register_inspector(particles_entry())
        .inspector_reads::<UiMarkup>("hui_particles")
        .inspector_reads::<MarkupSource>("hui_particles");
    app.register_inspector(typography_entry())
        .inspector_reads::<UiMarkup>("hui_typography")
        .inspector_reads::<MarkupSource>("hui_typography");
    app.register_inspector(effects_entry())
        .inspector_reads::<UiMarkup>("hui_effects")
        .inspector_reads::<MarkupSource>("hui_effects");
}
