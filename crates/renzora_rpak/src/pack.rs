#![allow(unused_mut, dead_code, unused_variables)]

//! Packing: create `.rpak` archives from a project directory.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::format::{
    encode_footer, encode_index, Compression, Header, PakEntry, FOOTER_LEN, FORMAT_VERSION,
    HEADER_FLAG_INDEX_COMPRESSED, HEADER_LEN,
};

/// Normalize a path into a canonical archive key: forward slashes, no `.`
/// segments, and no empty segments (collapsing `//`).
///
/// This matters because scene files can store paths with OS-native separators
/// — a script saved on Windows as `scripts\foo.lua` is escaped in RON as
/// `scripts\\foo.lua`, and the packer's textual scan turns the doubled
/// backslash into a doubled slash. Without collapsing, the entry is keyed
/// `scripts//foo.lua` while the runtime looks it up as `scripts/foo.lua`, so
/// the asset is never found. Normalizing both sides to the same canonical key
/// keeps subdirectory assets (scripts, models, …) loadable from the archive.
fn normalize_archive_key(path: &str) -> String {
    path.replace('\\', "/")
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// Extensions whose contents are already compressed. Re-compressing them with
/// zstd costs CPU (a lot at high levels) for essentially no size win and just
/// falls back to `Stored` anyway, so we store them verbatim and skip the pass.
fn is_already_compressed(path: &str) -> bool {
    const SKIP: &[&str] = &[
        // Images
        ".png", ".jpg", ".jpeg", ".webp", ".gif",
        // Audio
        ".ogg", ".mp3", ".flac",
        // GPU/baked textures and other already-compressed containers
        ".rmip", ".ktx2", ".basis", ".dds",
        // Gzipped SVG
        ".svgz",
        ".zst", ".zip",
    ];
    let lower = path.to_ascii_lowercase();
    SKIP.iter().any(|ext| lower.ends_with(ext))
}

/// Compress one entry. Returns `(Stored, None)` for already-compressed formats
/// or when zstd fails to shrink the data, otherwise `(Zstd, Some(bytes))`.
fn compress_entry(path: &str, data: &[u8], level: i32) -> io::Result<(Compression, Option<Vec<u8>>)> {
    if is_already_compressed(path) {
        return Ok((Compression::Stored, None));
    }
    let z = zstd::encode_all(data, level).map_err(io::Error::other)?;
    if (z.len() as u64) < data.len() as u64 {
        Ok((Compression::Zstd, Some(z)))
    } else {
        Ok((Compression::Stored, None))
    }
}

/// Compress all entries, in parallel across cores on native targets.
#[cfg(not(target_arch = "wasm32"))]
fn compress_entries(
    items: &[(&String, &Vec<u8>)],
    level: i32,
) -> io::Result<Vec<(Compression, Option<Vec<u8>>)>> {
    use rayon::prelude::*;
    items
        .par_iter()
        .map(|&(p, d)| compress_entry(p, d, level))
        .collect()
}

/// WASM has no thread pool; the runtime never packs anyway, but keep it building.
#[cfg(target_arch = "wasm32")]
fn compress_entries(
    items: &[(&String, &Vec<u8>)],
    level: i32,
) -> io::Result<Vec<(Compression, Option<Vec<u8>>)>> {
    items
        .iter()
        .map(|&(p, d)| compress_entry(p, d, level))
        .collect()
}

/// Collects files and writes them into an `.rpak` archive.
pub struct RpakPacker {
    /// path (relative, forward-slash) -> file contents
    entries: BTreeMap<String, Vec<u8>>,
}

impl Default for RpakPacker {
    fn default() -> Self {
        Self::new()
    }
}

impl RpakPacker {
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Add a file with the given archive-relative path.
    pub fn add_file(&mut self, archive_path: &str, data: Vec<u8>) {
        self.entries.insert(normalize_archive_key(archive_path), data);
    }

    /// Add a file from disk, computing the archive path relative to `base_dir`.
    pub fn add_from_disk(&mut self, base_dir: &Path, file_path: &Path) -> io::Result<()> {
        let relative = file_path
            .strip_prefix(base_dir)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let archive_path = relative.to_string_lossy().replace('\\', "/");
        let data = std::fs::read(file_path)?;
        self.add_file(&archive_path, data);
        Ok(())
    }

    /// Total number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Read the bytes of an entry by archive path.
    pub fn get(&self, archive_path: &str) -> Option<&[u8]> {
        self.entries.get(archive_path).map(|v| v.as_slice())
    }

    /// Serialize the archive into v2 bytes: header + per-entry-compressed
    /// data + (optionally compressed) index.
    ///
    /// Returns the standalone rpak content with no footer — append the
    /// 16-byte footer from [`crate::format::encode_footer`] when embedding
    /// in a host binary.
    pub fn finish(self, compression_level: i32) -> io::Result<Vec<u8>> {
        // Reserve header space; we'll backfill once the index offset is known.
        let mut out: Vec<u8> = vec![0u8; HEADER_LEN as usize];

        // ── Pass 1: compress every payload (in parallel off-wasm), then lay
        // them out sequentially so offsets stay deterministic. Already-compressed
        // formats skip zstd entirely (see `compress_entry`) — at high levels those
        // passes are the bulk of the cost and gain nothing.
        let items: Vec<(&String, &Vec<u8>)> = self.entries.iter().collect();
        let compressed = compress_entries(&items, compression_level)?;

        let mut entries: Vec<PakEntry> = Vec::with_capacity(items.len());
        for ((path, data), (compression, payload)) in items.iter().zip(compressed) {
            let uncompressed_size = data.len() as u64;
            let entry_offset = out.len() as u64;
            // `payload` is Some only when zstd actually shrank the data; otherwise
            // the original bytes are stored verbatim.
            let bytes: &[u8] = payload.as_deref().unwrap_or(data.as_slice());
            let compressed_size = bytes.len() as u64;
            out.extend_from_slice(bytes);

            entries.push(PakEntry {
                path: (*path).clone(),
                offset: entry_offset,
                compressed_size,
                uncompressed_size,
                compression,
                flags: 0,
                crc32: 0, // reserved for a later step
            });
        }

        // ── Pass 2: encode the index and (optionally) zstd it.
        let raw_index = encode_index(&entries);
        let index_uncompressed_len = raw_index.len();
        let compressed_index = zstd::encode_all(raw_index.as_slice(), compression_level)
            .map_err(io::Error::other)?;

        let (index_compress, stored_index): (bool, Vec<u8>) =
            if compressed_index.len() < index_uncompressed_len {
                (true, compressed_index)
            } else {
                (false, raw_index)
            };

        let index_offset = out.len() as u64;
        let index_compressed_len = stored_index.len();
        out.extend_from_slice(&stored_index);

        // ── Pass 3: backfill the header.
        let mut flags: u32 = 0;
        if index_compress {
            flags |= HEADER_FLAG_INDEX_COMPRESSED;
        }
        let header = Header {
            version: FORMAT_VERSION,
            flags,
            index_offset,
            index_compressed: index_compressed_len as u32,
            index_uncompressed: index_uncompressed_len as u32,
        };
        let mut header_bytes = Vec::with_capacity(HEADER_LEN as usize);
        header.write_into(&mut header_bytes);
        // Pad header to fixed length.
        while header_bytes.len() < HEADER_LEN as usize {
            header_bytes.push(0);
        }
        out[..HEADER_LEN as usize].copy_from_slice(&header_bytes);

        Ok(out)
    }

    /// Write the archive to a standalone `.rpak` file.
    pub fn write_to_file(self, path: &Path, compression_level: i32) -> io::Result<()> {
        let bytes = self.finish(compression_level)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, &bytes)?;
        Ok(())
    }

    /// Append the archive to a binary, creating a self-contained executable.
    /// The 16-byte footer carrying `rpak_total_size + RPAK_MAGIC` is written
    /// after the rpak content so the loader can locate the rpak start.
    pub fn append_to_binary(
        self,
        binary_path: &Path,
        output_path: &Path,
        compression_level: i32,
    ) -> io::Result<()> {
        let rpak_bytes = self.finish(compression_level)?;
        let binary_data = std::fs::read(binary_path)?;

        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut out = std::fs::File::create(output_path)?;
        out.write_all(&binary_data)?;
        out.write_all(&rpak_bytes)?;
        let footer = encode_footer(rpak_bytes.len() as u64);
        debug_assert_eq!(footer.len(), FOOTER_LEN as usize);
        out.write_all(&footer)?;
        out.flush()?;

        Ok(())
    }
}

/// Pack only files that are transitively referenced from project entry points.
///
/// Reads `project.toml` to find the main scene, then performs a BFS over
/// scene/script/config files, scanning quoted strings for asset paths.
/// Only files actually referenced end up in the archive.
///
/// If `allowed_extensions` is `Some`, only files whose extension (lowercase)
/// appears in the list will be considered during the walk.
pub fn pack_project(
    project_dir: &Path,
    allowed_extensions: Option<&[&str]>,
) -> io::Result<RpakPacker> {
    pack_project_with_progress(project_dir, allowed_extensions, |_| {})
}

