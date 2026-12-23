//! Asset installation — downloads and extracts marketplace assets into the
//! correct project subdirectory based on category.

use std::path::{Path, PathBuf};

/// Map a marketplace category slug to the project subdirectory where assets
/// of that type should be installed.
pub fn install_dir_for_category(category: &str) -> &'static str {
    match category {
        "themes" | "theme" => "themes",
        "plugins" | "plugin" => "plugins",
        "scripts" | "script" => "scripts",
        "textures" | "texture" => "textures",
        "models" | "model" | "3d-models" => "models",
        "audio" | "sound" | "music" | "sfx" => "audio",
        "materials" | "material" => "materials",
        "scenes" | "scene" => "scenes",
        "starters" | "starter" => "starters",
        "shaders" | "shader" => "shaders",
        "fonts" | "font" => "fonts",
        "animations" | "animation" => "animations",
        "particles" | "particle" => "particles",
        "ui" | "ui-kit" => "ui",
        _ => "assets",
    }
}

/// Install downloaded bytes into the project directory.
///
/// If the file is a `.zip`, it is extracted. Otherwise it is written as-is.
/// Returns the path where the asset was installed.
#[cfg(not(target_arch = "wasm32"))]
pub fn install_asset(
    project_path: &Path,
    category: &str,
    asset_name: &str,
    file_url: &str,
    data: &[u8],
) -> Result<PathBuf, String> {
    install_asset_with_filename(project_path, category, asset_name, file_url, "", data)
}

/// Install downloaded bytes into the project directory.
///
/// If `download_filename` is non-empty, it is used instead of the URL-derived name.
/// If the file is a `.zip`, it is extracted. Otherwise it is written as-is.
/// Returns the path where the asset was installed.
#[cfg(not(target_arch = "wasm32"))]
pub fn install_asset_with_filename(
    project_path: &Path,
    category: &str,
    asset_name: &str,
    file_url: &str,
    download_filename: &str,
    data: &[u8],
) -> Result<PathBuf, String> {
    let subdir = install_dir_for_category(category);
    let dest = project_path.join(subdir);
    std::fs::create_dir_all(&dest).map_err(|e| format!("Failed to create directory: {e}"))?;

    // Determine if this is a zip file by URL extension or magic bytes
    let is_zip = file_url.ends_with(".zip") || (data.len() >= 4 && &data[..4] == b"PK\x03\x04");

    if is_zip {
        extract_zip(data, &dest, asset_name)
    } else {
        let file_path = single_asset_path(&dest, category, asset_name, file_url, download_filename);
        std::fs::write(&file_path, data).map_err(|e| format!("Failed to write file: {e}"))?;
        Ok(file_path)
    }
}

/// Install downloaded bytes into an **explicit** destination directory (the
/// folder the user picked in the install prompt), rather than the
/// category-derived default. Zips extract into an asset-named subfolder; single
/// files are written directly into `dest`.
///
/// `category` is the asset's marketplace category (not the folder the user
/// picked): it's what tells us a lone `.toml` is a *theme*, which needs its
/// filename derived from the human asset name — see [`single_asset_path`].
#[cfg(not(target_arch = "wasm32"))]
pub fn install_asset_into(
    dest: &Path,
    category: &str,
    asset_name: &str,
    file_url: &str,
    download_filename: &str,
    data: &[u8],
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dest).map_err(|e| format!("Failed to create directory: {e}"))?;

    let is_zip = file_url.ends_with(".zip") || (data.len() >= 4 && &data[..4] == b"PK\x03\x04");
    if is_zip {
        extract_zip(data, dest, asset_name)
    } else {
        let file_path = single_asset_path(dest, category, asset_name, file_url, download_filename);
        std::fs::write(&file_path, data).map_err(|e| format!("Failed to write file: {e}"))?;
        Ok(file_path)
    }
}

/// Pick the on-disk path for a single (non-zip) downloaded asset.
///
/// Theme `.toml`s are the special case. The editor's theme picker shows a flat
/// theme by its **file stem**, so keeping the download's name would make the
/// dropdown read the asset UUID (e.g. `3e5959e4-….toml`) instead of the real
/// name like "Amber Terminal". For themes we therefore name the file from the
/// sanitized human asset name; every other category keeps the server's
/// `download_filename` / URL-tail name unchanged. (Zipped themes already land
/// in an asset-named folder via [`extract_zip`], so only the single-file path
/// was affected.)
#[cfg(not(target_arch = "wasm32"))]
fn single_asset_path(
    dest: &Path,
    category: &str,
    asset_name: &str,
    file_url: &str,
    download_filename: &str,
) -> PathBuf {
    if install_dir_for_category(category) == "themes" {
        if let Some(stem) = sanitize_theme_stem(asset_name) {
            return non_clobbering_theme_path(dest, &stem, asset_name);
        }
        // The name was all punctuation/control chars and sanitized to nothing:
        // fall through to the download's original name rather than write a
        // nameless file. Rare enough that the UUID fallback is acceptable.
    }

    // The name in the asset browser is the one from the store page.
    //
    // It used to be whatever the download was called, which is a storage key
    // for anything the server did not name — so a bought sound arrived as
    // `d999e56d-e24a-4a7a-bb22-fa82c1118e36`, with no extension, and the panel
    // showed that. The bytes were right and the asset was unfindable.
    //
    // Only the STEM comes from the asset; the extension still comes from the
    // download, because it is what says whether the bytes are a `.png` or an
    // `.ogg` and nothing in the catalogue is authoritative about that.
    let downloaded = if !download_filename.is_empty() {
        download_filename
    } else {
        file_url.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(asset_name)
    };
    let ext = Path::new(downloaded)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty());
    match (sanitize_theme_stem(asset_name), ext) {
        (Some(stem), Some(ext)) => dest.join(format!("{stem}.{ext}")),
        // No usable extension: keep the stem anyway. A file the asset browser
        // can name and not classify beats one it can do neither with.
        (Some(stem), None) => dest.join(stem),
        // Nothing usable in the asset's name — see the theme note above.
        (None, _) => dest.join(downloaded),
    }
}

