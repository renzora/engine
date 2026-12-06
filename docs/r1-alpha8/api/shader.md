# Shader API

The shader layer turns shader text into a Bevy `Shader`, whichever dialect it is written in, and checks plain WGSL for errors. Plugins that build shaders at runtime use it so they get the same treatment as the engine's own shaders.

**Crate:** `renzora_shader_api` · **Plugins and scripts:** `renzora::shader_source` and `renzora::wgsl`

## Building a shader from text

Shaders are WESL now. Older shader text written for the previous preprocessor (`#import`, `#ifdef`, `#{MATERIAL_BIND_GROUP}`) is still everywhere: older `.material` files, project `.wgsl` files, marketplace plugins. `shader()` accepts all of it, translating the old dialect to WESL on the way in, so you never have to know which dialect you were handed. Always build a shader from text with `shader()` rather than `Shader::from_wgsl`, which fails on text that carries directives. See [Shaders](/docs/r1-alpha8/rendering/shaders).

| Name | Kind | What it is |
|---|---|---|
| `renzora::shader_source::shader` | function | `shader(source, path) -> Shader`. Detects the dialect and builds the shader; legacy text is translated and its warnings are logged once. `path` names the shader in logs and, for WESL, is the module path that a relative `import super::x;` resolves against |
| `renzora::shader_source::dialect` | function | `dialect(source, path) -> Dialect`. Legacy if it uses old directives, WESL if the path ends in `.wesl` or it has an `import a::b;`, otherwise plain WGSL |
| `renzora::shader_source::Dialect` | enum | `Wgsl` (passed to the GPU as is), `Wesl` (compiled by Bevy's WESL compiler), `Legacy` (translated to WESL here) |
| `renzora::shader_source::to_wesl` | function | `to_wesl(source) -> Translation`. Legacy text translated; plain WGSL and WESL come back unchanged with no diagnostics |
| `renzora::shader_source::Translation` | struct | `source` (the WESL text), `module_name` (the old `#define_import_path`, if any), `diagnostics`. `has_errors()` |
| `renzora::shader_source::Diagnostic` | struct | One translator note: `line` (1-based, in the original text), `severity`, `message` |
| `renzora::shader_source::Severity` | enum | `Info` (translated unusually but works), `Warning` (compiles, may behave differently), `Error` (could not be translated) |
| `renzora::shader_source::report` | function | `report(path, &diagnostics)` logs warnings and errors; info notes stay quiet. `shader()` already calls it |
| `renzora::shader_source::wesl_import_files` | function | The project files a WESL shader's relative imports may live in. A shader built in memory skips Bevy's loader, so load each of these that exists and push its handle into `Shader::file_dependencies` yourself. Each import yields two candidates (`noise.wesl` and `noise/fbm.wesl`) |

```rust
use renzora::bevy::prelude::*;
use renzora::shader_source::{dialect, shader, to_wesl, Dialect};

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
```

## Checking WGSL

`renzora::wgsl` parses and validates self-contained WGSL, with the same flags and capabilities wgpu uses. "Self-contained" means no imports and no directives: a shader that imports anything needs a composer, not this.

| Name | Kind | What it is |
|---|---|---|
| `renzora::wgsl::check` | function | `check(source) -> Result<Module, String>`: parse and validate, with the compiler's own error text rendered against your source. The usual entry point |
| `renzora::wgsl::parse` | function | Parse WGSL into a naga module |
| `renzora::wgsl::validate` | function | Validate a parsed module the way wgpu will |

`parse` and `validate` take and return `naga` types (`Module`, `ModuleInfo`, the error types), and `naga` itself is not re-exported to plugins. A plugin can call `check` and read its `String` error without naming any of them; to use `parse` or `validate` directly it would need its own `naga` dependency of the same version as the engine's.

```rust
use renzora::wgsl::check;

fn validate_wgsl(source: &str) {
    match check(source) {
        Ok(_) => {}
        Err(message) => eprintln!("{message}"),
    }
}
```

## For engine crates

Engine crates depend on the layer directly, `renzora_shader_api = { path = "../api/renzora_shader_api" }`, and write `renzora_shader_api::shader_source::shader` and `renzora_shader_api::wgsl::check`. Material types are a separate layer; see the [Material API](/docs/r1-alpha8/api/material).

Every path on this page is compiled by `crates/shared/renzora_sdk/tests/api_shader.rs`.