/// Like [`pack_project`] but calls `on_packed(archive_key)` each time a
/// file is added to the archive, enabling real-time progress reporting.
pub fn pack_project_with_progress<P>(
    project_dir: &Path,
    allowed_extensions: Option<&[&str]>,
    mut on_packed: P,
) -> io::Result<RpakPacker>
where
    P: FnMut(&str),
{
    let mut packer = RpakPacker::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();

    // Helper: try to find a file on disk given an archive-relative path.
    let resolve = |archive_key: &str| -> Option<PathBuf> {
        let path = project_dir.join(archive_key);
        if path.is_file() {
            return Some(path);
        }
        None
    };

    // Compute the archive key for a disk path (project-root-relative, forward slashes).
    let archive_key_for = |disk_path: &Path| -> Option<String> {
        disk_path
            .strip_prefix(project_dir)
            .ok()
            .map(|rel| normalize_archive_key(&rel.to_string_lossy()))
    };

    // Try to pack a file by archive key if it passes the extension filter.
    let mut try_pack = |key: &str,
                        packer: &mut RpakPacker,
                        visited: &mut HashSet<String>,
                        queue: &mut VecDeque<String>,
                        on_packed: &mut P| {
        if visited.contains(key) {
            return;
        }
        // A reference that still climbs (`../secret.png` at the root) names a
        // file outside the project; `Path::strip_prefix` is lexical, so it
        // would otherwise be packed under a `..` key.
        if key.split('/').any(|seg| seg == "..") {
            return;
        }
        if let Some(exts) = allowed_extensions {
            let ext = Path::new(key)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            if let Some(ref ext) = ext {
                if !exts.iter().any(|a| a.eq_ignore_ascii_case(ext)) {
                    return;
                }
            }
        }
        if let Some(disk_path) = resolve(key) {
            if let Some(actual_key) = archive_key_for(&disk_path) {
                if visited.insert(actual_key.clone()) {
                    let _ = packer.add_from_disk(project_dir, &disk_path);
                    on_packed(&actual_key);
                    // Legacy compiled-material `.wgsl` files travel with a
                    // `<path>.meta` sidecar holding texture bindings,
                    // parameters, alpha mode, etc. The .wgsl itself contains
                    // no quoted asset paths, so the BFS would otherwise
                    // never reach the meta. Pack it here.
                    //
                    // Current materials embed their shader in the `.material`
                    // and emit no `.wgsl`, so this finds nothing for them. It
                    // stays because a project can be exported without its
                    // materials ever being re-saved, and stripping the sidecar
                    // would ship those unrenderable.
                    //
                    // An SVG's rasterization settings live in a
                    // `<path>.svg.toml` sidecar that nothing names by path
                    // either (`renzora_svg` derives it), so it rides along the
                    // same way. Without it an exported game would rasterize
                    // every SVG at its default size.
                    let sidecar_suffix = if actual_key.ends_with(".wgsl") {
                        Some("meta")
                    } else if is_svg_key(&actual_key) {
                        Some("toml")
                    } else {
                        None
                    };
                    if let Some(suffix) = sidecar_suffix {
                        let meta_key = format!("{}.{}", actual_key, suffix);
                        if !visited.contains(&meta_key) {
                            if let Some(meta_disk) = resolve(&meta_key) {
                                if let Some(meta_actual) = archive_key_for(&meta_disk) {
                                    if visited.insert(meta_actual.clone()) {
                                        let _ = packer.add_from_disk(project_dir, &meta_disk);
                                        on_packed(&meta_actual);
                                        queue.push_back(meta_actual);
                                    }
                                }
                            }
                        }
                    }
                    queue.push_back(actual_key);
                }
            }
        }
    };

    // Always include project config files.
    // For project.toml, strip the editor-only `[editor]` section before
    // packing so exported builds don't carry editor preferences.
    for name in &["project.toml", "project.ron"] {
        let path = project_dir.join(name);
        if path.is_file()
            && visited.insert(name.to_string()) {
                if *name == "project.toml" {
                    let text = std::fs::read_to_string(&path)?;
                    let stripped = strip_editor_section(&text);
                    packer.add_file(name, stripped.into_bytes());
                } else {
                    packer.add_from_disk(project_dir, &path)?;
                }
                on_packed(name);
                queue.push_back(name.to_string());
            }
    }

    // Note: there used to be a "tag-name → .html" index here for the old
    // `<cursor>` / `<chip>` magic where a template registry resolved
    // components by file stem. That mechanism is gone — markup now reuses
    // templates exclusively via `<node template="path">`, which is a quoted
    // string. The BFS below already follows quoted asset paths, so no
    // special-case index or hardcoded folder is needed: drop a template
    // anywhere in the project, reference it by path, and the export picks
    // it up automatically.

    // Read main_scene and icon from project.toml
    let project_toml_path = project_dir.join("project.toml");
    if project_toml_path.is_file() {
        if let Ok(text) = std::fs::read_to_string(&project_toml_path) {
            if let Some(scene) = extract_toml_value(&text, "main_scene") {
                try_pack(
                    &scene,
                    &mut packer,
                    &mut visited,
                    &mut queue,
                    &mut on_packed,
                );
            }
            if let Some(icon) = extract_toml_value(&text, "icon") {
                try_pack(&icon, &mut packer, &mut visited, &mut queue, &mut on_packed);
            }
        }
    }

    // The project's own language packs. Nothing names them by path: the
    // runtime loads every `languages/*.toml` it finds, so the walk would never
    // reach one and a translated game would ship in English only.
    for key in project_language_keys(project_dir) {
        try_pack(&key, &mut packer, &mut visited, &mut queue, &mut on_packed);
    }
    // The project's themes, for the same reason: `ui_theme` names one by name,
    // never by path, and a player can switch to any of them while the game runs.
    for key in project_theme_keys(project_dir) {
        try_pack(&key, &mut packer, &mut visited, &mut queue, &mut on_packed);
    }
    // The UI's design tokens, which templates name by `$token`, never by
    // path (see `renzora_ui::markup::tokens`). Packed when the project has
    // them; without them every `$accent` in a shipped game resolves to nothing.
    try_pack("ui/tokens.toml", &mut packer, &mut visited, &mut queue, &mut on_packed);

    // Rust scripts are entry points too, and they are the one kind that never
    // enters the archive itself.
    //
    // A `.lua` script is packed (a scene names its path), so the BFS reaches it
    // and follows the asset paths inside it. A `.rs` script is *compiled into
    // the binary* by the lean exporter, so nothing packs it and nothing ever
    // reads it — and every texture, sound or scene it loads by name went
    // missing from the export. The symptom is a game that runs and then logs
    // `Path not found: assets/sprites/z.png` once a frame, because the script
    // asking for it shipped and the file did not.
    //
    // So they are scanned in place: their references are packed, they are not.
    let project_files = project_asset_files(project_dir);
    for script in rust_scripts(project_dir) {
        let Ok(text) = std::fs::read_to_string(&script) else {
            continue;
        };
        let mut references = extract_quoted_asset_paths(&text);
        references.extend(built_path_files(&project_files, &text));
        for reference in references {
            let key = normalize_archive_key(&reference);
            if !visited.contains(&key) {
                try_pack(&key, &mut packer, &mut visited, &mut queue, &mut on_packed);
            }
        }
    }

    // BFS: for each queued file, scan for asset path references and pack them
    while let Some(file_key) = queue.pop_front() {
        let refs: Vec<String> = {
            let Some(data) = packer.get(&file_key) else {
                continue;
            };
            // `.svgz` is gzipped XML; inflate it so its `<image href>`s are
            // found like a plain `.svg`'s.
            let inflated;
            let data: &[u8] = if data.starts_with(&[0x1f, 0x8b]) && is_svg_key(&file_key) {
                let Some(bytes) = gunzip(data) else {
                    continue;
                };
                inflated = bytes;
                &inflated
            } else {
                data
            };
            // Binary GLBs aren't UTF-8 — pull out the JSON chunk so we can
            // discover externally-referenced textures and .bin files. A model
            // stored as `.rvg` carries the same JSON in its compressed scene.
            let scene_json;
            let is_rvg_model = file_key.ends_with(".rvg");
            let text: &str = if file_key.ends_with(".glb") {
                let Some(json) = extract_glb_json(data) else {
                    continue;
                };
                json
            } else if is_rvg_model {
                // A sidecar `.rvg` (no scene) references nothing.
                let Some(json) = renzora_rvg::scene_json(data) else {
                    continue;
                };
                scene_json = json;
                &scene_json
            } else if let Ok(t) = std::str::from_utf8(data) {
                t
            } else {
                continue;
            };
            let mut refs = extract_quoted_asset_paths(text);
            if [".lua", ".html"].iter().any(|ext| file_key.ends_with(ext)) {
                refs.extend(built_path_files(&project_files, text));
            }
            if is_rvg_model {
                refs.extend(bound_material_files(&file_key, text));
            }
            if file_key.ends_with(".glb") || file_key.ends_with(".gltf") {
                refs.extend(bound_material_files(&file_key, text));
                // The model's virtual geometry, which nothing names: the
                // renderer finds it by swapping the extension. Packed when
                // present; a model without one renders as ordinary geometry.
                if let Some((stem, _)) = file_key.rsplit_once('.') {
                    refs.push(format!("{stem}.rvg"));
                }
            }
            // A terrain drawn as virtual geometry names the folder holding
            // one `.rvg` per chunk, never the files themselves.
            refs.extend(terrain_cluster_files(project_dir, text));
            if is_svg_key(&file_key) {
                // XML allows single-quoted attributes, and Inkscape and
                // Illustrator both write them; the double-quote scan alone
                // would miss `href='img/a.png'`.
                refs.extend(extract_delimited_asset_paths(text, b'\''));
                refs.extend(svg_font_file_refs(text));
            }
            refs
        };

        // Parent dir of the referrer (forward-slashed). Used to resolve
        // references that are relative to the file containing them — e.g.
        // a GLB at models/foo/scene.glb pointing to "textures/img.png".
        let parent_dir: String = match Path::new(&file_key).parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().replace('\\', "/"),
            _ => String::new(),
        };

        for reference in refs {
            let stripped = normalize_archive_key(&reference);
            let mut candidates: Vec<String> = vec![stripped.clone()];
            if !parent_dir.is_empty() {
                // `..` is resolved here rather than left in the key: the
                // runtime looks a file up by its collapsed path, so an entry
                // keyed `ui/../img/a.png` would never be found. A climb above
                // the project root yields no candidate at all.
                if let Some(joined) = join_relative(&parent_dir, &stripped) {
                    candidates.push(joined);
                }
            }
            for candidate in candidates {
                if !visited.contains(&candidate) {
                    try_pack(
                        &candidate,
                        &mut packer,
                        &mut visited,
                        &mut queue,
                        &mut on_packed,
                    );
                }
            }
        }
    }

    Ok(packer)
}

