//! The import pipeline as one call: convert, write, and announce.
//!
//! [`convert_to_glb`](crate::convert_to_glb) produces bytes, textures and
//! materials in memory and stops there, which is right — it knows nothing about
//! projects. This is the other half: where those go on disk, and the event that
//! turns each extracted material into a `.material` file.
//!
//! It lives here rather than beside one of its callers because it has two. A
//! model dropped into the viewport and a model installed from the marketplace
//! must arrive identically — same GLB, same `textures/`, same materials — and
//! the surest way to guarantee that is for there to be one function rather than
//! two that agree today.

use std::path::Path;

use renzora::bevy::prelude::*;

/// Run the import pipeline on `source`, write the model beside `dest` (as
/// `<stem>.rvg`, see `model_file`), dump extracted textures under
/// `<model_dir>/textures/`, and fire one `PbrMaterialExtracted` event per
/// material so `renzora_shader::material` writes a `.material` file per entry.
///
/// Returns the file written, which the caller loads: `dest` with the
/// extension of what was stored. Logs and falls back to a plain file copy to
/// `dest` on failure, so the model still loads, just without per-material
/// editable graphs; `None` only when nothing could be written at all.
pub fn run_import_pipeline(
    world: &mut renzora::bevy::ecs::world::World,
    source: &Path,
    dest: &Path,
    model_dir: &Path,
    project_path: &Path,
) -> Option<std::path::PathBuf> {
    let done = convert_in_place(source, dest, model_dir, None)?;
    announce_materials(world, &done, project_path);
    Some(done.written)
}

/// What [`convert_in_place`] wrote, and the materials still to announce.
pub struct ConvertedInPlace {
    /// The model file written: `dest` with the extension of what was stored.
    pub written: std::path::PathBuf,
    pub model_dir: std::path::PathBuf,
    pub materials: Vec<crate::ExtractedPbrMaterial>,
}

