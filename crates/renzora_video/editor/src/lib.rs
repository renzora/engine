//! Editor-only half of `renzora_video`: the Video Player inspector card.
//!
//! A crate of its own so `renzora_video` compiles lean, without the editor
//! contract a game build does not carry. Reads only the contract, so the card
//! is there even in a build whose decoder is stripped.

use bevy::prelude::*;
use renzora_editor_api::{bool_field, float_field, string_field, AppEditorExt, FieldDef, FieldType, FieldValue, InspectorEntry};
use renzora_video_api::{VideoFrame, VideoPlayer, VIDEO_EXTENSIONS};

/// One line on what the player is doing, so a video that does not show says
/// why where the user is looking, not only in the Console.
fn status(world: &World, entity: Entity) -> String {
    let Some(player) = world.get::<VideoPlayer>(entity) else { return String::new() };
    if player.path.trim().is_empty() {
        return "No video file".into();
    }
    match world.get::<VideoFrame>(entity) {
        None => "Starting".into(),
        Some(f) if f.error.is_some() => f.error.clone().unwrap_or_default(),
        Some(f) if !f.ready() => "Opening".into(),
        Some(f) if f.ended => format!("Ended ({}x{})", f.size.x, f.size.y),
        Some(f) => format!("{:.1}s, {}x{}", f.time, f.size.x, f.size.y),
    }
}

/// The buses the video's sound can play on: the project's mixer board, by
/// routing key (what `VideoPlayer::bus` holds, not the display name). A bus
/// the player names that the board no longer has (deleted, or typed by a
/// script) is listed too, so the dropdown shows what is set instead of
/// pretending it is Master.
fn bus_choices(world: &World, entity: Entity) -> Vec<String> {
    let board = world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| renzora_audio_api::settings::effective(&p.config.audio))
        .unwrap_or_else(renzora_audio_api::settings::default_config);
    let mut keys: Vec<String> = board.buses.iter().map(|b| b.key.clone()).collect();
    if let Some(p) = world.get::<VideoPlayer>(entity) {
        if !keys.contains(&p.bus) {
            keys.push(p.bus.clone());
        }
    }
    keys
}

fn inspector_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "video_player",
        display_name: "Video Player",
        icon: "film-strip",
        category: "rendering",
        has_fn: |world, entity| world.get::<VideoPlayer>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(VideoPlayer::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<VideoPlayer>();
        }),
        is_enabled_fn: Some(|world, entity| world.get::<VideoPlayer>(entity).is_some_and(|p| p.playing)),
        set_enabled_fn: Some(|world, entity, on| {
            if let Some(mut p) = world.get_mut::<VideoPlayer>(entity) {
                p.playing = on;
            }
        }),
        fields: vec![
            FieldDef {
                name: "Video",
                field_type: FieldType::Asset { extensions: VIDEO_EXTENSIONS.iter().map(|e| (*e).to_string()).collect() },
                get_fn: |world, entity| {
                    world
                        .get::<VideoPlayer>(entity)
                        .map(|p| FieldValue::Asset((!p.path.is_empty()).then(|| p.path.clone())))
                },
                set_fn: |world, entity, value| {
                    if let (FieldValue::Asset(path), Some(mut p)) = (value, world.get_mut::<VideoPlayer>(entity)) {
                        p.path = path.unwrap_or_default();
                    }
                },
            },
            FieldDef {
                name: "Status",
                field_type: FieldType::ReadOnly,
                get_fn: |world, entity| Some(FieldValue::ReadOnly(status(world, entity))),
                set_fn: |_, _, _| {},
            },
            bool_field!("Loop", VideoPlayer, looping),
            // Rows; 0 keeps the file's own size. A drag, not a list, so any
            // height can be had, and the value is shown as typed.
            FieldDef {
                name: "Max Height",
                field_type: FieldType::Int { min: 0.0, max: 4320.0 },
                get_fn: |world, entity| world.get::<VideoPlayer>(entity).map(|p| FieldValue::Float(p.max_height as f32)),
                set_fn: |world, entity, value| {
                    if let (FieldValue::Float(v), Some(mut p)) = (value, world.get_mut::<VideoPlayer>(entity)) {
                        p.max_height = v.max(0.0).round() as u32;
                    }
                },
            },
            float_field!("Speed", VideoPlayer, speed, 0.05, 0.0, 8.0),
            // Only meaningful on a 3D mesh; harmless anywhere else.
            string_field!("Screen Slot", VideoPlayer, screen),
            bool_field!("Lit", VideoPlayer, lit),
            FieldDef::group(
                "Sound",
                vec![
                    FieldDef {
                        name: "Bus",
                        field_type: FieldType::DynamicEnum { options: |world, entity| bus_choices(world, entity) },
                        get_fn: |world, entity| {
                            let bus = world.get::<VideoPlayer>(entity)?.bus.clone();
                            let at = bus_choices(world, entity).iter().position(|b| *b == bus).unwrap_or(0);
                            Some(FieldValue::Float(at as f32))
                        },
                        set_fn: |world, entity, value| {
                            let FieldValue::Float(at) = value else { return };
                            let Some(bus) = bus_choices(world, entity).get(at.max(0.0) as usize).cloned() else {
                                return;
                            };
                            if let Some(mut p) = world.get_mut::<VideoPlayer>(entity) {
                                if p.bus != bus {
                                    p.bus = bus;
                                }
                            }
                        },
                    },
                    float_field!("Volume", VideoPlayer, volume, 0.01, 0.0, 4.0),
                    bool_field!("Muted", VideoPlayer, muted),
                ],
            ),
        ],
    }
}

#[derive(Default)]
pub struct VideoEditorPlugin;

impl Plugin for VideoEditorPlugin {
    fn build(&self, app: &mut App) {
        app.register_inspector(inspector_entry())
            .inspector_reads::<VideoPlayer>("video_player")
            .inspector_reads::<VideoFrame>("video_player");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_says_why_a_video_does_not_show() {
        let mut world = World::new();
        let e = world.spawn(VideoPlayer::default()).id();
        assert_eq!(status(&world, e), "No video file");
        world.entity_mut(e).insert((
            VideoPlayer::new("a.mp4"),
            VideoFrame { error: Some("a.mp4 was not found".into()), ..default() },
        ));
        assert_eq!(status(&world, e), "a.mp4 was not found");
        world.entity_mut(e).insert(VideoFrame { size: UVec2::new(640, 360), time: 1.25, ..default() });
        assert_eq!(status(&world, e), "1.2s, 640x360");
    }

    #[test]
    fn the_bus_dropdown_lists_the_board_and_keeps_a_bus_it_does_not_have() {
        let mut world = World::new();
        let e = world.spawn(VideoPlayer::default()).id();
        // No project: the default board, which has Master.
        let buses = bus_choices(&world, e);
        assert!(buses.contains(&"Master".to_string()) && buses.contains(&"Music".to_string()), "{buses:?}");
        world.get_mut::<VideoPlayer>(e).unwrap().bus = "Radio".into();
        assert_eq!(bus_choices(&world, e).last().map(String::as_str), Some("Radio"));
    }
}
