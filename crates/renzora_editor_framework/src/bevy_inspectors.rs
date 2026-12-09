//! Built-in inspector entries for core Bevy components.
//!
//! These live in the editor framework so that they are always available,
//! regardless of which engine plugins are loaded.

use bevy::light::{
    CascadeShadowConfig, CascadeShadowConfigBuilder, EnvironmentMapLight,
    GeneratedEnvironmentMapLight, LightProbe, ParallaxCorrection, VolumetricLight,
};
use bevy::pbr::Lightmap;
use bevy::prelude::*;

use crate::{ComponentIconEntry, ComponentIconRegistry};
use crate::{FieldDef, FieldType, FieldValue, InspectorEntry, InspectorRegistry};

/// Register spawn presets for core Bevy entity types.
pub fn register_bevy_presets(registry: &mut crate::SpawnRegistry) {
    use crate::EntityPreset;

    registry.register(EntityPreset {
        id: "empty_entity",
        display_name: "Empty Entity",
        icon: "circle",
        category: "general",
        spawn_fn: |world| {
            world
                .spawn((Name::new("Empty Entity"), Transform::default()))
                .id()
        },
    });

    registry.register(EntityPreset {
        id: "directional_light",
        display_name: "Directional Light",
        icon: "sun",
        category: "lighting",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Directional Light"),
                    Transform::default(),
                    DirectionalLight::default(),
                ))
                .id()
        },
    });

    registry.register(EntityPreset {
        id: "point_light",
        display_name: "Point Light",
        icon: "lightbulb",
        category: "lighting",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Point Light"),
                    Transform::default(),
                    PointLight::default(),
                ))
                .id()
        },
    });

    registry.register(EntityPreset {
        id: "spot_light",
        display_name: "Spot Light",
        icon: "flashlight",
        category: "lighting",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Spot Light"),
                    Transform::default(),
                    SpotLight::default(),
                ))
                .id()
        },
    });

    // Bevy 0.19 rectangular area light. Edited via `rect_light_entry()`
    // (color/intensity/range/width/height). `RectLight` requires
    // Transform/Visibility (auto-added). The rectangle lies in the local XY
    // plane and emits toward local -Z, so an identity transform would sit it at
    // the origin firing sideways (grazing the ground into a thin fan). Spawn it
    // elevated and aimed straight down so it casts a recognizable rectangle.
    registry.register(EntityPreset {
        id: "rect_light",
        display_name: "Rect Light",
        icon: "square",
        category: "lighting",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Rect Light"),
                    Transform::from_xyz(0.0, 3.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z),
                    RectLight::default(),
                ))
                .id()
        },
    });

    // Bevy 0.19 parallax-corrected reflection probe: a `LightProbe` bounded by
    // the entity's Transform, with a `ReflectionProbeSource` (the authored
    // cubemap/HDR path). The GPU `GeneratedEnvironmentMapLight` is **not** added
    // here — `renzora_environment_map` attaches it only once a valid power-of-two
    // cube is ready, because bevy's filter would otherwise run on the 1×1 default
    // handle and spam GPU validation errors. `ParallaxCorrection::Auto` is set
    // explicitly so the box is editable from frame 0.
    registry.register(EntityPreset {
        id: "reflection_probe",
        display_name: "Reflection Probe",
        icon: "globe",
        category: "lighting",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Reflection Probe"),
                    Transform::from_scale(Vec3::splat(4.0)),
                    Visibility::default(),
                    LightProbe::default(),
                    ParallaxCorrection::Auto,
                    renzora_scene_api::ReflectionProbeSource::default(),
                ))
                .id()
        },
    });

    registry.register(EntityPreset {
        id: "ambient_light",
        display_name: "Ambient Light",
        icon: "sun-dim",
        category: "lighting",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Ambient Light"),
                    AmbientLight {
                        color: Color::WHITE,
                        brightness: 300.0,
                        ..default()
                    },
                ))
                .id()
        },
    });

    registry.register(EntityPreset {
        id: "camera_3d",
        display_name: "Camera 3D",
        icon: "video-camera",
        category: "camera",
        spawn_fn: |world| {
            let mut count = 0u32;
            let mut q = world.query_filtered::<(), With<renzora_scene_api::SceneCamera>>();
            for _ in q.iter(world) {
                count += 1;
            }
            let is_first = count == 0;
            let name = if is_first {
                "Camera 3D".to_string()
            } else {
                format!("Camera 3D ({})", count + 1)
            };
            let entity = world
                .spawn((
                    Name::new(name),
                    Transform::default(),
                    Camera3d::default(),
                    Camera {
                        is_active: false,
                        ..default()
                    },
                    renzora_scene_api::SceneCamera,
                ))
                .id();
            if is_first {
                world
                    .entity_mut(entity)
                    .insert(renzora_scene_api::DefaultCamera);
            }
            entity
        },
    });

    // ── 2D presets ──────────────────────────────────────────────────────────
    registry.register(EntityPreset {
        id: "camera_2d",
        display_name: "Camera 2D",
        icon: "video-camera",
        category: "camera",
        spawn_fn: |world| {
            // Mirror the 3D preset: tag with SceneCamera so play mode can
            // discover it, and DefaultCamera if this is the first scene
            // camera in the world. Without these, the Play button stays
            // disabled and the play-mode picker can't find the camera.
            let mut count = 0u32;
            let mut q = world.query_filtered::<(), With<renzora_scene_api::SceneCamera>>();
            for _ in q.iter(world) {
                count += 1;
            }
            let is_first = count == 0;
            let name = if is_first {
                "Camera 2D".to_string()
            } else {
                format!("Camera 2D ({})", count + 1)
            };
            // Camera 2D spawns at world origin. The Godot-style
            // alignment (world (0, 0) renders at the top-left of the
            // viewport, matching the window-area outline) is handled
            // by an observer that sets `viewport_origin = (0, 1)` on
            // every Camera2d insert — see `renzora_engine::camera`.
            let entity = world
                .spawn((
                    Name::new(name),
                    Transform::default(),
                    Camera2d,
                    Camera {
                        is_active: false,
                        ..default()
                    },
                    renzora_scene_api::SceneCamera,
                ))
                .id();
            if is_first {
                world
                    .entity_mut(entity)
                    .insert(renzora_scene_api::DefaultCamera);
            }
            entity
        },
    });

    registry.register(EntityPreset {
        id: "sprite",
        display_name: "Sprite",
        icon: "image-square",
        category: "nodes_2d",
        // Default spawn is a 100×100 white square. Bevy's Sprite renders
        // a flat-colored quad when no image is set — gives the user something
        // visible to drag around in the 2D view before they assign a texture.
        // White, not a placeholder tint: the colour is a tint on whatever image
        // is assigned later, so a light-blue one turned every character made
        // from this preset blue, and only until the scene was reloaded, since
        // `Sprite::color` is not saved.
        // SpriteImagePath ships empty so the inspector shows a drop slot the
        // user can drag a texture onto; the rehydration system reads that
        // path back into Sprite.image.
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Sprite"),
                    Transform::default(),
                    Sprite {
                        color: Color::WHITE,
                        custom_size: Some(Vec2::new(100.0, 100.0)),
                        ..default()
                    },
                    renzora_scene_api::SpriteImagePath::default(),
                ))
                .id()
        },
    });

    // World-space text: a label over a chest, a sign, a damage number, a
    // title on a level. The Text Font and Rich Text inspectors already edit it.
    registry.register(EntityPreset {
        id: "text_2d",
        display_name: "Text 2D",
        icon: "text-t",
        category: "nodes_2d",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Text 2D"),
                    Transform::default(),
                    Text2d::new("Text"),
                    // World units in a 2D view, so 16 sits on one 16-unit tile.
                    TextFont::from_font_size(FontSize::Px(16.0)),
                    TextColor(Color::WHITE),
                    renzora_scene_api::Node2d,
                ))
                .id()
        },
    });

    registry.register(EntityPreset {
        id: "node_2d",
        display_name: "Node 2D",
        icon: "shapes",
        category: "nodes_2d",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("Node 2D"),
                    Transform::default(),
                    renzora_scene_api::Node2d,
                ))
                .id()
        },
    });
}

/// Register hierarchy icons for core Bevy components.
pub fn register_bevy_icons(registry: &mut ComponentIconRegistry) {
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<Camera3d>(),
        name: "Camera",
        icon: "video-camera",
        color: [100, 180, 255],
        priority: 100,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<Camera2d>(),
        name: "Camera 2D",
        icon: "video-camera",
        color: [180, 220, 130],
        priority: 100,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<Sprite>(),
        name: "Sprite",
        icon: "image-square",
        color: [180, 220, 130],
        priority: 50,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<renzora_scene_api::Node2d>(),
        name: "Node 2D",
        icon: "shapes",
        color: [180, 220, 130],
        priority: 70,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<DirectionalLight>(),
        name: "Directional Light",
        icon: "sun",
        color: [255, 220, 100],
        priority: 90,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<PointLight>(),
        name: "Point Light",
        icon: "lightbulb",
        color: [255, 200, 80],
        priority: 90,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<SpotLight>(),
        name: "Spot Light",
        icon: "flashlight",
        color: [255, 200, 80],
        priority: 90,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<RectLight>(),
        name: "Rect Light",
        icon: "square",
        color: [255, 200, 80],
        priority: 90,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<AmbientLight>(),
        name: "Ambient Light",
        icon: "sun-dim",
        color: [200, 200, 150],
        priority: 80,
        dynamic_icon_fn: None,
    });
    registry.register(ComponentIconEntry {
        type_id: std::any::TypeId::of::<Mesh3d>(),
        name: "Mesh",
        icon: "cube",
        color: [255, 170, 100],
        priority: 50,
        dynamic_icon_fn: None,
    });
}