/// The half of [`run_import_pipeline`] that needs no `World`: convert `source`,
/// write the model beside `dest` and its textures under `model_dir/textures/`.
/// Safe on any thread. The conversion runs in the companion when `remote` has
/// one connected (the same `model_convert` job the import window uses), and
/// here otherwise.
///
/// Falls back to a plain copy to `dest` when the conversion fails, as
/// [`run_import_pipeline`] does; `None` only when nothing could be written.
pub fn convert_in_place(
    source: &Path,
    dest: &Path,
    model_dir: &Path,
    remote: Option<&renzora_platform_api::CompanionRemote>,
) -> Option<ConvertedInPlace> {
    use crate::{convert_to_glb, ImportSettings};

    // Skip mesh optimization for the drop path — these reorder triangle
    // buffers and are only meaningful for re-importing source files. The
    // drop pipeline is for getting an existing GLB into the project quickly.
    let settings = ImportSettings {
        optimize_vertex_cache: false,
        optimize_overdraw: false,
        optimize_vertex_fetch: false,
        ..Default::default()
    };

    // Not a plugin's format: the companion loads no plugins to convert it.
    let remote = remote.filter(|_| crate::formats::converts_in_companion(source));
    let in_companion = remote.and_then(|remote| {
        let out_dir = std::env::temp_dir().join(format!(
            "renzora-in-place-{}-{:016x}",
            std::process::id(),
            renzora_scene_api::SceneEntityId::new_random().0
        ));
        let args = crate::remote::ConvertArgs { source: source.to_path_buf(), settings: settings.clone(), out_dir: out_dir.clone() };
        let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let answer = remote.run(crate::remote::CONVERT_KIND, name, &args, &mut |_, _| {})?;
        let result = answer
            .and_then(|json| serde_json::from_str::<crate::remote::Converted>(&json).map_err(|e| e.to_string()))
            .and_then(|converted| converted.into_result().map_err(|e| e.to_string()));
        let _ = std::fs::remove_dir_all(&out_dir);
        match result {
            Ok(result) => Some(Ok(result)),
            // Converted here instead, which reports its own failure.
            Err(why) => {
                warn!("[import] the companion could not convert {:?} ({why}); converting it here", source);
                None
            }
        }
    });
    let result = match in_companion.unwrap_or_else(|| convert_to_glb(source, &settings)) {
        Ok(r) => r,
        Err(e) => {
            if extract_animations_beside(source, None, model_dir, &settings) > 0 {
                info!("[import] {:?} has no model to convert; its animations were extracted", source);
            }
            warn!(
                "[import] convert failed for {:?}: {}; falling back to plain copy",
                source, e
            );
            if source != dest {
                if let Err(ce) = std::fs::copy(source, dest) {
                    error!("[import] copy fallback failed: {}", ce);
                    return None;
                }
            }
            return Some(ConvertedInPlace { written: dest.to_path_buf(), model_dir: model_dir.to_path_buf(), materials: Vec::new() });
        }
    };

    // Clips out first, then the GLB compacted, as the import window does: the
    // runtime plays the `.anim` files, so the keyframes left embedded (and the
    // bytes of textures written out above) are dead weight in the model file.
    let clips = extract_animations_beside(source, Some(&result.glb_bytes), model_dir, &settings);
    let glb = match crate::compact_glb(&result.glb_bytes, settings.extract_animations && clips > 0) {
        Ok(compacted) => compacted,
        Err(e) => {
            warn!("[import] GLB compaction failed for {:?}: {e}", source);
            result.glb_bytes.clone()
        }
    };

    let (bytes, extension) = crate::model_file(&glb);
    let dest = dest.with_extension(extension);
    if let Err(e) = std::fs::write(&dest, &bytes) {
        error!("[import] write model to {:?}: {}", dest, e);
        return None;
    }

    if !result.extracted_textures.is_empty() {
        let tex_dir = model_dir.join("textures");
        if let Err(e) = std::fs::create_dir_all(&tex_dir) {
            warn!("[import] create textures dir: {}", e);
        } else {
            for tex in &result.extracted_textures {
                let tex_path = tex_dir.join(format!("{}.{}", tex.name, tex.extension));
                if let Err(e) = tex.write_to(&tex_path) {
                    warn!("[import] write texture '{}': {}", tex.name, e);
                }
            }
        }
    }

    Some(ConvertedInPlace { written: dest, model_dir: model_dir.to_path_buf(), materials: result.extracted_materials })
}

/// Write `source`'s animations as `.anim` clips in `<model_dir>/animations/`,
/// with the rest pose they were keyed on beside them as `<stem>.skel`, which is
/// where clip discovery looks when the model is placed in a scene. Returns how
/// many clips were written.
///
/// The import window has always done this; the in-place path did not, so a
/// model copied into the project and imported where it stood (a marketplace
/// install, `import_model` on a project file) arrived with its mesh and no
/// clips, and spawned with no Animator.
///
/// `glb` is the converted model, or `None` when conversion failed: an
/// animation-only FBX or BVH has no mesh to convert but still carries clips.
/// glTF keeps its keyframes in the converted GLB; the FBX and USD converters
/// emit geometry only, so theirs are sampled from the source, as the window
/// does.
fn extract_animations_beside(
    source: &Path,
    glb: Option<&[u8]>,
    model_dir: &Path,
    settings: &crate::ImportSettings,
) -> usize {
    if !settings.extract_animations {
        return 0;
    }
    let anim_dir = model_dir.join("animations");
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let result = match (ext.as_str(), glb) {
        ("fbx", _) => crate::extract_animations_from_fbx(source, &anim_dir, settings),
        ("usd" | "usda" | "usdc" | "usdz", _) => crate::extract_animations_from_usd(source, &anim_dir),
        ("bvh", _) => crate::extract_animations_from_bvh(source, &anim_dir),
        (_, Some(glb)) => crate::extract_animations_from_glb(glb, &anim_dir),
        (_, None) => return 0,
    };
    let extracted = match result {
        Ok(r) => r,
        Err(e) => {
            warn!("[import] could not extract the animations of {}: {e}", source.display());
            return 0;
        }
    };
    for w in &extracted.warnings {
        warn!("[import] {}: {w}", source.display());
    }
    if let (Some(glb), false) = (glb, extracted.written_files.is_empty()) {
        let stem = source.file_stem().and_then(|s| s.to_str()).unwrap_or("model");
        if let Err(e) = crate::write_rest_skeleton(glb, &anim_dir, stem, &extracted.written_files) {
            warn!("[import] rest skeleton for {}: {e}", source.display());
        }
    }
    extracted.written_files.len()
}