/// Sanitize a human asset name into a filename-safe stem for a single-file
/// asset.
///
/// Named for themes because they were the first to need it; every single-file
/// install is named this way now — see [`single_asset_path`]. This stem is exactly what the user reads in the theme dropdown, so we
/// keep letters and spaces and only strip what a filesystem rejects: the path
/// separators / reserved characters `/ \ : * ? " < > |` and control chars.
/// Whitespace runs collapse to one space, and leading/trailing spaces and dots
/// are trimmed (both are illegal at the end of a Windows filename). Returns
/// `None` when nothing usable survives, so the caller falls back to the
/// download's original name rather than writing a blank one.
#[cfg(not(target_arch = "wasm32"))]
fn sanitize_theme_stem(name: &str) -> Option<String> {
    let mut out = String::with_capacity(name.len());
    let mut pending_space = false;
    for c in name.chars() {
        if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
            continue;
        }
        if c.is_whitespace() {
            pending_space = true;
            continue;
        }
        // Emit a single separating space only between kept characters.
        if pending_space && !out.is_empty() {
            out.push(' ');
        }
        pending_space = false;
        out.push(c);
    }
    let trimmed = out.trim_matches(|c: char| c == ' ' || c == '.').to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Resolve `<stem>.toml` inside `dest` without silently clobbering a *different*
/// theme. Reinstalling the same theme (the existing file's `[meta] name` equals
/// the incoming asset name) overwrites in place — that's a legitimate update. A
/// genuine clash with an unrelated theme that sanitized to the same stem is
/// parked under a ` (2)`, ` (3)`… suffix instead of destroying it.
#[cfg(not(target_arch = "wasm32"))]
fn non_clobbering_theme_path(dest: &Path, stem: &str, asset_name: &str) -> PathBuf {
    let primary = dest.join(format!("{stem}.toml"));
    if !primary.exists() || theme_meta_name(&primary).as_deref() == Some(asset_name) {
        return primary;
    }
    for n in 2..1000 {
        let candidate = dest.join(format!("{stem} ({n}).toml"));
        if !candidate.exists() {
            return candidate;
        }
    }
    // Pathological (1000 same-named themes): overwrite rather than loop forever.
    primary
}

/// Read `[meta] name` from an existing theme `.toml`, if it reads and parses.
/// Lets an install tell "same theme, update it" from "different theme, same
/// filename", so it won't overwrite a theme it doesn't own.
#[cfg(not(target_arch = "wasm32"))]
fn theme_meta_name(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    let value: toml::Value = toml::from_str(&content).ok()?;
    value
        .get("meta")
        .and_then(|meta| meta.get("name"))
        .and_then(|name| name.as_str())
        .map(str::to_string)
}

/// Metadata sidecar written next to an installed marketplace plugin dll, as
/// `<crate>.plugin.toml`. It ties the prebuilt dll back to its marketplace
/// identity and (eventually) its buildable source, which is what lets:
///   * a **lean export** fetch the plugin's source and compile it INTO the
///     static binary (a static binary can't dlopen), and
///   * the **official editor** fetch the right prebuilt dll per engine release.
///
/// `crate_name` (the dll stem / workspace crate name) is known at install time.
/// The source/release fields are written empty until the marketplace server's
/// build pipeline exists to populate them — this struct IS the contract that
/// pipeline must satisfy. See `docs/r1-alpha6` and `renzora_export::build`.
#[cfg(not(target_arch = "wasm32"))]
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Default)]
pub struct PluginSidecar {
    pub asset_id: String,
    pub name: String,
    pub slug: String,
    pub version: String,
    pub category: String,
    /// Workspace crate name = dll stem (e.g. `renzora_lumen`). What the lean
    /// exporter keys on to compile the plugin in from source.
    pub crate_name: String,
    /// Engine release whose frozen ABI this dll was built against. Empty until
    /// the server records it.
    #[serde(default)]
    pub engine_release: String,
    /// URL to download the plugin's buildable source for `engine_release`. Empty
    /// until the server exposes a `/source` endpoint.
    #[serde(default)]
    pub source_url: String,
    /// Per-release prebuilt dll URLs (`engine_release -> url`). A dll is
    /// ABI-frozen per release, so this is a matrix, not one URL. Empty for now.
    #[serde(default)]
    pub dylib_urls: std::collections::BTreeMap<String, String>,
    /// The source as it was delivered, so a later look can tell whether the
    /// user has changed it: see `prebuilt_fetch::source_is_unmodified`.
    #[serde(default)]
    pub source_sha256: String,
}

/// Write a [`PluginSidecar`] next to an installed plugin. `installed` is the
/// path an `install_*` call returned: for a single-file dll the sidecar is
/// `<stem>.plugin.toml` beside it; for an extracted dir it's `plugin.toml`
/// inside it.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_plugin_sidecar(installed: &Path, meta: &PluginSidecar) -> Result<PathBuf, String> {
    let sidecar = if installed.is_dir() {
        installed.join("plugin.toml")
    } else {
        installed.with_extension("plugin.toml")
    };
    let toml = toml::to_string_pretty(meta).map_err(|e| format!("serialize plugin sidecar: {e}"))?;
    std::fs::write(&sidecar, toml).map_err(|e| format!("write plugin sidecar: {e}"))?;
    Ok(sidecar)
}

