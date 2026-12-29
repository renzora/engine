//! WGSL code generation from material graphs.
//!
//! Walks the graph from the output node backwards, generating WGSL code for
//! each node encountered. Produces a complete Bevy-compatible material shader.
//!
//! - [`ctx`] holds the walk's accumulated state and the primitives every node
//!   emitter is written against
//! - [`emit`] holds the emitters themselves, one module per node category
//! - [`wgsl`] is the library of helper functions and binding declarations they
//!   call by name
//! - [`shaders`] assembles the finished shader, one builder per material domain
//!
//! This file keeps the public seam: the result types, the two `compile`
//! entry points, and the line→node lookup that turns a shader compile error
//! into a pointer at the node that authored it.

use super::graph::{
    self, MaterialDomain, MaterialFunction, MaterialGraph, MaterialNode, PinValue,
};
use super::nodes;
use std::collections::HashMap;

mod ctx;
mod emit;
mod shaders;
mod tiling;
mod wgsl;

use ctx::Ctx;
use shaders::{build_pbr_shader, build_sprite_shader, build_unlit_shader, build_vegetation_vertex_shader};
use wgsl::parallax_helper_wgsl;

/// Registry of loaded material functions, keyed by function name.
/// Populated from disk by the resolver and passed to `compile()`.
pub type FunctionRegistry = HashMap<String, MaterialFunction>;

/// How many distinct named parameters one master graph can declare. Must
/// match the array size in the WGSL `SurfaceGraphParams` declaration and
/// `surface_ext::SURFACE_GRAPH_PARAM_SLOTS`. Bumping this requires updating
/// all three locations together.
pub const MAX_PARAMETER_SLOTS: usize = 32;

/// How many distinct 2D images a 3D graph can sample: the `texture_0` ..
/// `texture_15` slots of `surface_ext::SurfaceGraphExt`. A sprite has the
/// first [`MAX_SPRITE_D2_TEXTURES`] only (`SpriteGraphExt`).
pub const MAX_D2_TEXTURES: usize = 16;

/// The 2D slots a sprite material's extension declares.
pub const MAX_SPRITE_D2_TEXTURES: usize = 6;

/// Bumped whenever codegen's output changes in a way a saved material should
/// pick up. A `.material` embeds the shader it was compiled to, and the
/// resolver ignores an embedded shader stamped with an older version (see
/// `precompiled::CompiledArtifact::is_current`), compiling the graph live
/// instead.
///
/// 1: Surface shaders gained a deferred G-buffer branch.
/// 2: Surface shaders gained the virtual geometry (visibility buffer) branch.
/// 3: Sample nodes reading the same image share one 2D slot, which renumbers
///    the slots of any graph that sampled an image twice.
/// 4: Reads at the mesh UV sample with explicit gradients, so a texture on
///    virtual geometry picks its mip from the resolve pass's true UV
///    derivatives rather than from quads that span unrelated micro-triangles.
/// 5: Texture bindings record which textures are data (`linear`), so a normal
///    map in a plain image file is loaded without the sRGB decode.
pub const CODEGEN_VERSION: u32 = 5;

/// Whether a generated Surface shader can also run as the deferred G-buffer
/// pass. Read from the source rather than carried beside it, so it holds for a
/// shader embedded in a saved `.material` as well as one compiled just now;
/// the call only appears in the branch `shaders::build_pbr_shader` emits for it.
pub fn supports_deferred(fragment_shader: &str) -> bool {
    fragment_shader.contains("deferred_output(in, pbr_input)")
}

/// Whether a generated shader can also shade virtual geometry: it was compiled
/// with the visibility buffer branch `shaders::fragment_signature` emits. Read
/// from the source for the same reason as [`supports_deferred`]. A shader saved
/// by an older engine has no such branch, which is why `CODEGEN_VERSION` 2
/// makes the resolver compile those graphs live instead.
pub fn supports_virtual_geometry(fragment_shader: &str) -> bool {
    fragment_shader.contains("resolve_vertex_output(frag_coord)")
}

/// Turn a generated Surface or Unlit shader into one that writes the values it
/// computed instead of lighting them, for `surface_probe` to read back.
///
/// The three kinds of value alternate along the diagonals: base colour (with
/// its alpha), roughness and metallic, emissive. One draw then measures all of
/// them, and every kind samples the whole surface. The last two have alpha 1,
/// which tells a drawn pixel from a cleared one.
///
/// The edit is to the last lines the builders emit, so the graph's own code
/// runs untouched. Leaving the lighting out is also most of what makes the
/// probe's pipeline quick to compile. `None` for a shader without those lines
/// (a sprite, or a hand-written one), which is then not measured.
pub fn probe_shader(fragment_shader: &str) -> Option<String> {
    const LIT: &str = "out.color = pbr_functions::apply_pbr_lighting(pbr_input);";
    const POST: &str = "out.color = pbr_functions::main_pass_post_lighting_processing(pbr_input, out.color);";
    const MEASURE: &str = "out.color = renzora_probe(in.position.xy, pbr_input.material.base_color, \
        pbr_input.material.perceptual_roughness, pbr_input.material.metallic, pbr_input.material.emissive.rgb);";
    const HELPER: &str = "
fn renzora_probe(at: vec2<f32>, base_color: vec4<f32>, roughness: f32, metallic: f32, emissive: vec3<f32>) -> vec4<f32> {
    let kind = (u32(at.x) + u32(at.y)) % 3u;
    if kind == 0u { return base_color; }
    if kind == 1u { return vec4<f32>(roughness, metallic, 0.0, 1.0); }
    return vec4<f32>(emissive, 1.0);
}
";
    if !fragment_shader.contains(LIT) || !fragment_shader.contains(POST) {
        return None;
    }
    // Without the alpha step a cut-out's transparent texels are not discarded,
    // and an opaque material's alpha is not forced to 1. Both are wanted: the
    // average is weighted by alpha.
    let body = fragment_shader
        .replace(shaders::ALPHA_DISCARD, "")
        .replace(LIT, MEASURE)
        // Not removed: the line may start with an `@if`, which would then
        // apply to the `return` after it.
        .replace(POST, "out.color = out.color;");
    Some(body + HELPER)
}

/// Sanitize a function name into a WGSL-identifier-safe string.
pub(crate) fn safe_fn_ident(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    out
}

/// Pull the parameter identifier off a `param/*` node, falling back to a
/// type-appropriate default if the user hasn't authored one.
pub(crate) fn param_name(node: &MaterialNode, fallback: &str) -> String {
    match node.input_values.get("name") {
        Some(PinValue::String(s)) if !s.trim().is_empty() => s.clone(),
        _ => fallback.to_string(),
    }
}

// ── Public result types ─────────────────────────────────────────────────────

pub struct CompileResult {
    /// Generated vertex shader (if domain needs custom vertex stage).
    pub vertex_shader: Option<String>,
    /// Generated fragment shader.
    pub fragment_shader: String,
    /// Texture assets needed by this material.
    pub texture_bindings: Vec<TextureBinding>,
    pub domain: MaterialDomain,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// True when the graph connects `specular_transmission` or
    /// `diffuse_transmission` on its Surface output. The resolver must flip
    /// the CPU-side `StandardMaterial.specular_transmission > 0` on the base,
    /// because that's what tells Bevy to schedule the transmissive pass and
    /// populate `view_transmission_texture` — a runtime-only shader mutation
    /// isn't enough to trigger the pipeline decision.
    pub requires_transmission: bool,
    /// Named parameters declared by `param/*` nodes in the graph. Each entry
    /// is the master's authored default value; material instances supply
    /// per-instance overrides keyed by name.
    pub parameters: Vec<MaterialParam>,
    /// Which node authored which lines of `fragment_shader`:
    /// `(node id, first line, last line)`, 1-based, sorted by node id.
    /// Header and helper lines appear in no range — an error there is an
    /// engine bug, not a user bug. This is what lets compile errors point
    /// at a node instead of a line nobody can see.
    pub node_lines: Vec<(u64, u32, u32)>,
    /// The landscape layers the graph declares, in the order its shader reads
    /// their weights ([`super::landscape::landscape_layers`]). Empty for a
    /// graph with no Landscape nodes.
    pub landscape_layers: Vec<String>,
}