/// Register inspector entries for core Bevy components (Name, Transform,
/// lights, cameras, etc.).  Called automatically by the editor framework
/// plugin — downstream crates do **not** need to call this.
pub fn register_bevy_inspectors(registry: &mut InspectorRegistry) {
    // No `name`/`visibility` sections: the entity id, label colour, icon and
    // visibility toggle all live in the inspector's fixed entity header now
    // (`renzora_inspector::native`), which is where a component list has no
    // business being anyway — none of them are components you can add or remove.
    registry.register(transform_entry());
    registry
        .reads::<Transform>("transform")
        .reads::<renzora_animation_api::EditorEulerCache>("transform");
    registry.register(directional_light_entry());
    // The Sun hides the shadow switches; the cascade fields read their config.
    registry
        .reads::<DirectionalLight>("directional_light")
        .reads::<renzora_world_api::Sun>("directional_light")
        .reads::<CascadeShadowConfig>("directional_light");
    registry.register(point_light_entry());
    registry.reads::<PointLight>("point_light");
    registry.register(spot_light_entry());
    registry.reads::<SpotLight>("spot_light");
    registry.register(rect_light_entry());
    registry.reads::<RectLight>("rect_light");
    registry.register(ambient_light_entry());
    registry.reads::<AmbientLight>("ambient_light");
    registry.register(generated_environment_map_entry());
    registry.reads::<GeneratedEnvironmentMapLight>("generated_environment_map_light");
    registry.register(text_font_entry());
    registry.reads::<TextFont>("text_font");
    registry.register(text_rich_entry());
    registry
        .reads::<Text>("text_rich")
        .reads::<Text2d>("text_rich");
    registry.register(camera_entry());
    registry
        .reads::<Camera>("camera")
        .reads::<Projection>("camera")
        .reads::<bevy::camera::Exposure>("camera")
        .reads::<renzora_scene_api::CameraRenderResolution>("camera");
    registry.register(camera_presets_entry());
    registry.reads::<Camera3d>("camera_presets");
    // No `camera3d` section either, for the same reason as `mesh3d` below: its
    // one field was a read-only "Perspective 3D", on an entity the Camera
    // section above it is already describing. It said the entity is a 3D camera
    // to someone who selected it in a list that shows a camera icon.
    // No `mesh3d` section: its one field was a read-only "Mesh attached", which
    // told you nothing the Material section and the viewport didn't already.
    registry.register(environment_map_light_entry());
    registry
        .reads::<EnvironmentMapLight>("environment_map_light")
        .reads::<renzora_animation_api::EditorEulerCache>("environment_map_light");
    registry.register(light_probe_entry());
    registry
        .reads::<LightProbe>("light_probe")
        .reads::<renzora_scene_api::ReflectionProbeSource>("light_probe");
    registry.register(parallax_correction_entry());
    registry.reads::<ParallaxCorrection>("parallax_correction");
    registry.register(lightmap_entry());
    registry.reads::<Lightmap>("lightmap");
    registry.register(volumetric_light_entry());
    registry.reads::<VolumetricLight>("volumetric_light");
    // `volumetric_fog_entry()` removed -- `renzora_volumetric_fog` now
    // provides the inspector entry (same `type_id: "volumetric_fog"`)
    // backed by a Settings wrapper that routes from the
    // WorldEnvironment entity to all active cameras via EffectRouting.
    // The sheet grid (H/V Frames, Frame) is merged into the Sprite Image
    // section — there is no separate Sprite Sheet section. Same for Y Sort:
    // its toggle + fields live in the Sprite Image card.
    // No reads for `sprite_image`: its size fields fall back to the loaded
    // image's size, which lives in `Assets<Image>`.
    registry.register(sprite_image_entry());
    registry.register(mesh_lod_entry());
    registry.reads::<renzora_scene_api::MeshLod>("mesh_lod");
    // The Mesh section (swap a shape or a model) is `renzora_scene`'s, since
    // the swap needs the engine's rehydration.
}

/// Read the `i`-th LOD boundary, falling back to the same geometric extension
/// the runtime band solver uses — the inspector must show the distance that
/// will actually apply, not a blank.
fn lod_distance(cfg: &renzora_scene_api::MeshLod, i: usize) -> f32 {
    if let Some(&d) = cfg.distances.get(i) {
        return d;
    }
    let mut last = cfg.distances.last().copied().unwrap_or(40.0);
    for _ in cfg.distances.len()..=i {
        last *= 2.2;
    }
    last
}

/// Write the `i`-th LOD boundary, growing the vec through the same extension
/// so intermediate levels keep their effective values instead of zeroing.
fn set_lod_distance(cfg: &mut renzora_scene_api::MeshLod, i: usize, value: f32) {
    while cfg.distances.len() <= i {
        let next = lod_distance(cfg, cfg.distances.len());
        cfg.distances.push(next);
    }
    cfg.distances[i] = value.max(1.0);
}

/// Distance-LOD tuning for models ([`renzora_scene_api::MeshLod`]). The runtime applies
/// default bands to any model with baked `_lodN.glb` variants even without
/// this component — adding it is only for overriding distances/culling, or
/// for turning LODs off on one model. Three boundary fields cover the levels
/// the exporter bakes (plus geometric extension beyond).
fn mesh_lod_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "mesh_lod",
        display_name: "Mesh LOD",
        icon: "stack",
        category: "rendering",
        has_fn: |world, entity| world.get::<renzora_scene_api::MeshLod>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(renzora_scene_api::MeshLod::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<renzora_scene_api::MeshLod>();
        }),
        is_enabled_fn: Some(|world, entity| {
            world
                .get::<renzora_scene_api::MeshLod>(entity)
                .map(|l| l.enabled)
                .unwrap_or(false)
        }),
        set_enabled_fn: Some(|world, entity, val| {
            if let Some(mut l) = world.get_mut::<renzora_scene_api::MeshLod>(entity) {
                l.enabled = val;
            }
        }),
        fields: vec![
            FieldDef {
                name: "LOD1 Distance",
                field_type: FieldType::Float {
                    speed: 0.5,
                    min: 1.0,
                    max: 10000.0,
                },
                get_fn: |w, e| {
                    w.get::<renzora_scene_api::MeshLod>(e)
                        .map(|l| FieldValue::Float(lod_distance(l, 0)))
                },
                set_fn: |w, e, v| {
                    if let FieldValue::Float(d) = v {
                        if let Some(mut l) = w.get_mut::<renzora_scene_api::MeshLod>(e) {
                            set_lod_distance(&mut l, 0, d);
                        }
                    }
                },
            },
            FieldDef {
                name: "LOD2 Distance",
                field_type: FieldType::Float {
                    speed: 0.5,
                    min: 1.0,
                    max: 10000.0,
                },
                get_fn: |w, e| {
                    w.get::<renzora_scene_api::MeshLod>(e)
                        .map(|l| FieldValue::Float(lod_distance(l, 1)))
                },
                set_fn: |w, e, v| {
                    if let FieldValue::Float(d) = v {
                        if let Some(mut l) = w.get_mut::<renzora_scene_api::MeshLod>(e) {
                            set_lod_distance(&mut l, 1, d);
                        }
                    }
                },
            },
            FieldDef {
                name: "LOD3 Distance",
                field_type: FieldType::Float {
                    speed: 0.5,
                    min: 1.0,
                    max: 10000.0,
                },
                get_fn: |w, e| {
                    w.get::<renzora_scene_api::MeshLod>(e)
                        .map(|l| FieldValue::Float(lod_distance(l, 2)))
                },
                set_fn: |w, e, v| {
                    if let FieldValue::Float(d) = v {
                        if let Some(mut l) = w.get_mut::<renzora_scene_api::MeshLod>(e) {
                            set_lod_distance(&mut l, 2, d);
                        }
                    }
                },
            },
            FieldDef {
                name: "Crossfade",
                field_type: FieldType::Float {
                    speed: 0.1,
                    min: 0.0,
                    max: 100.0,
                },
                get_fn: |w, e| {
                    w.get::<renzora_scene_api::MeshLod>(e)
                        .map(|l| FieldValue::Float(l.crossfade))
                },
                set_fn: |w, e, v| {
                    if let FieldValue::Float(f) = v {
                        if let Some(mut l) = w.get_mut::<renzora_scene_api::MeshLod>(e) {
                            l.crossfade = f.max(0.0);
                        }
                    }
                },
            },
            FieldDef {
                name: "Cull Distance",
                field_type: FieldType::Float {
                    speed: 1.0,
                    min: 0.0,
                    max: 100000.0,
                },
                get_fn: |w, e| {
                    w.get::<renzora_scene_api::MeshLod>(e)
                        .map(|l| FieldValue::Float(l.cull_distance))
                },
                set_fn: |w, e, v| {
                    if let FieldValue::Float(d) = v {
                        if let Some(mut l) = w.get_mut::<renzora_scene_api::MeshLod>(e) {
                            l.cull_distance = d.max(0.0);
                        }
                    }
                },
            },
        ],
    }
}

