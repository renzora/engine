//! Compile the shape shader without a GPU.
//!
//! A WESL mistake only surfaces when the pipeline is built, as shapes that
//! silently never draw and one log line. This compiles it the way the 2D
//! material pipeline does, against Bevy's own shader libraries, under each
//! output define the pipeline can set. Same approach as `renzora_particles`'
//! shader test.

use bevy::prelude::*;
use bevy::shader::Shader;
use renzora_shader::material::validate::{library_count, ShaderValidator};

const SHADER: &str = include_str!("../src/shape2d.wesl");
const BACKDROP: &str = include_str!("../src/backdrop.wesl");

const REQUIRED_LIBRARIES: [&str; 10] = [
    "bevy_core_pipeline::fullscreen_vertex_shader",
    "bevy_sprite_render::mesh2d::vertex_output",
    "bevy_sprite_render::mesh2d::view_bindings",
    "bevy_pbr::render::forward_io",
    "bevy_pbr::render::mesh_view_bindings",
    "bevy_pbr::render::pbr_functions",
    "bevy_pbr::render::pbr_types",
    "bevy_pbr::render::mesh_types",
    "bevy_core_pipeline::tonemapping",
    "bevy_render::color_operations",
];

fn validator() -> ShaderValidator {
    let mut app = renzora_test_harness::headless_app();
    // Settled means the library count has held for some frames and some wall
    // time: the libraries arrive on the IO pool, not per frame.
    const SETTLE: std::time::Duration = std::time::Duration::from_millis(300);
    let mut last = 0;
    let mut stable = 0;
    let mut since = std::time::Instant::now();
    for _ in 0..5000 {
        app.update();
        let n = library_count(app.world().resource::<Assets<Shader>>());
        if n != last {
            last = n;
            stable = 0;
            since = std::time::Instant::now();
            continue;
        }
        stable += 1;
        if stable >= 3 && since.elapsed() >= SETTLE {
            let v = ShaderValidator::new(app.world().resource::<Assets<Shader>>());
            if REQUIRED_LIBRARIES.iter().all(|m| v.has_module(m)) {
                return v;
            }
        }
    }
    let v = ShaderValidator::new(app.world().resource::<Assets<Shader>>());
    let missing: Vec<&str> = REQUIRED_LIBRARIES.iter().copied().filter(|m| !v.has_module(m)).collect();
    panic!("Bevy's shader libraries never all arrived; missing {missing:?}");
}

#[test]
fn the_shape_shader_compiles() {
    let validator = validator();
    let mut failures = Vec::new();
    // A shape's mesh always carries vertex colours (its layer data), so the
    // pipeline always sets `VERTEX_COLORS`.
    for flags in [
        &["VERTEX_COLORS"][..],
        &["VERTEX_COLORS", "TONEMAP_IN_SHADER"],
        &["VERTEX_COLORS", "SRGB_OUTPUT"],
        &["VERTEX_COLORS", "OKLAB_OUTPUT"],
        &["VERTEX_COLORS", "TONEMAP_IN_SHADER", "SRGB_OUTPUT"],
        // Drawn in 3D (`ShapeMaterial3d`): the 3D mesh pipeline names the uv
        // `VERTEX_UVS_A` and always passes the world position.
        &["SHAPE_3D", "VERTEX_COLORS", "VERTEX_UVS", "VERTEX_UVS_A", "VERTEX_POSITIONS", "VERTEX_NORMALS"],
        &["SHAPE_3D", "VERTEX_COLORS", "VERTEX_UVS", "VERTEX_UVS_A", "VERTEX_POSITIONS", "VERTEX_NORMALS", "TONEMAP_IN_SHADER"],
        &["SHAPE_3D", "SHAPE_LIT", "VERTEX_COLORS", "VERTEX_UVS", "VERTEX_UVS_A", "VERTEX_POSITIONS", "VERTEX_NORMALS"],
    ] {
        // `MATERIAL_BIND_GROUP` comes from the validator, as from the pipeline.
        if let Err(error) = validator.check_module("renzora_shape_2d::shape2d", SHADER, flags, &[]) {
            failures.push(format!("{flags:?}:\n{error}"));
        }
    }
    // The frosted-glass downsample (`backdrop.rs`), a plain fullscreen pass.
    if let Err(error) = validator.check_module("renzora_shape_2d::backdrop", BACKDROP, &[], &[]) {
        failures.push(format!("backdrop.wesl:\n{error}"));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}
