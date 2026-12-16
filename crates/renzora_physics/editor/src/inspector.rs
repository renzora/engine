//! Inspector entries for physics components.
//!
//! Registered by [`PhysicsEditorPlugin`](crate::PhysicsEditorPlugin) when the
//! editor bundle is present.

use bevy::prelude::*;
use renzora_ui::reactive::Rx;
use renzora_ui::UiInteraction;
use renzora_editor_api::InspectorEntry;

use renzora_physics::{
    CoefficientCombine, ColliderEditMode, CollisionShapeData, CollisionShapeType, PhysicsBodyData, PhysicsBodyType,
};

/// Register all physics inspector entries, spawn presets, icons, and observers via `AppEditorExt`.
/// Queue `root` and every descendant with a `Mesh3d` (lacking a collision
/// shape) into `ColliderStampQueue`. A background system drains it a batch
/// per frame so the hierarchy panel can show a live progress bar.
fn stamp_mesh_colliders_on_descendants(world: &mut World, root: Entity) {
    let mut stack = vec![root];
    let mut targets: Vec<Entity> = Vec::new();
    while let Some(e) = stack.pop() {
        let has_mesh = world.entity(e).contains::<bevy::prelude::Mesh3d>();
        let has_shape = world.entity(e).contains::<CollisionShapeData>();
        if has_mesh && !has_shape {
            targets.push(e);
        }
        if let Some(children) = world.get::<bevy::prelude::Children>(e) {
            for c in children.iter() {
                stack.push(c);
            }
        }
    }
    let total = targets.len();
    if total == 0 {
        renzora_log_api::console_warn("Physics", "No descendant mesh entities found to stamp");
        return;
    }
    if let Some(mut queue) = world.get_resource_mut::<crate::ColliderStampQueue>() {
        queue.root = Some(root);
        queue.total = total;
        queue.remaining = targets;
    }
    renzora_log_api::console_info(
        "Physics",
        format!("Queued {} entities for mesh collider stamping", total),
    );
}

/// Remove `PhysicsBodyData` + `CollisionShapeData` from `root` and every
/// descendant that currently has them. The physics backend drops its own
/// bodies and colliders when those components go.
fn strip_colliders_on_descendants(world: &mut World, root: Entity) {
    let mut stack = vec![root];
    let mut targets: Vec<Entity> = Vec::new();
    while let Some(e) = stack.pop() {
        let has_body = world.entity(e).contains::<PhysicsBodyData>();
        let has_shape = world.entity(e).contains::<CollisionShapeData>();
        if has_body || has_shape {
            targets.push(e);
        }
        if let Some(children) = world.get::<bevy::prelude::Children>(e) {
            for c in children.iter() {
                stack.push(c);
            }
        }
    }
    let count = targets.len();
    for e in &targets {
        world
            .entity_mut(*e)
            .remove::<PhysicsBodyData>()
            .remove::<CollisionShapeData>()
            .remove::<renzora_physics::RuntimePhysics>();
        let mut cmds = world.commands();
        renzora_physics::despawn_physics_components(&mut cmds, *e);
    }
    // Clear any pending stamp queue entries that reference the just-stripped root
    // so a strip immediately after a stamp doesn't keep adding components.
    if let Some(mut queue) = world.get_resource_mut::<crate::ColliderStampQueue>() {
        queue.remaining.retain(|e| !targets.contains(e));
        if queue.remaining.is_empty() {
            queue.root = None;
            queue.total = 0;
        }
    }
    renzora_log_api::console_success(
        "Physics",
        format!("Stripped colliders from {} descendant entities", count),
    );
}

pub fn register_physics_inspectors(app: &mut App) {
    // Auto-insert default collider on new MeshPrimitive entities: noted by the
    // observer, decided by the system once the frame's loads have finished.
    app.init_resource::<PendingShapeColliders>()
        .add_observer(auto_insert_collider_for_shape)
        .add_systems(PostUpdate, apply_default_shape_colliders);
    use renzora_editor_api::{AppEditorExt, EntityPreset};

    app.register_inspector(physics_body_entry())
        .inspector_reads::<PhysicsBodyData>("physics_body")
        .register_inspector(collision_shape_entry())
        .inspector_reads::<CollisionShapeData>("collision_shape")
        // The axle dropdowns' options walk the children, but those are the
        // section's own signature; every field value reads `Vehicle` alone.
        .register_inspector(crate::vehicle_inspector::vehicle_entry())
        .inspector_reads::<renzora_physics_api::vehicle::Vehicle>("vehicle");
    // Native (bevy_ui) inspector drawers.
    app.register_native_inspector_ui("physics_body", physics_body_native);
    app.register_native_inspector_ui("collision_shape", collision_shape_native);
    app.add_systems(
        bevy::prelude::Update,
        (edit_collider_click, stamp_strip_click)
            .in_set(renzora_ui::UiInteractionReactions)
            .run_if(bevy::prelude::in_state(renzora_project_api::SplashState::Editor)),
    );

    // No shelf or strip entry for Edit Collider. It is the Collision Shape
    // component's own row, and that component is on screen exactly when there is
    // a collider to edit — a second copy on a tool surface would be one toggle
    // with two homes, which is what the terrain tooling has just been untangled
    // from.

    // Spawn presets
    app.register_entity_preset(EntityPreset {
        id: "rigid_body",
        display_name: "Rigid Body",
        icon: "cube",
        category: "physics",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("RigidBody3D"),
                    Transform::default(),
                    PhysicsBodyData::default(),
                    CollisionShapeData::default(),
                ))
                .id()
        },
    });
    app.register_entity_preset(EntityPreset {
        id: "static_body",
        display_name: "Static Body",
        icon: "cube",
        category: "physics",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("StaticBody3D"),
                    Transform::default(),
                    PhysicsBodyData::static_body(),
                    CollisionShapeData::default(),
                ))
                .id()
        },
    });
    app.register_entity_preset(EntityPreset {
        id: "kinematic_body",
        display_name: "Kinematic Body",
        icon: "cube",
        category: "physics",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("KinematicBody3D"),
                    Transform::default(),
                    PhysicsBodyData::kinematic_body(),
                    CollisionShapeData::default(),
                ))
                .id()
        },
    });
    app.register_entity_preset(EntityPreset {
        id: "box_collider",
        display_name: "Box Collider",
        icon: "bounding-box",
        category: "physics",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("BoxShape3D"),
                    Transform::default(),
                    PhysicsBodyData::static_body(),
                    CollisionShapeData::default(),
                ))
                .id()
        },
    });
    app.register_entity_preset(EntityPreset {
        id: "sphere_collider",
        display_name: "Sphere Collider",
        icon: "globe-hemisphere-east",
        category: "physics",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("SphereShape3D"),
                    Transform::default(),
                    PhysicsBodyData::static_body(),
                    CollisionShapeData::sphere(0.5),
                ))
                .id()
        },
    });
    app.register_entity_preset(EntityPreset {
        id: "capsule_collider",
        display_name: "Capsule Collider",
        icon: "pill",
        category: "physics",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("CapsuleShape3D"),
                    Transform::default(),
                    PhysicsBodyData::static_body(),
                    CollisionShapeData::capsule(0.5, 0.5),
                ))
                .id()
        },
    });
    app.register_entity_preset(EntityPreset {
        id: "cylinder_collider",
        display_name: "Cylinder Collider",
        icon: "cylinder",
        category: "physics",
        spawn_fn: |world| {
            world
                .spawn((
                    Name::new("CylinderShape3D"),
                    Transform::default(),
                    PhysicsBodyData::static_body(),
                    CollisionShapeData::cylinder(0.5, 0.5),
                ))
                .id()
        },
    });
}