/// A sprite's drawn size: its `custom_size`, or else the size Bevy draws it at
/// with none, which is the cropped rect or the whole loaded image.
fn sprite_size(world: &World, entity: Entity) -> Option<Vec2> {
    let sprite = world.get::<Sprite>(entity)?;
    if let Some(size) = sprite.custom_size {
        return Some(size);
    }
    if let Some(rect) = sprite.rect {
        return Some(rect.size());
    }
    let images = world.get_resource::<Assets<Image>>()?;
    images.get(&sprite.image).map(|img| img.size_f32())
}

/// Write a sprite's size to `Sprite::custom_size` and to `SpriteCustomSize`,
/// the saved copy of it (Bevy's `Sprite` is not saved with the scene).
fn set_sprite_size(world: &mut World, entity: Entity, size: Vec2) {
    if let Some(mut sprite) = world.get_mut::<Sprite>(entity) {
        sprite.custom_size = Some(size);
    }
    world
        .entity_mut(entity)
        .insert(renzora_scene_api::SpriteCustomSize(size));
}

/// The sprite's saved look, or the plain default when it has none yet.
fn sprite_look(world: &World, entity: Entity) -> renzora_scene_api::SpriteLook {
    world.get::<renzora_scene_api::SpriteLook>(entity).copied().unwrap_or_default()
}

/// Change the sprite's saved look, adding it on the first edit. The engine's
/// `apply_sprite_look` puts it on the `Sprite` the same frame.
fn edit_sprite_look(world: &mut World, entity: Entity, edit: impl FnOnce(&mut renzora_scene_api::SpriteLook)) {
    let mut look = sprite_look(world, entity);
    edit(&mut look);
    if world.get::<renzora_scene_api::SpriteLook>(entity) != Some(&look) {
        world.entity_mut(entity).insert(look);
    }
}

/// The pixel size of one cell of the sprite's sheet grid, or of the whole
/// image without one. `None` until the image has loaded.
fn frame_size(world: &World, entity: Entity) -> Option<Vec2> {
    let sprite = world.get::<Sprite>(entity)?;
    let images = world.get_resource::<Assets<Image>>()?;
    let size = images.get(&sprite.image)?.size_f32();
    let (h, v) = world
        .get::<renzora_scene_api::SpriteSheet>(entity)
        .map_or((1, 1), |s| (s.hframes.max(1), s.vframes.max(1)));
    Some(Vec2::new(size.x / h as f32, size.y / v as f32))
}