/// The half of [`run_import_pipeline`] that needs the `World`: one
/// `PbrMaterialExtracted` per material [`convert_in_place`] found, so a
/// `.material` file is written for each.
pub fn announce_materials(
    world: &mut renzora::bevy::ecs::world::World,
    done: &ConvertedInPlace,
    project_path: &Path,
) {
    let model_dir = done.model_dir.as_path();
    if !done.materials.is_empty() {
        let mat_dir = model_dir.join("materials");
        // Texture URIs from the converter are relative to the model folder
        // (e.g. `textures/diffuse.png`). The material observer wants
        // project-relative paths so the resolver can find them — prefix with
        // the model folder's location under the project root.
        let model_rel = model_dir
            .strip_prefix(project_path)
            .ok()
            .and_then(|p| p.to_str())
            .map(|s| s.replace('\\', "/"))
            .unwrap_or_default();
        let prefix = |uri: &Option<String>| -> Option<String> {
            uri.as_ref().map(|u| {
                if model_rel.is_empty() {
                    u.clone()
                } else {
                    format!("{}/{}", model_rel, u)
                }
            })
        };

        for mat in &done.materials {
            world.trigger(renzora_scene_api::PbrMaterialExtracted {
                name: mat.name.clone(),
                output_dir: mat_dir.clone(),
                project_root: project_path.to_path_buf(),
                base_color: mat.base_color,
                metallic: mat.metallic,
                roughness: mat.roughness,
                emissive: mat.emissive,
                base_color_texture: prefix(&mat.base_color_texture),
                normal_texture: prefix(&mat.normal_texture),
                metallic_roughness_texture: prefix(&mat.metallic_roughness_texture),
                roughness_texture: prefix(&mat.roughness_texture),
                metallic_texture: prefix(&mat.metallic_texture),
                emissive_texture: prefix(&mat.emissive_texture),
                occlusion_texture: prefix(&mat.occlusion_texture),
                specular_glossiness_texture: prefix(&mat.specular_glossiness_texture),
                opacity_texture: prefix(&mat.opacity_texture),
                specular_texture: prefix(&mat.specular_texture),
                advanced: mat.advanced.rewrite_textures(prefix),
                alpha_mode: match mat.alpha_mode {
                    crate::ExtractedAlphaMode::Opaque => {
                        renzora_scene_api::PbrAlphaMode::Opaque
                    }
                    crate::ExtractedAlphaMode::Mask => renzora_scene_api::PbrAlphaMode::Mask,
                    crate::ExtractedAlphaMode::Blend => renzora_scene_api::PbrAlphaMode::Blend,
                },
                alpha_cutoff: mat.alpha_cutoff,
                double_sided: mat.double_sided,
            });
        }
    }
}