/// Extract a zip archive into a destination directory, inside a subfolder
/// named after the asset.
#[cfg(not(target_arch = "wasm32"))]
fn extract_zip(data: &[u8], dest: &Path, asset_name: &str) -> Result<PathBuf, String> {
    use std::io::Read;

    let cursor = std::io::Cursor::new(data);
    let mut archive =
        zip::ZipArchive::new(cursor).map_err(|e| format!("Invalid zip archive: {e}"))?;

    // Sanitize asset name for use as directory name
    let safe_name: String = asset_name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let extract_dir = dest.join(&safe_name);
    std::fs::create_dir_all(&extract_dir)
        .map_err(|e| format!("Failed to create extract directory: {e}"))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Failed to read zip entry: {e}"))?;

        let entry_name = entry
            .name()
            .map_err(|e| format!("Bad zip entry name: {e}"))?
            .into_owned();

        // Reject anything that would land outside `extract_dir`.
        //
        // This was `entry_name.contains("..")`, which misses the case that
        // matters: `Path::join` DISCARDS the base when the argument is
        // absolute, so an entry named `/etc/cron.d/x` (or `C:\…`, or a bare
        // leading `\` on Windows) made `extract_dir.join(name)` evaluate to
        // that path itself. No `..` anywhere, nothing to catch it, and this
        // archive comes off the marketplace and is compiled and loaded
        // afterwards, which turns an arbitrary file write into arbitrary code
        // execution.
        //
        // `enclosed_name` is the zip crate's own answer and is strictly
        // stronger than the string test both ways: it rejects
        // `Component::RootDir` and `Component::Prefix`, and it counts depth
        // rather than pattern-matching, so `a/../../b` is refused while a file
        // legitimately named `foo..bar` is no longer collateral.
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };

        let out_path = extract_dir.join(&rel);

        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)
                .map_err(|e| format!("Failed to create dir {entry_name}: {e}"))?;
        } else {
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create parent dir: {e}"))?;
            }
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("Failed to read {entry_name}: {e}"))?;
            std::fs::write(&out_path, &buf)
                .map_err(|e| format!("Failed to write {entry_name}: {e}"))?;
        }
    }

    Ok(extract_dir)
}

// ── Starter templates ───────────────────────────────────────────────────────

/// A safe directory name from a human string, or `None` if nothing usable is
/// left.
///
/// Shared by the starter installer, which names the installed directory after
/// the listing's slug: that name ends up in a path, in the splash's starter list
/// and in the id a project records, so it has to survive a round trip through
/// all three.
pub fn sanitize_dir_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-').to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}


/// Is this category's download a starter template?
pub fn is_starter_category(category: &str) -> bool {
    matches!(category, "starters" | "starter")
}

