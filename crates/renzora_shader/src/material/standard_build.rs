//! Trivial-graph compiler: tries to express a [`MaterialGraph`] as a plain
//! [`StandardMaterial`].
//!
//! The graph editor produces graphs that range from "imported glTF — a few
//! texture/sample nodes wired to PBR pins" to "fully procedural with noise,
//! UV scrolling and view-dependent math". The trivial subset is what every
//! glTF importer naturally emits: each pin is either a constant or a single
//! texture sample whose channels feed StandardMaterial inputs the way the
//! glTF spec describes them.
//!
//! For trivial graphs we skip codegen entirely and produce a regular
//! `Handle<StandardMaterial>` that goes through Bevy's stock PBR pipeline.
//! The benefits:
//!
//! - The drag/load asymmetry collapses, because both paths land on the same
//!   StandardMaterial that bevy_gltf would have produced from the same data.
//! - Bistro's 131 materials share Bevy's one PBR pipeline instead of
//!   producing 131 specialized pipelines via `ExtendedMaterial<...>`.
//! - We don't have to keep the `ExtendedMaterial` codegen pixel-equivalent to
//!   `apply_pbr_lighting` — Bevy is the reference implementation for trivial
//!   graphs.
//!
//! Anything outside the trivial subset (procedural noise, math nodes,
//! animated UVs, blend, custom WGSL, vertex displacement) returns `None` and
//! the caller falls back to the full graph codegen.
//!
//! The function is deliberately *strict*: when in doubt, fail. Failing means
//! "compile via the codegen path" which is always correct, just slower. A
//! permissive classifier that misclassifies a procedural graph as trivial
//! would render it wrong with no fallback.

use bevy::pbr::StandardMaterial;
use bevy::prelude::*;

use super::graph::{
    AlphaMode as GraphAlphaMode, MaterialDomain, MaterialGraph, MaterialNode, NodeId, PinValue,
};
use super::surface_ext::ComputedPins;

/// The base's roughness when the graph computes it in a way a
/// `StandardMaterial` cannot hold. See [`apply_base_approximation`].
const UNREPRESENTABLE_ROUGHNESS: f32 = 0.5;