fn sprite_image_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "sprite_image",
        display_name: "Sprite Image",
        icon: "image-square",
        category: "rendering",
        // Show for any Sprite — `SpriteImagePath` is auto-added on first
        // assignment if missing, so the user always sees the drop slot.
        has_fn: |world, entity| world.get::<Sprite>(entity).is_some(),
        add_fn: None,
        // Removing the path doesn't remove the Sprite, just clears the
        // image — so drop the path component back to default rather than
        // pulling it off entirely.
        remove_fn: Some(|world, entity| {
            world
                .entity_mut(entity)
                .remove::<renzora_scene_api::SpriteImagePath>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            // The image control is a **dropdown** of the sheet names — never a
            // drop slot. (Two asset drop areas on one component fight over the
            // drop, which is why images went blank before.) Options are the
            // `SpriteImages` list, or the lone `SpriteImagePath` for a
            // single-image sprite. Value = selected index; as a dynamic dropdown
            // it's animatable, so it gets a keyframe button (`field_anim_path`
            // maps "Image" → `SpriteImages.index`).
            FieldDef {
                name: "Image",
                field_type: FieldType::DynamicEnum {
                    options: |world, entity| {
                        if let Some(imgs) = world.get::<renzora_animation_api::SpriteImages>(entity) {
                            imgs.images
                                .iter()
                                .map(|p| p.rsplit(['/', '\\']).next().unwrap_or(p).to_string())
                                .collect()
                        } else if let Some(p) = world.get::<renzora_scene_api::SpriteImagePath>(entity)
                        {
                            if p.0.is_empty() {
                                Vec::new()
                            } else {
                                vec![p.0.rsplit(['/', '\\']).next().unwrap_or(&p.0).to_string()]
                            }
                        } else {
                            Vec::new()
                        }
                    },
                },
                get_fn: |world, entity| {
                    if let Some(imgs) = world.get::<renzora_animation_api::SpriteImages>(entity) {
                        (!imgs.images.is_empty()).then_some(FieldValue::Float(imgs.index as f32))
                    } else if let Some(p) = world.get::<renzora_scene_api::SpriteImagePath>(entity) {
                        (!p.0.is_empty()).then_some(FieldValue::Float(0.0))
                    } else {
                        None
                    }
                },
                set_fn: |world, entity, val| {
                    // Switching only applies to a multi-sheet list; a single
                    // image has one option and nothing to switch.
                    if let (FieldValue::Float(v), Some(mut s)) =
                        (val, world.get_mut::<renzora_animation_api::SpriteImages>(entity))
                    {
                        s.index = v.round().max(0.0) as u32;
                    }
                },
            },
            // The one drop area: drop a sheet here to append it to the image
            // list (populating the Image dropdown). The first drop migrates a
            // single `SpriteImagePath` into a `SpriteImages` list.
            FieldDef {
                name: "Add Sheet",
                field_type: FieldType::Asset {
                    // Every format that loads as an `Image`, SVG included.
                    extensions: renzora_project_api::IMAGE_EXTENSIONS
                        .iter()
                        .map(|e| (*e).to_string())
                        .collect(),
                },
                // Empty prompt — write-only ("drag to add").
                get_fn: |_world, _entity| Some(FieldValue::Asset(None)),
                set_fn: |world, entity, val| {
                    let FieldValue::Asset(Some(path)) = val else {
                        return;
                    };
                    if path.is_empty() {
                        return;
                    }
                    if let Some(mut imgs) = world.get_mut::<renzora_animation_api::SpriteImages>(entity) {
                        if !imgs.images.contains(&path) {
                            imgs.images.push(path.clone());
                        }
                        imgs.index = imgs.images.len().saturating_sub(1) as u32;
                    } else {
                        // Migrate the single SpriteImagePath into a list + append.
                        let mut images: Vec<String> = world
                            .get::<renzora_scene_api::SpriteImagePath>(entity)
                            .map(|p| p.0.clone())
                            .filter(|s| !s.is_empty())
                            .into_iter()
                            .collect();
                        if !images.contains(&path) {
                            images.push(path);
                        }
                        let index = images.len().saturating_sub(1) as u32;
                        world
                            .entity_mut(entity)
                            .insert(renzora_animation_api::SpriteImages { images, index });
                    }
                },
            },
            // Sheet grid, merged in from the old separate "Sprite Sheet"
            // section. Backed by the `SpriteSheet` component, which stays the
            // data + the thing the renderer/timeline/tilemap use; setting any
            // of these creates it on demand. `field_anim_path` maps their
            // keyframes onto `SpriteSheet`. Folded into a group, since the
            // grid is set once per sheet; Frame stays out, being what animates.
            FieldDef::group("Sheet", vec![
            FieldDef {
                name: "H Frames",
                field_type: FieldType::Int {
                    min: 1.0,
                    max: 1024.0,
                },
                get_fn: |world, entity| {
                    Some(FieldValue::Float(
                        world
                            .get::<renzora_scene_api::SpriteSheet>(entity)
                            .map(|s| s.hframes)
                            .unwrap_or(1) as f32,
                    ))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        let h = (v.round().max(1.0)) as u32;
                        if let Some(mut s) = world.get_mut::<renzora_scene_api::SpriteSheet>(entity) {
                            s.hframes = h;
                        } else {
                            world.entity_mut(entity).insert(renzora_scene_api::SpriteSheet {
                                hframes: h,
                                vframes: 1,
                                frame: 0,
                            });
                        }
                    }
                },
            },
            FieldDef {
                name: "V Frames",
                field_type: FieldType::Int {
                    min: 1.0,
                    max: 1024.0,
                },
                get_fn: |world, entity| {
                    Some(FieldValue::Float(
                        world
                            .get::<renzora_scene_api::SpriteSheet>(entity)
                            .map(|s| s.vframes)
                            .unwrap_or(1) as f32,
                    ))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        let vf = (v.round().max(1.0)) as u32;
                        if let Some(mut s) = world.get_mut::<renzora_scene_api::SpriteSheet>(entity) {
                            s.vframes = vf;
                        } else {
                            world.entity_mut(entity).insert(renzora_scene_api::SpriteSheet {
                                hframes: 1,
                                vframes: vf,
                                frame: 0,
                            });
                        }
                    }
                },
            },
            ]),
            FieldDef {
                name: "Frame",
                field_type: FieldType::Int {
                    min: 0.0,
                    max: 1_048_576.0,
                },
                get_fn: |world, entity| {
                    Some(FieldValue::Float(
                        world
                            .get::<renzora_scene_api::SpriteSheet>(entity)
                            .map(|s| s.frame)
                            .unwrap_or(0) as f32,
                    ))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        let f = (v.round().max(0.0)) as u32;
                        if let Some(mut s) = world.get_mut::<renzora_scene_api::SpriteSheet>(entity) {
                            s.frame = f;
                        } else {
                            world.entity_mut(entity).insert(renzora_scene_api::SpriteSheet {
                                hframes: 1,
                                vframes: 1,
                                frame: f,
                            });
                        }
                    }
                },
            },
            // The drawn size in world units. It used to be reachable only by
            // dragging the viewport handles, which cannot hit an exact pixel
            // size: a 16x28 character frame came out 100x100 from the Sprite
            // preset, stretched, with no way to type the right numbers.
            // Written to `Sprite::custom_size` and to its saved mirror together.
            FieldDef {
                name: "Width",
                field_type: FieldType::Float {
                    speed: 1.0,
                    min: 0.0,
                    max: 100_000.0,
                },
                get_fn: |world, entity| sprite_size(world, entity).map(|s| FieldValue::Float(s.x)),
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(w) = val {
                        let h = sprite_size(world, entity).map_or(w, |s| s.y);
                        set_sprite_size(world, entity, Vec2::new(w.max(0.0), h));
                    }
                },
            },
            FieldDef {
                name: "Height",
                field_type: FieldType::Float {
                    speed: 1.0,
                    min: 0.0,
                    max: 100_000.0,
                },
                get_fn: |world, entity| sprite_size(world, entity).map(|s| FieldValue::Float(s.y)),
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(h) = val {
                        let w = sprite_size(world, entity).map_or(h, |s| s.x);
                        set_sprite_size(world, entity, Vec2::new(w, h.max(0.0)));
                    }
                },
            },
            // One click to pixel-exact: the size of one sheet cell, or of the
            // whole image when there is no grid. Hidden until the image has
            // loaded, since before then there is no size to fit to.
            FieldDef {
                name: "Fit to Frame",
                field_type: FieldType::Button { icon: "frame-corners" },
                get_fn: |world, entity| {
                    if frame_size(world, entity).is_some() {
                        None
                    } else {
                        Some(FieldValue::Bool(false))
                    }
                },
                set_fn: |world, entity, _| {
                    if let Some(size) = frame_size(world, entity) {
                        set_sprite_size(world, entity, size);
                    }
                },
            },
            // Mirror the sprite about its axes: a pure render-side flip, so
            // unlike a negative Transform scale it doesn't mirror children,
            // colliders, or gizmos. Flip, tint and draw mode live in the saved
            // `SpriteLook`, which the engine copies onto `Sprite`; writing
            // `Sprite` directly, as these once did, was lost on save.
            FieldDef {
                name: "Flip X",
                field_type: FieldType::Bool,
                get_fn: |world, entity| Some(FieldValue::Bool(sprite_look(world, entity).flip_x)),
                set_fn: |world, entity, val| {
                    if let FieldValue::Bool(b) = val {
                        edit_sprite_look(world, entity, |l| l.flip_x = b);
                    }
                },
            },
            FieldDef {
                name: "Flip Y",
                field_type: FieldType::Bool,
                get_fn: |world, entity| Some(FieldValue::Bool(sprite_look(world, entity).flip_y)),
                set_fn: |world, entity, val| {
                    if let FieldValue::Bool(b) = val {
                        edit_sprite_look(world, entity, |l| l.flip_y = b);
                    }
                },
            },
            // Multiplies the image, alpha included: fade a sprite out, tint a
            // hit flash, darken a background layer.
            FieldDef {
                name: "Tint",
                field_type: FieldType::ColorRgba,
                get_fn: |world, entity| Some(FieldValue::ColorRgba(sprite_look(world, entity).tint)),
                set_fn: |world, entity, val| {
                    if let FieldValue::ColorRgba(c) = val {
                        edit_sprite_look(world, entity, |l| l.tint = c);
                    }
                },
            },
            // How the image fills the sprite's Width/Height: stretched, as a
            // nine-slice (corners keep their size; panels, frames, platforms),
            // or repeated (floors, walls, backgrounds).
            FieldDef {
                name: "Draw Mode",
                field_type: FieldType::Enum { options: &["Stretch", "9-Slice", "Tile"] },
                get_fn: |world, entity| {
                    let label = match sprite_look(world, entity).mode {
                        renzora_scene_api::SpriteDrawMode::Stretch => "Stretch",
                        renzora_scene_api::SpriteDrawMode::NineSlice => "9-Slice",
                        renzora_scene_api::SpriteDrawMode::Tile => "Tile",
                    };
                    Some(FieldValue::Enum(label.to_string()))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Enum(label) = val {
                        let mode = match label.as_str() {
                            "9-Slice" => renzora_scene_api::SpriteDrawMode::NineSlice,
                            "Tile" => renzora_scene_api::SpriteDrawMode::Tile,
                            _ => renzora_scene_api::SpriteDrawMode::Stretch,
                        };
                        edit_sprite_look(world, entity, |l| l.mode = mode);
                    }
                },
            },
            // Shown only in the mode that reads it.
            FieldDef {
                name: "Slice Border",
                field_type: FieldType::Float { speed: 0.25, min: 0.0, max: 4096.0 },
                get_fn: |world, entity| {
                    let look = sprite_look(world, entity);
                    (look.mode == renzora_scene_api::SpriteDrawMode::NineSlice)
                        .then_some(FieldValue::Float(look.slice_border))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        edit_sprite_look(world, entity, |l| l.slice_border = v.max(0.0));
                    }
                },
            },
            FieldDef {
                name: "Tile Scale",
                field_type: FieldType::Float { speed: 0.01, min: 0.01, max: 100.0 },
                get_fn: |world, entity| {
                    let look = sprite_look(world, entity);
                    (look.mode == renzora_scene_api::SpriteDrawMode::Tile)
                        .then_some(FieldValue::Float(look.tile_scale))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        edit_sprite_look(world, entity, |l| l.tile_scale = v.max(0.01));
                    }
                },
            },
            // Y-sort, merged in like the sheet grid. The switch heads a group
            // and adds/removes the `YSort` component; the two fields under it
            // only read once it's on (`get_fn` gives None and hides them
            // otherwise). The engine's `apply_y_sort` system owns the actual
            // Z writes.
            FieldDef::toggle_group(FieldDef {
                name: "Y Sort",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    Some(FieldValue::Bool(
                        world.get::<renzora_scene_api::YSort>(entity).is_some(),
                    ))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Bool(b) = val {
                        if b {
                            if world.get::<renzora_scene_api::YSort>(entity).is_none() {
                                world
                                    .entity_mut(entity)
                                    .insert(renzora_scene_api::YSort::default());
                            }
                        } else {
                            world.entity_mut(entity).remove::<renzora_scene_api::YSort>();
                        }
                    }
                },
            }, vec![
            // Where the sort point sits relative to the sprite center. A tall
            // prop wants its trunk/feet, i.e. roughly -half_height.
            FieldDef {
                name: "Sort Offset",
                field_type: FieldType::Float {
                    speed: 1.0,
                    min: -100_000.0,
                    max: 100_000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<renzora_scene_api::YSort>(entity)
                        .map(|y| FieldValue::Float(y.offset))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut y) = world.get_mut::<renzora_scene_api::YSort>(entity) {
                            y.offset = v;
                        }
                    }
                },
            },
            // No "Z Base": 2D draws in Hierarchy order and Y Sort sorts within
            // the entity's group, so a Z band no longer decides anything.
            ]),
        ],
    }
}

// Sprite-sheet frame cropping (`renzora_scene_api::SpriteSheet`): slice the bound
// texture into an hframes × vframes grid and show one cell. Merged into the
// Sprite Image section above; the `frame` field is the one users animate from
// the animation panel (it shows up in the Add Property picker via reflection).

// The entity id (`Name`), its label colour and its icon used to be a "ID"
// component section here. They are not components you can add or remove, so
// they now render as the inspector's fixed entity header instead — see
// `renzora_inspector::native::build_entity_header`, which owns the same
// sanitize-and-deduplicate rule for the id that this section did.