/// [`import_tree_in_place`] without the `World`, for a worker thread: convert
/// every model under `root` (in the companion when `remote` has one), write
/// the files, and replace each source with its model file. Each model's
/// materials are passed to `done` to be announced on the main thread with
/// [`announce_materials`].
///
/// A marketplace model install used to run the whole of this inside a command
/// on the main thread, and an FBX with a few 4K textures froze the editor for
/// seconds while it converted.
pub fn import_tree_in_background(
    root: &Path,
    remote: Option<&renzora_platform_api::CompanionRemote>,
    done: &mut dyn FnMut(ConvertedInPlace),
) {
    let mut sources: Vec<std::path::PathBuf> = Vec::new();
    collect_models(root, &mut sources);
    for source in sources {
        let Some(model_dir) = source.parent().map(Path::to_path_buf) else {
            continue;
        };
        let Some(converted) = convert_in_place(&source, &source, &model_dir, remote) else {
            continue;
        };
        // As in `import_tree_in_place`: the model file replaces its source.
        if converted.written != source {
            if let Err(e) = std::fs::remove_file(&source) {
                warn!("[import] could not remove {}: {e}", source.display());
            }
        }
        done(converted);
    }
}

/// Put every model file under `root` through the import pipeline, in place.
///
/// `root` may be a single file or a folder; both are walked the same way,
/// because the difference is the packaging a downloader happened to produce
/// rather than anything about the asset.
///
/// Each source becomes a sibling `.rvg` with its textures in `textures/` and a
/// `.material` per material, which is the layout the engine loads. A source that
/// is **already** GLB still goes through: the converter is what extracts the
/// materials, and skipping it would leave a model that renders untextured.
///
/// Failures are logged per file and the rest continue. A model the pipeline
/// cannot read is still on disk exactly as it was written, which is strictly
/// better than reporting failure and leaving nothing.
///
/// # Why this is here and not beside a caller
///
/// It has three now, and they must agree exactly: a marketplace install, a model
/// dropped into the viewport, and anything draining
/// [`renzora_project_api::ImportInPlaceQueue`] — which is how a plugin that cannot link this
/// crate asks for an import. Three copies that agree today is the shape that
/// stops agreeing quietly.
pub fn import_tree_in_place(world: &mut renzora::bevy::ecs::world::World, root: &Path) {
    let Some(project) = world.get_resource::<renzora_project_api::CurrentProject>() else {
        warn!("[import] no project open, so {:?} cannot be imported", root);
        return;
    };
    let project_path = project.path.clone();

    let mut sources: Vec<std::path::PathBuf> = Vec::new();
    collect_models(root, &mut sources);
    if sources.is_empty() {
        return;
    }
    for source in sources {
        let Some(model_dir) = source.parent().map(Path::to_path_buf) else {
            continue;
        };
        let Some(written) = run_import_pipeline(world, &source, &source, &model_dir, &project_path) else {
            continue;
        };
        // The source is replaced by its model file, not kept beside it: two
        // files describing one model is what makes an asset browser show it
        // twice.
        if written != source {
            if let Err(e) = std::fs::remove_file(&source) {
                warn!("[import] could not remove {}: {e}", source.display());
            }
        }
    }
}

/// Every importable file at or under `path`, depth-first.
fn collect_models(path: &Path, out: &mut Vec<std::path::PathBuf>) {
    if path.is_file() {
        if crate::detect_format(path).is_some() {
            out.push(path.to_path_buf());
        }
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    for entry in entries.flatten() {
        collect_models(&entry.path(), out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model imported where it stands gets its clips beside it, where clip
    /// discovery looks, exactly as one imported through the window does.
    #[test]
    fn in_place_import_writes_clips_beside_the_model() {
        let dir = std::env::temp_dir().join(format!("renzora_in_place_anim_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("Hero.glb");
        std::fs::write(&source, crate::anim_extract::tests::tiny_glb()).unwrap();

        let done = convert_in_place(&source, &source, &dir, None).expect("the model converts");

        let anim_dir = dir.join("animations");
        assert!(anim_dir.join("talk.anim").is_file(), "the clip is extracted");
        assert!(anim_dir.join("Hero.skel").is_file(), "its rest pose is written beside it");
        assert!(done.written.is_file(), "the model itself is still written");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