/// Map a shape ID to a default collision shape for auto-physics on spawned meshes.
pub fn default_collider_for_shape(id: &str) -> Option<CollisionShapeData> {
    Some(match id {
        "cube" => CollisionShapeData::cuboid(Vec3::splat(0.5)),
        "sphere" => CollisionShapeData::sphere(0.5),
        "cylinder" => CollisionShapeData::cylinder(0.5, 0.5),
        "capsule" => CollisionShapeData::capsule(0.5, 0.25),
        "cone" => CollisionShapeData::cylinder(0.5, 0.5),
        "plane" => CollisionShapeData::cuboid(Vec3::new(0.5, 0.001, 0.5)),
        "wall" => CollisionShapeData::cuboid(Vec3::new(0.5, 1.0, 0.05)),
        "pillar" => CollisionShapeData::cylinder(0.15, 1.0),
        "corner" => CollisionShapeData::cuboid(Vec3::new(0.5, 0.5, 0.5)),

        // ── Shapes whose point IS their surface ──────────────────────────
        //
        // A primitive here is not an approximation, it is a different object.
        // `stairs` was a solid unit cuboid: scaled to a 6 x 13.6 x 14 flight it
        // gave a 13.6 m vertical wall at the bottom step and a flat lid
        // floating over the treads, so a staircase could be neither walked up
        // nor jumped onto and the parkour probe read one ledge, too high to
        // mantle, where six climbable ones were drawn. Every shape below had
        // the same kind of hole: a ramp was a flat slab, a doorway was a solid
        // panel filling its own opening, a pipe and a funnel and a torus were
        // solid, and a hemisphere's collider sank half a sphere below the floor
        // it was standing on.
        //
        // The trade-off is real and worth stating: a trimesh is heavier than a
        // primitive, and avian trimeshes are hollow, which makes them a poor
        // fit for a *dynamic* body. These are level-building blocks and are
        // static in practice; anything spun up as a dynamic prop should be
        // given a primitive by hand in the inspector, which is exactly what the
        // shape dropdown is for.
        "stairs" => CollisionShapeData::mesh(),
        "spiral_stairs" => CollisionShapeData::mesh(),
        "ramp" => CollisionShapeData::mesh(),
        "wedge" => CollisionShapeData::mesh(),
        "quarter_pipe" => CollisionShapeData::mesh(),
        "pyramid" => CollisionShapeData::mesh(),
        "prism" => CollisionShapeData::mesh(),
        "half_cylinder" => CollisionShapeData::mesh(),
        "hemisphere" => CollisionShapeData::mesh(),
        "l_shape" => CollisionShapeData::mesh(),
        "t_shape" => CollisionShapeData::mesh(),
        "cross_shape" => CollisionShapeData::mesh(),
        "curved_wall" => CollisionShapeData::mesh(),
        "doorway" => CollisionShapeData::mesh(),
        "window_wall" => CollisionShapeData::mesh(),
        "pipe" => CollisionShapeData::mesh(),
        "ring" => CollisionShapeData::mesh(),
        "torus" => CollisionShapeData::mesh(),
        "funnel" => CollisionShapeData::mesh(),
        "gutter" => CollisionShapeData::mesh(),

        // Second-wave shapes. The few that are genuinely box- or drum-like
        // and likely to be knocked about as dynamic props (a crate, a barrel)
        // get a primitive; everything else is level geometry with holes,
        // steps or overhangs a primitive would fill in, so it gets its mesh.
        "rounded_cube" | "beveled_block" | "crate" => CollisionShapeData::cuboid(Vec3::splat(0.5)),
        "barrel" => CollisionShapeData::cylinder(0.43, 0.55),
        "disc" => CollisionShapeData::cylinder(0.5, 0.025),
        "tetrahedron" | "octahedron" | "dodecahedron" | "icosahedron" | "star_prism"
        | "ellipsoid" | "hex_prism" | "domed_cylinder" | "step_block" | "inner_corner_wedge"
        | "outer_corner_wedge" | "slope_2_1" | "rounded_edge_block" | "gear" | "frame"
        | "column" | "gable_roof" | "hip_roof" | "dome_shell" | "archway"
        | "crenellated_wall" | "railing" | "fence" | "window_frame" | "door_frame"
        | "wall_corner" | "floor_tile" | "balcony" | "l_stairs" | "u_stairs" | "curved_ramp"
        | "ladder" | "slab_stairs" | "pipe_elbow" | "pipe_tee" | "pipe_cross" | "pipe_flange"
        | "channel_bend" | "spring" | "torus_knot" | "platform" | "bridge" | "bench"
        | "table" | "pedestal" | "rock" | "sign_post" | "lamp_post" => CollisionShapeData::mesh(),
        _ => return None,
    })
}

// ── Physics Body ────────────────────────────────────────────────────────────

fn physics_body_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "physics_body",
        display_name: "Physics Body",
        icon: "cube",
        category: "physics",
        has_fn: |world, entity| world.get::<PhysicsBodyData>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(PhysicsBodyData::default());
            // A body without any collider does nothing, so adding one from the
            // inspector also drops in a default shape (auto-fit sizes it to the
            // mesh AABB next frame). Skipped when the entity or a descendant
            // already carries a shape — compound bodies keep shapes on children.
            if !subtree_has_collision_shape(&Rx::new(&*world), entity) {
                world.entity_mut(entity).insert(CollisionShapeData::default());
            }
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<PhysicsBodyData>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![],
    }
}