/// The chunk files of every terrain cluster folder `text` names
/// (`"terrain_clusters/<id>"`, a `TerrainClusters` component in a scene). The
/// game draws a chunk as virtual geometry only from these; one left out just
/// draws the ordinary way, so a folder that is gone yields nothing.
fn terrain_cluster_files(project_dir: &Path, text: &str) -> Vec<String> {
    const PREFIX: &str = "\"terrain_clusters/";
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(PREFIX) {
        let after = &rest[start + 1..];
        let Some(end) = after.find('"') else { break };
        let dir = after[..end].trim_end_matches('/');
        rest = &after[end..];
        if dir.contains("..") {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(project_dir.join(dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".rvg") {
                out.push(format!("{dir}/{name}"));
            }
        }
    }
    out
}

/// Every `.rs` script in the project, wherever it lives.
///
/// Recursive, and dot-directories are skipped: `.renzora/scripts/` holds staged
/// copies of these same files, and `.git` holds whatever git holds.
fn rust_scripts(project_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![project_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let dot = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'));
                if !dot {
                    stack.push(path);
                }
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    out
}

/// The archive keys a normal export would pack, without keeping the bytes.
///
/// What the "Only detected" button in the export dialog's Files tab ticks. Implemented
/// by running the real pack and throwing the archive away rather than by a
/// parallel traversal: the two answers must agree exactly, and the surest way to
/// guarantee that is for there to be only one of them.
pub fn referenced_keys(project_dir: &Path) -> io::Result<Vec<String>> {
    let mut keys = Vec::new();
    pack_project_with_progress(project_dir, None, |key| keys.push(key.to_string()))?;
    keys.sort();
    Ok(keys)
}

/// Pack exactly `keys` — no dependency crawl, no entry points.
///
/// What an export from the dialog uses: every project file, less whatever the
/// author unticked in the Files tab. Deliberately literal: the archive holds
/// what the list showed, so an export cannot silently leave a file out, or
/// include one the author unticked.
///
/// `project.toml` still has its `[editor]` section stripped: that is not a
/// selection question, it is about not shipping editor preferences.
pub fn pack_selected_with_progress<P>(
    project_dir: &Path,
    keys: &[String],
    mut on_packed: P,
) -> io::Result<RpakPacker>
where
    P: FnMut(&str),
{
    let mut packer = RpakPacker::new();
    for key in keys {
        let key = normalize_archive_key(key);
        let path = project_dir.join(&key);
        if !path.is_file() {
            continue;
        }
        if key == "project.toml" {
            let text = std::fs::read_to_string(&path)?;
            packer.add_file(&key, strip_editor_section(&text).into_bytes());
        } else {
            packer.add_from_disk(project_dir, &path)?;
        }
        on_packed(&key);
    }
    Ok(packer)
}

/// Pack only files matching `allowed_extensions` that are transitively
/// referenced from project entry points.
pub fn pack_project_filtered(
    project_dir: &Path,
    allowed_extensions: &[&str],
) -> io::Result<RpakPacker> {
    pack_project(project_dir, Some(allowed_extensions))
}

/// Extensions to include when packing a server rpak (no rendering assets).
pub const SERVER_EXTENSIONS: &[&str] = &[
    "ron",       // scenes (legacy)
    "bsn",       // scenes (current format)
    "lua",       // scripts
    "rhai",      // scripts
    "toml",      // project config
    "json",      // data files
];

// ============================================================================
// Mesh optimization
// ============================================================================

impl RpakPacker {
    /// Run an optimization function on every `.glb` entry in the archive.
    ///
    /// The closure receives the raw GLB bytes and should return optimized bytes.
    /// Entries that fail optimization are left unchanged.
    pub fn optimize_meshes<F>(&mut self, optimize_fn: F)
    where
        F: Fn(&[u8]) -> Result<Vec<u8>, String>,
    {
        self.optimize_meshes_with_progress(optimize_fn, |_, _, _| {});
    }

    /// Like [`optimize_meshes`] but calls `on_progress(current, total, filename)`
    /// before processing each `.glb` entry.
    pub fn optimize_meshes_with_progress<F, P>(&mut self, optimize_fn: F, mut on_progress: P)
    where
        F: Fn(&[u8]) -> Result<Vec<u8>, String>,
        P: FnMut(usize, usize, &str),
    {
        let glb_keys: Vec<String> = self
            .entries
            .keys()
            .filter(|k| k.ends_with(".glb"))
            .cloned()
            .collect();

        let total = glb_keys.len();
        for (i, key) in glb_keys.iter().enumerate() {
            on_progress(i + 1, total, key);
            if let Some(data) = self.entries.get(key).cloned() {
                match optimize_fn(&data) {
                    Ok(optimized) => {
                        self.entries.insert(key.clone(), optimized);
                    }
                    Err(_e) => {
                        // Leave entry unchanged on failure
                    }
                }
            }
        }
    }

    /// Rewrite every file ending in `extension` with `rewrite`, on every core.
    /// Files it returns `Ok(None)` for stay as they are, and so do the ones it
    /// fails on, which are returned with the reason.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn rewrite_files<F>(&mut self, extension: &str, rewrite: F) -> Vec<(String, String)>
    where
        F: Fn(&[u8]) -> Result<Option<Vec<u8>>, String> + Sync,
    {
        use rayon::prelude::*;
        let mut files: Vec<_> =
            self.entries.iter_mut().filter(|(k, _)| k.to_ascii_lowercase().ends_with(extension)).collect();
        files
            .par_iter_mut()
            .filter_map(|(key, data)| match rewrite(data) {
                Ok(new) => {
                    if let Some(new) = new {
                        **data = new;
                    }
                    None
                }
                Err(e) => Some((key.to_string(), e)),
            })
            .collect()
    }

    /// Generate LOD variants for every `.glb` entry.
    ///
    /// The closure receives `(glb_bytes, simplify_ratio)` and returns the
    /// simplified GLB bytes. LOD entries are added as `name_lod1.glb`, etc.
    pub fn generate_mesh_lods<F>(&mut self, lod_count: u32, lod_fn: F)
    where
        F: Fn(&[u8], f32) -> Result<Vec<u8>, String>,
    {
        self.generate_mesh_lods_with_progress(lod_count, lod_fn, |_, _, _| {});
    }

    /// Like [`generate_mesh_lods`] but calls `on_progress(current, total, filename)`
    /// before processing each `.glb` × LOD level combination.
    pub fn generate_mesh_lods_with_progress<F, P>(
        &mut self,
        lod_count: u32,
        lod_fn: F,
        mut on_progress: P,
    ) where
        F: Fn(&[u8], f32) -> Result<Vec<u8>, String>,
        P: FnMut(usize, usize, &str),
    {
        let glb_keys: Vec<String> = self
            .entries
            .keys()
            .filter(|k| k.ends_with(".glb"))
            .cloned()
            .collect();

        let total = glb_keys.len() * lod_count as usize;
        let mut current = 0;

        for key in &glb_keys {
            let Some(data) = self.entries.get(key).cloned() else {
                current += lod_count as usize;
                continue;
            };
            for lod in 1..=lod_count {
                current += 1;
                on_progress(current, total, key);
                let ratio = 1.0 / (2.0_f32.powi(lod as i32));
                match lod_fn(&data, ratio) {
                    Ok(lod_bytes) => {
                        let lod_key = key.replace(".glb", &format!("_lod{lod}.glb"));
                        self.entries.insert(lod_key, lod_bytes);
                    }
                    Err(_e) => {
                        // Skip this LOD level on failure
                    }
                }
            }
        }
    }
}

// ============================================================================
// Scene component stripping
// ============================================================================

/// Component type-path prefixes that the server needs. Everything else is stripped.
const SERVER_KEEP_PREFIXES: &[&str] = &[
    "bevy_ecs::",
    "bevy_transform::",
    "renzora::",
    "renzora_scripting::",
    "renzora_physics::",
    "renzora_terrain::",
    "renzora_network::",
    "renzora_engine::",
];

/// Components from server-kept prefixes that still reference visual assets
/// and should be stripped from headless server scenes.
const SERVER_STRIP_EXACT: &[&str] = &[
    "renzora::MeshInstanceData",
    "renzora::MeshColor",
    "renzora::MeshPrimitive",
];

/// Editor-only crate prefixes — stripped from runtime (client) exports so
/// the runtime binary can deserialize scenes without editor types.
const EDITOR_ONLY_PREFIXES: &[&str] = &[
    "renzora_camera::",
    "renzora_editor_framework::",
    "renzora_gizmo::",
    "renzora_grid::",
    "renzora_hierarchy::",
    "renzora_inspector::",
    "renzora_console::",
    "renzora_viewport::",
    "renzora_keybindings::",
    "renzora_settings::",
];

impl RpakPacker {
    /// Strip editor-only components from all `.ron` scene files.
    ///
    /// Also removes `.camera.ron` sidecar files (editor camera state).
    /// Call this after packing and before writing for **client runtime** exports.
    pub fn strip_for_runtime(&mut self) {
        // Remove camera sidecar files
        self.entries
            .retain(|path, _| !path.ends_with(".camera.ron"));

        let ron_keys: Vec<String> = self
            .entries
            .keys()
            .filter(|k| k.ends_with(".ron"))
            .cloned()
            .collect();

        for key in ron_keys {
            if let Some(data) = self.entries.get(&key) {
                if let Ok(input) = std::str::from_utf8(data) {
                    let stripped = strip_components_by_prefix(input, EDITOR_ONLY_PREFIXES);
                    self.entries.insert(key, stripped.into_bytes());
                }
            }
        }

        // Same for `.bsn` scenes (the current format, with unquoted type-paths).
        let bsn_keys: Vec<String> = self
            .entries
            .keys()
            .filter(|k| k.ends_with(".bsn"))
            .cloned()
            .collect();
        for key in bsn_keys {
            if let Some(data) = self.entries.get(&key) {
                if let Ok(input) = std::str::from_utf8(data) {
                    let stripped = strip_bsn_components_by_prefix(input, EDITOR_ONLY_PREFIXES);
                    self.entries.insert(key, stripped.into_bytes());
                }
            }
        }
    }

    /// Strip visual-only components from all `.ron` scene files in the archive.
    ///
    /// Also removes `.camera.ron` files entirely (editor-only camera state).
    /// Call this after packing and before writing for server exports.
    pub fn strip_for_server(&mut self) {
        // Remove camera sidecar files
        self.entries
            .retain(|path, _| !path.ends_with(".camera.ron"));

        // Strip visual components from scene .ron files
        let ron_keys: Vec<String> = self
            .entries
            .keys()
            .filter(|k| k.ends_with(".ron"))
            .cloned()
            .collect();

        for key in ron_keys {
            if let Some(data) = self.entries.get(&key) {
                if let Ok(input) = std::str::from_utf8(data) {
                    let stripped = strip_visual_components(input);
                    self.entries.insert(key, stripped.into_bytes());
                }
            }
        }

        // Same for `.bsn` scenes (unquoted, line-based; keep-list semantics).
        let bsn_keys: Vec<String> = self
            .entries
            .keys()
            .filter(|k| k.ends_with(".bsn"))
            .cloned()
            .collect();
        for key in bsn_keys {
            if let Some(data) = self.entries.get(&key) {
                if let Ok(input) = std::str::from_utf8(data) {
                    let stripped = strip_bsn_visual_components(input);
                    self.entries.insert(key, stripped.into_bytes());
                }
            }
        }
    }
}

/// `.bsn` counterpart of [`strip_visual_components`]: keep structural lines
/// (entity headers, braces, comments) and component lines whose unquoted
/// type-path matches a [`SERVER_KEEP_PREFIXES`] prefix; drop the rest.
fn strip_bsn_visual_components(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.lines() {
        let keep = match line.trim_start().split_once(": ") {
            // A component line — keep only server-relevant ones.
            Some((key, _)) if key.contains("::") => {
                SERVER_KEEP_PREFIXES.iter().any(|p| key.starts_with(p))
            }
            // Structural line (entity / `{` / `}` / comment / blank) — keep.
            _ => true,
        };
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Remove component entries from a Bevy scene RON whose type paths
/// don't match any `SERVER_KEEP_PREFIXES`.
///
/// Operates at the text level to avoid RON deserialization issues with
/// Bevy-specific enum syntax (e.g. `Srgba((...))`, `Window(Primary)`).
fn strip_visual_components(input: &str) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut copy_from = 0;

    while i < len {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }

        // Found opening quote — extract the key
        let quote_start = i;
        i += 1;
        while i < len {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                break;
            }
            i += 1;
        }
        if i >= len {
            break;
        }
        let key = &input[quote_start + 1..i];
        i += 1; // past closing quote

        // Is this a type-path map key? (contains "::" and followed by ":")
        if !key.contains("::") {
            continue;
        }
        let mut j = i;
        while j < len && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        if j >= len || bytes[j] != b':' {
            continue;
        }

        // It's a component entry — check the keep list
        let kept_by_prefix = SERVER_KEEP_PREFIXES.iter().any(|p| key.starts_with(p));
        let force_stripped = SERVER_STRIP_EXACT.contains(&key);
        if kept_by_prefix && !force_stripped {
            continue; // keep it
        }

        // Strip: find the start of this entry line (back up past indentation)
        let mut entry_start = quote_start;
        while entry_start > 0 && (bytes[entry_start - 1] == b' ' || bytes[entry_start - 1] == b'\t')
        {
            entry_start -= 1;
        }
        if entry_start > 0 && bytes[entry_start - 1] == b'\n' {
            entry_start -= 1;
        }
        if entry_start > 0 && bytes[entry_start - 1] == b'\r' {
            entry_start -= 1;
        }

        // Copy everything before this entry
        out.push_str(&input[copy_from..entry_start]);

        // Skip past ':' and whitespace to the value
        i = j + 1;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }

        // Skip the value
        i = skip_ron_value(bytes, i);

        // Skip trailing comma
        while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i < len && bytes[i] == b',' {
            i += 1;
        }

        copy_from = i;
    }

    out.push_str(&input[copy_from..]);
    out
}