fn transform_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "transform",
        display_name: "Transform",
        icon: "arrows-out-cardinal",
        category: "object",
        has_fn: |world, entity| world.get::<Transform>(entity).is_some(),
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Position",
                field_type: FieldType::Vec3 { speed: 0.1 },
                get_fn: |world, entity| {
                    world
                        .get::<Transform>(entity)
                        .map(|t| FieldValue::Vec3(t.translation.into()))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Vec3(v) = val {
                        if let Some(mut t) = world.get_mut::<Transform>(entity) {
                            t.translation = Vec3::from(v);
                        }
                    }
                },
            },
            FieldDef {
                name: "Rotation",
                field_type: FieldType::Vec3 { speed: 0.5 },
                get_fn: |world, entity| {
                    let t = world.get::<Transform>(entity)?;
                    // Prefer the typed-Euler cache (so the field holds 0..360+ and
                    // the middle axis doesn't snap at 90°); fall back to deriving
                    // from the quaternion when something else moved the entity.
                    let cache = world.get::<renzora_animation_api::EditorEulerCache>(entity);
                    let deg = renzora_animation_api::rotation_euler_deg(t.rotation, cache, "transform");
                    Some(FieldValue::Vec3(deg.to_array()))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Vec3(v) = val {
                        let q = renzora_animation_api::cache_euler_deg(
                            world,
                            entity,
                            "transform",
                            Vec3::from_array(v),
                        );
                        if let Some(mut t) = world.get_mut::<Transform>(entity) {
                            t.rotation = q;
                        }
                    }
                },
            },
            FieldDef {
                name: "Scale",
                field_type: FieldType::Vec3 { speed: 0.01 },
                get_fn: |world, entity| {
                    world
                        .get::<Transform>(entity)
                        .map(|t| FieldValue::Vec3(t.scale.into()))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Vec3(v) = val {
                        if let Some(mut t) = world.get_mut::<Transform>(entity) {
                            t.scale = Vec3::from(v);
                        }
                    }
                },
            },
        ],
    }
}

// A whole "Visibility" section for one boolean was the clearest case of the
// same thing: it is now the eye toggle in the entity header.

/// One field on a light, read and written straight through.
///
/// The shadow settings are a dozen fields that differ only in which light and
/// which field they touch. `FieldDef` takes plain function pointers, which
/// cannot capture the field, so this writes the two closures out per use.
macro_rules! light_field {
    ($light:ty, $name:literal, $field:ident, $speed:expr, $min:expr, $max:expr) => {
        FieldDef {
            name: $name,
            field_type: FieldType::Float {
                speed: $speed,
                min: $min,
                max: $max,
            },
            get_fn: |world, entity| world.get::<$light>(entity).map(|l| FieldValue::Float(l.$field)),
            set_fn: |world, entity, val| {
                if let FieldValue::Float(v) = val {
                    if let Some(mut l) = world.get_mut::<$light>(entity) {
                        l.$field = v;
                    }
                }
            },
        }
    };
    ($light:ty, $name:literal, $field:ident, Bool) => {
        FieldDef {
            name: $name,
            field_type: FieldType::Bool,
            get_fn: |world, entity| world.get::<$light>(entity).map(|l| FieldValue::Bool(l.$field)),
            set_fn: |world, entity, val| {
                if let FieldValue::Bool(v) = val {
                    if let Some(mut l) = world.get_mut::<$light>(entity) {
                        l.$field = v;
                    }
                }
            },
        }
    };
}

fn directional_light_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "directional_light",
        display_name: "Directional Light",
        icon: "sun",
        category: "lighting",
        has_fn: |world, entity| world.get::<DirectionalLight>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(DirectionalLight::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<DirectionalLight>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Illuminance",
                field_type: FieldType::Float {
                    speed: 100.0,
                    min: 0.0,
                    max: 200_000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<DirectionalLight>(entity)
                        .map(|l| FieldValue::Float(l.illuminance))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<DirectionalLight>(entity) {
                            l.illuminance = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Color",
                field_type: FieldType::Color,
                get_fn: |world, entity| {
                    world.get::<DirectionalLight>(entity).map(|l| {
                        let c = l.color.to_srgba();
                        FieldValue::Color([c.red, c.green, c.blue])
                    })
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Color([r, g, b]) = val {
                        if let Some(mut l) = world.get_mut::<DirectionalLight>(entity) {
                            l.color = Color::srgb(r, g, b);
                        }
                    }
                },
            },
            // On a Sun the two switches are the Sun card's: showing them on
            // both cards of one entity read as two settings. Shadows is a
            // group, though, whose settings are this card's alone, so on a Sun
            // it stays as a plain header (a non-`Bool` read) rather than going.
            // Contact Shadows has nothing under it here and simply goes.
            FieldDef {
                name: "Shadows",
                field_type: FieldType::Group { fields: directional_shadow_fields() },
                get_fn: |world, entity| {
                    if world.get::<renzora_world_api::Sun>(entity).is_some() {
                        return Some(FieldValue::ReadOnly(String::new()));
                    }
                    world
                        .get::<DirectionalLight>(entity)
                        .map(|l| FieldValue::Bool(l.shadow_maps_enabled))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Bool(v) = val {
                        if let Some(mut l) = world.get_mut::<DirectionalLight>(entity) {
                            l.shadow_maps_enabled = v;
                        }
                        // A `Sun` rewrites this flag from its own copy whenever
                        // the Sun changes, which would quietly undo the edit.
                        if let Some(mut sun) = world.get_mut::<renzora_world_api::Sun>(entity) {
                            sun.shadows_enabled = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Contact Shadows",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    if world.get::<renzora_world_api::Sun>(entity).is_some() {
                        return None;
                    }
                    world
                        .get::<DirectionalLight>(entity)
                        .map(|l| FieldValue::Bool(l.contact_shadows_enabled))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Bool(v) = val {
                        if let Some(mut l) = world.get_mut::<DirectionalLight>(entity) {
                            l.contact_shadows_enabled = v;
                        }
                        if let Some(mut sun) = world.get_mut::<renzora_world_api::Sun>(entity) {
                            sun.contact_shadows = v;
                        }
                    }
                },
            },
        ],
    }
}

/// What the Directional Light card's Shadows group holds: softness, the two
/// biases, and the cascades in a group of their own.
fn directional_shadow_fields() -> Vec<FieldDef> {
    vec![
            FieldDef {
                // One field for Bevy's `Option`: 0 is off (`None`, hard shadows),
                // anything above is the light's size. A separate on/off switch
                // would have to remember a size while off, and nothing stores one.
                name: "Soft Shadow Size",
                field_type: FieldType::Float {
                    speed: 0.01,
                    min: 0.0,
                    max: 10.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<DirectionalLight>(entity)
                        .map(|l| FieldValue::Float(l.soft_shadow_size.unwrap_or(0.0)))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<DirectionalLight>(entity) {
                            l.soft_shadow_size = (v > 0.0).then_some(v);
                        }
                    }
                },
            },
            light_field!(DirectionalLight, "Shadow Depth Bias", shadow_depth_bias, 0.001, 0.0, 1.0),
            light_field!(DirectionalLight, "Shadow Normal Bias", shadow_normal_bias, 0.01, 0.0, 10.0),
            FieldDef::group("Cascades", vec![
            FieldDef {
                name: "Shadow Cascades",
                field_type: FieldType::Int { min: 1.0, max: 4.0 },
                get_fn: |world, entity| {
                    cascade_layout(world, entity).map(|c| FieldValue::Float(c.count as f32))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        edit_cascades(world, entity, |c| c.count = v.round() as usize);
                    }
                },
            },
            FieldDef {
                name: "Shadow Distance",
                field_type: FieldType::Float {
                    speed: 1.0,
                    min: 1.0,
                    max: 10_000.0,
                },
                get_fn: |world, entity| {
                    cascade_layout(world, entity).map(|c| FieldValue::Float(c.maximum))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        edit_cascades(world, entity, |c| c.maximum = v);
                    }
                },
            },
            FieldDef {
                name: "First Cascade Distance",
                field_type: FieldType::Float {
                    speed: 0.1,
                    min: 0.1,
                    max: 1000.0,
                },
                get_fn: |world, entity| {
                    cascade_layout(world, entity).map(|c| FieldValue::Float(c.first))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        edit_cascades(world, entity, |c| c.first = v);
                    }
                },
            },
            FieldDef {
                name: "Cascade Blend",
                field_type: FieldType::Float {
                    speed: 0.01,
                    min: 0.0,
                    max: 0.95,
                },
                get_fn: |world, entity| {
                    cascade_layout(world, entity).map(|c| FieldValue::Float(c.overlap))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        edit_cascades(world, entity, |c| c.overlap = v);
                    }
                },
            },
            ]),
    ]
}

/// Bevy caps a directional light at four shadow cascades.
const MAX_CASCADES: usize = 4;

/// The settings a [`CascadeShadowConfig`] is built from, read back out of it.
///
/// Bevy keeps only the result, the far distance of each cascade, and not the
/// builder that produced it. So an edit recovers the other settings from those
/// distances, changes one, and builds the whole layout again.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CascadeLayout {
    count: usize,
    minimum: f32,
    first: f32,
    maximum: f32,
    overlap: f32,
}

impl CascadeLayout {
    fn read(config: &CascadeShadowConfig) -> Self {
        let defaults = CascadeShadowConfigBuilder::default();
        let count = config.bounds.len().clamp(1, MAX_CASCADES);
        let maximum = config.bounds.last().copied().unwrap_or(defaults.maximum_distance);
        // With one cascade its only bound is the maximum, and the first-cascade
        // distance it was built with is gone. Fall back to Bevy's default, so
        // raising the count again spreads the cascades sensibly instead of
        // stacking them all at the far end.
        let first = if count > 1 {
            config.bounds[0]
        } else {
            defaults.first_cascade_far_bound.min(maximum)
        };
        Self {
            count,
            minimum: config.minimum_distance,
            first,
            maximum,
            overlap: config.overlap_proportion,
        }
    }