/// Install a starter as a project, at `dest`.
///
/// # Why this is not an install location of its own
///
/// It briefly was: `<install root>/starters/`, beside `plugins/`, on the
/// reasoning that a starter is the engine's rather than a project's. That was
/// wrong, and the correction is worth keeping written down because the wrong
/// version is the tempting one. A starter template **is a project**. There is
/// nothing to keep a local library of and nothing to instantiate later: the
/// download is the finished thing, and the only question is where on disk the
/// user wants it. So it lands where they say, exactly as a project would,
/// and from that moment it is one -- openable, in recents, indistinguishable
/// from a project they made themselves.
///
/// The archive's own wrapper directory is stripped, so `dest` ends up holding
/// `project.toml` directly rather than `<name>/project.toml`.
#[cfg(not(target_arch = "wasm32"))]
pub fn install_starter_project(dest: &Path, data: &[u8]) -> Result<PathBuf, String> {
    let parent = dest
        .parent()
        .ok_or_else(|| "That folder has no parent".to_string())?;
    let leaf = dest
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "That folder has no name".to_string())?;

    // Staged beside the destination, on the same filesystem so the swap is a
    // rename: a download that dies half way must not leave a folder that looks
    // like a project and will not open.
    let staging = parent.join(format!(".project-incoming-{leaf}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)
        .map_err(|e| format!("Failed to create {}: {e}", staging.display()))?;

    let finish = |extracted: PathBuf| -> Result<PathBuf, String> {
        // Zipping the folder and zipping its contents are both normal, so the
        // manifest decides where the tree really starts.
        let manifest = find_project_root(&extracted).ok_or_else(|| {
            "This download has no project.toml, so it is not a project.".to_string()
        })?;

        if dest.join("project.toml").is_file() {
            return Err(format!(
                "{} is already a project. Choose an empty folder.",
                dest.display()
            ));
        }
        std::fs::create_dir_all(dest)
            .map_err(|e| format!("Failed to create {}: {e}", dest.display()))?;
        // Merged into the chosen folder rather than replacing it: the folder may
        // be one the user just made, and removing and recreating it would lose
        // anything they had already put there.
        copy_dir(&manifest, dest).map_err(|e| format!("Failed to install project: {e}"))?;

        // The project takes the folder's name, exactly as New Project does.
        // Without this every copy of a template is called whatever the listing
        // was, so downloading two leaves two projects with the same name.
        let toml_path = dest.join("project.toml");
        if let Ok(text) = std::fs::read_to_string(&toml_path) {
            let _ = std::fs::write(&toml_path, rewrite_project_name(&text, leaf));
        }
        Ok(dest.to_path_buf())
    };

    let outcome = extract_zip(data, &staging, leaf).and_then(finish);
    let _ = std::fs::remove_dir_all(&staging);
    outcome
}

/// Replace the top-level `name = "..."` in a `project.toml`, or add one if it
/// has none.
///
/// Line-based rather than a round trip through `ProjectConfig`, which would
/// quietly drop every key it does not know about -- including any a plugin
/// added, and a template is exactly where someone puts a key for a plugin they
/// ship alongside it.
///
/// Only the first match is touched, and only before any `[section]` header, so a
/// `name` belonging to an audio bus or a window config is never mistaken for the
/// project's.
#[cfg(not(target_arch = "wasm32"))]
fn rewrite_project_name(text: &str, name: &str) -> String {
    let escaped = name.replace('\\', "\\\\").replace('"', "\\\"");
    let mut out = String::with_capacity(text.len() + name.len());
    let mut replaced = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if !replaced && trimmed.starts_with('[') {
            // The first section, with no top-level name found: put one in before
            // the top-level table is out of reach.
            out.push_str(&format!("name = \"{escaped}\"\n"));
            replaced = true;
        }
        if !replaced && trimmed.starts_with("name") && trimmed[4..].trim_start().starts_with('=') {
            out.push_str(&format!("name = \"{escaped}\""));
            replaced = true;
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    if !replaced {
        out.push_str(&format!("name = \"{escaped}\"\n"));
    }
    out
}

/// The directory holding `project.toml`: this one, or the single wrapper
/// directory inside it. `None` if neither is a project.
#[cfg(not(target_arch = "wasm32"))]
fn find_project_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("project.toml").is_file() {
        return Some(dir.to_path_buf());
    }
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let nested = entry.path();
        if nested.join("project.toml").is_file() {
            return Some(nested);
        }
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

// ── Plugins ─────────────────────────────────────────────────────────────────

/// Is this category's download a buildable plugin source tree?
pub fn is_plugin_category(category: &str) -> bool {
    matches!(category, "plugins" | "plugin")
}

/// Where a plugin's source has to land: the install's **writable** plugin root.
///
/// For a plugin that loads in all projects. One that belongs to the open
/// project goes in that project's `plugins/` instead.
///
/// Not `<root>/plugins` either, though that is what it resolves to on Windows
/// and Linux. Inside a macOS `.app` that path is sealed by the bundle's code
/// signature, and installing there would invalidate it — silently, because a
/// signed bundle is still writable and the write succeeds. `plugins_write_dir`
/// answers with Application Support in that case, and
/// `install::plugin_dirs` is what makes the result visible to the loader.
#[cfg(not(target_arch = "wasm32"))]
pub fn engine_plugins_dir() -> Result<PathBuf, String> {
    renzora_native_build::install::root()
        .map(|r| renzora_native_build::install::plugins_write_dir(&r))
        .ok_or_else(|| "Could not locate the engine install directory".to_string())
}

/// The crate name from a plugin zip's `Cargo.toml`, and the archive prefix to
/// strip when extracting.
///
/// Mirrors the check the marketplace server runs at upload time
/// (`plugin_crate_name`), and for the same reason: the manifest is the only
/// authority on what the crate is called. Accepts the manifest at the archive
/// root (prefix `""`) or one directory down (prefix `"<dir>/"`), because
/// zipping the crate folder and zipping its contents are both normal.
#[cfg(not(target_arch = "wasm32"))]
fn plugin_crate_and_prefix(data: &[u8]) -> Result<(String, String), String> {
    use std::io::Read;

    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data))
        .map_err(|e| format!("Invalid zip archive: {e}"))?;

    let mut best: Option<(String, String)> = None; // (manifest text, prefix)
    for i in 0..archive.len() {
        let mut f = archive
            .by_index(i)
            .map_err(|e| format!("Failed to read zip entry: {e}"))?;
        let name = f
            .name()
            .map_err(|e| format!("Bad zip entry name: {e}"))?
            .into_owned();
        if !name.ends_with("Cargo.toml") || name.contains("..") {
            continue;
        }
        let depth = name.matches('/').count();
        if depth > 1 {
            continue;
        }
        let prefix = match name.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/"),
            None => String::new(),
        };
        let mut text = String::new();
        if f.read_to_string(&mut text).is_err() {
            return Err("Cargo.toml is not valid UTF-8".to_string());
        }
        if depth == 0 {
            best = Some((text, prefix));
            break;
        }
        best.get_or_insert((text, prefix));
    }

    let (text, prefix) = best.ok_or_else(|| {
        "This plugin's archive has no Cargo.toml — it does not contain buildable source"
            .to_string()
    })?;

    let parsed: toml::Table = text
        .parse()
        .map_err(|e| format!("Cargo.toml is not valid TOML: {e}"))?;
    let name = parsed
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .ok_or_else(|| "Cargo.toml has no [package] name".to_string())?;

    // The name becomes a directory and a library filename.
    if name.is_empty()
        || name.len() > 64
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!("Invalid crate name '{name}' in Cargo.toml"));
    }
    Ok((name.to_string(), prefix))
}

/// The outcome of installing a plugin's source.
#[cfg(not(target_arch = "wasm32"))]
pub struct PluginInstall {
    pub path: PathBuf,
    /// The directory name, which is also the name it compiles under.
    pub dir_name: String,
    /// This replaced an existing install of the same asset.
    pub updated: bool,
    /// The crate name wanted was taken by a different asset, so it went in
    /// under `dir_name` instead. Worth telling the user.
    pub renamed_from: Option<String>,
}