/// Remove component entries whose type paths start with any of the given prefixes.
///
/// Used by `strip_for_runtime` to remove editor-only components.
/// Like [`strip_components_by_prefix`] but for `.bsn` scenes, where each
/// component is its own line `    <type::path>: <value>,` with an UNQUOTED
/// type-path (RON uses quoted map keys; BSN does not, so the quote-scanning
/// pass would never match). Drops whole lines whose type-path starts with any
/// prefix. Component values are single-line in the interim BSN format, and the
/// only `": "` (colon-space) on a line separates the type-path from its value
/// (RON values inside use `:` without a space), so a simple split is safe.
fn strip_bsn_components_by_prefix(input: &str, strip_prefixes: &[&str]) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.lines() {
        let drop = line
            .trim_start()
            .split_once(": ")
            .map(|(key, _)| {
                key.contains("::") && strip_prefixes.iter().any(|p| key.starts_with(p))
            })
            .unwrap_or(false);
        if !drop {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn strip_components_by_prefix(input: &str, strip_prefixes: &[&str]) -> String {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;
    let mut copy_from = 0;

    while i < len {
        if bytes[i] != b'"' {
            i += 1;
            continue;
        }

        let quote_start = i;
        i += 1;
        while i < len {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                break;
            }
            i += 1;
        }
        if i >= len {
            break;
        }
        let key = &input[quote_start + 1..i];
        i += 1;

        if !key.contains("::") {
            continue;
        }
        let mut j = i;
        while j < len && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        if j >= len || bytes[j] != b':' {
            continue;
        }

        // Keep unless it matches a strip prefix
        if !strip_prefixes.iter().any(|p| key.starts_with(p)) {
            continue;
        }

        // Strip this entry
        let mut entry_start = quote_start;
        while entry_start > 0 && (bytes[entry_start - 1] == b' ' || bytes[entry_start - 1] == b'\t')
        {
            entry_start -= 1;
        }
        if entry_start > 0 && bytes[entry_start - 1] == b'\n' {
            entry_start -= 1;
        }
        if entry_start > 0 && bytes[entry_start - 1] == b'\r' {
            entry_start -= 1;
        }

        out.push_str(&input[copy_from..entry_start]);

        i = j + 1;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        i = skip_ron_value(bytes, i);
        while i < len && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i < len && bytes[i] == b',' {
            i += 1;
        }

        copy_from = i;
    }

    out.push_str(&input[copy_from..]);
    out
}

/// Skip a RON value starting at `start`, returning the index just past it.
fn skip_ron_value(bytes: &[u8], start: usize) -> usize {
    let len = bytes.len();
    let mut i = start;
    if i >= len {
        return i;
    }

    match bytes[i] {
        // Delimited: balanced skip over (), {}, []
        b'(' | b'{' | b'[' => {
            let mut depth = 1u32;
            i += 1;
            while i < len && depth > 0 {
                match bytes[i] {
                    b'"' => {
                        i = skip_ron_string(bytes, i);
                        continue;
                    }
                    b'(' | b'{' | b'[' => depth += 1,
                    b')' | b'}' | b']' => depth -= 1,
                    _ => {}
                }
                i += 1;
            }
            i
        }
        // String value
        b'"' => skip_ron_string(bytes, i),
        // Atom: identifier, number, bool, enum variant (may be followed by "(..)")
        _ => {
            while i < len
                && (bytes[i].is_ascii_alphanumeric()
                    || bytes[i] == b'_'
                    || bytes[i] == b'.'
                    || bytes[i] == b'-'
                    || bytes[i] == b'+')
            {
                i += 1;
            }
            // Enum variant with data: Variant(..)
            if i < len && bytes[i] == b'(' {
                i = skip_ron_value(bytes, i);
            }
            i
        }
    }
}

/// Skip a quoted string starting at the opening `"`, returning the index just past the closing `"`.
fn skip_ron_string(bytes: &[u8], start: usize) -> usize {
    let len = bytes.len();
    let mut i = start + 1; // past opening quote
    while i < len {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            return i + 1;
        }
        i += 1;
    }
    i
}

// ============================================================================
// Asset path scanning (used by pack_project)
// ============================================================================