    /// Build the layout, clamped so Bevy's builder assertions cannot fire. They
    /// panic, and a drag that pushes the first cascade past the shadow distance
    /// would otherwise take the editor down with it.
    fn build(self) -> CascadeShadowConfig {
        let minimum = self.minimum.max(0.0);
        let maximum = self.maximum.max(minimum + 0.01);
        CascadeShadowConfigBuilder {
            num_cascades: self.count.clamp(1, MAX_CASCADES),
            minimum_distance: minimum,
            maximum_distance: maximum,
            first_cascade_far_bound: self.first.clamp(minimum + 0.01, maximum),
            overlap_proportion: self.overlap.clamp(0.0, 0.95),
        }
        .build()
    }
}

fn cascade_layout(world: &World, entity: Entity) -> Option<CascadeLayout> {
    world.get::<CascadeShadowConfig>(entity).map(CascadeLayout::read)
}

fn edit_cascades(world: &mut World, entity: Entity, edit: impl FnOnce(&mut CascadeLayout)) {
    let Some(mut layout) = cascade_layout(world, entity) else {
        return;
    };
    edit(&mut layout);
    let built = layout.build();
    if let Some(mut config) = world.get_mut::<CascadeShadowConfig>(entity) {
        *config = built;
    }
}

fn point_light_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "point_light",
        display_name: "Point Light",
        icon: "lightbulb",
        category: "lighting",
        has_fn: |world, entity| world.get::<PointLight>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(PointLight::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<PointLight>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Color",
                field_type: FieldType::Color,
                get_fn: |world, entity| {
                    world.get::<PointLight>(entity).map(|l| {
                        let c = l.color.to_srgba();
                        FieldValue::Color([c.red, c.green, c.blue])
                    })
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Color([r, g, b]) = val {
                        if let Some(mut l) = world.get_mut::<PointLight>(entity) {
                            l.color = Color::srgb(r, g, b);
                        }
                    }
                },
            },
            FieldDef {
                name: "Intensity",
                field_type: FieldType::Float {
                    speed: 100.0,
                    min: 0.0,
                    max: 10_000_000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<PointLight>(entity)
                        .map(|l| FieldValue::Float(l.intensity))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<PointLight>(entity) {
                            l.intensity = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Range",
                field_type: FieldType::Float {
                    speed: 0.1,
                    min: 0.0,
                    max: 1000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<PointLight>(entity)
                        .map(|l| FieldValue::Float(l.range))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<PointLight>(entity) {
                            l.range = v;
                        }
                    }
                },
            },
            light_field!(PointLight, "Radius", radius, 0.01, 0.0, 100.0),
            // The switch heads the group; the map's tuning folds under it.
            FieldDef::toggle_group(
                light_field!(PointLight, "Shadows", shadow_maps_enabled, Bool),
                vec![
                    light_field!(PointLight, "Soft Shadows", soft_shadows_enabled, Bool),
                    light_field!(PointLight, "Shadow Depth Bias", shadow_depth_bias, 0.001, 0.0, 1.0),
                    light_field!(PointLight, "Shadow Normal Bias", shadow_normal_bias, 0.01, 0.0, 10.0),
                    light_field!(PointLight, "Shadow Near Plane", shadow_map_near_z, 0.01, 0.001, 10.0),
                ],
            ),
            light_field!(PointLight, "Contact Shadows", contact_shadows_enabled, Bool),
        ],
    }
}

fn rect_light_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "rect_light",
        display_name: "Rect Light",
        icon: "square",
        category: "lighting",
        has_fn: |world, entity| world.get::<RectLight>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(RectLight::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<RectLight>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Color",
                field_type: FieldType::Color,
                get_fn: |world, entity| {
                    world.get::<RectLight>(entity).map(|l| {
                        let c = l.color.to_srgba();
                        FieldValue::Color([c.red, c.green, c.blue])
                    })
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Color([r, g, b]) = val {
                        if let Some(mut l) = world.get_mut::<RectLight>(entity) {
                            l.color = Color::srgb(r, g, b);
                        }
                    }
                },
            },
            FieldDef {
                name: "Intensity",
                field_type: FieldType::Float {
                    speed: 100.0,
                    min: 0.0,
                    max: 10_000_000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<RectLight>(entity)
                        .map(|l| FieldValue::Float(l.intensity))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<RectLight>(entity) {
                            l.intensity = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Range",
                field_type: FieldType::Float {
                    speed: 0.1,
                    min: 0.0,
                    max: 1000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<RectLight>(entity)
                        .map(|l| FieldValue::Float(l.range))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<RectLight>(entity) {
                            l.range = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Width",
                field_type: FieldType::Float {
                    speed: 0.05,
                    min: 0.0,
                    max: 1000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<RectLight>(entity)
                        .map(|l| FieldValue::Float(l.width))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<RectLight>(entity) {
                            l.width = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Height",
                field_type: FieldType::Float {
                    speed: 0.05,
                    min: 0.0,
                    max: 1000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<RectLight>(entity)
                        .map(|l| FieldValue::Float(l.height))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<RectLight>(entity) {
                            l.height = v;
                        }
                    }
                },
            },
        ],
    }
}

fn spot_light_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "spot_light",
        display_name: "Spot Light",
        icon: "flashlight",
        category: "lighting",
        has_fn: |world, entity| world.get::<SpotLight>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(SpotLight::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<SpotLight>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Color",
                field_type: FieldType::Color,
                get_fn: |world, entity| {
                    world.get::<SpotLight>(entity).map(|l| {
                        let c = l.color.to_srgba();
                        FieldValue::Color([c.red, c.green, c.blue])
                    })
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Color([r, g, b]) = val {
                        if let Some(mut l) = world.get_mut::<SpotLight>(entity) {
                            l.color = Color::srgb(r, g, b);
                        }
                    }
                },
            },
            FieldDef {
                name: "Intensity",
                field_type: FieldType::Float {
                    speed: 100.0,
                    min: 0.0,
                    max: 10_000_000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<SpotLight>(entity)
                        .map(|l| FieldValue::Float(l.intensity))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<SpotLight>(entity) {
                            l.intensity = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Range",
                field_type: FieldType::Float {
                    speed: 0.1,
                    min: 0.0,
                    max: 1000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<SpotLight>(entity)
                        .map(|l| FieldValue::Float(l.range))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<SpotLight>(entity) {
                            l.range = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Inner Angle",
                field_type: FieldType::Float {
                    speed: 0.01,
                    min: 0.0,
                    max: 1.57,
                },
                get_fn: |world, entity| {
                    world
                        .get::<SpotLight>(entity)
                        .map(|l| FieldValue::Float(l.inner_angle))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<SpotLight>(entity) {
                            l.inner_angle = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Outer Angle",
                field_type: FieldType::Float {
                    speed: 0.01,
                    min: 0.0,
                    max: 1.57,
                },
                get_fn: |world, entity| {
                    world
                        .get::<SpotLight>(entity)
                        .map(|l| FieldValue::Float(l.outer_angle))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<SpotLight>(entity) {
                            l.outer_angle = v;
                        }
                    }
                },
            },
            light_field!(SpotLight, "Radius", radius, 0.01, 0.0, 100.0),
            FieldDef::toggle_group(
                light_field!(SpotLight, "Shadows", shadow_maps_enabled, Bool),
                vec![
                    light_field!(SpotLight, "Soft Shadows", soft_shadows_enabled, Bool),
                    light_field!(SpotLight, "Shadow Depth Bias", shadow_depth_bias, 0.001, 0.0, 1.0),
                    light_field!(SpotLight, "Shadow Normal Bias", shadow_normal_bias, 0.01, 0.0, 10.0),
                    light_field!(SpotLight, "Shadow Near Plane", shadow_map_near_z, 0.01, 0.001, 10.0),
                ],
            ),
            light_field!(SpotLight, "Contact Shadows", contact_shadows_enabled, Bool),
        ],
    }
}

fn ambient_light_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "ambient_light",
        display_name: "Ambient Light",
        icon: "sun-dim",
        category: "lighting",
        has_fn: |world, entity| world.get::<AmbientLight>(entity).is_some(),
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Color",
                field_type: FieldType::Color,
                get_fn: |world, entity| {
                    world.get::<AmbientLight>(entity).map(|l| {
                        let c = l.color.to_srgba();
                        FieldValue::Color([c.red, c.green, c.blue])
                    })
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Color([r, g, b]) = val {
                        if let Some(mut l) = world.get_mut::<AmbientLight>(entity) {
                            l.color = Color::srgb(r, g, b);
                        }
                    }
                },
            },
            FieldDef {
                name: "Brightness",
                field_type: FieldType::Float {
                    speed: 10.0,
                    min: 0.0,
                    max: 100_000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<AmbientLight>(entity)
                        .map(|l| FieldValue::Float(l.brightness))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<AmbientLight>(entity) {
                            l.brightness = v;
                        }
                    }
                },
            },
        ],
    }
}