/// True if `root` or any descendant carries a `CollisionShapeData`.
fn subtree_has_collision_shape(world: &Rx, root: Entity) -> bool {
    let mut stack = vec![root];
    while let Some(e) = stack.pop() {
        if world.get::<CollisionShapeData>(e).is_some() {
            return true;
        }
        if let Some(kids) = world.get::<Children>(e) {
            stack.extend(kids.iter());
        }
    }
    false
}

/// Native (bevy_ui / ember) drawer for `PhysicsBodyData` — mirrors the inspector layout.
fn physics_body_native(world: &mut World, entity: Entity) -> Entity {
    use renzora_ui::font::ui_font;
    use renzora_ui::inspector::{inspector_body, inspector_row};
    use renzora_ui::reactive::tracked::bind_2way;
    use renzora_ui::theme::{rgb, text_muted};
    use renzora_ui::widgets::{drag_value, dropdown, DragRange};

    let Some(b) = world.get::<PhysicsBodyData>(entity) else {
        return world.spawn(Node::default()).id();
    };
    let (bt_idx, mass, grav, lin, ang) = (
        match b.body_type {
            PhysicsBodyType::RigidBody => 0usize,
            PhysicsBodyType::StaticBody => 1,
            PhysicsBodyType::KinematicBody => 2,
        },
        b.mass,
        b.gravity_scale,
        b.linear_damping,
        b.angular_damping,
    );

    inspector_body(world, move |commands, fonts| {
        let col = commands
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                padding: UiRect::all(Val::Px(2.0)),
                ..default()
            })
            .id();
        let mut rows: Vec<Entity> = Vec::new();

        // Body Type dropdown.
        let dd = dropdown(commands, fonts, &["Rigid Body", "Static Body", "Kinematic Body"], bt_idx);
        bind_2way(
            commands,
            dd,
            move |w| match w.get::<PhysicsBodyData>(entity).map(|b| b.body_type) {
                Some(PhysicsBodyType::StaticBody) => 1usize,
                Some(PhysicsBodyType::KinematicBody) => 2,
                _ => 0,
            },
            move |w, v: &usize| {
                let kind = match v {
                    1 => PhysicsBodyType::StaticBody,
                    2 => PhysicsBodyType::KinematicBody,
                    _ => PhysicsBodyType::RigidBody,
                };
                edit_body(w, entity, |b| b.body_type = kind);
                seal(w);
            },
        );
        rows.push(inspector_row(commands, &fonts.ui, "Body Type", dd));

        // Numeric fields (label, init, step, min, max, get, set).
        let float_row =
            |commands: &mut Commands, fonts: &renzora_ui::font::EmberFonts, label: &'static str, init: f32, step: f32, min: f32, max: f32, get: fn(&PhysicsBodyData) -> f32, set: fn(&mut PhysicsBodyData, f32)| {
                let dv = drag_value(commands, &fonts.ui, "", (210, 210, 220), init, step);
                commands.entity(dv).insert(DragRange { min, max });
                bind_2way(
                    commands,
                    dv,
                    move |w| w.get::<PhysicsBodyData>(entity).map(get).unwrap_or(0.0),
                    move |w, v: &f32| edit_body(w, entity, |b| set(b, *v)),
                );
                inspector_row(commands, &fonts.ui, label, dv)
            };
        rows.push(float_row(commands, fonts, "Mass", mass, 0.1, 0.001, f32::MAX, |b| b.mass, |b, v| b.mass = v));
        rows.push(float_row(commands, fonts, "Gravity Scale", grav, 0.05, -10.0, 10.0, |b| b.gravity_scale, |b, v| b.gravity_scale = v));
        rows.push(float_row(commands, fonts, "Linear Damping", lin, 0.01, 0.0, 100.0, |b| b.linear_damping, |b, v| b.linear_damping = v));
        rows.push(float_row(commands, fonts, "Angular Damping", ang, 0.01, 0.0, 100.0, |b| b.angular_damping, |b, v| b.angular_damping = v));

        // Continuous collision detection, for bodies fast enough to pass
        // through a thin wall in one step.
        let ccd = renzora_ui::widgets::toggle_switch(commands, false);
        bind_2way(
            commands,
            ccd,
            move |w| w.get::<PhysicsBodyData>(entity).map(|b| b.ccd).unwrap_or(false),
            move |w, v: &bool| {
                let v = *v;
                edit_body(w, entity, |b| b.ccd = v);
                seal(w);
            },
        );
        rows.push(inspector_row(commands, &fonts.ui, "Continuous (CCD)", ccd));

        // Dominance is a small integer; the drag value rounds what it writes.
        rows.push(float_row(commands, fonts, "Dominance", 0.0, 0.1, -127.0, 127.0, |b| b.dominance as f32, |b, v| {
            b.dominance = v.round().clamp(-127.0, 127.0) as i8;
        }));
        // Zero is no limit, which is what a fresh body has.
        rows.push(float_row(commands, fonts, "Max Speed", 0.0, 0.1, 0.0, f32::MAX, |b| b.max_linear_speed, |b, v| b.max_linear_speed = v));
        rows.push(float_row(commands, fonts, "Max Spin", 0.0, 0.1, 0.0, f32::MAX, |b| b.max_angular_speed, |b, v| b.max_angular_speed = v));

        let toggle_row = |commands: &mut Commands, fonts: &renzora_ui::font::EmberFonts, label: &'static str, get: fn(&PhysicsBodyData) -> bool, set: fn(&mut PhysicsBodyData, bool)| {
            let t = renzora_ui::widgets::toggle_switch(commands, false);
            bind_2way(
                commands,
                t,
                move |w| w.get::<PhysicsBodyData>(entity).map(get).unwrap_or(false),
                move |w, v: &bool| {
                    let v = *v;
                    edit_body(w, entity, |b| set(b, v));
                    seal(w);
                },
            );
            inspector_row(commands, &fonts.ui, label, t)
        };
        rows.push(toggle_row(commands, fonts, "Never Sleep", |b| b.never_sleep, |b, v| b.never_sleep = v));

        // The mass overrides: a toggle to take over from the colliders, and
        // the value itself shown only while it is on. Turning one on starts
        // from a value that changes nothing visible (the middle, unit moments)
        // rather than from zero, which for inertia would mean "the colliders'".
        let vec3_row = |commands: &mut Commands, fonts: &renzora_ui::font::EmberFonts, label: &'static str, get: fn(&PhysicsBodyData) -> Option<Vec3>, set: fn(&mut PhysicsBodyData, Vec3)| {
            const AXES: [(&str, (u8, u8, u8)); 3] = [("X", (230, 90, 90)), ("Y", (130, 200, 90)), ("Z", (90, 150, 230))];
            let group = commands.spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(4.0), flex_grow: 1.0, min_width: Val::Px(0.0), ..default() }).id();
            let mut kids = Vec::new();
            for (i, (ax, axc)) in AXES.iter().enumerate() {
                let dv = drag_value(commands, &fonts.ui, ax, *axc, 0.0, 0.01);
                bind_2way(
                    commands,
                    dv,
                    move |w| w.get::<PhysicsBodyData>(entity).and_then(get).map_or(0.0, |v| v[i]),
                    move |w, v: &f32| {
                        edit_body(w, entity, |b| {
                            let mut cur = get(b).unwrap_or_default();
                            cur[i] = *v;
                            set(b, cur);
                        })
                    },
                );
                kids.push(dv);
            }
            commands.entity(group).add_children(&kids);
            let row = inspector_row(commands, &fonts.ui, label, group);
            renzora_ui::reactive::tracked::bind_display(commands, row, move |w| {
                w.get::<PhysicsBodyData>(entity).and_then(get).is_some()
            });
            row
        };
        rows.push(toggle_row(commands, fonts, "Custom Center", |b| b.center_of_mass.is_some(), |b, on| {
            b.center_of_mass = on.then_some(Vec3::ZERO);
        }));
        rows.push(vec3_row(commands, fonts, "Center of Mass", |b| b.center_of_mass, |b, v| b.center_of_mass = Some(v)));
        rows.push(toggle_row(commands, fonts, "Custom Inertia", |b| b.inertia.is_some(), |b, on| {
            b.inertia = on.then_some(Vec3::ONE);
        }));
        rows.push(vec3_row(commands, fonts, "Inertia", |b| b.inertia, |b, v| b.inertia = Some(v)));

        commands.entity(col).add_children(&rows);

        // "Lock Axes" sub-header + the two grouped X/Y/Z checkbox rows.
        let header = commands
            .spawn((
                Text::new("Lock Axes"),
                ui_font(&fonts.ui, 11.0),
                TextColor(rgb(text_muted())),
                Node { margin: UiRect::new(Val::Px(2.0), Val::ZERO, Val::Px(4.0), Val::Px(2.0)), ..default() },
            ))
            .id();
        let trans = lock_row(commands, fonts, entity, "Translation", false);
        let rot = lock_row(commands, fonts, entity, "Rotation", true);
        commands.entity(col).add_children(&[header, trans, rot]);

        col
    })
}

