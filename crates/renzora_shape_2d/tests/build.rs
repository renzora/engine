//! A shape in a running app gets the mesh that draws it and the outline the
//! picker hits, keeps them in step with edits, and loses them with the shape.

use bevy::prelude::*;
use renzora_scene_api::{Node2d, PickBounds2d, PickOutline2d};
use renzora_shape_2d::{Shape2d, Shape2dPlugin};

fn app() -> App {
    renzora_test_harness::headless_app_with(|app| {
        app.add_plugins(Shape2dPlugin);
    })
}

#[test]
fn a_shape_is_built_kept_in_step_and_cleared() {
    let mut app = app();
    let shape = app.world_mut().spawn(Shape2d { size: Vec2::new(40.0, 20.0), ..default() }).id();
    app.update();

    let e = app.world().entity(shape);
    assert!(e.contains::<Node2d>(), "a shape is a 2D node");
    let mesh = e.get::<Mesh2d>().expect("a built shape has a mesh").0.clone();
    assert_eq!(e.get::<PickOutline2d>().map(|o| o.0.len()), Some(4));
    assert_eq!(e.get::<PickBounds2d>().map(|b| b.half_extents), Some(Vec2::new(20.0, 10.0)));
    let triangles = app.world().resource::<Assets<Mesh>>().get(&mesh).and_then(|m| m.indices()).map(|i| i.len() / 3);
    assert_eq!(triangles, Some(2));

    // An edit rebuilds into the same mesh asset, not a new one per change.
    app.world_mut().get_mut::<Shape2d>(shape).unwrap().size = Vec2::new(80.0, 20.0);
    app.update();
    let e = app.world().entity(shape);
    assert_eq!(e.get::<Mesh2d>().map(|m| m.0.id()), Some(mesh.id()));
    assert_eq!(e.get::<PickBounds2d>().map(|b| b.half_extents), Some(Vec2::new(40.0, 10.0)));

    app.world_mut().entity_mut(shape).remove::<Shape2d>();
    app.update();
    let e = app.world().entity(shape);
    assert!(!e.contains::<Mesh2d>() && !e.contains::<PickOutline2d>() && !e.contains::<PickBounds2d>());
}

#[test]
fn a_copy_gets_its_own_mesh() {
    let mut app = app();
    let first = app.world_mut().spawn(Shape2d::default()).id();
    app.update();
    // A duplicate made by copying components carries the original's handle.
    let handle = app.world().get::<Mesh2d>(first).unwrap().clone();
    let copy = app.world_mut().spawn((Shape2d::default(), handle)).id();
    app.update();
    let id = |e| app.world().get::<Mesh2d>(e).unwrap().0.id();
    assert_ne!(id(first), id(copy));
}