/// Record what was just installed: the sidecar beside the source, and, for a
/// plugin that went into a project, that the user trusts it. They asked for this
/// plugin by name, which is the same agreement opening a project asks for.
///
/// The sidecar ties the installed source back to its listing, and it is also
/// what marks the directory as marketplace-owned: `xtask`'s `prune_orphans`
/// deletes any staged plugin directory without one, since that is how it
/// recognises a leftover copy of a repo plugin. So failing removes the install
/// rather than leaving one the next `cargo renzora` would silently delete.
#[cfg(not(target_arch = "wasm32"))]
pub fn record_plugin_install(
    done: &PluginInstall,
    asset: &crate::auth::marketplace::AssetSummary,
) -> Result<(), String> {
    let meta = PluginSidecar {
        asset_id: asset.id.clone(),
        name: asset.name.clone(),
        slug: asset.slug.clone(),
        version: asset.version.clone(),
        category: asset.category.clone(),
        crate_name: done.dir_name.clone(),
        source_sha256: renzora_native_plugin::prebuilt_fetch::source_hash(&done.path).unwrap_or_default(),
        ..Default::default()
    };
    write_plugin_sidecar(&done.path, &meta)
        // After the sidecar, which is part of what is trusted. Does nothing
        // for a plugin outside a project.
        .and_then(|_| renzora_plugin_build::project::trust(&done.path).map_err(|e| e.to_string()))
        .map_err(|e| {
            let _ = std::fs::remove_dir_all(&done.path);
            format!("Could not finish installing '{}': {e}", done.dir_name)
        })
}

/// Compile a plugin [`install_plugin_source`] just wrote, and say how it went
/// in a sentence for the install's result message.
///
/// Run on the install thread, so the restart that loads the plugin has nothing
/// left to compile: before, it restarted into the setup window to build, then
/// restarted again into the editor. A build that fails is an `Err`, with the
/// compiler's output, because the plugin will not load; the source stays
/// installed so a fixed version can replace it.
#[cfg(not(target_arch = "wasm32"))]
pub fn build_installed_plugin(path: &Path) -> Result<&'static str, String> {
    use renzora_native_plugin::prebuild::InstalledBuild;
    match renzora_native_plugin::prebuild::build_installed(path, &mut |_| {}) {
        Ok(InstalledBuild::Built | InstalledBuild::Current) => Ok(" It loads when the editor restarts."),
        // No SDK yet, or disabled: the launch-time pass builds it, as before.
        Ok(InstalledBuild::Deferred) => Ok(" It is built on the next start."),
        // Not a failure: the install itself worked, and the plugin builds on
        // the first start after Rust is installed. Said as an outcome rather
        // than an error, because nothing about the plugin needs fixing.
        Ok(InstalledBuild::NeedsRust) => Ok(" It builds once Rust is installed: use Install \
             Rust at the top of the start screen, then restart."),
        Err(e) => Err(format!("it failed to compile:\n{e}")),
    }
}

/// Make an installed plugin's source loadable: its prebuilt binary when the
/// marketplace has one for this exact engine build and it passes every check,
/// otherwise a build from source as before.
///
/// `from_source` skips the prebuilt, for a user who wants to compile it
/// themselves. Returns the sentence the install's result message ends with.
#[cfg(not(target_arch = "wasm32"))]
pub fn finish_plugin_install(
    token: Option<&str>,
    asset_id: &str,
    path: &Path,
    from_source: bool,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<String, String> {
    let mut why_source = None;
    if !from_source {
        match crate::prebuilt_install::install(token, asset_id, path, on_bytes) {
            crate::prebuilt_install::Outcome::Installed { version, engine_tag } => {
                let built_for = if engine_tag.is_empty() { String::new() } else { format!(" for {engine_tag}") };
                return Ok(format!(
                    " Installed the prebuilt v{version}{built_for}, so nothing had to compile. \
                     It loads when the editor restarts."
                ));
            }
            crate::prebuilt_install::Outcome::Unavailable(why) => why_source = Some(why),
        }
    }
    let built = build_installed_plugin(path)?;
    // Why it compiled rather than downloading, but only where a prebuilt could
    // have been used at all: on an engine that trusts no signing key (every
    // source build, every fork) the answer is always the same and not news.
    Ok(match why_source {
        Some(why) if renzora_plugin_build::prebuilt::prebuilts_supported() => {
            format!("{built} Built from source because {why}.")
        }
        _ => built.to_string(),
    })
}

/// Install a plugin by extracting its source into `plugins`, which is either the
/// open project's folder or the editor's ([`engine_plugins_dir`]), ready for
/// [`build_installed_plugin`] to compile.
///
/// The directory name is what the plugin compiles as —
/// `renzora_plugin_build::crate_name` reads it back off the directory, and
/// `layout` derives `<dir>/build/<dir>.<ext>` from it — so it starts from the
/// crate's own name. Which directory it actually gets is decided by
/// [`crate::installed::destination_for`], because two different listings can
/// ship the same crate name and the second must not overwrite the first.
///
/// Reinstalling the same asset replaces its directory wholesale, dropping the
/// `build/` inside it: no stamp means `prebuild` rebuilds, which is what a new
/// version needs anyway. The old tree is moved aside rather than deleted,
/// because the plugin being replaced is usually the one running and its library
/// cannot be deleted while it is mapped into this process. See the comment on
/// the swap itself, and [`sweep_retired_plugins`].
#[cfg(not(target_arch = "wasm32"))]
pub fn install_plugin_source(plugins: &Path, asset_id: &str, data: &[u8]) -> Result<PluginInstall, String> {
    use std::io::Read;

    let (crate_name, prefix) = plugin_crate_and_prefix(data)?;
    let (dir_name, updated) = crate::installed::destination_for(plugins, asset_id, &crate_name);
    let renamed_from = (dir_name != crate_name).then(|| crate_name.clone());
    let dest = plugins.join(&dir_name);

    // Extract to a staging directory and swap, so a failure part-way through
    // cannot leave a half-written plugin behind. Staged *outside* `plugins/`,
    // on the same filesystem so the rename is atomic: `prebuild` compiles any
    // directory under `plugins/` with a `src/lib.rs`, so a crash mid-extract
    // would otherwise leave it a broken tree to build.
    let root = plugins
        .parent()
        .ok_or_else(|| "Install directory has no parent".to_string())?;
    let staging = root.join(format!(".plugin-incoming-{dir_name}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)
        .map_err(|e| format!("Failed to create {}: {e}", staging.display()))?;

    let extract = || -> Result<(), String> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data))
            .map_err(|e| format!("Invalid zip archive: {e}"))?;
        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| format!("Failed to read zip entry: {e}"))?;
            let raw = entry
                .name()
                .map_err(|e| format!("Bad zip entry name: {e}"))?
                .into_owned();
            // See `extract_zip` for why this is `enclosed_name` and not a `..`
            // string test. The `strip_prefix` below looks like it already
            // guards this, and does for a wrapped archive, but `prefix` is ""
            // whenever the manifest sits at the archive root (which
            // `reads_a_root_manifest_with_no_prefix_to_strip` asserts is a
            // shape we accept). An empty prefix strips nothing, so an absolute
            // entry name reached `staging.join` unchanged.
            if entry.enclosed_name().is_none() {
                continue;
            }
            // Strip the wrapper directory, if the archive has one, so the tree
            // always lands as `<crate>/Cargo.toml` rather than
            // `<crate>/<crate>/Cargo.toml`.
            let Some(rel) = raw.strip_prefix(prefix.as_str()) else {
                continue;
            };
            if rel.is_empty() {
                continue;
            }
            let out = staging.join(rel);
            if entry.is_dir() {
                std::fs::create_dir_all(&out)
                    .map_err(|e| format!("Failed to create {}: {e}", out.display()))?;
                continue;
            }
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
            }
            let mut buf = Vec::new();
            entry
                .read_to_end(&mut buf)
                .map_err(|e| format!("Failed to read {rel}: {e}"))?;
            std::fs::write(&out, &buf)
                .map_err(|e| format!("Failed to write {}: {e}", out.display()))?;
        }
        Ok(())
    };

    if let Err(e) = extract() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }

    // `prebuild` keys off `src/lib.rs`; without it the plugin would be silently
    // ignored rather than reported, so say so now.
    if !staging.join("src").join("lib.rs").is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!(
            "Plugin '{crate_name}' has no src/lib.rs — it does not look like a plugin crate"
        ));
    }

    swap_in_plugin(plugins, &staging, &dest, &dir_name)?;
    Ok(PluginInstall { path: dest, dir_name, updated, renamed_from })
}