/// One "Lock Axes" row: a label + three X/Y/Z checkboxes bound to the body's
/// translation- or rotation-lock flags.
fn lock_row(commands: &mut Commands, fonts: &renzora_ui::font::EmberFonts, entity: Entity, label: &str, rotation: bool) -> Entity {
    use renzora_ui::font::ui_font;
    use renzora_ui::inspector::inspector_row;
    use renzora_ui::reactive::tracked::bind_2way;
    use renzora_ui::theme::{rgb, text_muted};
    use renzora_ui::widgets::checkbox;

    let group = commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            flex_grow: 1.0,
            ..default()
        })
        .id();
    let mut cells: Vec<Entity> = Vec::new();
    for axis in 0..3usize {
        // Initial value is corrected by the two-way binding on the first frame.
        let cb = checkbox(commands, false);
        bind_2way(
            commands,
            cb,
            move |w| read_lock(w, entity, rotation, axis),
            move |w, v: &bool| write_lock(w, entity, rotation, axis, *v),
        );
        let txt = commands
            .spawn((
                Text::new(["X", "Y", "Z"][axis]),
                ui_font(&fonts.ui, 10.0),
                TextColor(rgb(text_muted())),
            ))
            .id();
        let cell = commands
            .spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(3.0), ..default() })
            .id();
        commands.entity(cell).add_children(&[cb, txt]);
        cells.push(cell);
    }
    commands.entity(group).add_children(&cells);
    inspector_row(commands, &fonts.ui, label, group)
}

fn read_lock(w: &Rx, e: Entity, rotation: bool, axis: usize) -> bool {
    w.get::<PhysicsBodyData>(e)
        .map(|b| {
            if rotation {
                [b.lock_rotation_x, b.lock_rotation_y, b.lock_rotation_z][axis]
            } else {
                [b.lock_translation_x, b.lock_translation_y, b.lock_translation_z][axis]
            }
        })
        .unwrap_or(false)
}

fn write_lock(w: &mut World, e: Entity, rotation: bool, axis: usize, v: bool) {
    edit_body(w, e, |b| {
        if rotation {
            match axis {
                0 => b.lock_rotation_x = v,
                1 => b.lock_rotation_y = v,
                _ => b.lock_rotation_z = v,
            }
        } else {
            match axis {
                0 => b.lock_translation_x = v,
                1 => b.lock_translation_y = v,
                _ => b.lock_translation_z = v,
            }
        }
    });
    seal(w);
}

/// Every edit the Physics Body card makes goes through here, as the Collision
/// Shape card's do through [`edit_shape`], so each is one undo step: a scrub
/// of one number shares a merge key and is one step, and a toggle or dropdown
/// seals its own.
fn edit_body(w: &mut World, entity: Entity, edit: impl FnOnce(&mut PhysicsBodyData)) {
    let Some(before) = w.get::<PhysicsBodyData>(entity).cloned() else { return };
    let mut after = before.clone();
    edit(&mut after);
    if after == before {
        return;
    }
    if let Some(mut b) = w.get_mut::<PhysicsBodyData>(entity) {
        *b = after.clone();
    }
    fn restore(w: &mut World, snap: &(Entity, PhysicsBodyData)) {
        if let Some(mut b) = w.get_mut::<PhysicsBodyData>(snap.0) {
            *b = snap.1.clone();
        }
    }
    let ctx = renzora_undo::active_context(w);
    renzora_undo::record(
        w,
        ctx,
        Box::new(renzora_undo::SnapshotCmd {
            label: "Physics Body".to_string(),
            before: (entity, before),
            after: (entity, after),
            restore,
            merge_key: Some(format!("physics-body-{entity}")),
        }),
    );
}

