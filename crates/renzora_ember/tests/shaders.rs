//! Compile the markup shape shader without a GPU.
//!
//! A WESL mistake only surfaces when the pipeline is built, as shaped boxes
//! that silently never draw and one log line. This compiles `shape.wesl` the
//! way the UI material pipeline does, with the material validator's compiler.
//!
//! The one library it imports, `bevy_ui_render::ui_vertex_output`, is
//! registered by Bevy's UI render plugin, which a headless app does not have,
//! so the test registers that file itself under the same import path. It
//! imports nothing of its own.

use bevy::prelude::*;
use bevy::shader::Shader;
use renzora_shader::material::validate::ShaderValidator;

const SHADER: &str = include_str!("../src/markup/shape.wesl");
const UI_VERTEX_OUTPUT: &str =
    include_str!("../../../bevy/crates/bevy_ui_render/src/ui_vertex_output.wesl");

#[test]
fn the_shape_shader_compiles() {
    let mut shaders = Assets::<Shader>::default();
    let mut library = Shader::from_wesl(UI_VERTEX_OUTPUT, "bevy_ui_render/ui_vertex_output.wesl");
    library.import_path = bevy::shader::ShaderImport::Custom("bevy_ui_render::ui_vertex_output".into());
    shaders.add(library);

    let validator = ShaderValidator::new(&shaders);
    assert!(validator.has_module("bevy_ui_render::ui_vertex_output"));
    if let Err(error) = validator.check_module("renzora_ember::markup::shape", SHADER, &[], &[]) {
        panic!("{error}");
    }
    // The same compile has to reject a mistake, or the pass above proves nothing.
    let broken = SHADER.replace("fn corner(i: i32)", "fn corner(i: i32, j: i32)");
    assert!(validator.check_module("renzora_ember::markup::shape", &broken, &[], &[]).is_err());
}