/// One named graph-boundary parameter discovered by the compiler.
///
/// Master shaders bake the default value into the WGSL; downstream tooling
/// (material instances, the inspector) consults this list to know what
/// overrides are valid and what defaults they replace.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MaterialParam {
    /// Identifier the user authored on the parameter node (e.g. "BaseColor").
    pub name: String,
    /// What kind of value the parameter holds.
    pub kind: ParamKind,
    /// Authored default — what the master shader uses absent an override.
    pub default: graph::PinValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ParamKind {
    Float,
    Color,
    Vec2,
    Vec3,
    Vec4,
    Bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TextureKind {
    /// Standard 2D sampler (bindings 100/102/104/106 + paired samplers).
    D2,
    /// User cubemap (binding 108). One per material.
    Cube,
    /// 2D array (binding 110). One per material.
    D2Array,
    /// 3D volume (binding 112). One per material.
    D3,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TextureBinding {
    pub name: String,
    pub binding: u32,
    pub asset_path: String,
    pub kind: TextureKind,
    /// The texture holds data, not colour (a normal map), and must be read
    /// without the sRGB decode. See [`load_texture_binding`].
    #[serde(default)]
    pub linear: bool,
}

/// Image files Bevy's own `ImageLoader` reads, whose colour space is chosen at
/// load time by `ImageLoaderSettings::is_srgb`. `.rmip` and the GPU container
/// formats carry their colour space in the file and are loaded as they are.
const PLAIN_IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "tga", "bmp", "webp"];

/// Load a texture a compiled graph samples.
///
/// A normal map in a plain image file is bound to its linear twin (see
/// `linear_textures`), so it is read as data however the file itself was
/// loaded. Imported normal maps are `.rmip` (BC5, linear by format) and are
/// loaded as they are.
pub fn load_texture_binding(
    asset_server: &bevy::asset::AssetServer,
    binding: &TextureBinding,
) -> bevy::asset::Handle<bevy::image::Image> {
    let plain = std::path::Path::new(&binding.asset_path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| PLAIN_IMAGE_EXTENSIONS.iter().any(|p| p.eq_ignore_ascii_case(e)));
    if binding.linear && plain {
        super::linear_textures::linear_twin(asset_server, &binding.asset_path)
    } else {
        asset_server.load(&binding.asset_path)
    }
}

// ── Public compile function ─────────────────────────────────────────────────

pub fn compile(graph: &MaterialGraph) -> CompileResult {
    compile_with_functions(graph, None)
}

/// Compile a material graph that may reference subgraph functions.
pub fn compile_with_functions(
    graph: &MaterialGraph,
    functions: Option<&FunctionRegistry>,
) -> CompileResult {
    let mut errors = Vec::new();

    let output_node = match graph.output_node() {
        Some(n) => n.clone(),
        None => {
            errors.push("No output node found in graph".to_string());
            return CompileResult {
                vertex_shader: None,
                fragment_shader: String::new(),
                texture_bindings: Vec::new(),
                domain: graph.domain,
                errors,
                warnings: Vec::new(),
                requires_transmission: false,
                parameters: Vec::new(),
                node_lines: Vec::new(),
                landscape_layers: Vec::new(),
            };
        }
    };

    // Probe the output node for any transmission usage. This runs BEFORE the
    // codegen walk so the flag is ready in time for the resolver.
    //
    // A transmission pin counts as "used" when either:
    //   * it has a graph connection (the user drives it at runtime), OR
    //   * it has a non-zero input_values override (the user set a constant).
    //
    // Checking for non-zero matters: a user who explicitly sets transmission=0
    // to disable refraction shouldn't pay the transmissive-pass cost.
    let requires_transmission = {
        let oid = output_node.id;
        let positive_override = |pin: &str| -> bool {
            match output_node.input_values.get(pin) {
                Some(PinValue::Float(v)) => *v > 0.0,
                _ => false,
            }
        };
        graph.connection_to(oid, "specular_transmission").is_some()
            || graph.connection_to(oid, "diffuse_transmission").is_some()
            || positive_override("specular_transmission")
            || positive_override("diffuse_transmission")
    };

    let mut ctx = Ctx::new_with_functions(graph, functions);

    // Generate code for all inputs connected to the output node
    let output_pins: Vec<String> = if let Some(def) = nodes::node_def(&output_node.node_type) {
        (def.pins)()
            .iter()
            .filter(|p| p.direction == graph::PinDir::Input)
            .map(|p| p.name.clone())
            .collect()
    } else {
        errors.push(format!(
            "Unknown output node type: {}",
            output_node.node_type
        ));
        Vec::new()
    };

    // Parallax first, and out of band: it rewrites `mat_uv`, so its subgraph
    // has to be compiled before any pin that samples with it. Only a wired
    // `displacement` counts — a constant height describes a flat surface, and
    // marching one would burn a loop to return the UV it started with.
    if graph.domain == MaterialDomain::Surface
        && graph
            .connection_to(output_node.id, "displacement")
            .is_some()
    {
        let scale = match output_node.input_values.get("displacement_scale") {
            Some(PinValue::Float(v)) => *v,
            _ => 0.05,
        };
        let disp_fn = ctx.compile_displacement_fn(&output_node);
        ctx.module_prelude.push(disp_fn);
        ctx.module_prelude.push(parallax_helper_wgsl(scale));
        ctx.uses_parallax = true;
    }

    // Resolve each output pin's input (triggers recursive codegen).
    //
    // The two displacement pins are skipped: they produce no `pbr_input`
    // mutation, the march above is their only consumer, and resolving them
    // again out here would emit the height subgraph a second time — a second
    // texture *binding* for the same image, out of the six 2D slots the
    // extension has, plus a sample nothing reads.
    let mut resolved: HashMap<String, String> = HashMap::new();
    for pin_name in &output_pins {
        if matches!(pin_name.as_str(), "displacement" | "displacement_scale") {
            continue;
        }
        let expr = ctx.input(&output_node, pin_name);
        resolved.insert(pin_name.clone(), expr);
    }

    // A sprite's extension has six 2D slots, not sixteen; past them the
    // shader would name bindings its material does not have.
    if graph.domain == MaterialDomain::Sprite
        && ctx.next_texture_binding as usize > MAX_SPRITE_D2_TEXTURES
    {
        ctx.errors.push(format!(
            "a Sprite material samples at most {MAX_SPRITE_D2_TEXTURES} different textures"
        ));
    }

    // Build the full shader
    let (fragment_shader, node_lines) = match graph.domain {
        MaterialDomain::Surface | MaterialDomain::Vegetation => {
            build_pbr_shader(&ctx, &resolved, graph.domain)
        }
        MaterialDomain::Unlit => build_unlit_shader(&ctx, &resolved),
        MaterialDomain::Sprite => build_sprite_shader(&ctx, &resolved),
    };
    errors.extend(ctx.errors.iter().cloned());

    let vertex_shader = if graph.domain == MaterialDomain::Vegetation {
        if resolved.contains_key("vertex_offset") {
            Some(build_vegetation_vertex_shader(&ctx, &resolved))
        } else {
            None
        }
    } else {
        None
    };

    CompileResult {
        vertex_shader,
        fragment_shader,
        texture_bindings: ctx.texture_bindings,
        domain: graph.domain,
        errors,
        warnings: ctx.warnings,
        requires_transmission,
        parameters: ctx.parameters,
        node_lines,
        landscape_layers: super::landscape::landscape_layers(graph),
    }
}

/// Which node authored `line` (1-based) of the generated shader — the
/// innermost range containing it, since a node nested inside another's
/// lines is the more specific answer. `None` for header/helper lines, which
/// no node authored; an error there is an engine bug, not a user bug.
pub fn node_for_line(node_lines: &[(u64, u32, u32)], line: u32) -> Option<u64> {
    node_lines
        .iter()
        .filter(|(_, start, end)| *start <= line && line <= *end)
        .max_by_key(|(_, start, _)| *start)
        .map(|(node, _, _)| *node)
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use graph::*;

    /// One graph per node that reads something a pipeline may not provide
    /// (a prepass, an environment map, tangents, vertex colours), plus the
    /// vegetation and terrain domains: every place the generator emits a gate.
    fn gated_graphs() -> Vec<(String, MaterialGraph)> {
        let mut graphs = Vec::new();
        for (domain, ty) in [
            (MaterialDomain::Surface, "scene/scene_depth"),
            (MaterialDomain::Surface, "scene/depth_fade"),
            (MaterialDomain::Surface, "scene/scene_normal"),
            (MaterialDomain::Surface, "scene/motion_vector"),
            (MaterialDomain::Surface, "scene/scene_color"),
            (MaterialDomain::Surface, "scene/env_map_sample"),
            (MaterialDomain::Surface, "scene/env_map_reflect"),
            (MaterialDomain::Surface, "input/vertex_color"),
            (MaterialDomain::Surface, "input/particle_color"),
            (MaterialDomain::Surface, "input/particle_velocity"),
            (MaterialDomain::Unlit, "input/particle_age"),
            (MaterialDomain::Surface, "texture/sample_normal"),
            (MaterialDomain::Vegetation, "input/uv"),
            (MaterialDomain::Surface, "landscape/layer_coords"),
            (MaterialDomain::Surface, "landscape/layer_sample"),
            (MaterialDomain::Surface, "landscape/slope"),
        ] {
            let mut graph = MaterialGraph::new("Dump", domain);
            let n = graph.add_node(ty, [0.0, 0.0]);
            let pin = (nodes::node_def(ty).unwrap().pins)()
                .into_iter()
                .find(|p| p.direction == PinDir::Output)
                .unwrap()
                .name;
            let output_id = graph.output_node().unwrap().id;
            graph.connect(n, &pin, output_id, "base_color");
            if ty == "texture/sample_normal" {
                // With displacement too, for the parallax block.
                let h = graph.add_node("texture/sample", [0.0, 0.0]);
                graph.connect(h, "r", output_id, "displacement");
            }
            graphs.push((format!("{domain:?} {ty}"), graph));
        }
        graphs
    }

    /// Codegen writes WESL, so a generated shader never goes through the
    /// legacy translator. Proven equivalent when this changed: compiled
    /// against Bevy 0.20's shader library under every combination of the flags
    /// these shaders test, the new output produced the same modules as the
    /// translated old output.
    #[test]
    fn generated_shaders_are_wesl() {
        use renzora_shader_api::shader_source::{dialect, Dialect};
        for (name, graph) in gated_graphs() {
            let result = compile(&graph);
            assert!(result.errors.is_empty(), "{name}: {:?}", result.errors);
            for src in std::iter::once(&result.fragment_shader).chain(result.vertex_shader.as_ref()) {
                assert_eq!(dialect(src, "material/x.wesl"), Dialect::Wesl, "{name}:\n{src}");
                for legacy in ["#import", "#ifdef", "#ifndef", "#else", "#endif", "#{"] {
                    assert!(!src.contains(legacy), "{name} still writes `{legacy}`:\n{src}");
                }
            }
        }
    }

    /// Sprite graphs: the empty one (the sprite as it is), and ones that
    /// distort the sprite's own texture, tint it from a parameter, mix in a
    /// texture and noise, and read time and the object's position.
    fn sprite_graphs() -> Vec<(String, MaterialGraph)> {
        let mut graphs = vec![("empty".to_string(), MaterialGraph::new("Sprite", MaterialDomain::Sprite))];

        // The sprite scrolled through a panner, blended towards a parameter
        // colour by animated noise.
        let mut g = MaterialGraph::new("Wave", MaterialDomain::Sprite);
        let uv = g.add_node("input/uv_panner", [0.0, 0.0]);
        let sprite = g.add_node("input/sprite_color", [0.0, 0.0]);
        let tint = g.add_node("param/color", [0.0, 0.0]);
        let noise = g.add_node("procedural/noise_perlin", [0.0, 0.0]);
        let lerp = g.add_node("color/lerp", [0.0, 0.0]);
        let out = g.output_node().unwrap().id;
        g.connect(uv, "uv", sprite, "uv");
        g.connect(uv, "uv", noise, "uv");
        g.connect(sprite, "color", lerp, "a");
        g.connect(tint, "value", lerp, "b");
        g.connect(noise, "value", lerp, "t");
        g.connect(lerp, "color", out, "color");
        graphs.push(("wave".to_string(), g));

        // A texture in place of the sprite's, faded by noise seeded from the
        // object's position (which reaches for `mesh_functions`).
        let mut g = MaterialGraph::new("Mix", MaterialDomain::Sprite);
        let tex = g.add_node("texture/sample", [0.0, 0.0]);
        let pos = g.add_node("input/object_position", [0.0, 0.0]);
        let noise = g.add_node("procedural/noise_perlin", [0.0, 0.0]);
        let out = g.output_node().unwrap().id;
        g.connect(tex, "color", out, "color");
        g.connect(pos, "position", noise, "uv");
        g.connect(noise, "value", out, "alpha");
        graphs.push(("mix".to_string(), g));

        graphs.push(("dissolve".to_string(), dissolve_sprite_graph()));
        graphs
    }

    /// A looping burn-away: noise is cut at a threshold that sweeps with time,
    /// and the band just above the cut glows a parameter colour. Exercises
    /// step, sine, parameters and the sprite's own alpha together.
    fn dissolve_sprite_graph() -> MaterialGraph {
        fn set(g: &mut MaterialGraph, id: NodeId, pin: &str, v: PinValue) {
            g.get_node_mut(id).unwrap().input_values.insert(pin.to_string(), v);
        }
        let mut g = MaterialGraph::new("Dissolve", MaterialDomain::Sprite);
        let out = g.output_node().unwrap().id;
        g.get_node_mut(out).unwrap().position = [900.0, 0.0];

        let uv = g.add_node("input/uv", [0.0, -120.0]);
        let noise = g.add_node("procedural/noise_perlin", [200.0, -120.0]);
        set(&mut g, noise, "scale", PinValue::Float(8.0));

        let speed = g.add_node("param/float", [0.0, 80.0]);
        set(&mut g, speed, "name", PinValue::String("speed".into()));
        set(&mut g, speed, "default", PinValue::Float(1.0));
        let wave = g.add_node("animation/sine_wave", [200.0, 80.0]);
        set(&mut g, wave, "amplitude", PinValue::Float(0.55));
        let amount = g.add_node("math/add", [400.0, 80.0]);
        set(&mut g, amount, "b", PinValue::Float(0.5));

        let width = g.add_node("param/float", [400.0, 220.0]);
        set(&mut g, width, "name", PinValue::String("edge_width".into()));
        set(&mut g, width, "default", PinValue::Float(0.06));
        let edge_at = g.add_node("math/add", [600.0, 200.0]);

        let visible = g.add_node("math/step", [600.0, -60.0]);
        let core = g.add_node("math/step", [600.0, 60.0]);
        let band = g.add_node("math/subtract", [750.0, 0.0]);

        let sprite = g.add_node("input/sprite_color", [400.0, -260.0]);
        let glow = g.add_node("param/color", [400.0, -400.0]);
        set(&mut g, glow, "name", PinValue::String("edge_color".into()));
        set(&mut g, glow, "default", PinValue::Color([1.0, 0.45, 0.1, 1.0]));
        let tint = g.add_node("color/lerp", [750.0, -260.0]);
        let alpha = g.add_node("math/multiply", [750.0, 120.0]);

        g.connect(uv, "uv", noise, "uv");
        g.connect(speed, "value", wave, "frequency");
        g.connect(wave, "value", amount, "a");
        g.connect(amount, "result", edge_at, "a");
        g.connect(width, "value", edge_at, "b");
        g.connect(amount, "result", visible, "edge");
        g.connect(noise, "value", visible, "value");
        g.connect(edge_at, "result", core, "edge");
        g.connect(noise, "value", core, "value");
        g.connect(visible, "result", band, "a");
        g.connect(core, "result", band, "b");
        g.connect(sprite, "color", tint, "a");
        g.connect(glow, "value", tint, "b");
        g.connect(band, "result", tint, "t");
        g.connect(visible, "result", alpha, "a");
        g.connect(sprite, "a", alpha, "b");
        g.connect(tint, "color", out, "color");
        g.connect(alpha, "result", out, "alpha");
        g
    }

    #[test]
    fn sprite_shaders_compile_from_the_sprite_pipeline() {
        for (name, graph) in sprite_graphs() {
            let result = compile(&graph);
            assert!(result.errors.is_empty(), "{name}: {:?}", result.errors);
            let s = &result.fragment_shader;
            assert!(!s.contains("Unknown node type"), "{name} names a node that does not exist:\n{s}");
            assert!(s.contains("import bevy_sprite_render::sprite_mesh::functions as sprite_fn;"), "{s}");
            assert!(s.contains("sprite_fn::get_final_color("), "{s}");
            assert!(!s.contains("bevy_pbr"), "{name} reaches for the 3D pipeline:\n{s}");
            // Past the sprite's own bindings (0..2, bindless at 10).
            assert!(s.contains("@group(constants::MATERIAL_BIND_GROUP) @binding(20) var texture_0"), "{s}");
        }
    }

    #[test]
    fn an_empty_sprite_material_draws_the_sprite() {
        let s = compile(&MaterialGraph::new("Sprite", MaterialDomain::Sprite)).fragment_shader;
        assert!(
            s.contains("var sprite_color = sprite_fn::sample_sprite_texture(mat_uv, in.instance_index);"),
            "{s}"
        );
    }

    /// A Particle node gives the fragment the particle inputs, behind the
    /// define only the particle pipeline sets, and its aliases fall back to
    /// white and zeros; a graph without one is the shader it always was.
    #[test]
    fn particle_nodes_declare_their_inputs_only_when_used() {
        let mut graph = MaterialGraph::new("Sparks", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let age = graph.add_node("input/particle_age", [0.0, 0.0]);
        let random = graph.add_node("input/particle_random", [0.0, 0.0]);
        let vel = graph.add_node("input/particle_velocity", [0.0, 0.0]);
        let color = graph.add_node("input/particle_color", [0.0, 0.0]);
        graph.connect(age, "age", out, "roughness");
        graph.connect(random, "value", out, "metallic");
        graph.connect(vel, "direction", out, "emissive");
        graph.connect(color, "color", out, "base_color");
        let result = compile(&graph);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let s = &result.fragment_shader;
        assert!(s.contains("@if(RENZORA_PARTICLE_SURFACE) @location(10) particle_in: vec4<f32>"), "{s}");
        assert!(s.contains("@if(RENZORA_PARTICLE_SURFACE) @location(11) particle_velocity_in: vec3<f32>"), "{s}");
        assert!(s.contains("@if(!RENZORA_PARTICLE_SURFACE) let mat_particle_color = vec4<f32>(1.0, 1.0, 1.0, 1.0);"), "{s}");
        assert!(s.contains("@if(!RENZORA_PARTICLE_SURFACE) let mat_particle = vec4<f32>(0.0, 0.0, 0.0, 0.0);"), "{s}");
        assert!(s.contains("mat_particle.x"), "age reads life: {s}");
        assert!(s.contains("mat_particle.y"), "random reads the seed: {s}");
        assert!(s.contains("mat_particle_velocity"), "{s}");
        // A particle graph has no virtual geometry branch: its inputs come
        // from the particle pipeline's own vertex stage.
        assert!(!supports_virtual_geometry(s), "{s}");
        // A plain graph declares no particle inputs, and does get the virtual
        // geometry branch, with the ordinary vertex inputs kept beside it.
        let plain = compile(&MaterialGraph::new("Plain", MaterialDomain::Surface)).fragment_shader;
        assert!(!plain.contains("particle_in"), "{plain}");
        assert!(plain.contains("@if(!MESHLET_MESH_MATERIAL_PASS) in: VertexOutput,"), "{plain}");
        assert!(supports_virtual_geometry(&plain), "{plain}");
    }

    /// The graph an imported glTF material with a normal map becomes: texture
    /// samples, a normal-map sample and a one-minus. Such a graph is not on
    /// the `StandardMaterial` fast path, so it reaches virtual geometry only
    /// through codegen's branch.
    #[test]
    fn imported_textured_graph_supports_virtual_geometry() {
        let mut graph = MaterialGraph::new("Imported", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let colour = graph.add_node("texture/sample", [0.0, 0.0]);
        let mask = graph.add_node("texture/sample", [0.0, 0.0]);
        let normal = graph.add_node("texture/sample_normal", [0.0, 0.0]);
        let invert = graph.add_node("math/one_minus", [0.0, 0.0]);
        graph.connect(colour, "color", out, "base_color");
        graph.connect(mask, "r", invert, "value");
        graph.connect(invert, "result", out, "roughness");
        graph.connect(normal, "normal", out, "normal");
        let result = compile(&graph);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert!(supports_virtual_geometry(&result.fragment_shader), "{}", result.fragment_shader);
    }

    /// A read at the mesh UV samples with the UV's explicit gradients, which
    /// is what keeps a texture on virtual geometry from picking a random mip
    /// per pixel. A UV the graph computed keeps the hardware sample, since its
    /// derivatives are not `mat_uv`'s, and a sprite, whose shader declares no
    /// gradients, keeps it too.
    #[test]
    fn mesh_uv_reads_sample_with_explicit_gradients() {
        let mut graph = MaterialGraph::new("Grad", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let colour = graph.add_node("texture/sample", [0.0, 0.0]);
        let normal = graph.add_node("texture/sample_normal", [0.0, 0.0]);
        graph.connect(colour, "color", out, "base_color");
        graph.connect(normal, "normal", out, "normal");
        let s = compile(&graph).fragment_shader;
        assert!(s.contains("@if(MESHLET_MESH_MATERIAL_PASS) let mat_uv_dx = in.ddx_uv;"), "{s}");
        assert!(s.contains("@if(!MESHLET_MESH_MATERIAL_PASS) let mat_uv_dx = dpdx(mat_uv);"), "{s}");
        assert_eq!(s.matches("mat_uv, mat_uv_dx, mat_uv_dy)").count(), 2, "{s}");
        assert!(!s.contains("textureSample(texture_"), "{s}");

        let mut tiled = MaterialGraph::new("Tiled", MaterialDomain::Surface);
        let out = tiled.output_node().unwrap().id;
        let uv = tiled.add_node("input/uv", [0.0, 0.0]);
        let scale = tiled.add_node("math/multiply", [0.0, 0.0]);
        let sample = tiled.add_node("texture/sample", [0.0, 0.0]);
        tiled.connect(uv, "uv", scale, "a");
        tiled.connect(scale, "result", sample, "uv");
        tiled.connect(sample, "color", out, "base_color");
        let s = compile(&tiled).fragment_shader;
        assert!(!s.contains("textureSampleGrad("), "a computed UV keeps the hardware path: {s}");

        let mut sprite = MaterialGraph::new("Sprite", MaterialDomain::Sprite);
        let out = sprite.output_node().unwrap().id;
        let sample = sprite.add_node("texture/sample", [0.0, 0.0]);
        sprite.connect(sample, "color", out, "color");
        let s = compile(&sprite).fragment_shader;
        assert!(!s.contains("mat_uv_dx"), "{s}");
    }

    /// A normal map is bound as data, to be loaded without the sRGB decode; a
    /// colour texture is not. Decoded as colour, a JPEG normal map tilted
    /// every normal about 45 degrees.
    #[test]
    fn normal_maps_are_bound_linear_and_colour_maps_are_not() {
        let mut graph = MaterialGraph::new("Bumpy", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let colour = graph.add_node("texture/sample", [0.0, 0.0]);
        let normal = graph.add_node("texture/sample_normal", [0.0, 0.0]);
        graph.get_node_mut(colour).unwrap().input_values.insert("texture".into(), PinValue::TexturePath("a.jpg".into()));
        graph.get_node_mut(normal).unwrap().input_values.insert("texture".into(), PinValue::TexturePath("a_nor.jpg".into()));
        graph.connect(colour, "color", out, "base_color");
        graph.connect(normal, "normal", out, "normal");
        let bindings = compile(&graph).texture_bindings;
        let linear = |path: &str| bindings.iter().find(|b| b.asset_path == path).map(|b| b.linear);
        assert_eq!(linear("a.jpg"), Some(false));
        assert_eq!(linear("a_nor.jpg"), Some(true));
    }

    /// World Normal From Height divides by the screen-space frame's
    /// determinant with its sign kept. Clamping it to a small positive number
    /// turned every upward surface seen from above (a negative determinant)
    /// into a gradient ten million times too large: a normal snapping between
    /// up and sideways at any strength.
    #[test]
    fn world_normal_from_height_keeps_the_determinants_sign() {
        let mut graph = MaterialGraph::new("Ripples", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let noise = graph.add_node("procedural/noise_fbm", [0.0, 0.0]);
        let normal = graph.add_node("procedural/world_normal_from_height", [0.0, 0.0]);
        graph.connect(noise, "value", normal, "height");
        graph.connect(normal, "normal", out, "normal");
        let result = compile(&graph);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let s = result.fragment_shader;
        assert!(!s.contains("max(dot("), "the determinant must not be clamped positive: {s}");
        assert!(s.contains("_det_raw = dot("), "{s}");
        assert!(s.contains("abs(") && s.contains("_det_raw) < 0.0000001)"), "only a near-zero determinant is replaced: {s}");
    }

    /// A sprite is never a particle, so its Particle nodes are plain
    /// constants and its fragment declares nothing extra.
    #[test]
    fn particle_nodes_on_a_sprite_are_constants() {
        let mut g = MaterialGraph::new("Sprite", MaterialDomain::Sprite);
        let color = g.add_node("input/particle_color", [0.0, 0.0]);
        let age = g.add_node("input/particle_age", [0.0, 0.0]);
        let out = g.output_node().unwrap().id;
        g.connect(color, "color", out, "color");
        g.connect(age, "age", out, "alpha");
        let result = compile(&g);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let s = &result.fragment_shader;
        assert!(!s.contains("particle_in") && !s.contains("RENZORA_PARTICLE_SURFACE"), "{s}");
        assert!(s.contains("vec4<f32>(1.0, 1.0, 1.0, 1.0)"), "{s}");
    }

    /// The one rule the add-node menu, the wiring check and codegen share.
    #[test]
    fn each_domain_refuses_the_other_kinds_nodes() {
        assert!(MaterialDomain::Sprite.refuses_node("scene/scene_depth").is_some());
        assert!(MaterialDomain::Sprite.refuses_node("scene/env_map_sample").is_some());
        assert!(MaterialDomain::Sprite.refuses_node("input/sprite_color").is_none());
        assert!(MaterialDomain::Sprite.refuses_node("math/add").is_none());
        assert!(MaterialDomain::Surface.refuses_node("input/sprite_color").is_some());
        assert!(MaterialDomain::Surface.refuses_node("scene/scene_depth").is_none());
        // Screen UV is plain arithmetic, so a sprite may use it.
        assert!(MaterialDomain::Sprite.refuses_node("scene/screen_uv").is_none());
    }

    #[test]
    fn a_sprite_material_refuses_nodes_that_need_a_3d_view() {
        let mut g = MaterialGraph::new("Fog", MaterialDomain::Sprite);
        let depth = g.add_node("scene/scene_depth", [0.0, 0.0]);
        let out = g.output_node().unwrap().id;
        g.connect(depth, "depth", out, "alpha");
        let result = compile(&g);
        assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
        assert!(result.errors[0].contains("3D view"), "{:?}", result.errors);
    }

    /// What the spec-gloss importer writes: gloss inverted into roughness by a
    /// maths node. That node keeps it off the plain StandardMaterial path, and
    /// before the deferred branch existed its G-buffer pass drew the base
    /// approximation instead of the graph.
    #[test]
    fn a_procedural_surface_writes_the_gbuffer() {
        let mut graph = MaterialGraph::new("Wet stone", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let sg = graph.add_node("texture/sample", [0.0, 0.0]);
        let invert = graph.add_node("math/one_minus", [0.0, 0.0]);
        graph.connect(sg, "a", invert, "value");
        graph.connect(invert, "result", output_id, "roughness");
        let shader = compile(&graph).fragment_shader;
        assert!(supports_deferred(&shader), "{shader}");
    }

    /// A graph reading a prepass target, or a binding only the forward view
    /// has, can't run in the G-buffer pass and must not claim it can: the
    /// pipeline would fail to build and the mesh would vanish.
    #[test]
    fn forward_only_reads_keep_the_forward_only_shader() {
        for ty in [
            "scene/scene_depth",
            "scene/scene_normal",
            "scene/motion_vector",
            "scene/scene_color",
            "scene/env_map_sample",
        ] {
            let mut graph = MaterialGraph::new("Forward", MaterialDomain::Surface);
            let n = graph.add_node(ty, [0.0, 0.0]);
            let pin = (nodes::node_def(ty).unwrap().pins)()
                .into_iter()
                .find(|p| p.direction == PinDir::Output)
                .unwrap()
                .name;
            let output_id = graph.output_node().unwrap().id;
            graph.connect(n, &pin, output_id, "base_color");
            let shader = compile(&graph).fragment_shader;
            assert!(!supports_deferred(&shader), "{ty}:\n{shader}");
        }
        let vegetation = MaterialGraph::new("Grass", MaterialDomain::Vegetation);
        assert!(!supports_deferred(&compile(&vegetation).fragment_shader));
    }

    /// Bevy 0.20 dropped `mesh_functions::mesh_position_world_to_clip`, so a
    /// vegetation vertex shader that called it could not compile.
    #[test]
    fn vegetation_projects_through_view_transformations() {
        let graph = MaterialGraph::new("Grass", MaterialDomain::Vegetation);
        let vertex = compile(&graph).vertex_shader.expect("vegetation has a vertex stage");
        assert!(!vertex.contains("mesh_position_world_to_clip"), "{vertex}");
        assert!(vertex.contains("position_world_to_clip(world_pos.xyz)"), "{vertex}");
    }

    /// A file saved with the retired Terrain Layer domain still parses, as a
    /// Surface graph, and is refused by name instead of crashing the loader.
    #[test]
    fn an_old_terrain_layer_material_loads_and_is_refused() {
        let json = r#"{"name":"Old","domain":"TerrainLayer","nodes":[{"id":1,"node_type":"output/terrain_layer","position":[0.0,0.0],"input_values":{}}],"connections":[],"next_id":2}"#;
        let graph: MaterialGraph = serde_json::from_str(json).expect("old domain parses");
        assert_eq!(graph.domain, MaterialDomain::Surface);
        let result = compile(&graph);
        assert!(result.errors.iter().any(|e| e.contains("output/terrain_layer")), "{:?}", result.errors);
    }

    /// Two sample nodes reading the same image share one slot, and a graph
    /// may now use more than the original six.
    #[test]
    fn samples_of_one_image_share_a_slot_and_sixteen_fit() {
        let mut graph = MaterialGraph::new("Many", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let mut last = None;
        for i in 0..16 {
            let n = graph.add_node("texture/sample", [0.0, 0.0]);
            graph.get_node_mut(n).unwrap().input_values.insert(
                "texture".into(),
                PinValue::TexturePath(format!("textures/t{i}.png")),
            );
            let add = graph.add_node("math/add", [0.0, 0.0]);
            graph.connect(n, "color", add, "a");
            if let Some(prev) = last {
                graph.connect(prev, "result", add, "b");
            }
            last = Some(add);
        }
        // A second read of texture 3, and of texture 3 again through triplanar.
        let again = graph.add_node("texture/sample", [0.0, 0.0]);
        graph.get_node_mut(again).unwrap().input_values.insert(
            "texture".into(),
            PinValue::TexturePath("textures/t3.png".into()),
        );
        let add = graph.add_node("math/add", [0.0, 0.0]);
        graph.connect(again, "color", add, "a");
        graph.connect(last.unwrap(), "result", add, "b");
        graph.connect(add, "result", out, "base_color");

        let result = compile(&graph);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.texture_bindings.len(), 16);
        let s = &result.fragment_shader;
        assert!(s.contains("@group(3) @binding(133) var texture_15: texture_2d<f32>;"), "{s}");

        // A seventeenth image is refused at compile time.
        let extra = graph.add_node("texture/sample", [0.0, 0.0]);
        graph.get_node_mut(extra).unwrap().input_values.insert(
            "texture".into(),
            PinValue::TexturePath("textures/t16.png".into()),
        );
        graph.connect(extra, "color", out, "emissive");
        assert!(!compile(&graph).errors.is_empty());
    }

    /// Anti-tiling reads a layer's colour and its normal map through the same
    /// patches (same UV, same helper), and a graph that leaves it off carries
    /// none of it, whether the pin is absent or saved as false.
    #[test]
    fn anti_tiling_is_emitted_only_when_it_is_on() {
        let mut graph = MaterialGraph::new("Ground", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let colour = graph.add_node("texture/sample", [0.0, 0.0]);
        let normal = graph.add_node("texture/sample_normal", [0.0, 0.0]);
        graph.connect(colour, "color", out, "base_color");
        graph.connect(normal, "normal", out, "normal");
        let plain = compile(&graph).fragment_shader;
        assert!(!plain.contains("mat_tile"), "{plain}");

        let set = |graph: &mut MaterialGraph, on: bool| {
            for id in [colour, normal] {
                graph.get_node_mut(id).unwrap().input_values.insert("anti_tiling".into(), PinValue::Bool(on));
            }
        };
        set(&mut graph, false);
        assert_eq!(compile(&graph).fragment_shader, plain);
        set(&mut graph, true);
        let s = compile(&graph).fragment_shader;
        assert!(s.contains("mat_tile_sample(texture_0, texture_sampler, mat_uv, mat_uv_dx, mat_uv_dy, 1.0, true)"), "{s}");
        assert!(s.contains("mat_tile_tilt("), "{s}");
        assert!(!s.contains("fn mat_tri_"), "triplanar helpers without a triplanar node:\n{s}");
    }

    /// A graph using six slots or fewer declares exactly the bindings it did
    /// before slots 6..15 existed.
    #[test]
    fn a_small_graph_declares_only_the_original_six_slots() {
        let graph = MaterialGraph::new("Plain", MaterialDomain::Surface);
        let s = compile(&graph).fragment_shader;
        assert!(s.contains("var texture_5: texture_2d<f32>;"), "{s}");
        assert!(!s.contains("texture_6"), "{s}");
        assert!(!s.contains("landscape"), "{s}");
    }

    /// A Custom node may still hold old-dialect code (`#ifdef`), which makes
    /// the whole shader legacy and sends it through the translator, WESL and
    /// all. The translator has to leave the WESL it is handed working.
    #[test]
    fn a_legacy_custom_node_still_translates_cleanly() {
        let mut graph = MaterialGraph::new("Mixed", MaterialDomain::Surface);
        let depth = graph.add_node("scene/scene_depth", [0.0, 0.0]);
        let code = graph.add_node("custom/code", [100.0, 0.0]);
        graph.get_node_mut(code).unwrap().input_values.insert(
            "code".to_string(),
            PinValue::String(
                "#ifdef VERTEX_COLORS\nresult = vec4<f32>(a.xyz, 1.0);\n#else\nresult = vec4<f32>(1.0);\n#endif"
                    .to_string(),
            ),
        );
        let output_id = graph.output_node().unwrap().id;
        graph.connect(depth, "depth", code, "a");
        graph.connect(code, "result", output_id, "base_color");

        let src = compile(&graph).fragment_shader;
        let t = renzora_shader_api::shader_source::to_wesl(&src);
        let errors: Vec<_> = t
            .diagnostics
            .iter()
            .filter(|d| d.severity == renzora_shader_api::shader_source::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:?}\n{}", t.source);
        assert!(t.source.contains("import bevy_pbr::render::pbr_functions;"), "{}", t.source);
        assert!(t.source.contains("@if(DEPTH_PREPASS)"), "{}", t.source);
        assert!(!t.source.contains("#ifdef"), "{}", t.source);
    }

    #[test]
    fn compile_default_surface() {
        let graph = MaterialGraph::new("Test", MaterialDomain::Surface);
        let result = compile(&graph);
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        assert!(result
            .fragment_shader
            .contains("pbr_input_from_standard_material"));
        assert!(result.fragment_shader.contains("apply_pbr_lighting"));
    }

    #[test]
    fn compile_checkerboard() {
        let mut graph = MaterialGraph::new("Checker", MaterialDomain::Surface);
        let uv_id = graph.add_node("input/uv", [-200.0, 0.0]);
        let check_id = graph.add_node("procedural/checkerboard", [0.0, 0.0]);
        let lerp_id = graph.add_node("color/lerp", [200.0, 0.0]);

        // UV → checkerboard
        graph.connect(uv_id, "uv", check_id, "uv");
        // checkerboard → lerp T
        graph.connect(check_id, "value", lerp_id, "t");

        // Set colors on the lerp
        let output_id = graph.output_node().unwrap().id;
        graph.connect(lerp_id, "color", output_id, "base_color");

        let result = compile(&graph);
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        assert!(result.fragment_shader.contains("fract(floor("));
    }

    #[test]
    fn compile_unlit() {
        let graph = MaterialGraph::new("Glow", MaterialDomain::Unlit);
        let result = compile(&graph);
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        // Unlit uses the same extension-hook skeleton as Surface — the
        // resolver's `unlit = true` on the base material is what makes
        // `apply_pbr_lighting` pass base_color through unlit.
        assert!(result
            .fragment_shader
            .contains("pbr_input_from_standard_material"));
        assert!(result.fragment_shader.contains("apply_pbr_lighting"));
    }

    #[test]
    fn compile_checkerboard_direct_to_base_color() {
        // Float output → Color input (should auto-widen to vec4)
        let mut graph = MaterialGraph::new("CheckDirect", MaterialDomain::Surface);
        let uv_id = graph.add_node("input/uv", [-200.0, 0.0]);
        let check_id = graph.add_node("procedural/checkerboard", [0.0, 0.0]);
        let output_id = graph.output_node().unwrap().id;

        graph.connect(uv_id, "uv", check_id, "uv");
        graph.connect(check_id, "value", output_id, "base_color");

        let result = compile(&graph);
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        // The float must be widened to vec4 for base_color
        assert!(
            result.fragment_shader.contains("vec4<f32>(check_"),
            "Expected float→vec4 coercion in shader:\n{}",
            result.fragment_shader
        );
    }

    #[test]
    fn displacement_emits_a_parallax_march_before_the_body() {
        let mut graph = MaterialGraph::new("Parallax", MaterialDomain::Surface);
        let height = graph.add_node("texture/sample", [-200.0, 0.0]);
        let output_id = graph.output_node().unwrap().id;
        graph.connect(height, "r", output_id, "displacement");

        let result = compile(&graph);
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        let s = &result.fragment_shader;
        assert!(s.contains("fn graph_displacement("), "shader:\n{s}");
        assert!(s.contains("fn graph_parallax_uv("), "shader:\n{s}");
        // `mat_uv` has to be assignable, and the march has to run before the
        // graph body that samples through it.
        assert!(s.contains("var mat_uv = in.uv;"), "shader:\n{s}");
        let march = s.find("graph_parallax_uv(in, mat_uv").expect("march call");
        let aliases = s.find("var mat_uv = in.uv;").expect("alias");
        assert!(march > aliases, "march must follow the alias:\n{s}");
        // Height reads sit inside a variable-length loop, so they must not
        // carry gradient instructions.
        assert!(
            s.contains("textureSampleLevel(texture_0, texture_sampler, mat_uv, 0.0)"),
            "shader:\n{s}"
        );
        // The height texture must claim exactly one of the six 2D slots — the
        // subgraph is compiled standalone, so a second resolve out in the main
        // body would silently bind the same image twice.
        assert_eq!(result.texture_bindings.len(), 1, "shader:\n{s}");
    }

    #[test]
    fn a_constant_displacement_emits_no_march() {
        // No relief to walk through — marching would spend a loop arriving
        // back at the UV it started from.
        let mut graph = MaterialGraph::new("Flat", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        graph
            .get_node_mut(output_id)
            .unwrap()
            .input_values
            .insert("displacement".into(), PinValue::Float(0.7));

        let result = compile(&graph);
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        assert!(!result.fragment_shader.contains("graph_parallax_uv"));
    }

    #[test]
    fn flip_green_negates_the_normal_maps_y() {
        let mut graph = MaterialGraph::new("DxNormal", MaterialDomain::Surface);
        let n = graph.add_node("texture/sample_normal", [-200.0, 0.0]);
        let output_id = graph.output_node().unwrap().id;
        graph.connect(n, "normal", output_id, "normal");

        let plain = compile(&graph);
        assert!(plain.fragment_shader.contains("select(1.0, -1.0, false)"));

        graph
            .get_node_mut(n)
            .unwrap()
            .input_values
            .insert("flip_green".into(), PinValue::Bool(true));
        let flipped = compile(&graph);
        assert!(flipped.fragment_shader.contains("select(1.0, -1.0, true)"));
    }

    /// glTF factors multiply their texture; treating them as fallbacks
    /// discarded them on every imported material. Values are the Porsche's
    /// `coat`: a clear-coat over a separate `paint` material, authored at
    /// `baseColorFactor.a = 0.243`. Dropping that rendered the coat opaque and
    /// its metallic shell replaced the silver paint underneath.
    #[test]
    fn a_wired_pin_still_multiplies_by_its_factor() {
        let mut graph = MaterialGraph::new("Coat", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;

        let tex = graph.add_node("texture/sample", [-200.0, 0.0]);
        graph.connect(tex, "color", output_id, "base_color");
        graph.connect(tex, "a", output_id, "alpha");
        graph.connect(tex, "g", output_id, "roughness");

        if let Some(out) = graph.get_node_mut(output_id) {
            out.input_values
                .insert("alpha".into(), PinValue::Float(0.242617));
            out.input_values
                .insert("roughness".into(), PinValue::Float(0.716311));
        }

        let shader = compile(&graph).fragment_shader;
        assert!(
            shader.contains("0.242617"),
            "the opacity factor must reach the shader:\n{shader}"
        );
        assert!(shader.contains("0.716311"), "roughness factor dropped");
    }

    /// A pin with a constant and *no* wire keeps writing the constant straight
    /// through — multiplying is only for the both-present case, or every
    /// unwired slider would square itself.
    #[test]
    fn an_unwired_factor_is_not_multiplied_by_itself() {
        let mut graph = MaterialGraph::new("Plain", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        if let Some(out) = graph.get_node_mut(output_id) {
            out.input_values
                .insert("roughness".into(), PinValue::Float(0.25));
        }

        let shader = compile(&graph).fragment_shader;
        // `to_wgsl` wraps floats in `f32(..)` so naga never faces a bare
        // abstract literal; the point is the assignment carries no `*` factor.
        assert!(
            shader.contains("perceptual_roughness = f32(0.250000);"),
            "unwired constant must pass straight through:\n{shader}"
        );
    }

    /// A normal map decodes to tangent space, but the Surface Output `normal`
    /// pin feeds `pbr_input.N`, which `apply_pbr_lighting` reads as world
    /// space. Handing the tangent-space vector over unmapped makes a flat map
    /// region — (0,0,1) — claim the surface faces world +Z, so a floor loses
    /// half of every light to `N·L` clamping: a spot light renders as a
    /// half-disc with a hard straight edge, and rotating it in X or Z moves
    /// that edge instead of moving the pool. Reproduce with a spot light over
    /// any surface that has a normal map wired.
    #[test]
    fn a_sampled_normal_map_reaches_the_normal_pin_in_world_space() {
        let mut graph = MaterialGraph::new("WorldNormal", MaterialDomain::Surface);
        let n = graph.add_node("texture/sample_normal", [-200.0, 0.0]);
        let output_id = graph.output_node().unwrap().id;
        graph.connect(n, "normal", output_id, "normal");

        let shader = compile(&graph).fragment_shader;
        assert!(
            shader.contains("calculate_tbn_mikktspace(in.world_normal, in.world_tangent)"),
            "expected a mikktspace TBN, got:\n{shader}"
        );
        // Tangent-less meshes have no frame to map through; StandardMaterial
        // falls back to the vertex normal and so must we.
        assert!(shader.contains("normalize(in.world_normal)"));
    }

    /// The import pipeline bakes normal maps to `Bc5RgUnorm`, which has no blue
    /// channel. Reading `.b` off one of those gives 0 → z = -1, a normal facing
    /// into the surface, and the model lights inside-out. Z must be derived from
    /// XY, which is also exact for an ordinary three-channel map.
    #[test]
    fn a_normal_map_derives_z_instead_of_sampling_blue() {
        let mut graph = MaterialGraph::new("Bc5Normal", MaterialDomain::Surface);
        let n = graph.add_node("texture/sample_normal", [-200.0, 0.0]);
        let output_id = graph.output_node().unwrap().id;
        graph.connect(n, "normal", output_id, "normal");

        let shader = compile(&graph).fragment_shader;
        assert!(
            shader.contains("sqrt(max(0.0, 1.0 -"),
            "expected a derived Z, got:\n{shader}"
        );
        // `.rgb` would drag in the absent blue channel.
        assert!(!shader.contains(".rgb * 2.0 - 1.0"));
    }

    /// A normal map laid down by Landscape Layer Coords is projected from
    /// above in world space, so it is oriented by the surface normal, not by a
    /// chunk's tangents (which describe UVs that restart at every chunk edge).
    #[test]
    fn a_landscape_normal_map_is_oriented_without_tangents() {
        let mut graph = MaterialGraph::new("TerrainNormal", MaterialDomain::Surface);
        let coords = graph.add_node("landscape/layer_coords", [-400.0, 0.0]);
        let n = graph.add_node("texture/sample_normal", [-200.0, 0.0]);
        let output_id = graph.output_node().unwrap().id;
        graph.connect(coords, "uv", n, "uv");
        graph.connect(n, "normal", output_id, "normal");

        let shader = compile(&graph).fragment_shader;
        assert!(!shader.contains("calculate_tbn_mikktspace"), "{shader}");
        assert!(!shader.contains("in.world_tangent"), "{shader}");
        assert!(shader.contains("landscape.bounds.xy"), "{shader}");
    }

    /// A Layer Blend over Weight, Height and Alpha layers with an auto rule:
    /// every stage is emitted, the weights are read once, and the layer list
    /// comes back with the result.
    #[test]
    fn a_layer_blend_mixes_by_painted_weight() {
        let mut graph = MaterialGraph::new("Blend", MaterialDomain::Surface);
        let out = graph.output_node().unwrap().id;
        let blend = graph.add_node("landscape/layer_blend", [0.0, 0.0]);
        let rough = graph.add_node("landscape/layer_blend", [0.0, 0.0]);
        let slope = graph.add_node("landscape/slope", [0.0, 0.0]);
        let wet = graph.add_node("landscape/layer_sample", [0.0, 0.0]);
        let colour = graph.add_node("color/constant", [0.0, 0.0]);
        let set = |g: &mut MaterialGraph, id: NodeId, pin: &str, v: &str| {
            g.get_node_mut(id).unwrap().input_values.insert(pin.into(), PinValue::String(v.into()));
        };
        for (slot, name, mode) in [(0, "Grass", "Height"), (1, "Rock", "Height"), (2, "Snow", "Weight"), (3, "Moss", "Alpha")] {
            set(&mut graph, blend, &format!("name_{slot}"), name);
            set(&mut graph, blend, &format!("blend_{slot}"), mode);
            graph.connect(colour, "color", blend, &format!("layer_{slot}"));
        }
        set(&mut graph, rough, "name_0", "Rock");
        graph.connect(colour, "color", rough, "layer_0");
        set(&mut graph, wet, "name", "Wet");
        graph.connect(slope, "degrees", blend, "auto_1");
        graph.connect(blend, "result", out, "base_color");
        graph.connect(rough, "value", out, "roughness");
        graph.connect(wet, "weight", out, "metallic");

        let result = compile(&graph);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.landscape_layers, ["Grass", "Rock", "Snow", "Moss", "Wet"]);
        let s = &result.fragment_shader;
        assert_eq!(s.matches("= landscape_layer_weights(in.world_position.xyz);").count(), 1, "{s}");
        assert!(s.contains("@group(3) @binding(122) var<uniform> landscape: LandscapeParams;"), "{s}");
        assert!(s.contains("@group(3) @binding(123) var landscape_weights: texture_2d_array<f32>;"), "{s}");
        assert!(s.contains("fn landscape_layer_weights("), "{s}");
        // The rule, the height cut and the alpha layer all made it in.
        assert!(s.contains("= saturate(land_slope"), "{s}");
        assert!(s.contains("_kt = max("), "{s}");
        assert!(s.contains(" = mix(land_b"), "{s}");
        // Rock in the second blend reads the same layer index as in the first.
        assert!(s.contains(".w[1];"), "{s}");
        assert!(supports_deferred(s) && supports_virtual_geometry(s), "{s}");
    }

    /// A sprite has no landscape bindings, so the nodes are refused there.
    #[test]
    fn a_sprite_refuses_landscape_nodes() {
        assert!(MaterialDomain::Sprite.refuses_node("landscape/layer_blend").is_some());
        assert!(MaterialDomain::Surface.refuses_node("landscape/layer_blend").is_none());
    }

    /// 1-based line of the first line containing `needle`.
    fn line_of(source: &str, needle: &str) -> u32 {
        source
            .lines()
            .position(|l| l.contains(needle))
            .map(|i| i as u32 + 1)
            .unwrap_or_else(|| panic!("'{needle}' not in shader:\n{source}"))
    }

    #[test]
    fn custom_code_nodes_map_their_lines_back() {
        let mut graph = MaterialGraph::new("Map", MaterialDomain::Surface);
        let first = graph.add_node("custom/code", [0.0, 0.0]);
        graph
            .get_node_mut(first)
            .unwrap()
            .input_values
            .insert(
                "code".to_string(),
                PinValue::String("result = vec4<f32>(1.0, 0.0, 0.0, 1.0);".to_string()),
            );
        let second = graph.add_node("custom/code", [100.0, 0.0]);
        graph
            .get_node_mut(second)
            .unwrap()
            .input_values
            .insert("code".to_string(), PinValue::String("result = a;".to_string()));
        let output_id = graph.output_node().unwrap().id;
        graph.connect(first, "result", second, "a");
        graph.connect(second, "result", output_id, "base_color");

        let result = compile(&graph);
        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);

        // Two helpers, each starting on its own line — a missing separator
        // would glue the second `fn` onto the first's closing brace.
        assert!(result.fragment_shader.contains(&format!("fn mat_custom_{first}(")));
        assert!(result.fragment_shader.contains(&format!("\nfn mat_custom_{second}(")));

        let first_line = line_of(&result.fragment_shader, "result = vec4<f32>(1.0, 0.0, 0.0, 1.0);");
        let second_line = line_of(&result.fragment_shader, "result = a;");
        assert_eq!(node_for_line(&result.node_lines, first_line), Some(first));
        assert_eq!(node_for_line(&result.node_lines, second_line), Some(second));

        // The PbrInput mutation attributes to the node wired into the pin.
        let mutation_line = line_of(&result.fragment_shader, "pbr_input.material.base_color = ");
        assert_eq!(node_for_line(&result.node_lines, mutation_line), Some(second));
    }
}