/// End the current undo step, so a click is not merged into the next scrub.
fn seal(w: &mut World) {
    let ctx = renzora_undo::active_context(w);
    renzora_undo::seal(w, &ctx);
}

// ── Collision Shape ─────────────────────────────────────────────────────────

fn collision_shape_entry() -> InspectorEntry {
    InspectorEntry {
        type_id: "collision_shape",
        display_name: "Collision Shape",
        icon: "bounding-box",
        category: "physics",
        has_fn: |world, entity| world.get::<CollisionShapeData>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world
                .entity_mut(entity)
                .insert(CollisionShapeData::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<CollisionShapeData>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![],
    }
}

// ── Collision Shape native drawer ───────────────────────────────────────────

#[derive(Component)]
struct EditColliderBtn;
#[derive(Component)]
struct StampBtn {
    entity: Entity,
}
#[derive(Component)]
struct StripBtn {
    entity: Entity,
}

fn edit_active(w: &Rx) -> bool {
    w.get_resource::<ColliderEditMode>().map(|c| c.active).unwrap_or(false)
}

/// Every edit the Collision Shape card makes goes through here, so it is one
/// undo step. Before this none of the card's fields reached the undo stack,
/// the shape dropdown included. A scrub of one number sends a write per frame;
/// they share a merge key, so the scrub is one step, and the gesture seal
/// between separate scrubs keeps those apart.
fn edit_shape(w: &mut World, entity: Entity, edit: impl FnOnce(&mut CollisionShapeData)) {
    let Some(before) = w.get::<CollisionShapeData>(entity).cloned() else { return };
    let mut after = before.clone();
    edit(&mut after);
    if after == before {
        return;
    }
    if let Some(mut s) = w.get_mut::<CollisionShapeData>(entity) {
        *s = after.clone();
    }
    fn restore(w: &mut World, snap: &(Entity, CollisionShapeData)) {
        if let Some(mut s) = w.get_mut::<CollisionShapeData>(snap.0) {
            *s = snap.1.clone();
        }
    }
    let ctx = renzora_undo::active_context(w);
    renzora_undo::record(
        w,
        ctx,
        Box::new(renzora_undo::SnapshotCmd {
            label: "Collision Shape".to_string(),
            before: (entity, before),
            after: (entity, after),
            restore,
            merge_key: Some(format!("collision-shape-{entity}")),
        }),
    );
}

fn shape_of(w: &Rx, e: Entity) -> Option<CollisionShapeType> {
    w.get::<CollisionShapeData>(e).map(|s| s.shape_type)
}

/// Native (ember) drawer for `CollisionShapeData` — mirrors `collision_shape_ui`:
/// the Edit/Stamp/Strip buttons, the shape dropdown, the per-shape parameters
/// (shown/hidden by shape type), and offset/friction/restitution/sensor.
fn collision_shape_native(world: &mut World, entity: Entity) -> Entity {
    use renzora_ui::font::{icon_text, ui_font};
    use renzora_ui::inspector::{inspector_body, inspector_row};
    use renzora_ui::reactive::tracked::{bind_2way, bind_bg, bind_display, bind_text};
    use renzora_ui::theme::{accent, card_bg, rgb, text_muted, text_primary};
    use renzora_ui::widgets::{drag_value, dropdown, toggle_switch, DragRange};

    let Some(s) = world.get::<CollisionShapeData>(entity) else {
        return world.spawn(Node::default()).id();
    };
    let shape_idx = match s.shape_type {
        CollisionShapeType::Box => 0usize,
        CollisionShapeType::Sphere => 1,
        CollisionShapeType::Capsule => 2,
        CollisionShapeType::Cylinder => 3,
        CollisionShapeType::Mesh => 4,
        CollisionShapeType::Polygon => 5,
    };

    inspector_body(world, move |commands, fonts| {
        let col = commands
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                padding: UiRect::all(Val::Px(2.0)),
                ..default()
            })
            .id();

        let float_row = |commands: &mut Commands, fonts: &renzora_ui::font::EmberFonts, label: &'static str, speed: f32, min: f32, max: f32, get: fn(&CollisionShapeData) -> f32, set: fn(&mut CollisionShapeData, f32)| {
            let dv = drag_value(commands, &fonts.ui, "", (210, 210, 220), 0.0, speed);
            commands.entity(dv).insert(DragRange { min, max });
            bind_2way(
                commands,
                dv,
                move |w| w.get::<CollisionShapeData>(entity).map(get).unwrap_or(0.0),
                move |w, v: &f32| edit_shape(w, entity, |s| set(s, *v)),
            );
            inspector_row(commands, &fonts.ui, label, dv)
        };

        let vec3_row = |commands: &mut Commands, fonts: &renzora_ui::font::EmberFonts, label: &'static str, speed: f32, get: fn(&CollisionShapeData) -> Vec3, set: fn(&mut CollisionShapeData, Vec3)| {
            const AXES: [(&str, (u8, u8, u8)); 3] = [("X", (230, 90, 90)), ("Y", (130, 200, 90)), ("Z", (90, 150, 230))];
            let group = commands.spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(4.0), flex_grow: 1.0, min_width: Val::Px(0.0), ..default() }).id();
            let mut kids = Vec::new();
            for (i, (ax, axc)) in AXES.iter().enumerate() {
                let dv = drag_value(commands, &fonts.ui, ax, *axc, 0.0, speed);
                bind_2way(
                    commands,
                    dv,
                    move |w| w.get::<CollisionShapeData>(entity).map(|s| get(s)[i]).unwrap_or(0.0),
                    move |w, v: &f32| {
                        edit_shape(w, entity, |s| {
                            let mut cur = get(s);
                            cur[i] = *v;
                            set(s, cur);
                        })
                    },
                );
                kids.push(dv);
            }
            commands.entity(group).add_children(&kids);
            inspector_row(commands, &fonts.ui, label, group)
        };

        // Edit Collider toggle button (active highlight + Edit/Editing… label).
        let edit_btn = commands
            .spawn((
                Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(5.0), padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)), border_radius: BorderRadius::all(Val::Px(4.0)), ..default() },
                BackgroundColor(rgb(card_bg())),
                UiInteraction::default(),
                EditColliderBtn,
                Name::new("edit-collider-btn"),
            ))
            .id();
        let edit_ic = icon_text(commands, &fonts.phosphor, "pencil-simple", text_primary(), 12.0);
        let edit_lbl = commands.spawn((Text::new("Edit"), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_primary())))).id();
        bind_text(commands, edit_lbl, |w| if edit_active(w) { "Editing\u{2026}" } else { "Edit" }.to_string());
        commands.entity(edit_btn).add_children(&[edit_ic, edit_lbl]);
        bind_bg(commands, edit_btn, |w| if edit_active(w) { rgb(accent()) } else { rgb(card_bg()) });
        let r_edit = inspector_row(commands, &fonts.ui, "Edit Collider", edit_btn);

        // Apply to children: Stamp / Strip.
        let action_button = |commands: &mut Commands, fonts: &renzora_ui::font::EmberFonts, icon: &str, label: &str| {
            let btn = commands
                .spawn((
                    Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(4.0), padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)), border_radius: BorderRadius::all(Val::Px(4.0)), ..default() },
                    BackgroundColor(rgb(card_bg())),
                    UiInteraction::default(),
                ))
                .id();
            let ic = icon_text(commands, &fonts.phosphor, icon, text_muted(), 12.0);
            let lbl = commands.spawn((Text::new(label.to_string()), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_primary())))).id();
            commands.entity(btn).add_children(&[ic, lbl]);
            btn
        };
        let apply_group = commands.spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(6.0), flex_grow: 1.0, ..default() }).id();
        let stamp = action_button(commands, fonts, "tree-structure", "Stamp");
        commands.entity(stamp).insert(StampBtn { entity });
        let strip = action_button(commands, fonts, "trash", "Strip");
        commands.entity(strip).insert(StripBtn { entity });
        commands.entity(apply_group).add_children(&[stamp, strip]);
        let r_apply = inspector_row(commands, &fonts.ui, "Apply to children", apply_group);

        // Shape dropdown.
        let dd = dropdown(commands, fonts, &["Box", "Sphere", "Capsule", "Cylinder", "Mesh", "Polygon"], shape_idx);
        bind_2way(
            commands,
            dd,
            move |w| match shape_of(w, entity) {
                Some(CollisionShapeType::Sphere) => 1usize,
                Some(CollisionShapeType::Capsule) => 2,
                Some(CollisionShapeType::Cylinder) => 3,
                Some(CollisionShapeType::Mesh) => 4,
                Some(CollisionShapeType::Polygon) => 5,
                _ => 0,
            },
            move |w, v: &usize| {
                let v = *v;
                edit_shape(w, entity, |s| {
                    s.shape_type = match v {
                        1 => CollisionShapeType::Sphere,
                        2 => CollisionShapeType::Capsule,
                        3 => CollisionShapeType::Cylinder,
                        4 => CollisionShapeType::Mesh,
                        5 => CollisionShapeType::Polygon,
                        _ => CollisionShapeType::Box,
                    };
                    if s.shape_type == CollisionShapeType::Polygon {
                        // A fresh polygon starts as the box the shape already
                        // had, so it keeps its size and has points to drag.
                        if s.points.len() < 3 {
                            s.points = s.box_outline();
                        }
                    } else {
                        // Any other shape ignores the outline; dropping it
                        // keeps it out of the saved scene. Undo brings it back.
                        s.points.clear();
                    }
                });
                // A shape switch is a step of its own, not merged into the
                // next number scrub.
                let ctx = renzora_undo::active_context(w);
                renzora_undo::seal(w, &ctx);
            },
        );
        let r_shape = inspector_row(commands, &fonts.ui, "Shape", dd);

        // Per-shape parameters (shown/hidden by shape type).
        let r_half_extents = vec3_row(commands, fonts, "Half Extents", 0.01, |s| s.half_extents, |s, v| s.half_extents = v);
        bind_display(commands, r_half_extents, move |w| matches!(shape_of(w, entity), Some(CollisionShapeType::Box)));
        let r_radius = float_row(commands, fonts, "Radius", 0.01, 0.001, f32::MAX, |s| s.radius, |s, v| s.radius = v);
        bind_display(commands, r_radius, move |w| matches!(shape_of(w, entity), Some(CollisionShapeType::Sphere | CollisionShapeType::Capsule | CollisionShapeType::Cylinder)));
        let r_half_height = float_row(commands, fonts, "Half Height", 0.01, 0.001, f32::MAX, |s| s.half_height, |s, v| s.half_height = v);
        bind_display(commands, r_half_height, move |w| matches!(shape_of(w, entity), Some(CollisionShapeType::Capsule | CollisionShapeType::Cylinder)));
        let mesh_note = commands
            .spawn((Text::new("Uses the entity's mesh as a trimesh collider."), ui_font(&fonts.ui, 10.0), TextColor(rgb(text_muted()))))
            .id();
        let r_mesh = inspector_row(commands, &fonts.ui, "", mesh_note);
        bind_display(commands, r_mesh, move |w| matches!(shape_of(w, entity), Some(CollisionShapeType::Mesh)));
        let poly_note = commands
            .spawn((
                Text::new("Edit the outline in the 2D view: drag a point, click an edge to add one, Alt+click a point to remove it."),
                ui_font(&fonts.ui, 10.0),
                TextColor(rgb(text_muted())),
            ))
            .id();
        let r_poly = inspector_row(commands, &fonts.ui, "", poly_note);
        bind_display(commands, r_poly, move |w| matches!(shape_of(w, entity), Some(CollisionShapeType::Polygon)));

        // Offset / rotation / friction / restitution / sensor / layers.
        let r_offset = vec3_row(commands, fonts, "Offset", 0.01, |s| s.offset, |s, v| s.offset = v);
        // In degrees, as the Transform inspector shows rotation.
        let r_rotation = vec3_row(
            commands,
            fonts,
            "Rotation",
            0.5,
            |s| {
                let (x, y, z) = s.rotation.to_euler(EulerRot::XYZ);
                Vec3::new(x, y, z) * (180.0 / std::f32::consts::PI)
            },
            |s, v| {
                let r = v * (std::f32::consts::PI / 180.0);
                s.rotation = Quat::from_euler(EulerRot::XYZ, r.x, r.y, r.z);
            },
        );
        // A mesh collider is the mesh itself, in place; it has no turn of its own.
        bind_display(commands, r_rotation, move |w| !matches!(shape_of(w, entity), Some(CollisionShapeType::Mesh)));
        let r_friction = float_row(commands, fonts, "Friction", 0.01, 0.0, 2.0, |s| s.friction, |s, v| s.friction = v);
        let r_restitution = float_row(commands, fonts, "Restitution", 0.01, 0.0, 2.0, |s| s.restitution, |s, v| s.restitution = v);
        let r_rolling = float_row(
            commands,
            fonts,
            "Rolling Resistance",
            0.005,
            0.0,
            1.0,
            |s| s.rolling_resistance,
            |s, v| s.rolling_resistance = v,
        );
        let r_density = float_row(commands, fonts, "Density", 0.01, 0.0, f32::MAX, |s| s.density, |s, v| s.density = v);

        // How this collider's friction and restitution meet another's.
        let combine_names: Vec<&str> = CoefficientCombine::ALL.iter().map(|c| c.label()).collect();
        let combine_row = |commands: &mut Commands, fonts: &renzora_ui::font::EmberFonts, label: &'static str, get: fn(&CollisionShapeData) -> CoefficientCombine, set: fn(&mut CollisionShapeData, CoefficientCombine)| {
            let dd = dropdown(commands, fonts, &combine_names, 0);
            bind_2way(
                commands,
                dd,
                move |w| {
                    let rule = w.get::<CollisionShapeData>(entity).map(get).unwrap_or_default();
                    CoefficientCombine::ALL.iter().position(|c| *c == rule).unwrap_or(0)
                },
                move |w, v: &usize| {
                    let rule = CoefficientCombine::ALL.get(*v).copied().unwrap_or_default();
                    edit_shape(w, entity, |s| set(s, rule));
                    let ctx = renzora_undo::active_context(w);
                    renzora_undo::seal(w, &ctx);
                },
            );
            inspector_row(commands, &fonts.ui, label, dd)
        };
        let r_friction_combine =
            combine_row(commands, fonts, "Friction Combine", |s| s.friction_combine, |s, v| s.friction_combine = v);
        let r_restitution_combine =
            combine_row(commands, fonts, "Restitution Combine", |s| s.restitution_combine, |s, v| s.restitution_combine = v);

        let sensor = toggle_switch(commands, false);
        bind_2way(
            commands,
            sensor,
            move |w| w.get::<CollisionShapeData>(entity).map(|s| s.is_sensor).unwrap_or(false),
            move |w, v: &bool| {
                let v = *v;
                edit_shape(w, entity, |s| s.is_sensor = v);
                let ctx = renzora_undo::active_context(w);
                renzora_undo::seal(w, &ctx);
            },
        );
        let r_sensor = inspector_row(commands, &fonts.ui, "Is Sensor", sensor);

        // A platform you jump up through: 2D only, so a 3D collider ignores it.
        let one_way = toggle_switch(commands, false);
        bind_2way(
            commands,
            one_way,
            move |w| w.get::<CollisionShapeData>(entity).map(|s| s.one_way).unwrap_or(false),
            move |w, v: &bool| {
                let v = *v;
                edit_shape(w, entity, |s| s.one_way = v);
                let ctx = renzora_undo::active_context(w);
                renzora_undo::seal(w, &ctx);
            },
        );
        let r_one_way = inspector_row(commands, &fonts.ui, "One-Way (2D)", one_way);

        let r_layers = layer_row(commands, fonts, entity, "Layers", |s| s.collision_layers, |s, v| s.collision_layers = v);
        let r_collides = layer_row(commands, fonts, entity, "Collides With", |s| s.collides_with, |s, v| s.collides_with = v);

        let rows = [r_edit, r_apply, r_shape, r_half_extents, r_radius, r_half_height, r_mesh, r_poly, r_offset, r_rotation, r_friction, r_restitution, r_friction_combine, r_restitution_combine, r_rolling, r_density, r_sensor, r_one_way, r_layers, r_collides];
        commands.entity(col).add_children(&rows);
        col
    })
}