/// Known asset file extensions for reference scanning.
const ASSET_EXTENSIONS: &[&str] = &[
    // Images
    ".png",
    ".jpg",
    ".jpeg",
    ".bmp",
    ".tga",
    ".hdr",
    ".exr",
    ".webp",
    ".gif",
    // Vector images (`renzora_svg`), and the raster files they embed are
    // covered by the entries above.
    ".svg",
    ".svgz",
    // Renzora baked textures (pre-mipmapped, GPU-compressed; referenced by
    // `.material` files as literal paths next to the source model).
    ".rmip",
    // 3D models, and the virtual geometry built beside them.
    ".glb",
    ".gltf",
    ".bin",
    ".rvg",
    // Audio
    ".ogg",
    ".wav",
    ".mp3",
    ".flac",
    // Scenes
    ".bsn",
    ".ron",
    // Animations (clips + state machines, RON-based), and the rest pose a
    // retargeted clip slot names
    ".anim",
    ".animsm",
    ".skel",
    // Particle effects (RON-based): the old format, and the node-graph one
    // that replaced it. `.vfx` was missing, so every effect saved in the new
    // format was left out of exports and the game logged "Path not found".
    ".particle",
    ".vfx",
    // Materials / shaders
    ".material",
    ".shader",
    ".wgsl",
    ".wesl",
    // GPU-ready images
    ".ktx2",
    ".dds",
    // Video (`renzora_video_api::VIDEO_EXTENSIONS`)
    ".mp4",
    ".m4v",
    ".mov",
    ".webm",
    ".mkv",
    ".avi",
    ".wmv",
    // Scripts
    ".lua",
    ".rhai",
    // Data
    ".json",
    // UI markup (`.html` templates)
    ".html",
    // Fonts
    ".ttf",
    ".otf",
];

/// Extract a simple `key = "value"` from TOML text.
fn extract_toml_value(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(key) {
            let rest = rest.trim();
            if let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim();
                if rest.starts_with('"') && rest.len() >= 2 {
                    if let Some(end) = rest[1..].find('"') {
                        return Some(rest[1..1 + end].to_string());
                    }
                }
            }
        }
    }
    None
}

/// The `.material` files a model's meshes are bound to at load time, as
/// archive keys.
///
/// No file names them. The material binder (`renzora_engine::material_binding`)
/// works each one out from the model's own material names, as
/// `<model folder>/materials/<sanitized name>.material`, so a crawl that only
/// follows written paths never found them: an exported Bistro shipped one
/// `.material` of its 131 and logged "Failed to read material file" for the
/// rest. A name whose file does not exist is harmless; packing just skips it.
fn bound_material_files(model_key: &str, gltf_json: &str) -> Vec<String> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(gltf_json) else {
        return Vec::new();
    };
    let Some(materials) = json.get("materials").and_then(|m| m.as_array()) else {
        return Vec::new();
    };
    let dir = match model_key.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/materials"),
        None => "materials".to_string(),
    };
    materials
        .iter()
        .filter_map(|m| m.get("name").and_then(|n| n.as_str()))
        .map(|name| format!("{dir}/{}.material", sanitize_material_name(name)))
        .collect()
}

/// A material name as a file name. Must match
/// `renzora_engine::material_binding::sanitize_material_name`, which names the
/// files this packs (this crate cannot depend on that one).
fn sanitize_material_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    if safe.is_empty() {
        "material".to_string()
    } else {
        safe
    }
}

/// Scan text for quoted strings that look like asset paths.
fn extract_quoted_asset_paths(text: &str) -> Vec<String> {
    extract_delimited_asset_paths(text, b'"')
}

/// Every asset file in the project, as sorted archive keys, for
/// [`built_path_files`] to match against. Dot-directories are skipped: they
/// hold caches and staged copies, never something a game loads.
fn project_asset_files(project_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![project_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(rel) = path.strip_prefix(project_dir) {
                let key = normalize_archive_key(&rel.to_string_lossy());
                if looks_like_asset_path(&key) {
                    out.push(key);
                }
            }
        }
    }
    out.sort();
    out
}

/// The files a script's *built* paths could name.
///
/// A script seldom writes every path out. It writes `format!("audio/{name}.wav")`
/// and fills in the name as it runs, which is no file on disk, so the crawl
/// found nothing: Kill Count exported with none of its 278 sounds, and each one
/// logged "Path not found" the first time it should have played. What the name
/// will be cannot be known here, but which files it could be is a short list,
/// so every one of them ships. An unneeded file costs some space and can be
/// unticked; a missing one breaks the game.
fn built_path_files(files: &[String], text: &str) -> Vec<String> {
    // Line by line, so a lone quote (a `'"'` in Rust, an inch mark in a
    // comment) can only confuse its own line and not the rest of the script.
    let patterns: HashSet<Vec<String>> = text
        .lines()
        .flat_map(|line| quoted_strings(line, b'"'))
        .filter_map(built_path_pattern)
        .collect();
    files
        .iter()
        .filter(|file| patterns.iter().any(|pattern| matches_pattern(file, pattern)))
        .cloned()
        .collect()
}

/// The fixed pieces of a path a script fills in, or `None` when `s` is not one.
///
/// Two spellings: a `{...}` placeholder, and a bare folder (`"levels/"`, put
/// before a name with `..` or `+`, or listed whole). Either way a fixed folder
/// must come first. Without that rule `"{model}.glb"` would claim every model
/// in the project.
fn built_path_pattern(s: &str) -> Option<Vec<String>> {
    if s.len() > 512 {
        return None;
    }
    let mut pieces = Vec::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        pieces.push(rest[..open].to_string());
        let close = rest[open..].find('}')?;
        // `{{name}}`, the markup spelling, is one placeholder too.
        rest = rest[open + close..].trim_start_matches('}');
    }
    pieces.push(rest.to_string());

    pieces[0] = pieces[0].trim_start_matches("./").trim_start_matches('/').to_string();
    if !pieces[0].contains('/') {
        return None;
    }
    // Without a file ending the script adds the rest elsewhere
    // (`"holes/hole_{n}"`, then `".rmip"`), so anything may follow.
    let open_ended = pieces.last().is_some_and(|last| !last.contains('.'));
    if pieces.len() == 1 && !(open_ended && s.ends_with('/')) {
        return None;
    }
    if open_ended {
        pieces.push(String::new());
    }
    Some(pieces)
}

/// Whether `file` is the fixed `pieces` in order with anything between them.
/// A gap may hold a `/`: a script may well fill in `ranks/gold` as one name.
fn matches_pattern(file: &str, pieces: &[String]) -> bool {
    let [first, middle @ .., last] = pieces else {
        return false;
    };
    let Some(mut rest) = file.strip_prefix(first.as_str()) else {
        return false;
    };
    for piece in middle {
        let Some(at) = rest.find(piece.as_str()) else {
            return false;
        };
        rest = &rest[at + piece.len()..];
    }
    rest.ends_with(last.as_str())
}

/// [`extract_quoted_asset_paths`] for any one-byte quote character.
fn extract_delimited_asset_paths(text: &str, quote: u8) -> Vec<String> {
    quoted_strings(text, quote)
        .into_iter()
        .filter(|s| looks_like_asset_path(s))
        .map(str::to_string)
        .collect()
}

/// Every string in `text` between two `quote` characters.
fn quoted_strings(text: &str, quote: u8) -> Vec<&str> {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut refs = Vec::new();
    let mut i = 0;

    while i < len {
        if bytes[i] == quote {
            let start = i + 1;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    break;
                }
                i += 1;
            }
            if i < len {
                refs.push(&text[start..i]);
            }
            i += 1;
        } else {
            i += 1;
        }
    }

    refs
}

/// Whether an archive key is an SVG (`.svg` or gzipped `.svgz`).
/// Archive keys of the project's `languages/*.toml` packs, sorted.
fn project_language_keys(project_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(project_dir.join("languages")) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|name| name.to_ascii_lowercase().ends_with(".toml"))
        .map(|name| format!("languages/{name}"))
        .collect();
    keys.sort();
    keys
}

/// Archive keys of the project's themes, sorted: every `themes/<Name>.toml` and
/// `themes/<Name>/theme.toml`.
///
/// Only the TOML: it is all a game reads (the palette and per-widget styles). A
/// folder theme's shaders and images paint the editor's chrome, which a game
/// does not have.
fn project_theme_keys(project_dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(project_dir.join("themes")) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = e.file_name().to_str()?.to_string();
            if path.is_dir() {
                path.join("theme.toml").is_file().then(|| format!("themes/{name}/theme.toml"))
            } else {
                name.to_ascii_lowercase().ends_with(".toml").then(|| format!("themes/{name}"))
            }
        })
        .collect();
    keys.sort();
    keys
}

fn is_svg_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.ends_with(".svg") || lower.ends_with(".svgz")
}

/// Inflate a gzip stream, or `None` if it is not one. Capped so a gzip bomb
/// posing as an `.svgz` cannot exhaust memory during an export.
fn gunzip(data: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    const MAX: u64 = 64 * 1024 * 1024;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(data)
        .take(MAX)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

/// `dir` + `rel` with `.` and `..` collapsed, or `None` when `rel` climbs
/// above the root. A `/`-rooted `rel` (an SVG's project-root form) is taken
/// from the root rather than from `dir`.
fn join_relative(dir: &str, rel: &str) -> Option<String> {
    let mut segments: Vec<&str> = Vec::new();
    if !rel.starts_with('/') {
        segments.extend(dir.split('/').filter(|s| !s.is_empty() && *s != "."));
    }
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            s => segments.push(s),
        }
    }
    (!segments.is_empty()).then(|| segments.join("/"))
}