/// Whether the entity is a scene UI node, built from its `UiMarkup`.
///
/// Its text components are rebuilt from the markup and are not saved, so the
/// generic text sections, which edit those components, would make changes that
/// look applied and are gone after a save. Ember's own sections edit the markup
/// and stand in for them.
fn is_scene_ui_node(world: &World, entity: Entity) -> bool {
    world
        .get::<renzora_ember::game_ui::components::UiMarkup>(entity)
        .is_some()
}

/// Bevy `TextFont` (the per-entity font of any text component). The fields are
/// empty — a native drawer (`renzora_inspector`, `type_id = "text_font"`) renders
/// the font picker (bound to the shared `FontRegistry`) + size.
fn text_font_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "text_font",
        display_name: "Text Font",
        icon: "text-aa",
        category: "rendering",
        has_fn: |world, entity| world.get::<TextFont>(entity).is_some() && !is_scene_ui_node(world, entity),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(TextFont::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<TextFont>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![],
    }
}

/// Bevy rich text — the styled `TextSpan` runs under a `Text` / `Text2d`. The
/// fields are empty; a native drawer (`renzora_inspector`, `type_id =
/// "text_rich"`) lists the spans with per-run text + color + add/remove. Shown
/// whenever the entity has a text component (not separately addable).
fn text_rich_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "text_rich",
        display_name: "Rich Text",
        icon: "text-t",
        category: "rendering",
        has_fn: |world, entity| {
            (world.get::<Text>(entity).is_some() || world.get::<Text2d>(entity).is_some())
                && !is_scene_ui_node(world, entity)
        },
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![],
    }
}

/// Bevy `LightProbe` — a reflection probe (bounds via Transform). Carries the
/// authored cubemap **Source** + **Intensity** (`ReflectionProbeSource`, which
/// is what persists) and the influence **Falloff**. The GPU
/// `GeneratedEnvironmentMapLight` is attached by `renzora_environment_map` only
/// once a valid cube is ready, so it's not edited directly here.
fn light_probe_entry() -> InspectorEntry {
    use renzora_scene_api::ReflectionProbeSource;
    InspectorEntry {
        type_id: "light_probe",
        display_name: "Reflection Probe",
        icon: "globe",
        category: "lighting",
        has_fn: |world, entity| world.get::<LightProbe>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world
                .entity_mut(entity)
                .insert((LightProbe::default(), ReflectionProbeSource::default()));
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<(
                LightProbe,
                ReflectionProbeSource,
                GeneratedEnvironmentMapLight,
            )>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                // Equirect `.exr`/`.hdr`/`.png` (reprojected to a POT cube) or a
                // `.ktx2`/`.dds` cube container. Stored on `ReflectionProbeSource`
                // so it persists; the GPU cube is regenerated on load.
                name: "Source (HDR / Cube)",
                field_type: FieldType::Asset {
                    extensions: vec![
                        "exr".into(),
                        "hdr".into(),
                        "png".into(),
                        "ktx2".into(),
                        "dds".into(),
                    ],
                },
                get_fn: |world, entity| {
                    let path = world
                        .get::<ReflectionProbeSource>(entity)
                        .map(|s| s.path.clone())
                        .filter(|s| !s.is_empty());
                    Some(FieldValue::Asset(path))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Asset(path) = val {
                        let intensity = world
                            .get::<ReflectionProbeSource>(entity)
                            .map(|s| s.intensity)
                            .unwrap_or(1.0);
                        world.entity_mut(entity).insert(ReflectionProbeSource {
                            path: path.unwrap_or_default(),
                            intensity,
                        });
                    }
                },
            },
            FieldDef {
                name: "Intensity",
                field_type: FieldType::Float {
                    speed: 0.05,
                    min: 0.0,
                    max: 10000.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<ReflectionProbeSource>(entity)
                        .map(|s| FieldValue::Float(s.intensity))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(f) = val {
                        if let Some(mut s) = world.get_mut::<ReflectionProbeSource>(entity) {
                            s.intensity = f;
                        }
                    }
                },
            },
            FieldDef {
                name: "Falloff",
                field_type: FieldType::Vec3 { speed: 0.01 },
                get_fn: |world, entity| {
                    world
                        .get::<LightProbe>(entity)
                        .map(|p| FieldValue::Vec3(p.falloff.to_array()))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Vec3(v) = val {
                        if let Some(mut p) = world.get_mut::<LightProbe>(entity) {
                            p.falloff = Vec3::from_array(v);
                        }
                    }
                },
            },
        ],
    }
}

/// Bevy `ParallaxCorrection` — how a reflection probe's cubemap is box-corrected.
/// `None` = infinite (no correction); `Auto` = the probe's Transform cube;
/// `Custom` = manual half-extents (editing "Half Extents" switches to Custom).
fn parallax_correction_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "parallax_correction",
        display_name: "Parallax Correction",
        icon: "bounding-box",
        category: "lighting",
        has_fn: |world, entity| world.get::<ParallaxCorrection>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(ParallaxCorrection::Auto);
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<ParallaxCorrection>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Mode",
                field_type: FieldType::Enum {
                    options: &["None", "Auto", "Custom"],
                },
                get_fn: |world, entity| {
                    world.get::<ParallaxCorrection>(entity).map(|p| {
                        FieldValue::Enum(
                            match p {
                                ParallaxCorrection::None => "None",
                                ParallaxCorrection::Auto => "Auto",
                                ParallaxCorrection::Custom(_) => "Custom",
                            }
                            .to_string(),
                        )
                    })
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Enum(s) = val {
                        // Preserve existing custom extents when re-selecting Custom.
                        let existing = world
                            .get::<ParallaxCorrection>(entity)
                            .and_then(|p| match p {
                                ParallaxCorrection::Custom(v) => Some(*v),
                                _ => None,
                            })
                            .unwrap_or(Vec3::splat(0.5));
                        let next = match s.as_str() {
                            "None" => ParallaxCorrection::None,
                            "Custom" => ParallaxCorrection::Custom(existing),
                            _ => ParallaxCorrection::Auto,
                        };
                        world.entity_mut(entity).insert(next);
                    }
                },
            },
            FieldDef {
                name: "Half Extents",
                field_type: FieldType::Vec3 { speed: 0.05 },
                get_fn: |world, entity| {
                    world.get::<ParallaxCorrection>(entity).map(|p| {
                        let v = match p {
                            ParallaxCorrection::Custom(v) => *v,
                            _ => Vec3::splat(0.5),
                        };
                        FieldValue::Vec3(v.to_array())
                    })
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Vec3(v) = val {
                        // Editing the extents implies Custom correction.
                        world
                            .entity_mut(entity)
                            .insert(ParallaxCorrection::Custom(Vec3::from_array(v)));
                    }
                },
            },
        ],
    }
}

/// Bevy `GeneratedEnvironmentMapLight` — the GPU side of a reflection probe,
/// attached automatically by `renzora_environment_map` once a valid cube is
/// ready (source + intensity are edited on the probe's `ReflectionProbeSource`,
/// not here). Shown when present so the niche `affects_lightmapped` toggle is
/// reachable; not directly addable (adding it with no cube fails GPU validation).
fn generated_environment_map_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "generated_environment_map_light",
        display_name: "Environment Map",
        icon: "image",
        category: "lighting",
        has_fn: |world, entity| world.get::<GeneratedEnvironmentMapLight>(entity).is_some(),
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![FieldDef {
            name: "Affects Lightmaps",
            field_type: FieldType::Bool,
            get_fn: |world, entity| {
                world
                    .get::<GeneratedEnvironmentMapLight>(entity)
                    .map(|g| FieldValue::Bool(g.affects_lightmapped_mesh_diffuse))
            },
            set_fn: |world, entity, val| {
                if let FieldValue::Bool(b) = val {
                    if let Some(mut g) = world.get_mut::<GeneratedEnvironmentMapLight>(entity) {
                        g.affects_lightmapped_mesh_diffuse = b;
                    }
                }
            },
        }],
    }
}