/// Layers shown as checkboxes. The data holds 32; the first eight are the ones
/// a scene realistically names by hand, and the rest stay reachable from code
/// without crowding the inspector. A bit set beyond these survives editing,
/// since each box only ever flips its own bit.
const SHOWN_LAYERS: u32 = 8;

/// A row of layer checkboxes bound to one bitmask of the collision shape.
fn layer_row(
    commands: &mut Commands,
    fonts: &renzora_ui::font::EmberFonts,
    entity: Entity,
    label: &str,
    get: fn(&CollisionShapeData) -> u32,
    set: fn(&mut CollisionShapeData, u32),
) -> Entity {
    use renzora_ui::font::ui_font;
    use renzora_ui::inspector::inspector_row;
    use renzora_ui::reactive::tracked::bind_2way;
    use renzora_ui::theme::{rgb, text_muted};
    use renzora_ui::widgets::checkbox;

    let group = commands
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            flex_wrap: FlexWrap::Wrap,
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            row_gap: Val::Px(2.0),
            flex_grow: 1.0,
            min_width: Val::Px(0.0),
            ..default()
        })
        .id();
    let mut cells: Vec<Entity> = Vec::new();
    for bit in 0..SHOWN_LAYERS {
        let cb = checkbox(commands, false);
        bind_2way(
            commands,
            cb,
            move |w| w.get::<CollisionShapeData>(entity).is_some_and(|s| get(s) & (1 << bit) != 0),
            move |w, v: &bool| {
                let v = *v;
                edit_shape(w, entity, |s| {
                    let mask = get(s);
                    set(s, if v { mask | (1 << bit) } else { mask & !(1 << bit) });
                });
                let ctx = renzora_undo::active_context(w);
                renzora_undo::seal(w, &ctx);
            },
        );
        let txt = commands
            .spawn((Text::new(bit.to_string()), ui_font(&fonts.ui, 10.0), TextColor(rgb(text_muted()))))
            .id();
        let cell = commands
            .spawn(Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: Val::Px(2.0), ..default() })
            .id();
        commands.entity(cell).add_children(&[cb, txt]);
        cells.push(cell);
    }
    commands.entity(group).add_children(&cells);
    inspector_row(commands, &fonts.ui, label, group)
}