/// Put the freshly extracted tree at `dest`, moving whatever was there aside.
///
/// # Why the old tree is moved and not deleted
///
/// Deleting it is what this did, with the error thrown away, and it is why
/// updating a plugin from inside the editor could not work: the plugin being
/// replaced is usually the one *running*, its built library is mapped into this
/// process, and a mapped image cannot be deleted. The discarded failure then
/// left `dest` in place, so the rename reported "The directory is not empty
/// (os error 145)", an error about the wrong thing, on the one path every
/// update takes.
///
/// `renzora_native_build::install::retire_plugin_dir` is the shared answer; see
/// its module for why renaming works where deleting cannot, and why the tree has
/// to leave `plugins/` rather than move within it. Settings' Delete button takes
/// the same path, for the same reason.
///
/// Consumes `staging` either way: on failure it is removed, so a part-written
/// install never survives the error that reported it.
#[cfg(not(target_arch = "wasm32"))]
fn swap_in_plugin(plugins: &Path, staging: &Path, dest: &Path, dir_name: &str) -> Result<(), String> {
    if let Err(e) = std::fs::create_dir_all(plugins) {
        let _ = std::fs::remove_dir_all(staging);
        return Err(format!("Failed to create {}: {e}", plugins.display()));
    }
    if dest.exists() {
        if let Err(e) = renzora_native_build::install::retire_plugin_dir(plugins, dir_name) {
            let _ = std::fs::remove_dir_all(staging);
            return Err(format!(
                "Failed to replace the installed {dir_name}: {e}. Close the editor and install it again."
            ));
        }
    }
    std::fs::rename(staging, dest).map_err(|e| {
        let _ = std::fs::remove_dir_all(staging);
        format!("Failed to move plugin into {}: {e}", dest.display())
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod plugin_swap_tests {
    use super::*;

    /// A scratch install root holding an empty `plugins/`, plus a staging
    /// directory with one file in it. Returns `(root, plugins, dest, staging)`.
    fn scratch(tag: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir()
            .join(format!("renzora-swap-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let plugins = root.join("plugins");
        std::fs::create_dir_all(&plugins).unwrap();
        let staging = root.join(".plugin-incoming-lumen");
        std::fs::create_dir_all(staging.join("src")).unwrap();
        std::fs::write(staging.join("src").join("lib.rs"), b"new").unwrap();
        let dest = plugins.join("lumen");
        (root, plugins, dest, staging)
    }

    #[test]
    fn a_first_install_lands_at_the_destination() {
        let (root, plugins, dest, staging) = scratch("first");
        swap_in_plugin(&plugins, &staging, &dest, "lumen").expect("a fresh install");
        assert_eq!(std::fs::read(dest.join("src").join("lib.rs")).unwrap(), b"new");
        assert!(!staging.exists(), "staging is consumed by the move");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The case the whole retire-rather-delete arrangement exists for: the
    /// destination is already there, with something in it. `rename` onto a
    /// non-empty directory is what produced "The directory is not empty
    /// (os error 145)".
    #[test]
    fn an_update_replaces_a_non_empty_destination() {
        let (root, plugins, dest, staging) = scratch("update");
        std::fs::create_dir_all(dest.join("build")).unwrap();
        std::fs::write(dest.join("build").join("lumen.dll"), b"old").unwrap();
        std::fs::write(dest.join("stale.txt"), b"old").unwrap();

        swap_in_plugin(&plugins, &staging, &dest, "lumen").expect("an update");

        assert_eq!(std::fs::read(dest.join("src").join("lib.rs")).unwrap(), b"new");
        assert!(
            !dest.join("stale.txt").exists(),
            "the old tree must not be merged into the new one"
        );
        assert!(
            !dest.join("build").exists(),
            "the stale build has to go, or `prebuild` keeps the old library"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A retired tree must not be left anywhere `prebuild` looks. It compiles
    /// every directory under `plugins/` with a `src/lib.rs`, so a copy left
    /// there would be built beside its own replacement.
    #[test]
    fn nothing_retired_is_left_under_plugins() {
        let (root, plugins, dest, staging) = scratch("contained");
        std::fs::create_dir_all(dest.join("src")).unwrap();
        std::fs::write(dest.join("src").join("lib.rs"), b"old").unwrap();

        swap_in_plugin(&plugins, &staging, &dest, "lumen").expect("an update");

        let under_plugins: Vec<_> = std::fs::read_dir(&plugins)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(under_plugins.len(), 1, "only the plugin itself: {under_plugins:?}");
        assert_eq!(under_plugins[0], std::ffi::OsStr::new("lumen"));
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod plugin_install_tests {
    use super::*;
    use std::io::Write;

    fn zip_of(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            for (name, body) in entries {
                w.start_file::<_, ()>(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                w.write_all(body.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        buf
    }

    const MANIFEST: &str = "[package]\nname = \"renzora_lumen\"\nversion = \"0.1.0\"\n";

    #[test]
    fn reads_a_root_manifest_with_no_prefix_to_strip() {
        let zip = zip_of(&[("Cargo.toml", MANIFEST), ("src/lib.rs", "")]);
        let (name, prefix) = plugin_crate_and_prefix(&zip).unwrap();
        assert_eq!(name, "renzora_lumen");
        assert_eq!(prefix, "");
    }

    /// Zipping the crate folder is just as common as zipping its contents, and
    /// the wrapper directory has to come off or the tree lands one level deep.
    #[test]
    fn reads_a_wrapped_manifest_and_reports_the_prefix() {
        let zip = zip_of(&[
            ("renzora_lumen/Cargo.toml", MANIFEST),
            ("renzora_lumen/src/lib.rs", ""),
        ]);
        let (name, prefix) = plugin_crate_and_prefix(&zip).unwrap();
        assert_eq!(name, "renzora_lumen");
        assert_eq!(prefix, "renzora_lumen/");
    }

    /// The wrapper directory's name is irrelevant — the manifest names the crate.
    #[test]
    fn the_crate_name_comes_from_the_manifest_not_the_folder() {
        let zip = zip_of(&[
            ("some-download-folder/Cargo.toml", MANIFEST),
            ("some-download-folder/src/lib.rs", ""),
        ]);
        let (name, _) = plugin_crate_and_prefix(&zip).unwrap();
        assert_eq!(name, "renzora_lumen");
    }

    /// An absolute entry name must not escape the extraction directory.
    ///
    /// The regression this pins is not a traversal in the usual sense: there is
    /// no `..` anywhere in these names, which is exactly why the old
    /// `contains("..")` test passed them through. `Path::join` discards its base
    /// when handed an absolute path, so each of these used to be written to
    /// itself rather than under `dest`.
    ///
    /// Asserted through `enclosed_name` rather than by running `extract_zip`,
    /// because a test that genuinely reproduced the bug would write to
    /// `/tmp/renzora-escape-probe` (and, on a developer's box, could write
    /// wherever the name pointed). The predicate is the fix; exercising it is
    /// what the sites now do.
    #[test]
    fn an_absolute_entry_name_is_refused() {
        for name in [
            "/tmp/renzora-escape-probe",
            "/etc/cron.d/renzora",
            // Windows shapes. Both are absolute to `Path` on Windows only, so
            // this arm of the assert is meaningful there; on Unix they are
            // ordinary (if oddly named) relative paths and stay contained.
            r"C:\Windows\System32\renzora.dll",
            r"\\server\share\renzora",
        ] {
            let zip = zip_of(&[(name, "payload")]);
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
            let entry = archive.by_index(0).unwrap();
            if let Some(rel) = entry.enclosed_name() {
                assert!(
                    rel.is_relative(),
                    "`{name}` was accepted as `{}`, which would escape the destination",
                    rel.display()
                );
            }
        }
    }

    /// `..` that climbs past the root is refused; `..` that stays inside is not.
    ///
    /// The old string test could not tell these apart and rejected both, which
    /// also meant a file merely *named* `notes..txt` was silently dropped from
    /// an otherwise valid plugin.
    #[test]
    fn parent_components_are_counted_not_pattern_matched() {
        let escapes = zip_of(&[("a/../../outside", "")]);
        let mut a = zip::ZipArchive::new(std::io::Cursor::new(escapes)).unwrap();
        assert!(a.by_index(0).unwrap().enclosed_name().is_none());

        // Returned as written, not normalised: the check counts depth and hands
        // the original path back, so `a/b/../c` stays `a/b/../c` and is resolved
        // under the destination by the filesystem. Contained either way, since
        // depth never reaches below zero.
        let contained = zip_of(&[("a/b/../c", ""), ("notes..txt", "")]);
        let mut c = zip::ZipArchive::new(std::io::Cursor::new(contained)).unwrap();
        let inner = c.by_index(0).unwrap().enclosed_name().unwrap();
        assert!(inner.is_relative(), "{} should stay under the destination", inner.display());
        assert_eq!(c.by_index(1).unwrap().enclosed_name().unwrap(), Path::new("notes..txt"));
    }

    #[test]
    fn a_manifest_nested_deeper_than_one_level_is_not_the_plugins() {
        let zip = zip_of(&[("a/b/Cargo.toml", MANIFEST)]);
        assert!(plugin_crate_and_prefix(&zip).is_err());
    }

    #[test]
    fn rejects_an_archive_with_no_manifest() {
        let zip = zip_of(&[("src/lib.rs", ""), ("readme.md", "hi")]);
        assert!(plugin_crate_and_prefix(&zip).is_err());
    }

    #[test]
    fn rejects_a_crate_name_that_would_escape_the_plugins_directory() {
        for bad in ["../../evil", "a/b", "with space"] {
            let manifest = format!("[package]\nname = \"{bad}\"\n");
            let zip = zip_of(&[("Cargo.toml", manifest.as_str())]);
            assert!(plugin_crate_and_prefix(&zip).is_err(), "accepted {bad:?}");
        }
    }

    #[test]
    fn rejects_bytes_that_are_not_a_zip() {
        assert!(plugin_crate_and_prefix(b"definitely not a zip").is_err());
    }

    /// The whole path, on real bytes: a zipped project folder goes in, a project
    /// in the chosen folder comes out, named after it.
    ///
    /// Worth doing end to end rather than on the pieces, because the two things
    /// most likely to break are the seam between them: whether the archive's
    /// wrapper directory is stripped, and whether the rewrite reaches the file
    /// that actually landed.
    #[test]
    fn a_zipped_project_installs_into_the_chosen_folder() {
        let zip = zip_of(&[
            ("town-square/project.toml", "name = \"Town Square\"\nversion = \"0.1.0\"\n"),
            ("town-square/scenes/main.bsn", "// renzora interim bsn v1\n"),
        ]);
        let root = std::env::temp_dir().join(format!("renzora-starter-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let dest = root.join("my-level");

        let out = install_starter_project(&dest, &zip).expect("installs");
        assert_eq!(out, dest);
        // The wrapper directory is stripped: `project.toml` is at the top.
        assert!(dest.join("project.toml").is_file(), "no project.toml at the root");
        assert!(dest.join("scenes/main.bsn").is_file(), "the scene did not come with it");
        let toml = std::fs::read_to_string(dest.join("project.toml")).unwrap();
        assert!(toml.contains("name = \"my-level\""), "not renamed: {toml}");
        assert!(toml.contains("version = \"0.1.0\""), "lost a key: {toml}");
        // Nothing staged is left behind.
        assert!(!root.join(".project-incoming-my-level").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Landing on an existing project is refused rather than merged. Merging two
    /// projects into one folder produces a third that is neither.
    #[test]
    fn it_refuses_a_folder_that_is_already_a_project() {
        let zip = zip_of(&[("p/project.toml", "name = \"T\"\n")]);
        let root = std::env::temp_dir().join(format!("renzora-starter-clash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dest = root.join("taken");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("project.toml"), "name = \"Mine\"\n").unwrap();

        assert!(install_starter_project(&dest, &zip).is_err());
        // The existing project is untouched.
        let kept = std::fs::read_to_string(dest.join("project.toml")).unwrap();
        assert!(kept.contains("Mine"), "clobbered an existing project");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A download that is not a project is rejected at install time, where there
    /// is someone to read the message.
    #[test]
    fn it_rejects_an_archive_that_is_not_a_project() {
        let zip = zip_of(&[("stuff/readme.txt", "hello")]);
        let root = std::env::temp_dir().join(format!("renzora-starter-junk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let err = install_starter_project(&root.join("x"), &zip).unwrap_err();
        assert!(err.contains("project.toml"), "unhelpful message: {err}");

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A project created from a template takes the folder's name. Without this
    /// every copy of a listing is called whatever the listing was, so two
    /// downloads leave two projects with the same name.
    #[test]
    fn a_template_project_takes_the_folder_name() {
        let src = "name = \"Town Square\"\nversion = \"0.1.0\"\n\n[window]\nwidth = 1280\n";
        let out = rewrite_project_name(src, "my-level");
        assert!(out.starts_with("name = \"my-level\"\n"), "{out}");
        assert!(out.contains("version = \"0.1.0\""));
        assert!(out.contains("[window]"));
        assert_eq!(out.matches("name =").count(), 1);
    }

    /// A `name` inside a section belongs to that section. Rewriting it would
    /// rename an audio bus and leave the project called after the template.
    #[test]
    fn a_name_inside_a_section_is_not_the_projects() {
        let src = "version = \"0.1.0\"\n\n[[audio.buses]]\nname = \"Master\"\n";
        let out = rewrite_project_name(src, "my-level");
        assert!(out.contains("name = \"Master\""), "{out}");
        let project = out.find("name = \"my-level\"").expect("a project name");
        let section = out.find("[[audio.buses]]").expect("the section");
        assert!(project < section, "the project name must stay top-level: {out}");
    }

    /// A template whose `project.toml` never names one still produces a named
    /// project rather than an unnamed one.
    #[test]
    fn a_template_with_no_name_gets_one() {
        let out = rewrite_project_name("version = \"0.1.0\"\n", "my-level");
        assert!(out.contains("name = \"my-level\""), "{out}");
    }

    /// Quotes in a folder name must not end the TOML string early.
    #[test]
    fn a_quoted_folder_name_stays_one_string() {
        let out = rewrite_project_name("name = \"x\"\n", "My \"Great\" Level");
        assert!(out.contains(r#"name = "My \"Great\" Level""#), "{out}");
    }

    #[test]
    fn plugin_categories_match_the_servers() {
        assert!(is_plugin_category("plugins"));
        assert!(is_plugin_category("plugin"));
        assert!(!is_plugin_category("scripts"));
        // The directory mapping has to agree, or the restart prompt and the
        // install path would disagree about what a plugin is.
        assert_eq!(install_dir_for_category("plugins"), "plugins");
    }
}