/// Try to compile `graph` to a plain [`StandardMaterial`]. Returns `None` if
/// any reachable node falls outside the trivial subset, in which case the
/// caller should fall back to full codegen (`ExtendedMaterial` path).
pub fn try_build_standard_material(
    graph: &MaterialGraph,
    asset_server: &AssetServer,
) -> Option<StandardMaterial> {
    // StandardMaterial only models the Surface domain. Vegetation needs a
    // custom vertex stage, and Unlit and Sprite shade through other paths.
    if graph.domain != MaterialDomain::Surface {
        return None;
    }

    // Anything wired into a `uv` pin puts the graph outside the trivial subset.
    // A plain `StandardMaterial` samples raw mesh UVs and has nowhere to put UV
    // math, so a graph with `input/uv_scale` (or a panner, rotator, polar, or
    // plain arithmetic) feeding a sampler used to compile to a texture that
    // ignored it entirely — the mesh rendered stretched, with the UV Scale node
    // silently doing nothing.
    //
    // Checked once over the whole graph rather than at each texture-acceptance
    // site. There are six of those today and they reach samplers through two
    // different paths (directly, and via `pin_texture_source` for the shared
    // metallic/roughness texture), so a per-site guard has to be repeated
    // correctly six times and again for every site added later. A graph-wide
    // check cannot be missed, and being stricter than strictly necessary — it
    // also rejects a `uv` connection in a subgraph that never reaches the
    // output — is the right direction here: failing means "compile via codegen",
    // which is always correct, just slower.
    if graph.connections.iter().any(|c| c.to_pin == "uv") {
        return None;
    }

    // Anti-tiling is three reads blended in the generated shader, which
    // `StandardMaterial` cannot do either: on this path the switch would be
    // on in the editor and do nothing. Graph-wide for the same reason.
    if graph.connections.iter().any(|c| c.to_pin == "anti_tiling")
        || graph.nodes.iter().any(|n| matches!(n.input_values.get("anti_tiling"), Some(PinValue::Bool(true))))
    {
        return None;
    }

    let output = graph.output_node()?;

    // Two output pins carry constants this path cannot express, and both are
    // now reachable from the node's inline editors rather than only from a
    // wire. `ao` has no StandardMaterial factor at all — occlusion is a texture
    // and nothing else — and `reflectance` is a `Vec3` in the graph (matching
    // the GPU uniform) against an `f32` here. Left alone, either would be
    // accepted by the editor and then silently dropped. Hand the graph to
    // codegen instead, where the constant compiles in like any other
    // expression; slower to build, but it actually renders what was typed.
    //
    // A `Vec3` whose three components are equal is a scalar in all but type,
    // and it is what every import writes (`pbr_build` broadcasts glTF's single
    // specular factor), so it stays on this path. Rejecting it sent every
    // imported model through codegen, which costs a shader compile per material
    // and takes it out of ray tracing, since Solari only traces
    // `StandardMaterial`.
    if output.input_values.contains_key("ao")
        || matches!(
            output.input_values.get("reflectance"),
            Some(v @ PinValue::Vec3(_)) if uniform_reflectance(v).is_none()
        )
    {
        return None;
    }

    // Displacement always compiles through codegen, even though StandardMaterial
    // has `depth_map` and would parallax this for free. The two disagree about
    // what the texture means: `depth_map` is a *depth* (white = bottom), while a
    // Displacement map out of any PBR set is a *height* (white = peak). Wiring
    // the pin straight through would render every material's relief inside-out,
    // and Bevy offers no invert. Codegen owns the height convention, so sending
    // every displacement graph there keeps one answer instead of two opposite
    // ones depending on how complicated the rest of the graph happens to be.
    if graph.connection_to(output.id, "displacement").is_some() {
        return None;
    }

    // Dithered alpha is a step in the generated shader that `StandardMaterial`
    // has no equivalent of; on this path it would be a plain hard cut-out.
    if matches!(graph.alpha_mode, GraphAlphaMode::Dithered { .. }) {
        return None;
    }

    // Apply graph-level flags first; nothing below should override these.
    let mut mat = StandardMaterial::default();
    apply_surface_flags(&mut mat, graph.alpha_mode, graph.double_sided);

    // ── base_color (factor + texture) ───────────────────────────────────
    if let Some(PinValue::Color(c)) = output.input_values.get("base_color") {
        mat.base_color = Color::linear_rgba(c[0], c[1], c[2], c[3]);
    }
    if let Some(conn) = graph.connection_to(output.id, "base_color") {
        let src = graph.get_node(conn.from_node)?;
        // Accept the whole-RGBA pin or the rgb-only pin. Other channels (.r,
        // .g, .b, .a alone) on a base_color route mean the user is doing
        // something non-PBR and we let codegen handle it.
        if is_param_node(src) {
            // Param node — treat as a constant equivalent to the master's
            // authored default. Stage 3 will rebind these as uniforms so
            // material instances can override without recompiling.
            if let Some(PinValue::Color(c)) = src.input_values.get("default") {
                mat.base_color = Color::linear_rgba(c[0], c[1], c[2], c[3]);
            } else {
                return None;
            }
        } else if !is_texture_sample(src) {
            return None;
        } else {
            match conn.from_pin.as_str() {
                "color" | "rgb" => {
                    mat.base_color_texture = Some(asset_server.load(texture_path(src)?));
                }
                _ => return None,
            }
        }
    }

    // The "alpha" pin lands on `base_color.a`. Two common shapes coexist:
    //
    // - `texture/sample.a → output.alpha` *and* `texture/sample.color →
    //   output.base_color`, both from the SAME node. This is what every
    //   imported glTF emits — alpha is the texture's alpha channel,
    //   already covered by `base_color_texture`'s alpha. We accept and
    //   ignore.
    // - A constant `Float` on the alpha pin → `mat.base_color.a` factor.
    //
    // Anything else (alpha sourced from a different texture, or a
    // computed alpha) isn't expressible by StandardMaterial alone.
    if let Some(conn) = graph.connection_to(output.id, "alpha") {
        let src = graph.get_node(conn.from_node)?;
        if is_param_node(src) {
            if let Some(PinValue::Float(a)) = src.input_values.get("default") {
                let bc = mat.base_color.to_linear();
                mat.base_color = Color::linear_rgba(bc.red, bc.green, bc.blue, *a);
            }
        } else {
            if !is_texture_sample(src) || conn.from_pin != "a" {
                return None;
            }
            // Must be the same texture as base_color.
            let bc_conn = graph.connection_to(output.id, "base_color");
            match bc_conn {
                Some(bc) if bc.from_node == conn.from_node => { /* ok */ }
                _ => return None,
            }
        }
    }
    if let Some(PinValue::Float(a)) = output.input_values.get("alpha") {
        let bc = mat.base_color.to_linear();
        mat.base_color = Color::linear_rgba(bc.red, bc.green, bc.blue, *a);
    }

    // ── metallic + roughness (factors and the shared MR texture) ────────
    if let Some(PinValue::Float(m)) = output.input_values.get("metallic") {
        mat.metallic = *m;
    }
    if let Some(PinValue::Float(r)) = output.input_values.get("roughness") {
        mat.perceptual_roughness = *r;
    }
    // Param connections feed factors directly with the authored default.
    if let Some(PinValue::Float(m)) = param_default(graph, output.id, "metallic") {
        mat.metallic = m;
    }
    if let Some(PinValue::Float(r)) = param_default(graph, output.id, "roughness") {
        mat.perceptual_roughness = r;
    }
    let metallic_src = pin_texture_source(graph, output.id, "metallic", "b")?;
    let roughness_src = pin_texture_source(graph, output.id, "roughness", "g")?;
    match (metallic_src, roughness_src) {
        (PinSource::Constant, PinSource::Constant) => {}
        (PinSource::Texture(m_node), PinSource::Texture(r_node)) if m_node == r_node => {
            // glTF MR layout: G=roughness, B=metallic on a single texture.
            let src = graph.get_node(m_node)?;
            let path = texture_path(src)?;
            mat.metallic_roughness_texture = Some(asset_server.load(path));
        }
        // Texture wired to one but not the other, or two different
        // textures — non-trivial.
        _ => return None,
    }

    // ── normal map ──────────────────────────────────────────────────────
    if let Some(conn) = graph.connection_to(output.id, "normal") {
        let src = graph.get_node(conn.from_node)?;
        if src.node_type != "texture/sample_normal" || conn.from_pin != "normal" {
            return None;
        }
        mat.normal_map_texture = Some(asset_server.load(texture_path(src)?));
        // StandardMaterial has the same DirectX/OpenGL switch the sampler node
        // exposes, so a flipped map stays on the fast path instead of dragging
        // the whole material into codegen for one negated channel.
        if let Some(PinValue::Bool(true)) = src.input_values.get("flip_green") {
            mat.flip_normal_map_y = true;
        }
    }

    // ── emissive (factor + texture) ─────────────────────────────────────
    if let Some(PinValue::Vec3(e)) = output.input_values.get("emissive") {
        // glTF / KHR_materials_emissive_strength HDR values land here. The
        // factor multiplies with the texture in Bevy's PBR shader, so a
        // factor of `[8, 0, 0]` with a white texture gives 8x red emissive.
        mat.emissive = LinearRgba::new(e[0], e[1], e[2], 1.0);
    }
    if let Some(conn) = graph.connection_to(output.id, "emissive") {
        let src = graph.get_node(conn.from_node)?;
        if is_param_node(src) {
            match src.input_values.get("default") {
                Some(PinValue::Vec3(e)) => {
                    mat.emissive = LinearRgba::new(e[0], e[1], e[2], 1.0);
                }
                Some(PinValue::Color(c)) => {
                    mat.emissive = LinearRgba::new(c[0], c[1], c[2], 1.0);
                }
                _ => return None,
            }
        } else if !is_texture_sample(src) {
            return None;
        } else {
            match conn.from_pin.as_str() {
                "rgb" | "color" => {
                    mat.emissive_texture = Some(asset_server.load(texture_path(src)?));
                    // If no factor was set, default to white so the texture
                    // shows through unmodulated.
                    if !output.input_values.contains_key("emissive") {
                        mat.emissive = LinearRgba::WHITE;
                    }
                }
                _ => return None,
            }
        }
    }

    // ── ambient occlusion (R-channel sample) ────────────────────────────
    if let Some(conn) = graph.connection_to(output.id, "ao") {
        let src = graph.get_node(conn.from_node)?;
        if !is_texture_sample(src) || conn.from_pin != "r" {
            return None;
        }
        mat.occlusion_texture = Some(asset_server.load(texture_path(src)?));
    }

    // ── extension fields (transmission, ior, clearcoat, anisotropy) ─────
    //
    // Pure factors map directly. Texture connections on these pins would
    // require routing into the matching `*_texture` field; for now we treat
    // a connection as non-trivial and let codegen handle it. Most imported
    // materials don't use these anyway.
    if let Some(PinValue::Float(v)) = output.input_values.get("specular_transmission") {
        mat.specular_transmission = *v;
    }
    if let Some(PinValue::Float(v)) = output.input_values.get("diffuse_transmission") {
        mat.diffuse_transmission = *v;
    }
    if let Some(PinValue::Float(v)) = output.input_values.get("thickness") {
        mat.thickness = *v;
    }
    if let Some(PinValue::Float(v)) = output.input_values.get("ior") {
        mat.ior = *v;
    }
    if let Some(PinValue::Float(v)) = output.input_values.get("attenuation_distance") {
        mat.attenuation_distance = *v;
    }
    // Vec3 pin, so it can't ride the `scalar_ext_pins` loop below — and a
    // *connection* to it would be silently dropped there, hence the explicit
    // bail.
    if let Some(PinValue::Vec3(c)) = output.input_values.get("attenuation_color") {
        mat.attenuation_color = Color::linear_rgb(c[0], c[1], c[2]);
    }
    if graph
        .connection_to(output.id, "attenuation_color")
        .is_some()
    {
        return None;
    }
    if let Some(PinValue::Float(v)) = output.input_values.get("clearcoat") {
        mat.clearcoat = *v;
    }
    if let Some(PinValue::Float(v)) = output.input_values.get("clearcoat_roughness") {
        mat.clearcoat_perceptual_roughness = *v;
    }
    if let Some(PinValue::Float(v)) = output.input_values.get("anisotropy_strength") {
        mat.anisotropy_strength = *v;
    }
    if let Some(PinValue::Float(v)) = output.input_values.get("anisotropy_rotation") {
        mat.anisotropy_rotation = *v;
    }
    if let Some(v) = output.input_values.get("reflectance").and_then(uniform_reflectance) {
        mat.reflectance = v;
    }

    // Any of these pins being *connected* to a non-param node (i.e. the user
    // is computing the value with math/textures) is non-trivial. Param-driven
    // connections are folded into the StandardMaterial as the authored default
    // so they remain in the trivial subset.
    let scalar_ext_pins = [
        "specular_transmission",
        "diffuse_transmission",
        "thickness",
        "ior",
        "attenuation_distance",
        "clearcoat",
        "clearcoat_roughness",
        "anisotropy_strength",
        "anisotropy_rotation",
        "reflectance",
    ];
    for pin in scalar_ext_pins {
        match graph.connection_to(output.id, pin) {
            None => {}
            Some(conn) => {
                let src = graph.get_node(conn.from_node)?;
                if !is_param_node(src) {
                    return None;
                }
                if let Some(PinValue::Float(v)) = src.input_values.get("default") {
                    match pin {
                        "specular_transmission" => mat.specular_transmission = *v,
                        "diffuse_transmission" => mat.diffuse_transmission = *v,
                        "thickness" => mat.thickness = *v,
                        "ior" => mat.ior = *v,
                        "attenuation_distance" => mat.attenuation_distance = *v,
                        "clearcoat" => mat.clearcoat = *v,
                        "clearcoat_roughness" => mat.clearcoat_perceptual_roughness = *v,
                        "anisotropy_strength" => mat.anisotropy_strength = *v,
                        "anisotropy_rotation" => mat.anisotropy_rotation = *v,
                        "reflectance" => mat.reflectance = *v,
                        _ => {}
                    }
                }
            }
        }
    }

    // Vegetation-only output pins: a non-empty connection to vertex_offset
    // means custom vertex displacement, which StandardMaterial doesn't
    // expose. Belt-and-braces — we already rejected non-Surface domains
    // above, but the editor may set vertex_offset on a Surface graph by
    // accident.
    if graph.connection_to(output.id, "vertex_offset").is_some() {
        return None;
    }

    Some(mat)
}