fn edit_collider_click(q: Query<&UiInteraction, (Changed<UiInteraction>, With<EditColliderBtn>)>, mut commands: Commands) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        commands.queue(|w: &mut World| {
            if let Some(mut m) = w.get_resource_mut::<ColliderEditMode>() {
                m.active = !m.active;
            }
        });
    }
}

fn stamp_strip_click(stamp: Query<(&UiInteraction, &StampBtn), Changed<UiInteraction>>, strip: Query<(&UiInteraction, &StripBtn), Changed<UiInteraction>>, mut commands: Commands) {
    for (i, b) in &stamp {
        if *i == UiInteraction::Pressed {
            let e = b.entity;
            commands.queue(move |w: &mut World| stamp_mesh_colliders_on_descendants(w, e));
        }
    }
    for (i, b) in &strip {
        if *i == UiInteraction::Pressed {
            let e = b.entity;
            commands.queue(move |w: &mut World| strip_colliders_on_descendants(w, e));
        }
    }
}

/// Shapes whose `MeshPrimitive` was just inserted, waiting for
/// [`apply_default_shape_colliders`] to decide whether they get physics.
#[derive(Resource, Default)]
pub(crate) struct PendingShapeColliders(Vec<Entity>);

/// Note a shape that may need a default static body + collider.
///
/// Only noted here, never decided. This observer also fires when a scene
/// loads, and a scene load writes an entity's components one at a time, so at
/// the moment `MeshPrimitive` lands the entity's saved `CollisionShapeData`
/// and `SceneEntityId` may not have yet. Deciding here put a Static body back
/// on every shape on every load: a collider the author had parented under a
/// moving body was pinned in place again, and one deleted on purpose came
/// back. Deferring to a queued command was not late enough either, because the
/// loader flushes commands between the components it writes.
fn auto_insert_collider_for_shape(
    trigger: On<Insert<renzora_scene_api::MeshPrimitive>>,
    mut pending: ResMut<PendingShapeColliders>,
) {
    pending.0.push(trigger.entity);
}