/// Font files an SVG reaches by family name rather than by path.
///
/// `renzora_svg` looks a `font-family` it does not know up as a file under
/// `fonts/` or beside the SVG, trying the names a font file is conventionally
/// saved under. Nothing quotes those paths, so the reference scan cannot see
/// them; this produces the same guesses (mirroring
/// `renzora_svg::refs::font_file_candidates`) so `try_pack` can pick up the
/// ones that exist. A guess that names no file costs one `is_file` check.
fn svg_font_file_refs(text: &str) -> Vec<String> {
    if !text.contains("<text") {
        return Vec::new();
    }
    // A quoted family inside a `style` attribute arrives entity-escaped.
    let text = text.replace("&quot;", "\"").replace("&apos;", "'");
    let mut families: Vec<String> = Vec::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find("font-family") {
        rest = &rest[at + "font-family".len()..];
        // `font-family="A, B"` (attribute) or `font-family: A, B;` (CSS).
        let Some(sep) = rest.find(['=', ':']) else { break };
        if !rest[..sep].trim().is_empty() {
            continue;
        }
        let value = rest[sep + 1..].trim_start();
        let value = value.strip_prefix(['"', '\'']).unwrap_or(value);
        let end = value.find(['"', ';', '}', '>', '\n']).unwrap_or(value.len());
        for name in value[..end].split(',') {
            let name = name.trim().trim_matches(|c| c == '\'' || c == '"').trim();
            // CSS generics resolve to the bundled font, never to a file.
            let generic = ["serif", "sans-serif", "monospace", "cursive", "fantasy", "system-ui"]
                .iter()
                .any(|g| g.eq_ignore_ascii_case(name));
            if !name.is_empty()
                && !generic
                && !families.iter().any(|f| f.eq_ignore_ascii_case(name))
            {
                families.push(name.to_string());
            }
        }
        rest = &value[end..];
    }
    let mut out = Vec::new();
    for family in families {
        for stem in [family.clone(), family.replace(' ', ""), family.replace(' ', "-")] {
            for suffix in ["", "-Regular"] {
                for ext in ["ttf", "otf"] {
                    let file = format!("{stem}{suffix}.{ext}");
                    // Project fonts folder first, then beside the SVG (the
                    // bare name resolves against the referrer's folder).
                    out.push(format!("/fonts/{file}"));
                    out.push(file);
                }
            }
        }
    }
    out.dedup();
    out
}

/// Extract the JSON chunk from a binary glTF (GLB) file.
///
/// GLB layout: 12-byte header (`glTF` magic + version + total length), then
/// a sequence of chunks. The first chunk must be JSON. We need its bytes so
/// the BFS can discover external `uri` references (textures, `.bin` buffers)
/// inside the glTF JSON without choking on the binary BIN chunk.
fn extract_glb_json(data: &[u8]) -> Option<&str> {
    if data.len() < 20 || &data[0..4] != b"glTF" {
        return None;
    }
    let chunk_len = u32::from_le_bytes(data[12..16].try_into().ok()?) as usize;
    if &data[16..20] != b"JSON" {
        return None;
    }
    let json_end = 20usize.checked_add(chunk_len)?;
    if json_end > data.len() {
        return None;
    }
    std::str::from_utf8(&data[20..json_end]).ok()
}