/// Internal helper: how a particular output pin is sourced.
enum PinSource {
    /// Pin has no connection, only (optional) constant input_values, or it's
    /// driven by a param/* node whose default has already been applied.
    Constant,
    /// Pin is connected to the named texture/sample node.
    Texture(NodeId),
}

/// Resolve the source of `pin_name` on the output node, requiring that any
/// connection comes from a `texture/sample` node via `expected_channel` (or
/// from a `param/*` node — treated like a constant). Returns `None` if the
/// connection routes through anything else (a math node, a different texture
/// pin, etc.) — i.e. non-trivial.
fn pin_texture_source(
    graph: &MaterialGraph,
    output_id: NodeId,
    pin_name: &str,
    expected_channel: &str,
) -> Option<PinSource> {
    match graph.connection_to(output_id, pin_name) {
        None => Some(PinSource::Constant),
        Some(conn) => {
            let src = graph.get_node(conn.from_node)?;
            if is_param_node(src) {
                return Some(PinSource::Constant);
            }
            if !is_texture_sample(src) || conn.from_pin != expected_channel {
                return None;
            }
            Some(PinSource::Texture(conn.from_node))
        }
    }
}

/// Returns true if `node` is the basic 2D texture sample node — *not* lod /
/// grad / cubemap / 2d-array / triplanar variants, which require
/// non-StandardMaterial sampling logic.
fn is_texture_sample(node: &MaterialNode) -> bool {
    node.node_type == "texture/sample"
}

/// Returns true if `node` is one of the named-parameter nodes. Parameter
/// nodes are treated as constants for trivial-classification purposes — the
/// authored default value flows into the StandardMaterial just like a literal
/// would. Stage 3 will rebind these as uniforms so material instances can
/// override the value without recompiling.
fn is_param_node(node: &MaterialNode) -> bool {
    node.node_type.starts_with("param/")
}

/// If the given pin is connected to a param/* node, return the param's
/// authored default. Otherwise None. Lets callers treat a connected param
/// the same as if the value had been set on the output node's input_values.
fn param_default(graph: &MaterialGraph, output_id: NodeId, pin_name: &str) -> Option<PinValue> {
    let conn = graph.connection_to(output_id, pin_name)?;
    let src = graph.get_node(conn.from_node)?;
    if !is_param_node(src) {
        return None;
    }
    src.input_values.get("default").cloned()
}