fn camera_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "camera",
        display_name: "Camera",
        icon: "video-camera",
        category: "camera",
        has_fn: |world, entity| world.get::<Camera>(entity).is_some(),
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Order",
                field_type: FieldType::Float {
                    speed: 1.0,
                    min: -100.0,
                    max: 100.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<Camera>(entity)
                        .map(|c| FieldValue::Float(c.order as f32))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut c) = world.get_mut::<Camera>(entity) {
                            c.order = v as isize;
                        }
                    }
                },
            },
            FieldDef {
                name: "Active",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    world
                        .get::<Camera>(entity)
                        .map(|c| FieldValue::Bool(c.is_active))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Bool(v) = val {
                        if let Some(mut c) = world.get_mut::<Camera>(entity) {
                            c.is_active = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Output",
                field_type: FieldType::ReadOnly,
                get_fn: |world, entity| {
                    world
                        .get::<Camera>(entity)
                        .map(|c| FieldValue::ReadOnly(format!("{:?}", c.output_mode)))
                },
                set_fn: |_, _, _| {},
            },
            FieldDef {
                name: "FOV",
                field_type: FieldType::Float {
                    speed: 0.5,
                    min: 10.0,
                    max: 170.0,
                },
                get_fn: |world, entity| {
                    world.get::<Projection>(entity).and_then(|p| match p {
                        Projection::Perspective(persp) => {
                            Some(FieldValue::Float(persp.fov.to_degrees()))
                        }
                        _ => None,
                    })
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut p) = world.get_mut::<Projection>(entity) {
                            if let Projection::Perspective(ref mut persp) = *p {
                                persp.fov = v.clamp(10.0, 170.0).to_radians();
                            }
                        }
                    }
                },
            },
            // Manual exposure — a lens attribute, alongside FOV. Reads/writes the
            // camera's `Exposure.ev100`. When Auto Exposure is enabled it overrides
            // this each frame (so this is the manual value, used when AE is off).
            FieldDef {
                name: "EV100",
                field_type: FieldType::Float {
                    speed: 0.05,
                    min: -10.0,
                    max: 20.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<bevy::camera::Exposure>(entity)
                        .map(|e| FieldValue::Float(e.ev100))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut e) = world.get_mut::<bevy::camera::Exposure>(entity) {
                            e.ev100 = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Resolution",
                field_type: FieldType::Enum {
                    options: &["Full", "Half", "Quarter"],
                },
                get_fn: |world, entity| {
                    let r = world
                        .get::<renzora_scene_api::CameraRenderResolution>(entity)
                        .map(|c| c.0)
                        .unwrap_or_default();
                    Some(FieldValue::Enum(r.label().to_string()))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Enum(label) = val {
                        let r = renzora_viewport_api::RenderResolution::from_label(&label);
                        if let Some(mut c) =
                            world.get_mut::<renzora_scene_api::CameraRenderResolution>(entity)
                        {
                            c.0 = r;
                        } else {
                            world
                                .entity_mut(entity)
                                .insert(renzora_scene_api::CameraRenderResolution(r));
                        }
                    }
                },
            },
            FieldDef {
                name: "Snap to Viewport",
                field_type: FieldType::Button {
                    icon: "frame-corners",
                },
                get_fn: |_, _| None,
                set_fn: |world, entity, _| {
                    crate::camera::snap_entity_to_editor_camera(world, entity);
                },
            },
        ],
    }
}

/// Camera angle presets. The body is a native (bevy_ui) drawer registered by
/// `renzora_inspector` (`register_native_inspector_ui("camera_presets", …)`),
/// so the fields here stay empty. Shown on any 3D camera; the `CameraPresets`
/// component is inserted lazily when the first preset is captured.
fn camera_presets_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "camera_presets",
        display_name: "Camera Presets",
        icon: "video-camera",
        category: "camera",
        has_fn: |world, entity| world.get::<Camera3d>(entity).is_some(),
        add_fn: None,
        remove_fn: None,
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: Vec::new(),
    }
}

fn environment_map_light_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "environment_map_light",
        display_name: "Environment Map",
        icon: "globe-hemisphere-east",
        category: "lighting",
        has_fn: |world, entity| world.get::<EnvironmentMapLight>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(EnvironmentMapLight {
                diffuse_map: Handle::default(),
                specular_map: Handle::default(),
                intensity: 1.0,
                rotation: Quat::IDENTITY,
                affects_lightmapped_mesh_diffuse: true,
            });
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<EnvironmentMapLight>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "Intensity",
                field_type: FieldType::Float {
                    speed: 0.01,
                    min: 0.0,
                    max: 100.0,
                },
                get_fn: |world, entity| {
                    world
                        .get::<EnvironmentMapLight>(entity)
                        .map(|l| FieldValue::Float(l.intensity))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Float(v) = val {
                        if let Some(mut l) = world.get_mut::<EnvironmentMapLight>(entity) {
                            l.intensity = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Affects Lightmapped",
                field_type: FieldType::Bool,
                get_fn: |world, entity| {
                    world
                        .get::<EnvironmentMapLight>(entity)
                        .map(|l| FieldValue::Bool(l.affects_lightmapped_mesh_diffuse))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Bool(v) = val {
                        if let Some(mut l) = world.get_mut::<EnvironmentMapLight>(entity) {
                            l.affects_lightmapped_mesh_diffuse = v;
                        }
                    }
                },
            },
            FieldDef {
                name: "Rotation",
                field_type: FieldType::Vec3 { speed: 0.5 },
                get_fn: |world, entity| {
                    let l = world.get::<EnvironmentMapLight>(entity)?;
                    // Same typed-Euler cache as Transform, but under its own key so
                    // the two rotation fields on one entity don't collide.
                    let cache = world.get::<renzora_animation_api::EditorEulerCache>(entity);
                    let deg =
                        renzora_animation_api::rotation_euler_deg(l.rotation, cache, "environment_map_light");
                    Some(FieldValue::Vec3(deg.to_array()))
                },
                set_fn: |world, entity, val| {
                    if let FieldValue::Vec3(v) = val {
                        let q = renzora_animation_api::cache_euler_deg(
                            world,
                            entity,
                            "environment_map_light",
                            Vec3::from_array(v),
                        );
                        if let Some(mut l) = world.get_mut::<EnvironmentMapLight>(entity) {
                            l.rotation = q;
                        }
                    }
                },
            },
        ],
    }
}

fn lightmap_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "lightmap",
        display_name: "Lightmap",
        icon: "image",
        category: "lighting",
        has_fn: |world, entity| world.get::<Lightmap>(entity).is_some(),
        add_fn: None,
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<Lightmap>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            FieldDef {
                name: "UV Min",
                field_type: FieldType::ReadOnly,
                get_fn: |world, entity| {
                    world.get::<Lightmap>(entity).map(|l| {
                        FieldValue::ReadOnly(format!(
                            "({:.2}, {:.2})",
                            l.uv_rect.min.x, l.uv_rect.min.y
                        ))
                    })
                },
                set_fn: |_, _, _| {},
            },
            FieldDef {
                name: "UV Max",
                field_type: FieldType::ReadOnly,
                get_fn: |world, entity| {
                    world.get::<Lightmap>(entity).map(|l| {
                        FieldValue::ReadOnly(format!(
                            "({:.2}, {:.2})",
                            l.uv_rect.max.x, l.uv_rect.max.y
                        ))
                    })
                },
                set_fn: |_, _, _| {},
            },
        ],
    }
}

fn volumetric_light_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "volumetric_light",
        display_name: "Volumetric Light",
        icon: "sun-horizon",
        category: "lighting",
        has_fn: |world, entity| world.get::<VolumetricLight>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(VolumetricLight);
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<VolumetricLight>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![FieldDef {
            name: "Info",
            field_type: FieldType::ReadOnly,
            get_fn: |world, entity| {
                world.get::<VolumetricLight>(entity).map(|_| {
                    FieldValue::ReadOnly(
                        "Enables god rays (requires VolumetricFog on camera)".to_string(),
                    )
                })
            },
            set_fn: |_, _, _| {},
        }],
    }
}

// `volumetric_fog_entry` removed -- now provided by
// `renzora_volumetric_fog::inspector_entry`, which routes settings
// from a WorldEnvironment-style source onto every active camera via
// `EffectRouting`. Keeping the direct-on-camera variant here would
// create a duplicate inspector entry with the same `type_id`.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cascade_layout_round_trips_bevys_default() {
        let config = CascadeShadowConfig::default();
        let layout = CascadeLayout::read(&config);
        let defaults = CascadeShadowConfigBuilder::default();
        assert_eq!(layout.count, defaults.num_cascades);
        assert!((layout.maximum - defaults.maximum_distance).abs() < 1e-3);
        assert!((layout.first - defaults.first_cascade_far_bound).abs() < 1e-3);
        let rebuilt = layout.build();
        assert_eq!(rebuilt.bounds, config.bounds);
        assert_eq!(rebuilt.minimum_distance, config.minimum_distance);
        assert_eq!(rebuilt.overlap_proportion, config.overlap_proportion);
    }

    /// Every setting an inspector drag can produce must build. Bevy's builder
    /// panics on an inconsistent layout, and these are the ways a user reaches
    /// one: a first cascade past the shadow distance, a near distance past the
    /// first cascade, a blend of 1, a count of zero or above the cap.
    #[test]
    fn cascade_layout_never_builds_an_invalid_config() {
        for count in [0, 1, 2, 4, 9] {
            for (minimum, first, maximum) in
                [(0.1, 500.0, 50.0), (20.0, 5.0, 100.0), (-1.0, 10.0, 0.0), (5.0, 5.0, 5.0)]
            {
                let built = CascadeLayout { count, minimum, first, maximum, overlap: 1.0 }.build();
                assert!(!built.bounds.is_empty() && built.bounds.len() <= MAX_CASCADES);
                assert!(built.bounds.windows(2).all(|w| w[0] <= w[1]), "{:?}", built.bounds);
            }
        }
    }

    #[test]
    fn going_down_to_one_cascade_and_back_spreads_them_again() {
        let one = CascadeLayout { count: 1, ..CascadeLayout::read(&CascadeShadowConfig::default()) }.build();
        let mut layout = CascadeLayout::read(&one);
        layout.count = 4;
        let four = layout.build();
        // Not all stacked at the shadow distance: the first sits well inside it.
        assert!(four.bounds[0] < four.bounds[3] * 0.5, "{:?}", four.bounds);
    }
}