/// Check if a quoted string looks like an asset file path.
fn looks_like_asset_path(s: &str) -> bool {
    if s.is_empty() || s.len() > 512 {
        return false;
    }
    // Rust type paths like "bevy_ecs::name::Name" are not asset paths
    if s.contains("::") {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    ASSET_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
}

/// Strip the editor-only `[editor]` section (and any `[editor.*]` subtables)
/// from a project.toml string. Returns the original text on parse failure.
fn strip_editor_section(text: &str) -> String {
    let Ok(mut value) = text.parse::<toml::Value>() else {
        return text.to_string();
    };
    if let Some(table) = value.as_table_mut() {
        table.remove("editor");
    }
    toml::to_string_pretty(&value).unwrap_or_else(|_| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::RpakArchive;

    /// A translated game ships its translations: nothing references a language
    /// pack by path, so the walk has to seed them itself.
    #[test]
    fn project_language_packs_are_packed() {
        let dir = std::env::temp_dir().join("renzora_rpak_test_languages");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("languages")).unwrap();
        std::fs::write(dir.join("project.toml"), "name = \"t\"\n").unwrap();
        std::fs::write(dir.join("languages/fr.toml"), "[meta]\ncode = \"fr\"\n").unwrap();
        std::fs::write(dir.join("languages/notes.txt"), "not a pack").unwrap();

        let keys = referenced_keys(&dir).unwrap();
        assert!(keys.contains(&"languages/fr.toml".to_string()), "{keys:?}");
        assert!(!keys.iter().any(|k| k.ends_with("notes.txt")), "{keys:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A path a script builds as it runs ships every file it could name, and
    /// nothing outside the folder it starts with.
    #[test]
    fn paths_a_script_builds_are_packed() {
        let dir = std::env::temp_dir().join("renzora_rpak_test_built_paths");
        let _ = std::fs::remove_dir_all(&dir);
        let write = |path: &str, text: &str| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("project.toml", "name = \"t\"\nmain_scene = \"main.bsn\"\n");
        write("main.bsn", "script: \"scripts/level.lua\"");
        // The char literal leaves an odd quote on its line, which must not
        // hide the paths after it.
        write(
            "scripts/a.rs",
            "let q = '\"';\nformat!(\"audio/{folder}/{name}.wav\");\nformat!(\"fx/hole_{k}_{n}\");\nformat!(\"{any}.png\");\nlet fonts = \"fonts/\";",
        );
        write("scripts/level.lua", "load(\"levels/\" .. n .. \".bsn\")");
        for file in [
            "audio/guns/shot.wav",
            "audio/guns/shot.ogg",
            "fx/hole_wood_1.rmip",
            "fx/spark.png",
            "fonts/deep/a.ttf",
            "fonts/LICENSE.txt",
            "levels/2.bsn",
            "other/unused.png",
        ] {
            write(file, "x");
        }

        let keys = referenced_keys(&dir).unwrap();
        for wanted in ["audio/guns/shot.wav", "fx/hole_wood_1.rmip", "fonts/deep/a.ttf", "levels/2.bsn"] {
            assert!(keys.iter().any(|k| k == wanted), "{wanted} missing: {keys:?}");
        }
        for unwanted in ["audio/guns/shot.ogg", "fx/spark.png", "fonts/LICENSE.txt", "other/unused.png", "scripts/a.rs"] {
            assert!(!keys.iter().any(|k| k == unwanted), "{unwanted} packed: {keys:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every theme ships, flat or folder, and a folder theme's chrome shaders
    /// stay behind.
    #[test]
    fn project_themes_are_packed() {
        let dir = std::env::temp_dir().join("renzora_rpak_test_themes");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("themes/Neon")).unwrap();
        std::fs::write(dir.join("project.toml"), "name = \"t\"\n").unwrap();
        std::fs::write(dir.join("themes/Paper.toml"), "[meta]\n").unwrap();
        std::fs::write(dir.join("themes/Neon/theme.toml"), "[meta]\n").unwrap();
        std::fs::write(dir.join("themes/Neon/rain.wgsl"), "// chrome").unwrap();

        let keys = referenced_keys(&dir).unwrap();
        assert!(keys.contains(&"themes/Paper.toml".to_string()), "{keys:?}");
        assert!(keys.contains(&"themes/Neon/theme.toml".to_string()), "{keys:?}");
        assert!(!keys.iter().any(|k| k.ends_with("rain.wgsl")), "{keys:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_packer_is_empty() {
        let p = RpakPacker::new();
        assert!(p.is_empty());
        assert_eq!(p.len(), 0);
    }

    #[test]
    fn add_file_normalizes_backslashes() {
        let mut p = RpakPacker::new();
        p.add_file("models\\car.glb", vec![1, 2, 3]);
        // Lookups go through normalize, so both spellings hit the same entry.
        assert_eq!(p.get("models/car.glb"), Some(&[1u8, 2, 3][..]));
        assert_eq!(p.len(), 1);
    }

    #[test]
    fn normalize_collapses_doubled_separators() {
        // A Windows-saved `scripts\foo.lua` is escaped to `scripts\\foo.lua` in
        // RON; the textual asset scan reads the doubled backslash and turns it
        // into a doubled slash. The key must collapse to the form the runtime
        // looks up, or subdirectory scripts never load from the archive.
        assert_eq!(normalize_archive_key("scripts//foo.lua"), "scripts/foo.lua");
        assert_eq!(normalize_archive_key("scripts\\foo.lua"), "scripts/foo.lua");
        assert_eq!(normalize_archive_key("scripts\\\\foo.lua"), "scripts/foo.lua");
        assert_eq!(normalize_archive_key("./models/a.glb"), "models/a.glb");
        assert_eq!(
            normalize_archive_key("models/character/Idle.anim"),
            "models/character/Idle.anim"
        );

        // Entries keyed by a doubled-slash path are reachable at the clean key.
        let mut p = RpakPacker::new();
        p.add_file("scripts//foo.lua", vec![9]);
        assert_eq!(p.get("scripts/foo.lua"), Some(&[9u8][..]));
    }

    #[test]
    fn add_file_overwrites_duplicate_path() {
        // BTreeMap semantics — last write wins. Documented contract;
        // pinning it so we don't accidentally start collecting duplicates.
        let mut p = RpakPacker::new();
        p.add_file("scenes/main.ron", vec![1]);
        p.add_file("scenes/main.ron", vec![2, 3]);
        assert_eq!(p.len(), 1);
        assert_eq!(p.get("scenes/main.ron"), Some(&[2u8, 3][..]));
    }

    #[test]
    fn empty_archive_round_trips() {
        let p = RpakPacker::new();
        let bytes = p.finish(3).expect("finish");
        let archive = RpakArchive::from_bytes(&bytes).expect("read");
        assert!(archive.is_empty());
        assert_eq!(archive.len(), 0);
    }

    #[test]
    fn pack_then_read_preserves_files() {
        let mut p = RpakPacker::new();
        let scene = b"(\"main scene\")".to_vec();
        let model: Vec<u8> = (0u8..=200).cycle().take(2048).collect();
        p.add_file("scenes/main.ron", scene.clone());
        p.add_file("models/car.glb", model.clone());
        p.add_file("textures/wall.png", vec![0xff, 0xee, 0xdd]);

        let bytes = p.finish(3).expect("finish");
        let archive = RpakArchive::from_bytes(&bytes).expect("read");

        assert_eq!(archive.len(), 3);
        assert_eq!(
            archive.get("scenes/main.ron").as_deref(),
            Some(scene.as_slice())
        );
        assert_eq!(
            archive.get("models/car.glb").as_deref(),
            Some(model.as_slice())
        );
        assert_eq!(
            archive.get("textures/wall.png").as_deref(),
            Some(&[0xff, 0xee, 0xdd][..])
        );
    }

    #[test]
    fn read_normalizes_backslash_queries() {
        // Archive paths are stored with forward slashes. Asking with
        // backslashes (Windows callers) should find the file anyway.
        let mut p = RpakPacker::new();
        p.add_file("models/car.glb", vec![1, 2, 3]);
        let bytes = p.finish(3).expect("finish");
        let archive = RpakArchive::from_bytes(&bytes).expect("read");
        assert_eq!(
            archive.get("models\\car.glb").as_deref(),
            Some(&[1u8, 2, 3][..])
        );
        assert!(archive.contains("models\\car.glb"));
    }

    #[test]
    fn read_paths_iter_lists_all_entries() {
        let mut p = RpakPacker::new();
        p.add_file("a.txt", vec![1]);
        p.add_file("b.txt", vec![2]);
        p.add_file("nested/c.txt", vec![3]);
        let bytes = p.finish(3).expect("finish");
        let archive = RpakArchive::from_bytes(&bytes).expect("read");
        let mut paths: Vec<&str> = archive.paths().collect();
        paths.sort();
        assert_eq!(paths, vec!["a.txt", "b.txt", "nested/c.txt"]);
    }

    #[test]
    fn missing_file_returns_none() {
        let mut p = RpakPacker::new();
        p.add_file("only.txt", vec![42]);
        let bytes = p.finish(3).expect("finish");
        let archive = RpakArchive::from_bytes(&bytes).expect("read");
        assert!(archive.get("nope.txt").is_none());
        assert!(!archive.contains("nope.txt"));
    }

    #[test]
    fn corrupted_bytes_return_error() {
        // A garbage buffer doesn't have a valid header → archive load fails.
        // Earlier versions silently produced an empty archive on garbage; this
        // pins the error path so we can't regress.
        let result = RpakArchive::from_bytes(&[0u8, 1, 2, 3]);
        assert!(result.is_err());
    }

    #[test]
    fn large_file_round_trips() {
        // Sanity-check the offset/size arithmetic with a file bigger than
        // the header so any off-by-one in pos accounting shows up.
        let mut p = RpakPacker::new();
        let big: Vec<u8> = (0..10_000).map(|i| (i % 251) as u8).collect();
        p.add_file("big.bin", big.clone());
        let bytes = p.finish(3).expect("finish");
        let archive = RpakArchive::from_bytes(&bytes).expect("read");
        assert_eq!(archive.get("big.bin").as_deref(), Some(big.as_slice()));
    }

    #[test]
    fn already_compressed_files_use_stored_compression() {
        // Random bytes don't compress — the packer should fall through to
        // Stored so we don't waste CPU decompressing a buffer that grew.
        let mut p = RpakPacker::new();
        let mut rnd = 0xdeadbeefu64;
        let random: Vec<u8> = (0..4096)
            .map(|_| {
                rnd = rnd
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (rnd >> 33) as u8
            })
            .collect();
        p.add_file("noise.bin", random.clone());
        let bytes = p.finish(3).expect("finish");
        let archive = RpakArchive::from_bytes(&bytes).expect("read");

        let entry = archive.entry("noise.bin").expect("entry");
        assert_eq!(entry.compression, crate::format::Compression::Stored);
        assert_eq!(entry.compressed_size, entry.uncompressed_size);
        assert_eq!(archive.get("noise.bin").as_deref(), Some(random.as_slice()));
    }

    #[test]
    fn appended_to_binary_round_trips() {
        // Build a fake host-binary file, append a packed rpak with footer,
        // and verify `from_bytes` (which auto-detects the footer) extracts
        // the rpak content correctly.
        let mut p = RpakPacker::new();
        p.add_file("hello.txt", b"world".to_vec());
        let rpak = p.finish(3).expect("finish");

        let mut combined = b"PRETEND_THIS_IS_AN_EXE".to_vec();
        combined.extend_from_slice(&rpak);
        combined.extend_from_slice(&crate::format::encode_footer(rpak.len() as u64));

        let archive = RpakArchive::from_bytes(&combined).expect("read");
        assert_eq!(
            archive.get("hello.txt").as_deref(),
            Some(b"world".as_slice())
        );
    }

    #[test]
    fn from_file_uses_mmap_backend() {
        // Write a packed rpak to a temp file and read it back through
        // `from_file`, which should pick the `MmapBackend` path. Verifies
        // the backend abstraction round-trips end-to-end on real disk I/O.
        let mut p = RpakPacker::new();
        let payload: Vec<u8> = (0u8..=255).cycle().take(8192).collect();
        p.add_file("blob.bin", payload.clone());
        p.add_file("text/readme.txt", b"hello from disk".to_vec());

        let dir = std::env::temp_dir().join("renzora_rpak_test_mmap");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("test.rpak");
        p.write_to_file(&path, 3).expect("write");

        let archive = RpakArchive::from_file(&path).expect("read");
        assert_eq!(archive.get("blob.bin").as_deref(), Some(payload.as_slice()));
        assert_eq!(
            archive.get("text/readme.txt").as_deref(),
            Some(b"hello from disk".as_slice())
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn from_binary_finds_appended_rpak_via_file() {
        // Same end-to-end check, but for the appended-to-binary case —
        // exercises footer detection through the mmap/file backend.
        let mut p = RpakPacker::new();
        p.add_file("config.toml", b"name = \"test\"".to_vec());

        let dir = std::env::temp_dir().join("renzora_rpak_test_appended");
        let _ = std::fs::create_dir_all(&dir);
        let host_path = dir.join("fake_exe.bin");
        let combined_path = dir.join("fake_exe_with_rpak.bin");

        std::fs::write(&host_path, b"FAKE_HOST_BINARY_BYTES").unwrap();
        p.append_to_binary(&host_path, &combined_path, 3)
            .expect("append");

        let archive = RpakArchive::from_binary(&combined_path)
            .expect("read")
            .expect("found");
        assert_eq!(
            archive.get("config.toml").as_deref(),
            Some(b"name = \"test\"".as_slice())
        );

        let _ = std::fs::remove_file(&host_path);
        let _ = std::fs::remove_file(&combined_path);
    }

    /// Build a minimal GLB byte sequence wrapping `json` as the JSON chunk,
    /// followed by a binary BIN chunk of garbage bytes (so the whole file
    /// is not valid UTF-8 — that's the case the BFS used to choke on).
    fn synth_glb(json: &str) -> Vec<u8> {
        let json_bytes = json.as_bytes();
        // GLB JSON chunks must be 4-byte aligned, padded with 0x20.
        let json_pad = (4 - (json_bytes.len() % 4)) % 4;
        let json_chunk_len = json_bytes.len() + json_pad;
        let bin: [u8; 8] = [0xff, 0x00, 0xfe, 0x80, 0x00, 0xc0, 0xff, 0xee];
        let total = 12 + 8 + json_chunk_len + 8 + bin.len();

        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(b"glTF");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(json_chunk_len as u32).to_le_bytes());
        out.extend_from_slice(b"JSON");
        out.extend_from_slice(json_bytes);
        for _ in 0..json_pad {
            out.push(0x20);
        }
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&bin);
        out
    }

    #[test]
    fn extract_glb_json_returns_json_chunk() {
        let json = r#"{"images":[{"uri":"textures/img.png"}]}"#;
        let glb = synth_glb(json);
        // Whole file is not UTF-8 because of the BIN chunk bytes.
        assert!(std::str::from_utf8(&glb).is_err());
        let extracted = extract_glb_json(&glb).expect("json chunk");
        // Padding bytes are part of the chunk; trim before comparison.
        assert_eq!(extracted.trim_end_matches(' '), json);
    }

    #[test]
    fn extract_glb_json_rejects_non_glb() {
        assert!(extract_glb_json(b"").is_none());
        assert!(extract_glb_json(b"not a glb at all").is_none());
        assert!(extract_glb_json(&[0u8; 24]).is_none());
    }

    #[test]
    fn a_model_names_the_material_files_it_is_bound_to() {
        let json = r#"{"materials":[{"name":"Foliage_Leaves"},{"name":"Paris Sign (A)"},{}]}"#;
        assert_eq!(
            bound_material_files("models/bistro/Bistro.glb", json),
            vec![
                "models/bistro/materials/Foliage_Leaves.material".to_string(),
                "models/bistro/materials/Paris_Sign__A_.material".to_string(),
            ]
        );
        assert_eq!(
            bound_material_files("root.glb", r#"{"materials":[{"name":"M"}]}"#),
            vec!["materials/M.material".to_string()]
        );
        assert!(bound_material_files("a.glb", r#"{"meshes":[]}"#).is_empty());
    }

    #[test]
    fn material_names_sanitize_like_the_binder() {
        assert_eq!(sanitize_material_name("Glass.001"), "Glass_001");
        assert_eq!(sanitize_material_name("a-b_c"), "a-b_c");
        assert_eq!(sanitize_material_name(""), "material");
    }

    /// A throwaway project directory, removed even if an assertion fails.
    struct TempProject(PathBuf);

    impl TempProject {
        fn new(tag: &str, files: &[(&str, &str)]) -> Self {
            let root = std::env::temp_dir().join(format!(
                "renzora_pack_{tag}_{}_{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            for (rel, body) in files {
                let path = root.join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, body).unwrap();
            }
            Self(root)
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An asset only a Rust script names still ships.
    ///
    /// `.rs` scripts are compiled into the exported binary rather than packed,
    /// so nothing put them in the archive and the crawl never read them — every
    /// texture, sound or scene loaded from one went missing, and the game said
    /// so once a frame at runtime.
    #[test]
    fn a_rust_script_s_assets_are_packed() {
        let p = TempProject::new(
            "rs_refs",
            &[
                ("project.toml", "main_scene = \"scenes/level.bsn\"\n"),
                ("scenes/level.bsn", "entity 1 {\n bevy_ecs::name::Name: \"a\",\n}\n"),
                // Named nowhere but here.
                ("scripts/idle.rs", "let h = server.load(\"assets/sprites/z.png\");\n"),
                ("assets/sprites/z.png", "not really a png"),
            ],
        );
        let keys = referenced_keys(&p.0).unwrap();
        assert!(
            keys.iter().any(|k| k == "assets/sprites/z.png"),
            "script-only asset missing: {keys:?}"
        );
        // The script itself is not packed — it ships as compiled code.
        assert!(!keys.iter().any(|k| k.ends_with(".rs")), "{keys:?}");
    }

    /// A model's `.rvg` ships with it, though nothing names it; a model without
    /// one packs without complaint.
    #[test]
    fn a_model_s_virtual_geometry_is_packed() {
        // A GLB with only a JSON chunk. Every length here is under 128, so the
        // whole file is ASCII and fits the helper's text contents.
        let json = r#"{"asset":{"version":"2.0"}}  "#;
        let mut glb = Vec::new();
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&((12 + 8 + json.len()) as u32).to_le_bytes());
        glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
        glb.extend_from_slice(b"JSON");
        glb.extend_from_slice(json.as_bytes());
        let glb = String::from_utf8(glb).unwrap();
        let p = TempProject::new(
            "rvg_refs",
            &[
                ("project.toml", "main_scene = \"scenes/level.bsn\"\n"),
                (
                    "scenes/level.bsn",
                    "entity 1 {\n \"models/a.glb\"\n}\nentity 2 {\n \"models/b.glb\"\n}\n",
                ),
                ("models/a.glb", &glb),
                ("models/a.rvg", "RVG1 virtual geometry"),
                ("models/b.glb", &glb),
            ],
        );
        let keys = referenced_keys(&p.0).unwrap();
        assert!(keys.iter().any(|k| k == "models/a.rvg"), "{keys:?}");
        assert!(keys.iter().any(|k| k == "models/b.glb"), "{keys:?}");
        assert!(!keys.iter().any(|k| k == "models/b.rvg"), "{keys:?}");
    }

    /// A terrain's chunk clusters ship, though the scene names only their folder.
    #[test]
    fn a_terrains_cluster_folder_is_packed() {
        let p = TempProject::new(
            "terrain_clusters",
            &[
                ("project.toml", "main_scene = \"scenes/level.bsn\"\n"),
                ("scenes/level.bsn", "entity 1 {\n TerrainClusters(dir: \"terrain_clusters/ab12\")\n}\n"),
                ("terrain_clusters/ab12/chunk_0_0.rvg", "RVG1"),
                ("terrain_clusters/ab12/chunk_1_0.rvg", "RVG1"),
                ("terrain_clusters/other/chunk_0_0.rvg", "RVG1"),
            ],
        );
        let keys = referenced_keys(&p.0).unwrap();
        assert!(keys.iter().any(|k| k == "terrain_clusters/ab12/chunk_0_0.rvg"), "{keys:?}");
        assert!(keys.iter().any(|k| k == "terrain_clusters/ab12/chunk_1_0.rvg"), "{keys:?}");
        assert!(!keys.iter().any(|k| k.starts_with("terrain_clusters/other")), "{keys:?}");
    }

    /// A model stored as `.rvg` ships with what its scene references: its
    /// textures, and the `.material` files its meshes are bound to by name.
    #[test]
    fn a_model_stored_as_rvg_packs_what_it_references() {
        let json = r#"{"asset":{"version":"2.0"},"images":[{"uri":"textures/wall.rmip"}],"materials":[{"name":"Wall"}]}"#;
        let mut scene = Vec::new();
        scene.extend_from_slice(b"glTF");
        scene.extend_from_slice(&2u32.to_le_bytes());
        scene.extend_from_slice(&((12 + 8 + json.len()) as u32).to_le_bytes());
        scene.extend_from_slice(&(json.len() as u32).to_le_bytes());
        scene.extend_from_slice(b"JSON");
        scene.extend_from_slice(json.as_bytes());
        let rvg = renzora_rvg::RvgFile {
            scene: Some(std::sync::Arc::new(scene)),
            ..Default::default()
        };
        let p = TempProject::new(
            "rvg_model_refs",
            &[
                ("project.toml", "main_scene = \"scenes/level.bsn\"\n"),
                ("scenes/level.bsn", "entity 1 {\n \"models/statue/statue.rvg\"\n}\n"),
                ("models/statue/textures/wall.rmip", "texture"),
                ("models/statue/materials/Wall.material", "{}"),
            ],
        );
        std::fs::write(p.0.join("models/statue/statue.rvg"), rvg.to_bytes()).unwrap();
        let keys = referenced_keys(&p.0).unwrap();
        for want in [
            "models/statue/statue.rvg",
            "models/statue/textures/wall.rmip",
            "models/statue/materials/Wall.material",
        ] {
            assert!(keys.iter().any(|k| k == want), "{want} not packed: {keys:?}");
        }
    }

    /// The explicit selection packs exactly what it is given, and nothing else.
    #[test]
    fn selected_pack_is_literal() {
        let p = TempProject::new(
            "selected",
            &[
                ("project.toml", "main_scene = \"scenes/level.bsn\"\n"),
                ("scenes/level.bsn", "entity 1 {\n \"assets/a.png\"\n}\n"),
                ("assets/a.png", "a"),
                ("assets/b.png", "b"),
            ],
        );
        // `a.png` is referenced and `b.png` is not, but the selection wins both
        // ways: b in, a out.
        let want = vec!["project.toml".to_string(), "assets/b.png".to_string()];
        let mut packed = Vec::new();
        let packer =
            pack_selected_with_progress(&p.0, &want, |k| packed.push(k.to_string())).unwrap();
        packed.sort();
        assert_eq!(packed, vec!["assets/b.png".to_string(), "project.toml".to_string()]);
        assert!(packer.get("assets/a.png").is_none());
        // …and `project.toml` still loses its editor section.
        assert!(packer.get("project.toml").is_some());
    }

    /// An SVG ships with its sidecar, the images it embeds (both quote styles,
    /// `..` resolved), and a font it names only by family; a reference that
    /// climbs out of the project does not.
    #[test]
    fn an_svg_ships_with_everything_it_references() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg">
            <image href="img/a.png"/>
            <image href='../shared/b.jpg'/>
            <image href="../../outside.png"/>
            <text font-family="Brand Sans">hi</text>
        </svg>"#;
        let p = TempProject::new(
            "svg_refs",
            &[
                ("project.toml", "main_scene = \"scenes/level.bsn\"\n"),
                ("scenes/level.bsn", "entity 1 {\n \"ui/logo.svg\"\n}\n"),
                ("ui/logo.svg", svg),
                ("ui/logo.svg.toml", "width = 256\n"),
                ("ui/img/a.png", "a"),
                ("shared/b.jpg", "b"),
                ("fonts/BrandSans-Regular.ttf", "f"),
            ],
        );
        let keys = referenced_keys(&p.0).unwrap();
        for want in [
            "ui/logo.svg",
            "ui/logo.svg.toml",
            "ui/img/a.png",
            "shared/b.jpg",
            "fonts/BrandSans-Regular.ttf",
        ] {
            assert!(keys.iter().any(|k| k == want), "{want} missing: {keys:?}");
        }
        assert!(!keys.iter().any(|k| k.contains("..") || k.contains("outside")), "{keys:?}");
    }

    #[test]
    fn join_relative_collapses_and_refuses_climbs() {
        assert_eq!(join_relative("ui/icons", "../img/a.png").as_deref(), Some("ui/img/a.png"));
        assert_eq!(join_relative("ui", "./a.png").as_deref(), Some("ui/a.png"));
        assert_eq!(join_relative("ui", "/fonts/a.ttf").as_deref(), Some("fonts/a.ttf"));
        assert_eq!(join_relative("ui", "../../a.png"), None);
    }
}