/// The surface values [`apply_base_approximation`] can only leave a placeholder
/// for: pins wired to something other than a parameter or a plain texture.
///
/// Must stay the mirror of that function. A pin it fills truthfully is not
/// listed, so an imported texture keeps its detail in reflections instead of
/// being flattened to its average.
pub fn computed_pins(graph: &MaterialGraph) -> ComputedPins {
    let Some(output) = graph.output_node() else {
        return ComputedPins::default();
    };
    if graph.domain == MaterialDomain::Unlit {
        // The approximation reads `base_color`, and an Unlit output's colour
        // pin is called `color`, so its base is white however it was set.
        let set = graph.connection_to(output.id, "color").is_some() || output.input_values.contains_key("color");
        return ComputedPins { base_color: set, ..Default::default() };
    }
    let source = |pin: &str| {
        let conn = graph.connection_to(output.id, pin)?;
        Some((conn.from_pin.as_str(), graph.get_node(conn.from_node)?))
    };
    let colour = |pin: &str| {
        source(pin).is_some_and(|(from, node)| !(is_texture_sample(node) && matches!(from, "color" | "rgb")))
    };
    let packed = matches!(
        (
            pin_texture_source(graph, output.id, "metallic", "b"),
            pin_texture_source(graph, output.id, "roughness", "g"),
        ),
        (Some(PinSource::Texture(m)), Some(PinSource::Texture(r))) if m == r
    );
    // Left at the base's 1, glass that works out its own alpha (dirt, streaks)
    // was ray traced as a solid wall. A cut-out's is left alone: its mean would
    // put the whole surface on one side of the cutoff.
    let blends = matches!(
        graph.alpha_mode.to_bevy(),
        AlphaMode::Blend | AlphaMode::Premultiplied | AlphaMode::Add | AlphaMode::Multiply
    );
    // The colour texture's own alpha comes along with the colour.
    let with_colour = graph.connection_to(output.id, "alpha").is_some_and(|alpha| {
        alpha.from_pin == "a"
            && graph.get_node(alpha.from_node).is_some_and(is_texture_sample)
            && !colour("base_color")
            && graph.connection_to(output.id, "base_color").is_some_and(|c| c.from_node == alpha.from_node)
    });
    ComputedPins {
        alpha: blends
            && source("alpha").is_some()
            && !with_colour
            && !matches!(param_default(graph, output.id, "alpha"), Some(PinValue::Float(_))),
        base_color: colour("base_color") &&!matches!(param_default(graph, output.id, "base_color"), Some(PinValue::Color(_))),
        roughness: !packed
            && source("roughness").is_some()
            && !matches!(param_default(graph, output.id, "roughness"), Some(PinValue::Float(_))),
        metallic: !packed && source("metallic").is_some(),
        emissive: colour("emissive"),
    }
}

/// The two settings a material has outside its graph, alpha mode and double
/// sided, put on a `StandardMaterial`: the one function the scene resolver,
/// the fast path and the Material Editor's preview all use, so a setting
/// cannot show in one and not the others.
pub fn apply_surface_flags(mat: &mut StandardMaterial, alpha_mode: GraphAlphaMode, double_sided: bool) {
    mat.alpha_mode = alpha_mode.to_bevy();
    mat.cull_mode = if double_sided { None } else { Some(bevy::render::render_resource::Face::Back) };
    // Not redundant with `cull_mode`: that one decides whether the back face
    // is drawn, this one sets `STANDARD_MATERIAL_FLAGS_DOUBLE_SIDED_BIT`, which
    // makes Bevy flip the normal on it. Without it a two-sided leaf shaded its
    // back with the front's normal and lit from the wrong side.
    mat.double_sided = double_sided;
}

