//! Every path and example on docs/r1-alpha8/api/shader.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::bevy::prelude::*;

use renzora::shader_source::{
    dialect, report, shader, to_wesl, wesl_import_files, Diagnostic, Dialect, Severity, Translation,
};
use renzora::wgsl::{check, parse, validate};

fn build(mut shaders: ResMut<Assets<Shader>>) {
    let source = "#import bevy_pbr::forward_io::VertexOutput\n\
                  @fragment fn fragment(in: VertexOutput) -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
    let handle: Handle<Shader> = shaders.add(shader(source, "my_plugin/glow.wgsl"));
}

fn translate(source: &str) {
    if dialect(source, "glow.wgsl") == Dialect::Legacy {
        let t = to_wesl(source);
        if t.has_errors() {
            for d in &t.diagnostics {
                eprintln!("line {}: {}", d.line, d.message);
            }
        }
    }
}

fn validate_wgsl(source: &str) {
    match check(source) {
        Ok(_) => {}
        Err(message) => eprintln!("{message}"),
    }
}

#[test]
fn every_documented_path_resolves() {}