/// Give each noted shape a default static body + collider, if it is a fresh
/// spawn.
///
/// Runs as a system, after the load that inserted the shape has finished
/// writing every entity. An entity carrying a `SceneEntityId` (assigned only by
/// a save, so present only on something read from a file or restored from one)
/// keeps exactly the physics it was saved with, which may be none.
///
/// Nothing gets one while scripts run. The default is an authoring
/// convenience: a shape placed by hand should be something to stand on. A
/// shape a script spawns in Simulate (a bolt, a maze wall, a flock member) is
/// gameplay, and the game process, which has no editor, never gives it a
/// collider; adding one here made Simulate collide with things Play does not.
fn apply_default_shape_colliders(world: &mut World) {
    let pending = std::mem::take(&mut world.resource_mut::<PendingShapeColliders>().0);
    let scripts_running = world
        .get_resource::<renzora_project_api::play_mode::PlayModeState>()
        .is_some_and(|pm| pm.is_scripts_running() || pm.is_paused());
    if scripts_running {
        return;
    }
    for entity in pending {
        let Ok(e) = world.get_entity(entity) else {
            continue;
        };
        if e.contains::<renzora_physics_api::physics::NoDefaultCollider>() {
            world.entity_mut(entity).remove::<renzora_physics_api::physics::NoDefaultCollider>();
            continue;
        }
        if e.contains::<renzora_scene_api::SceneEntityId>()
            || e.contains::<CollisionShapeData>()
            || e.contains::<PhysicsBodyData>()
        {
            continue;
        }
        let Some(collider) = e
            .get::<renzora_scene_api::MeshPrimitive>()
            .and_then(|prim| default_collider_for_shape(&prim.0))
        else {
            continue;
        };
        world.entity_mut(entity).insert((PhysicsBodyData::static_body(), collider));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use renzora_scene_api::{MeshPrimitive, SceneEntityId};

    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<PendingShapeColliders>()
            .add_observer(auto_insert_collider_for_shape)
            .add_systems(PostUpdate, apply_default_shape_colliders);
        app
    }

    #[test]
    fn a_fresh_shape_gets_a_static_body_and_collider() {
        let mut app = app();
        let e = app.world_mut().spawn(MeshPrimitive("cube".into())).id();
        app.update();
        assert!(app.world().get::<PhysicsBodyData>(e).is_some());
        assert!(app.world().get::<CollisionShapeData>(e).is_some());
    }

    /// The way a scene load writes an entity: `MeshPrimitive` first, the rest
    /// of the saved components after it, with command flushes in between.
    #[test]
    fn a_loaded_shape_keeps_the_physics_it_was_saved_with() {
        let mut app = app();
        let world = app.world_mut();
        // Saved with no physics at all (the author removed it).
        let bare = world.spawn(MeshPrimitive("cube".into())).id();
        world.flush();
        world.entity_mut(bare).insert(SceneEntityId(7));
        // Saved with a collider but no body (it belongs to a parent's body).
        let child = world.spawn(MeshPrimitive("cube".into())).id();
        world.flush();
        world
            .entity_mut(child)
            .insert((CollisionShapeData::cuboid(Vec3::splat(0.5)), SceneEntityId(8)));
        app.update();

        assert!(app.world().get::<PhysicsBodyData>(bare).is_none(), "removed physics came back");
        assert!(app.world().get::<CollisionShapeData>(bare).is_none());
        assert!(app.world().get::<PhysicsBodyData>(child).is_none(), "a body was added under the parent's");
    }

    /// A shape spawned as decoration stays without physics, and the marker
    /// does not outlive the decision.
    #[test]
    fn a_shape_marked_no_default_collider_stays_bare() {
        use renzora_physics_api::physics::NoDefaultCollider;
        let mut app = app();
        let e = app.world_mut().spawn((MeshPrimitive("cube".into()), NoDefaultCollider)).id();
        app.update();
        assert!(app.world().get::<PhysicsBodyData>(e).is_none());
        assert!(app.world().get::<CollisionShapeData>(e).is_none());
        assert!(app.world().get::<NoDefaultCollider>(e).is_none());
    }

    /// What a script spawns in Simulate stays as the game would have it.
    #[test]
    fn a_shape_spawned_while_simulating_gets_no_physics() {
        use renzora_project_api::play_mode::{PlayModeState, PlayState};
        let mut app = app();
        app.insert_resource(PlayModeState { state: PlayState::Simulating, ..Default::default() });
        let e = app.world_mut().spawn(MeshPrimitive("cube".into())).id();
        app.update();
        assert!(app.world().get::<PhysicsBodyData>(e).is_none());
        assert!(app.world().get::<CollisionShapeData>(e).is_none());
    }
}