/// Pull the texture asset path off a `texture/sample` or
/// `texture/sample_normal` node's `texture` input value.
fn texture_path(node: &MaterialNode) -> Option<String> {
    match node.input_values.get("texture")? {
        PinValue::TexturePath(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// The output node's `reflectance` as the scalar `StandardMaterial` stores, or
/// `None` when it is a genuinely coloured `Vec3` that only codegen can render.
///
/// The pin is a `Vec3` to match the GPU uniform, but importers write the same
/// value into all three components, so a uniform one loses nothing here.
fn uniform_reflectance(value: &PinValue) -> Option<f32> {
    match value {
        PinValue::Float(v) => Some(*v),
        PinValue::Vec3([r, g, b]) if r == g && g == b => Some(*r),
        _ => None,
    }
}

/// Fill `mat` with whatever of `graph` a plain `StandardMaterial` can express,
/// ignoring everything it cannot.
///
/// This is [`try_build_standard_material`]'s lenient twin, and it exists for a
/// completely different reason. That one asks "is this graph *entirely*
/// expressible?", so it can hand the material to Bevy's stock pipeline; it is
/// deliberately all-or-nothing. This one asks "how much of it can we express?"
/// and takes the answer, however partial.
///
/// A `GraphMaterial` is an `ExtendedMaterial<StandardMaterial, SurfaceGraphExt>`
/// whose generated fragment shader is **forward-only** — `specialize()` skips
/// the shader swap for prepass, shadow and deferred pipelines, because the
/// generated code imports `apply_pbr_lighting` and reads `forward_io`. Every one
/// of those passes therefore shades with the *base* `StandardMaterial`, and
/// until now that base was `Color::WHITE` with no textures at all. The results
/// were bad in ways that looked unrelated to each other:
///
/// - **Alpha-masked geometry lost its cutout in the prepass.** `alpha_mode` was
///   set, but with no `base_color_texture` the base samples opaque white and
///   discards nothing, so the depth prepass wrote the *whole* leaf quad. The
///   forward pass then depth-tests against that, and anything behind a leaf's
///   transparent region fails the test and is never shaded — foliage and signs
///   render as solid cards.
/// - **Shadows had the same problem**, from the same missing texture.
/// - **Deferred rendered the scene white**, because the G-buffer pass is one of
///   the passes that falls back to the base.
/// - **`renzora_lumen` voxelised the wrong colour**, since it reads
///   `StandardMaterial.base_color` on the CPU to tint its voxels — so global
///   illumination bounced white light off every imported surface.
///
/// One empty struct, four unrelated-looking bugs. Filling it in fixes all four
/// at once, and it is the same representation a ray tracer needs at a hit point,
/// where a per-material fragment shader cannot be run.
///
/// The base is an *approximation*, and deliberately so: the generated shader
/// still overrides it in the forward pass, so anything procedural — noise,
/// blends, UV math, custom WGSL — is invisible here and stays that way. What
/// matters is that the parts every other pass needs (albedo and its alpha,
/// normals, metallic-roughness, occlusion, emissive) are truthful.
pub fn apply_base_approximation(
    mat: &mut StandardMaterial,
    graph: &MaterialGraph,
    asset_server: &AssetServer,
) {
    let Some(output) = graph.output_node() else {
        return;
    };

    // ── base colour: factor, then texture ───────────────────────────────
    if let Some(PinValue::Color(c)) = output.input_values.get("base_color") {
        mat.base_color = Color::linear_rgba(c[0], c[1], c[2], c[3]);
    }
    if let Some(conn) = graph.connection_to(output.id, "base_color") {
        if let Some(src) = graph.get_node(conn.from_node) {
            if is_param_node(src) {
                if let Some(PinValue::Color(c)) = src.input_values.get("default") {
                    mat.base_color = Color::linear_rgba(c[0], c[1], c[2], c[3]);
                }
            } else if is_texture_sample(src) && matches!(conn.from_pin.as_str(), "color" | "rgb") {
                mat.base_color_texture = texture_path(src).map(|p| asset_server.load(p));
            }
        }
    }

    // The alpha pin is what the prepass and shadow cutout actually read, so it
    // matters more here than anywhere else. A constant lands on `base_color.a`;
    // a texture's `.a` needs nothing, because it rides along in the base colour
    // texture that was just loaded.
    if let Some(PinValue::Float(a)) = output.input_values.get("alpha") {
        let c = mat.base_color.to_linear();
        mat.base_color = Color::linear_rgba(c.red, c.green, c.blue, *a);
    }

    // ── metallic + roughness ────────────────────────────────────────────
    if let Some(PinValue::Float(m)) = output.input_values.get("metallic") {
        mat.metallic = *m;
    }
    if let Some(PinValue::Float(r)) = output.input_values.get("roughness") {
        mat.perceptual_roughness = *r;
    }
    // Only the glTF packing — one texture feeding both pins — maps onto
    // StandardMaterial's single `metallic_roughness_texture`. Two separate
    // greyscale maps cannot be represented, so the base keeps the factors and
    // the generated shader supplies the real values in the forward pass.
    let mr = (
        pin_texture_source(graph, output.id, "metallic", "b"),
        pin_texture_source(graph, output.id, "roughness", "g"),
    );
    if let (Some(PinSource::Texture(m)), Some(PinSource::Texture(r))) = mr {
        if m == r {
            if let Some(path) = graph.get_node(m).and_then(texture_path) {
                mat.metallic_roughness_texture = Some(asset_server.load(path));
            }
        }
    }
    if let Some(PinValue::Float(r)) = param_default(graph, output.id, "roughness") {
        mat.perceptual_roughness = r;
    } else if graph.connection_to(output.id, "roughness").is_some()
        && mat.metallic_roughness_texture.is_none()
    {
        // Roughness is wired to something the base can't hold (a maths node, a
        // second texture, noise). The pin's own constant is then a leftover the
        // generated shader never reads: the spec-gloss importer writes
        // `1 - glossinessFactor` there, which is 0.0 for the common factor of
        // 1.0. Kept as-is, every pass that shades from the base (the deferred
        // G-buffer, and Solari's ray hits) drew those surfaces as perfect
        // mirrors. A middling value is the honest answer when the real one is
        // per-pixel and out of reach, the same call `glb_compat` makes for a
        // spec-gloss texture it cannot convert.
        mat.perceptual_roughness = UNREPRESENTABLE_ROUGHNESS;
    }

    // ── reflectance ─────────────────────────────────────────────────────
    // Solari's ray hits shade from this base. Left at the default 0.5, an
    // imported hair material authored at about 1% F0 reflected four times as
    // much there, and since a see-through layer adds its reflection over every
    // overlapping strand, the hair drew as a pale veil of sky. A colour that
    // differs per channel has no scalar home, so it keeps the default.
    if let Some(v) = output.input_values.get("reflectance").and_then(uniform_reflectance) {
        mat.reflectance = v;
    }

    // ── normal map ──────────────────────────────────────────────────────
    if let Some(conn) = graph.connection_to(output.id, "normal") {
        if let Some(src) = graph.get_node(conn.from_node) {
            if src.node_type == "texture/sample_normal" && conn.from_pin == "normal" {
                mat.normal_map_texture = texture_path(src).map(|p| asset_server.load(p));
                if let Some(PinValue::Bool(true)) = src.input_values.get("flip_green") {
                    mat.flip_normal_map_y = true;
                }
            }
        }
    }

    // ── emissive ────────────────────────────────────────────────────────
    if let Some(PinValue::Vec3(e)) = output.input_values.get("emissive") {
        mat.emissive = LinearRgba::new(e[0], e[1], e[2], 1.0);
    }
    if let Some(conn) = graph.connection_to(output.id, "emissive") {
        if let Some(src) = graph.get_node(conn.from_node) {
            if is_texture_sample(src) && matches!(conn.from_pin.as_str(), "rgb" | "color") {
                mat.emissive_texture = texture_path(src).map(|p| asset_server.load(p));
                if !output.input_values.contains_key("emissive") {
                    mat.emissive = LinearRgba::WHITE;
                }
            }
        }
    }

    // ── ambient occlusion ───────────────────────────────────────────────
    if let Some(conn) = graph.connection_to(output.id, "ao") {
        if let Some(src) = graph.get_node(conn.from_node) {
            if is_texture_sample(src) && conn.from_pin == "r" {
                mat.occlusion_texture = texture_path(src).map(|p| asset_server.load(p));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::graph::*;

    /// `try_build_standard_material` turns texture paths into handles via a
    /// real `AssetServer`; a bare `App::new()` doesn't have one.
    fn asset_app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()));
        app.init_asset::<Image>();
        app
    }

    #[test]
    fn empty_graph_yields_default_material() {
        let graph = MaterialGraph::new("Empty", MaterialDomain::Surface);
        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        let mat = try_build_standard_material(&graph, asset_server);
        assert!(mat.is_some());
    }

    #[test]
    fn rejects_non_surface_domains() {
        let graph = MaterialGraph::new("Veg", MaterialDomain::Vegetation);
        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(try_build_standard_material(&graph, asset_server).is_none());
    }

    #[test]
    fn rejects_procedural_node() {
        let mut graph = MaterialGraph::new("Procedural", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let noise = graph.add_node("procedural/noise_perlin", [-200.0, 0.0]);
        graph.connect(noise, "value", output_id, "base_color");
        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(try_build_standard_material(&graph, asset_server).is_none());
    }

    #[test]
    fn rejects_a_wired_displacement_pin() {
        // Even though StandardMaterial has `depth_map` — the height/depth
        // conventions are inverted, so codegen owns this one.
        let mut graph = MaterialGraph::new("Parallax", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let height = graph.add_node("texture/sample", [-200.0, 0.0]);
        graph.connect(height, "r", output_id, "displacement");
        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(try_build_standard_material(&graph, asset_server).is_none());
    }

    #[test]
    fn a_directx_normal_map_stays_on_the_fast_path() {
        let mut graph = MaterialGraph::new("DxNormal", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let n = graph.add_node("texture/sample_normal", [-200.0, 0.0]);
        graph
            .get_node_mut(n)
            .unwrap()
            .input_values
            .insert("texture".into(), PinValue::TexturePath("n.png".into()));
        graph
            .get_node_mut(n)
            .unwrap()
            .input_values
            .insert("flip_green".into(), PinValue::Bool(true));
        graph.connect(n, "normal", output_id, "normal");
        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        let mat = try_build_standard_material(&graph, asset_server).expect("trivial");
        assert!(mat.flip_normal_map_y);
    }

    #[test]
    fn rejects_math_node_on_pbr_pin() {
        let mut graph = MaterialGraph::new("Math", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let m = graph.add_node("math/multiply", [-200.0, 0.0]);
        graph.connect(m, "result", output_id, "roughness");
        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(try_build_standard_material(&graph, asset_server).is_none());
    }

    #[test]
    fn rejects_split_metallic_roughness_textures() {
        let mut graph = MaterialGraph::new("SplitMR", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let tex_m = graph.add_node("texture/sample", [-200.0, -100.0]);
        let tex_r = graph.add_node("texture/sample", [-200.0, 100.0]);
        if let Some(n) = graph.get_node_mut(tex_m) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("a.rmip".into()));
        }
        if let Some(n) = graph.get_node_mut(tex_r) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("b.rmip".into()));
        }
        graph.connect(tex_m, "b", output_id, "metallic");
        graph.connect(tex_r, "g", output_id, "roughness");
        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(try_build_standard_material(&graph, asset_server).is_none());
    }

    #[test]
    fn accepts_imported_glb_shape() {
        // Mirrors what `pbr_build::build_surface_graph` produces: one MR
        // texture, one normal texture, one base color texture all wired
        // through a single `output/surface` node, no math.
        let mut graph = MaterialGraph::new("Imported", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;

        let bc = graph.add_node("texture/sample", [-200.0, -200.0]);
        if let Some(n) = graph.get_node_mut(bc) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("bc.rmip".into()));
        }
        graph.connect(bc, "color", output_id, "base_color");
        graph.connect(bc, "a", output_id, "alpha");

        let mr = graph.add_node("texture/sample", [-200.0, -50.0]);
        if let Some(n) = graph.get_node_mut(mr) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("mr.rmip".into()));
        }
        graph.connect(mr, "g", output_id, "roughness");
        graph.connect(mr, "b", output_id, "metallic");

        let n = graph.add_node("texture/sample_normal", [-200.0, 100.0]);
        if let Some(node) = graph.get_node_mut(n) {
            node.input_values
                .insert("texture".into(), PinValue::TexturePath("n.rmip".into()));
        }
        graph.connect(n, "normal", output_id, "normal");

        // Constants on the factor pins, as importer emits.
        if let Some(out) = graph.get_node_mut(output_id) {
            out.input_values
                .insert("base_color".into(), PinValue::Color([1.0, 1.0, 1.0, 1.0]));
            out.input_values
                .insert("metallic".into(), PinValue::Float(1.0));
            out.input_values
                .insert("roughness".into(), PinValue::Float(1.0));
            out.input_values
                .insert("emissive".into(), PinValue::Vec3([8.0, 0.0, 0.0]));
            out.input_values
                .insert("alpha".into(), PinValue::Float(1.0));
            // `pbr_build` broadcasts glTF's scalar specular factor into the
            // Vec3 pin. Leaving this out of the test is how every imported
            // model silently fell off the fast path.
            out.input_values
                .insert("reflectance".into(), PinValue::Vec3([0.4, 0.4, 0.4]));
        }

        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        let mat = try_build_standard_material(&graph, asset_server).expect("trivial");
        assert!(mat.base_color_texture.is_some());
        assert!(mat.metallic_roughness_texture.is_some());
        assert!(mat.normal_map_texture.is_some());
        // HDR emissive lands as a LinearRgba > 1.0 — what bloom needs.
        assert_eq!(mat.emissive.red, 8.0);
        assert_eq!(mat.reflectance, 0.4);
    }

    #[test]
    fn coloured_reflectance_goes_to_codegen() {
        // A per-channel reflectance has no StandardMaterial field to land in,
        // so it must not be flattened to one channel here.
        let mut graph = MaterialGraph::new("Tinted", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        if let Some(out) = graph.get_node_mut(output_id) {
            out.input_values
                .insert("reflectance".into(), PinValue::Vec3([0.5, 0.2, 0.2]));
        }
        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(try_build_standard_material(&graph, asset_server).is_none());
    }

    #[test]
    fn accepts_param_color_on_base_color() {
        // A "master" graph: a single Color Parameter wired into base_color.
        // Should classify as trivial and bake the param's authored default
        // into the StandardMaterial's base_color.
        let mut graph = MaterialGraph::new("Param", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let p = graph.add_node("param/color", [-200.0, 0.0]);
        if let Some(n) = graph.get_node_mut(p) {
            n.input_values
                .insert("name".into(), PinValue::String("BaseColor".into()));
            n.input_values
                .insert("default".into(), PinValue::Color([0.25, 0.5, 0.75, 1.0]));
        }
        graph.connect(p, "value", output_id, "base_color");

        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        let mat = try_build_standard_material(&graph, asset_server).expect("trivial");
        let bc = mat.base_color.to_linear();
        assert!((bc.red - 0.25).abs() < 1e-4);
        assert!((bc.green - 0.5).abs() < 1e-4);
        assert!((bc.blue - 0.75).abs() < 1e-4);
    }

    #[test]
    fn accepts_param_float_on_metallic() {
        let mut graph = MaterialGraph::new("Param", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let p = graph.add_node("param/float", [-200.0, 0.0]);
        if let Some(n) = graph.get_node_mut(p) {
            n.input_values
                .insert("name".into(), PinValue::String("Metallic".into()));
            n.input_values
                .insert("default".into(), PinValue::Float(0.7));
        }
        graph.connect(p, "value", output_id, "metallic");

        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        let mat = try_build_standard_material(&graph, asset_server).expect("trivial");
        assert!((mat.metallic - 0.7).abs() < 1e-4);
    }

    #[test]
    fn rejects_uv_scale_driving_base_color() {
        // Reproduction for the user's bug: a `texture/sample` whose `uv` is
        // driven by `input/uv_scale` (or any node at all) must NOT be
        // classified as trivial. The trivial fast path can only model a
        // sample that uses raw mesh UVs — anything else needs full codegen.
        let mut graph = MaterialGraph::new("Tiled", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let sampler = graph.add_node("texture/sample", [-200.0, -200.0]);
        if let Some(n) = graph.get_node_mut(sampler) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("tex.png".into()));
        }
        let uv_scale = graph.add_node("input/uv_scale", [-400.0, -300.0]);
        if let Some(n) = graph.get_node_mut(uv_scale) {
            n.input_values
                .insert("scale".into(), PinValue::Vec2([50.0, 50.0]));
        }
        graph.connect(uv_scale, "uv", sampler, "uv");
        graph.connect(sampler, "color", output_id, "base_color");

        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(
            try_build_standard_material(&graph, asset_server).is_none(),
            "graph with uv_scale feeding texture/sample.uv must fall through to codegen"
        );
    }

    /// The `uv` check covers the metallic/roughness texture too, which reaches
    /// its sampler through `pin_texture_source` rather than directly — the path
    /// a per-site guard is most likely to miss, since the sampler is found via
    /// a shared helper instead of at the acceptance site.
    #[test]
    fn rejects_uv_scale_driving_the_metallic_roughness_texture() {
        let mut graph = MaterialGraph::new("TiledMR", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let sampler = graph.add_node("texture/sample", [-200.0, 0.0]);
        if let Some(n) = graph.get_node_mut(sampler) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("mr.png".into()));
        }
        let uv_scale = graph.add_node("input/uv_scale", [-400.0, 0.0]);
        graph.connect(uv_scale, "uv", sampler, "uv");
        graph.connect(sampler, "b", output_id, "metallic");
        graph.connect(sampler, "g", output_id, "roughness");

        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(
            try_build_standard_material(&graph, asset_server).is_none(),
            "uv math on the shared MR sampler must fall through to codegen"
        );
    }

    /// Anti-tiling lives in the generated shader. Taken by this path the switch
    /// would show as on in the editor and change nothing.
    #[test]
    fn rejects_anti_tiling() {
        let mut graph = MaterialGraph::new("Ground", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let sampler = graph.add_node("texture/sample", [-200.0, 0.0]);
        graph
            .get_node_mut(sampler)
            .unwrap()
            .input_values
            .insert("texture".into(), PinValue::TexturePath("grass.png".into()));
        graph.connect(sampler, "color", output_id, "base_color");

        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(try_build_standard_material(&graph, asset_server).is_some());
        graph.get_node_mut(sampler).unwrap().input_values.insert("anti_tiling".into(), PinValue::Bool(true));
        assert!(try_build_standard_material(&graph, asset_server).is_none());
    }

    /// The graph-wide check is deliberately stricter than a per-site one: a
    /// `uv` connection in a subgraph that never reaches the output still
    /// rejects. That is the safe direction — rejecting means "compile via
    /// codegen", which is always correct and only slower, whereas a permissive
    /// classifier renders a graph wrong with no fallback.
    #[test]
    fn rejects_uv_math_even_in_a_disconnected_subgraph() {
        let mut graph = MaterialGraph::new("Orphan", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let used = graph.add_node("texture/sample", [-200.0, 0.0]);
        if let Some(n) = graph.get_node_mut(used) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("base.png".into()));
        }
        graph.connect(used, "color", output_id, "base_color");

        // An orphaned sampler with UV math, wired to nothing downstream.
        let orphan = graph.add_node("texture/sample", [-200.0, -400.0]);
        let uv_scale = graph.add_node("input/uv_scale", [-400.0, -400.0]);
        graph.connect(uv_scale, "uv", orphan, "uv");

        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(
            try_build_standard_material(&graph, asset_server).is_none(),
            "a uv connection anywhere in the graph rejects the trivial path"
        );
    }

    /// The bug this exists for: alpha-masked foliage. `alpha_mode` was already
    /// set on the base, but with no `base_color_texture` the prepass sampled
    /// opaque white and cut nothing, so it wrote depth for the whole leaf quad.
    /// The forward pass depth-tests against that, so anything behind a leaf's
    /// transparent region was never shaded — foliage and signs rendered as
    /// solid cards. The base needs the albedo texture, alpha included.
    #[test]
    fn the_base_gets_the_albedo_texture_so_the_prepass_can_cut_alpha() {
        let mut graph = MaterialGraph::new("Leaves", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;

        let bc = graph.add_node("texture/sample", [-200.0, 0.0]);
        if let Some(n) = graph.get_node_mut(bc) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("leaf.rmip".into()));
        }
        graph.connect(bc, "color", output_id, "base_color");
        graph.connect(bc, "a", output_id, "alpha");

        let app = asset_app();
        let mut mat = StandardMaterial::default();
        apply_base_approximation(&mut mat, &graph, app.world().resource::<AssetServer>());
        assert!(
            mat.base_color_texture.is_some(),
            "without this the prepass cannot alpha-cut foliage"
        );
    }

    /// The approximation has to survive a graph the *strict* classifier
    /// rejects — that is the whole point of it existing separately. A UV-math
    /// node makes this non-trivial, but the albedo, normal and MR maps are
    /// still exactly what the prepass, shadow pass and deferred G-buffer need.
    #[test]
    fn a_non_trivial_graph_still_yields_a_usable_base() {
        let mut graph = MaterialGraph::new("Scrolled", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;

        // UV math — an instant rejection for `try_build_standard_material`.
        let uv = graph.add_node("input/uv_scale", [-600.0, 0.0]);

        let bc = graph.add_node("texture/sample", [-400.0, 0.0]);
        if let Some(n) = graph.get_node_mut(bc) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("bc.rmip".into()));
        }
        graph.connect(uv, "uv", bc, "uv");
        graph.connect(bc, "color", output_id, "base_color");

        let mr = graph.add_node("texture/sample", [-400.0, 200.0]);
        if let Some(n) = graph.get_node_mut(mr) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("mr.rmip".into()));
        }
        graph.connect(mr, "g", output_id, "roughness");
        graph.connect(mr, "b", output_id, "metallic");

        let nm = graph.add_node("texture/sample_normal", [-400.0, 400.0]);
        if let Some(n) = graph.get_node_mut(nm) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("n.rmip".into()));
        }
        graph.connect(nm, "normal", output_id, "normal");

        let app = asset_app();
        let asset_server = app.world().resource::<AssetServer>();
        assert!(
            try_build_standard_material(&graph, asset_server).is_none(),
            "uv math must stay off the trivial fast path"
        );

        let mut mat = StandardMaterial::default();
        apply_base_approximation(&mut mat, &graph, asset_server);
        assert!(mat.base_color_texture.is_some());
        assert!(mat.metallic_roughness_texture.is_some());
        assert!(mat.normal_map_texture.is_some());
    }

    /// Two separate greyscale maps cannot ride StandardMaterial's single
    /// `metallic_roughness_texture`, so the base keeps the factors rather than
    /// binding whichever map it happened to see last. The generated shader
    /// supplies the real values in the forward pass either way.
    #[test]
    fn split_metallic_and_roughness_maps_leave_the_base_texture_unset() {
        let mut graph = MaterialGraph::new("Split", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;

        let m = graph.add_node("texture/sample", [-400.0, 0.0]);
        if let Some(n) = graph.get_node_mut(m) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("m.rmip".into()));
        }
        graph.connect(m, "b", output_id, "metallic");

        let r = graph.add_node("texture/sample", [-400.0, 200.0]);
        if let Some(n) = graph.get_node_mut(r) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("r.rmip".into()));
        }
        graph.connect(r, "g", output_id, "roughness");

        let app = asset_app();
        let mut mat = StandardMaterial::default();
        apply_base_approximation(&mut mat, &graph, app.world().resource::<AssetServer>());
        assert!(mat.metallic_roughness_texture.is_none());
    }

    /// What the spec-gloss importer writes: per-pixel gloss inverted into the
    /// roughness pin, with the pin's own constant left at `1 - glossinessFactor`
    /// = 0.0. Taking that constant made the base a perfect mirror, which the
    /// deferred G-buffer and Solari both shade from.
    #[test]
    fn roughness_from_a_maths_node_does_not_leave_the_base_a_mirror() {
        let mut graph = MaterialGraph::new("Wet stone", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        if let Some(n) = graph.get_node_mut(output_id) {
            n.input_values
                .insert("roughness".into(), PinValue::Float(0.0));
        }

        let sg = graph.add_node("texture/sample", [-400.0, 0.0]);
        if let Some(n) = graph.get_node_mut(sg) {
            n.input_values
                .insert("texture".into(), PinValue::TexturePath("sg.rmip".into()));
        }
        let invert = graph.add_node("math/one_minus", [-200.0, 0.0]);
        graph.connect(sg, "a", invert, "value");
        graph.connect(invert, "result", output_id, "roughness");

        let app = asset_app();
        let mut mat = StandardMaterial::default();
        apply_base_approximation(&mut mat, &graph, app.world().resource::<AssetServer>());
        assert_eq!(mat.perceptual_roughness, UNREPRESENTABLE_ROUGHNESS);
    }

    /// An unwired roughness pin is a real authored value and is kept.
    #[test]
    fn a_constant_roughness_is_kept() {
        let mut graph = MaterialGraph::new("Mirror", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        if let Some(n) = graph.get_node_mut(output_id) {
            n.input_values
                .insert("roughness".into(), PinValue::Float(0.0));
        }

        let app = asset_app();
        let mut mat = StandardMaterial::default();
        apply_base_approximation(&mut mat, &graph, app.world().resource::<AssetServer>());
        assert_eq!(mat.perceptual_roughness, 0.0);
    }

    /// Only what the base cannot hold is measured: a procedural colour is, a
    /// parameter or an imported texture beside it is not.
    #[test]
    fn computed_pins_are_the_ones_the_base_cannot_hold() {
        let mut graph = MaterialGraph::new("Plaster", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        assert_eq!(computed_pins(&graph), ComputedPins::default());

        let noise = graph.add_node("procedural/noise_perlin", [-200.0, 0.0]);
        graph.connect(noise, "value", output_id, "base_color");
        let rough = graph.add_node("param/float", [-200.0, 100.0]);
        if let Some(n) = graph.get_node_mut(rough) {
            n.input_values.insert("default".into(), PinValue::Float(0.7));
        }
        graph.connect(rough, "value", output_id, "roughness");
        let glow = graph.add_node("texture/sample", [-200.0, 200.0]);
        graph.connect(glow, "rgb", output_id, "emissive");
        assert_eq!(computed_pins(&graph), ComputedPins { base_color: true, ..Default::default() });
    }

    /// Glass whose dirt decides how clear it is has to be measured, or it is
    /// ray traced as a wall. Nothing asks for the alpha of a solid material.
    #[test]
    fn a_blended_materials_computed_alpha_is_measured() {
        let mut graph = MaterialGraph::new("Glass", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let noise = graph.add_node("procedural/noise_perlin", [-200.0, 0.0]);
        graph.connect(noise, "value", output_id, "alpha");
        assert!(!computed_pins(&graph).alpha);
        graph.alpha_mode = GraphAlphaMode::Blend;
        assert!(computed_pins(&graph).alpha);

        let mut graph = MaterialGraph::new("Leaf", MaterialDomain::Surface);
        graph.alpha_mode = GraphAlphaMode::Blend;
        let output_id = graph.output_node().unwrap().id;
        let picture = graph.add_node("texture/sample", [-200.0, 0.0]);
        graph.connect(picture, "rgb", output_id, "base_color");
        graph.connect(picture, "a", output_id, "alpha");
        assert!(!computed_pins(&graph).alpha, "the colour texture carries it");
    }

    #[test]
    fn a_packed_metallic_roughness_texture_is_not_computed() {
        let mut graph = MaterialGraph::new("Imported", MaterialDomain::Surface);
        let output_id = graph.output_node().unwrap().id;
        let mr = graph.add_node("texture/sample", [-200.0, 0.0]);
        graph.connect(mr, "b", output_id, "metallic");
        graph.connect(mr, "g", output_id, "roughness");
        assert!(!computed_pins(&graph).any());
    }

    /// The ray tracer shades a graph material from its base, so an authored
    /// reflectance has to be there; a per-channel one has no scalar home.
    #[test]
    fn the_base_carries_a_uniform_reflectance() {
        let base_with = |value: PinValue| {
            let mut graph = MaterialGraph::new("Hair", MaterialDomain::Surface);
            let output_id = graph.output_node().unwrap().id;
            if let Some(n) = graph.get_node_mut(output_id) {
                n.input_values.insert("reflectance".into(), value);
            }
            let app = asset_app();
            let mut mat = StandardMaterial::default();
            apply_base_approximation(&mut mat, &graph, app.world().resource::<AssetServer>());
            mat.reflectance
        };
        assert_eq!(base_with(PinValue::Vec3([0.284, 0.284, 0.284])), 0.284);
        assert_eq!(base_with(PinValue::Vec3([0.2, 0.3, 0.4])), 0.5);
    }
}
