//! Plugins that belong to a project: `<project>/plugins/<name>/`.
//!
//! A plugin can be installed in two places. Beside the editor it is a tool of
//! yours, loaded whatever project is open. Inside a project it is part of the
//! game: it is committed with it, and whoever clones the game gets it too. This
//! module is everything that differs for the second kind.
//!
//! # The project holds source, never a build
//!
//! A plugin beside the editor is compiled into its own `build/` folder. Doing
//! that inside a project would put a library for one machine and one engine
//! build into the game's repository, and two editor versions opening the same
//! project would overwrite each other's. So a project plugin compiles into a
//! per-user cache ([`BuildPaths`]), in a folder named after a hash of its source
//! and the engine build. The same source and engine always name the same folder,
//! so "is it built?" is "is the library there?".
//!
//! That naming also solves the Windows problem of rebuilding a plugin the editor
//! has loaded. The new source hashes to a new folder, so the compiler never has
//! to overwrite a file that is mapped into a process.
//!
//! # Opening a project must not run it
//!
//! A native plugin can do anything the user can, and a project is something
//! people download. So a project's plugins are neither compiled (build scripts
//! and macros run code too) nor loaded until the user has said they trust them.
//! The answer is kept per user, outside the project, as a hash of each plugin's
//! source ([`TrustStore`]). A `git pull` that changes a plugin changes its hash,
//! and the question is asked again.
//!
//! What the hash covers is the plugin's own folder. A plugin that reaches out of
//! it (`#[path = "../../x.rs"]`, a `path` dependency) was trusted with that in
//! plain sight, and a later change to the file it reaches is not noticed.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The folder in a project that holds its plugins.
pub const PLUGINS_FOLDER: &str = "plugins";

/// `<project>/plugins`.
pub fn plugins_dir(project: &Path) -> PathBuf {
    project.join(PLUGINS_FOLDER)
}

/// The project this process was started for: the folder `--project` names.
///
/// Plugins load while the `App` is being built, which is before the editor's
/// start screen, so the command line is the only place this can come from. The
/// start screen relaunches the editor with `--project` for exactly that reason.
pub fn session_project() -> Option<PathBuf> {
    project_from_args(std::env::args())
}

/// [`session_project`] over given arguments. `--project` may name the folder or
/// the `project.toml` in it, as it may everywhere else it is read.
fn project_from_args(args: impl Iterator<Item = String>) -> Option<PathBuf> {
    let path = PathBuf::from(args.skip_while(|a| a != "--project").nth(1)?);
    let root = if path.is_file() { path.parent()?.to_path_buf() } else { path };
    root.join("project.toml").is_file().then_some(root)
}

/// The project a plugin folder belongs to, or `None` for one installed beside
/// the editor.
///
/// Answered from the path alone, so nothing has to carry "which kind is this"
/// alongside every plugin path. The install root is excluded by name: a game
/// exported with its `project.toml` beside the binary has the same shape.
pub fn project_of(plugin_dir: &Path) -> Option<PathBuf> {
    let plugins = plugin_dir.parent()?;
    if plugins.file_name()? != PLUGINS_FOLDER {
        return None;
    }
    let project = plugins.parent()?;
    if !project.join("project.toml").is_file() || crate::install::root().as_deref() == Some(project) {
        return None;
    }
    Some(project.to_path_buf())
}

/// The project plugin a file is part of, however deep inside it.
pub fn plugin_containing(file: &Path) -> Option<PathBuf> {
    file.ancestors().skip(1).find(|dir| project_of(dir).is_some()).map(Path::to_path_buf)
}

/// Every plugin in `project`, sorted by name.
///
/// Only folders holding source this crate can compile. A folder with a library
/// and no source is a plugin in a shipped game; in a project it would be a
/// binary nobody can read or rebuild, so it is not one here.
pub fn plugins_in(project: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(plugins_dir(project))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| !n.starts_with('.')))
        .filter(|p| crate::is_native_source(p))
        .collect();
    out.sort();
    out
}

// ── The source hash ──────────────────────────────────────────────────────────

/// Files that are not part of a plugin's source wherever they appear.
fn is_noise(name: &str) -> bool {
    matches!(name, ".git" | ".DS_Store" | "Thumbs.db" | "desktop.ini")
}

/// A hash of everything in a plugin's folder.
///
/// Everything, rather than the `.rs` files: a plugin can `include!` or embed any
/// file it ships, so any of them can change what it does. The one folder left
/// out is `target/`, which a plugin author's own `cargo check` fills with
/// gigabytes.
pub fn digest(plugin_dir: &Path) -> io::Result<String> {
    digest_without(plugin_dir, &[])
}

/// [`digest`], leaving out some files at the top of the folder.
///
/// For the marketplace's `plugin.toml`, which records the hash of the source it
/// was written beside and so cannot be part of it.
pub fn digest_without(plugin_dir: &Path, skip: &[&str]) -> io::Result<String> {
    let mut files = Vec::new();
    collect(plugin_dir, plugin_dir, &mut files)?;
    files.retain(|(rel, _)| !skip.contains(&rel.as_str()));
    files.sort();

    let mut hash = Sha256::new();
    for (rel, path) in files {
        let bytes = std::fs::read(path)?;
        // Lengths first, so no two different trees can produce the same bytes
        // by moving the boundary between a name and its contents.
        hash.update((rel.len() as u64).to_le_bytes());
        hash.update(rel.as_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(&bytes);
    }
    Ok(hex(&hash.finalize()))
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_noise(&name) || (dir == root && name == "target") {
            continue;
        }
        let kind = entry.file_type()?;
        // A linked folder's contents live somewhere this hash would not notice
        // changing, so a plugin with one cannot be vouched for.
        if kind.is_symlink() && path.is_dir() {
            return Err(io::Error::other(format!("{} is a link to another folder", path.display())));
        }
        if path.is_dir() {
            collect(root, &path, out)?;
        } else {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            out.push((rel, path));
        }
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

// ── Putting a plugin into a plugins folder ───────────────────────────────────

/// Whether a plugin can be called this.
///
/// The name becomes a folder and a Rust crate, so it is held to what both allow,
/// which also means it can never climb out of the `plugins/` folder.
pub fn valid_name(name: &str) -> bool {
    // Crates every plugin is compiled against, then names Windows keeps for
    // devices, then words Rust keeps for itself.
    const TAKEN: &[&str] = &[
        "bevy", "renzora", "std", "core", "alloc", "test", "proc_macro", "con", "prn", "aux", "nul", "as", "async",
        "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "gen",
        "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "static",
        "struct", "super", "trait", "true", "try", "type", "unsafe", "use", "where", "while",
    ];
    name.len() <= 64
        && name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !TAKEN.contains(&name.to_ascii_lowercase().replace('-', "_").as_str())
}

/// The name a plugin's own manifest gives it, when it is a usable one.
///
/// What an install is called, rather than the folder it was picked from: that is
/// as likely to be `my-plugin-main (1)`.
pub fn package_name(plugin_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(plugin_dir.join("Cargo.toml")).ok()?;
    let name = text
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "[package]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .find_map(|l| l.strip_prefix("name")?.trim_start().strip_prefix('='))?
        .split('#')
        .next()?
        .trim()
        .trim_matches(['"', '\''])
        .to_string();
    valid_name(&name).then_some(name)
}

/// Copy a plugin's source to `to`, replacing a plugin already there only when
/// `replace` is set.
///
/// Everything in the folder goes, `.git` included, because one use of this is
/// moving a plugin and what is left behind is deleted. The exceptions are what a
/// compiler wrote: `target/`, and an installed plugin's `build/`.
pub fn copy_source(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    let (Some(plugins), Some(name)) = (to.parent(), name_of(to)) else {
        return Err(io::Error::other(format!("{} is not a place for a plugin", to.display())));
    };
    if to.exists() && !replace {
        return Err(io::Error::other(format!("there is already a plugin called {name} there")));
    }
    std::fs::create_dir_all(plugins)?;
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    // Copying a folder into itself would never end, and replacing a plugin with
    // itself would delete it.
    if real(plugins).starts_with(real(from)) || real(to) == real(from) {
        return Err(io::Error::other(format!("{} is already where it would go", from.display())));
    }

    // Built beside `plugins/` and renamed in, so a copy that fails part way
    // leaves nothing that looks like a plugin. The name is one the loader's
    // sweep of retired plugins recognises, in case this process dies here.
    let beside = plugins.parent().unwrap_or(plugins);
    let staging = beside.join(format!("{}{name}-copy-{}", crate::install::RETIRED_PREFIX, std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    let skip_build = project_of(from).is_none();
    let result = copy_tree(from, &staging, &|name| name == "target" || (skip_build && name == "build")).and_then(|()| {
        if to.exists() {
            crate::install::retire_plugin_dir(plugins, &name)?;
        }
        std::fs::rename(&staging, to)
    });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

fn copy_tree(from: &Path, to: &Path, skip: &dyn Fn(&str) -> bool) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        if skip(&entry.file_name().to_string_lossy()) {
            continue;
        }
        if !path.is_dir() {
            let copy = to.join(entry.file_name());
            std::fs::copy(&path, &copy)?;
            // A copy keeps the original's time on Windows, and an installed
            // plugin is rebuilt when a source file is newer than its library.
            let _ = std::fs::File::options()
                .write(true)
                .open(&copy)
                .and_then(|f| f.set_modified(std::time::SystemTime::now()));
        } else if entry.file_type()?.is_symlink() {
            // It may point back at one of its own parents.
            return Err(io::Error::other(format!("{} is a link to another folder", path.display())));
        } else {
            copy_tree(&path, &to.join(entry.file_name()), &|_| false)?;
        }
    }
    Ok(())
}

// ── Trust ────────────────────────────────────────────────────────────────────

/// The user's home directory, as `~/.renzora` is resolved everywhere else.
fn home() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// A project's key in the trust file and the cache: its real path, so opening it
/// through a link or a differently spelled path is still the same project.
fn project_key(project: &Path) -> String {
    std::fs::canonicalize(project)
        .unwrap_or_else(|_| project.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// Which project plugins the user has agreed to run, and at which source.
///
/// One JSON file per user. Never in the project: a project that could say it is
/// trusted would be asking itself.
pub struct TrustStore {
    file: Option<PathBuf>,
    /// Project path, then plugin name, then the source hash that was trusted.
    projects: BTreeMap<String, BTreeMap<String, String>>,
}

impl TrustStore {
    /// The user's own store, `~/.renzora/trusted_plugins.json`.
    pub fn load() -> Self {
        Self::at(home().map(|h| h.join(".renzora").join("trusted_plugins.json")))
    }

    /// A store kept in a given file. An unreadable one trusts nothing, which
    /// costs the user a question rather than the check.
    fn at(file: Option<PathBuf>) -> Self {
        let projects = file
            .as_deref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { file, projects }
    }

    /// Whether this plugin's source is exactly what the user agreed to.
    pub fn is_trusted(&self, plugin_dir: &Path) -> bool {
        let (Some(project), Some(name)) = (project_of(plugin_dir), name_of(plugin_dir)) else {
            return false;
        };
        let Some(trusted) = self.projects.get(&project_key(&project)).and_then(|p| p.get(&name)) else {
            return false;
        };
        digest(plugin_dir).is_ok_and(|now| now == *trusted)
    }

    /// Record that the user trusts these plugins as they are now.
    pub fn trust<'a>(&mut self, plugins: impl IntoIterator<Item = &'a Path>) -> io::Result<()> {
        for dir in plugins {
            let (Some(project), Some(name)) = (project_of(dir), name_of(dir)) else {
                continue;
            };
            let now = digest(dir)?;
            self.projects.entry(project_key(&project)).or_default().insert(name, now);
        }
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        let file = self.file.as_ref().ok_or_else(|| io::Error::other("the home directory is unknown"))?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Written beside and renamed over, so a crash part way through cannot
        // leave half a file that reads as "nothing is trusted".
        let partial = file.with_extension(format!("json.{}", std::process::id()));
        std::fs::write(&partial, serde_json::to_string_pretty(&self.projects)?)?;
        std::fs::rename(&partial, file)
    }
}

fn name_of(plugin_dir: &Path) -> Option<String> {
    plugin_dir.file_name().and_then(|n| n.to_str()).map(str::to_string)
}

/// The plugins in `project` the user has not agreed to run as they are now.
pub fn untrusted_in(project: &Path) -> Vec<PathBuf> {
    let plugins = plugins_in(project);
    if plugins.is_empty() {
        return plugins;
    }
    let store = TrustStore::load();
    plugins.into_iter().filter(|p| !store.is_trusted(p)).collect()
}

/// Record that the user trusts one plugin as it is now.
pub fn trust(plugin_dir: &Path) -> io::Result<()> {
    TrustStore::load().trust([plugin_dir])
}

/// Make a change to a file from inside the editor without losing the trust of
/// the plugin it is in.
///
/// The user editing their own plugin is not a stranger's code arriving, so it
/// must not raise the question. Only a plugin that was trusted before the change
/// is trusted after it: saving one file of an untrusted plugin says nothing
/// about the rest of it.
pub fn editing<T>(file: &Path, change: impl FnOnce() -> T) -> T {
    let trusted = plugin_containing(file).filter(|p| TrustStore::load().is_trusted(p));
    let out = change();
    if let Some(plugin) = trusted {
        // Gone when the change was deleting the plugin itself.
        if plugin.is_dir() {
            let _ = trust(&plugin);
        }
    }
    out
}

/// [`editing`] for a move, a rename or a copy made inside the editor: `change`
/// takes `from` to `to`, and either may be in a plugin or be a whole one.
///
/// A plugin moved or copied whole is trusted at its new place if it was at its
/// old one. The files are the same ones the user agreed to.
pub fn carrying<T>(from: &Path, to: &Path, change: impl FnOnce() -> T) -> T {
    carrying_in(TrustStore::load, from, to, change)
}

fn carrying_in<T>(load: impl Fn() -> TrustStore, from: &Path, to: &Path, change: impl FnOnce() -> T) -> T {
    let store = load();
    let mut keep: Vec<PathBuf> =
        [from, to].into_iter().filter_map(plugin_containing).filter(|p| store.is_trusted(p)).collect();
    if store.is_trusted(from) {
        keep.push(to.to_path_buf());
    }
    let out = change();
    keep.retain(|p| p.is_dir());
    if !keep.is_empty() {
        let _ = load().trust(keep.iter().map(PathBuf::as_path));
    }
    out
}

// ── The build cache ──────────────────────────────────────────────────────────

/// Where one plugin's build output goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildPaths {
    /// Holds the library, its stamp, and the record of a failed build.
    pub out: PathBuf,
    /// Holds the compiled third-party dependencies. For a project plugin this is
    /// shared by all of its builds: every edit makes a new `out`, and compiling
    /// the dependencies again each time would turn a 3 s rebuild into a 44 s one.
    pub deps: PathBuf,
    /// `out` is named after the source, so a library in it is always current and
    /// file times say nothing. They would say something false: a checkout gives
    /// unchanged files new times.
    pub keyed: bool,
}

/// Where the plugin at `plugin_dir` is built for the engine `stamp` names.
pub fn build_paths(plugin_dir: &Path, stamp: Option<&str>) -> BuildPaths {
    let Some(project) = project_of(plugin_dir) else {
        let build = plugin_dir.join("build");
        return BuildPaths { out: build.clone(), deps: build, keyed: false };
    };
    build_paths_in(&cache_root(), &project, plugin_dir, stamp)
}

fn build_paths_in(cache: &Path, project: &Path, plugin_dir: &Path, stamp: Option<&str>) -> BuildPaths {
    let plugin = project_cache(cache, project).join(name_of(plugin_dir).unwrap_or_default());
    // Source that cannot be read has no hash, and then no library may match it.
    let source = digest(plugin_dir).unwrap_or_else(|_| "unreadable".into());
    let key = hex(&Sha256::digest(format!("{source}\n{}", stamp.unwrap_or_default())));
    BuildPaths { out: plugin.join(&key[..32]), deps: plugin, keyed: true }
}

fn project_cache(cache: &Path, project: &Path) -> PathBuf {
    cache.join(&hex(&Sha256::digest(project_key(project)))[..16])
}

/// The per-user folder project plugins are compiled into. A cache in the plain
/// sense: deleting it costs a rebuild and nothing else.
fn cache_root() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home().map(|h| h.join(".cache")))
    };
    // Beside the engine when the user has no home. Never a shared temporary
    // folder: libraries are loaded from here, and anyone could put one there.
    base.map(|b| b.join("renzora"))
        .or_else(crate::install::root)
        .unwrap_or_default()
        .join("plugin-builds")
}

/// Names the project a cache folder is for, so [`sweep`] can tell when it is gone.
const PROJECT_FILE: &str = "project.txt";

/// How many builds of one plugin are kept. More than one because the running
/// editor and the game it started may each hold a different one, and because
/// undoing an edit then costs nothing.
const KEPT_BUILDS: usize = 4;

/// Create a plugin's build folders, and drop builds it no longer needs.
pub fn prepare(plugin_dir: &Path, paths: &BuildPaths) -> io::Result<()> {
    std::fs::create_dir_all(&paths.out)?;
    if let (true, Some(project)) = (paths.keyed, project_of(plugin_dir)) {
        if let Some(dir) = paths.deps.parent() {
            std::fs::write(dir.join(PROJECT_FILE), project_key(&project))?;
        }
        drop_old_builds(&paths.deps, &paths.out);
    }
    Ok(())
}

fn drop_old_builds(plugin_cache: &Path, current: &Path) {
    let mut builds: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(plugin_cache)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        // Only the folders this module named. `deps/` sits beside them.
        .filter(|p| p != current && name_of(p).is_some_and(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit())))
        .filter_map(|p| Some((std::fs::metadata(&p).and_then(|m| m.modified()).ok()?, p)))
        .collect();
    builds.sort_by(|a, b| b.cmp(a));
    for (_, old) in builds.into_iter().skip(KEPT_BUILDS - 1) {
        // The library first. While a process has it loaded Windows refuses, and
        // the folder is then left whole instead of losing its stamp and looking
        // like a build that still has to happen.
        let library = std::fs::read_dir(&old).into_iter().flatten().flatten().map(|e| e.path()).find(|p| {
            p.extension().is_some_and(|e| e == std::env::consts::DLL_EXTENSION)
        });
        if library.is_none_or(|l| std::fs::remove_file(l).is_ok()) {
            let _ = std::fs::remove_dir_all(old);
        }
    }
}

/// Delete the builds of projects that no longer exist. Once per launch, off the
/// main thread.
pub fn sweep() {
    sweep_in(&cache_root());
}

fn sweep_in(cache: &Path) {
    for dir in std::fs::read_dir(cache).into_iter().flatten().flatten().map(|e| e.path()) {
        let Ok(project) = std::fs::read_to_string(dir.join(PROJECT_FILE)) else { continue };
        if !Path::new(&project).join("project.toml").is_file() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project with one plugin in it. Returns `(project, plugin)`.
    fn project(tag: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("renzora-project-plugins-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let plugin = root.join("plugins").join("lumen");
        std::fs::create_dir_all(plugin.join("src")).unwrap();
        std::fs::write(root.join("project.toml"), "name = \"t\"\n").unwrap();
        std::fs::write(plugin.join("src").join("lib.rs"), "// one").unwrap();
        std::fs::write(plugin.join("Cargo.toml"), "[lib]\ncrate-type = [\"dylib\"]\n").unwrap();
        (root, plugin)
    }

    fn store(root: &Path) -> TrustStore {
        TrustStore::at(Some(root.join("trust.json")))
    }

    #[test]
    fn a_plugin_belongs_to_the_project_around_it() {
        let (root, plugin) = project("belongs");
        assert_eq!(project_of(&plugin), Some(root.clone()));
        assert_eq!(plugin_containing(&plugin.join("src").join("lib.rs")), Some(plugin.clone()));
        assert_eq!(plugin_containing(&root.join("scripts").join("a.rs")), None);
        assert_eq!(plugins_in(&root), vec![plugin.clone()]);

        std::fs::remove_file(root.join("project.toml")).unwrap();
        assert_eq!(project_of(&plugin), None, "a plugins folder with no project is an install");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_project_argument_may_name_the_folder_or_its_file() {
        let (root, _) = project("args");
        let args = |p: PathBuf| ["renzora".into(), "--project".into(), p.display().to_string()].into_iter();
        assert_eq!(project_from_args(args(root.clone())), Some(root.clone()));
        assert_eq!(project_from_args(args(root.join("project.toml"))), Some(root.clone()));
        assert_eq!(project_from_args(args(root.join("nowhere"))), None);
        assert_eq!(project_from_args(["renzora".to_string()].into_iter()), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn nothing_is_trusted_until_it_is_and_only_as_it_was() {
        let (root, plugin) = project("trust");
        assert!(!store(&root).is_trusted(&plugin));
        store(&root).trust([plugin.as_path()]).unwrap();
        assert!(store(&root).is_trusted(&plugin), "read back from disk");

        std::fs::write(plugin.join("src").join("lib.rs"), "// two").unwrap();
        assert!(!store(&root).is_trusted(&plugin), "an edit from outside asks again");
        std::fs::write(plugin.join("src").join("lib.rs"), "// one").unwrap();
        assert!(store(&root).is_trusted(&plugin), "and undoing it does not");

        std::fs::write(plugin.join("data.bin"), "x").unwrap();
        assert!(!store(&root).is_trusted(&plugin), "any new file counts, not only Rust");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trust_goes_with_a_plugin_that_is_renamed_and_never_to_one_that_had_none() {
        let (root, plugin) = project("carry");
        let renamed = root.join("plugins").join("renamed");
        let go = |from: &Path, to: &Path| carrying_in(|| store(&root), from, to, || std::fs::rename(from, to).unwrap());

        go(&plugin, &renamed);
        assert!(!store(&root).is_trusted(&renamed), "moving a plugin is not agreeing to it");
        store(&root).trust([renamed.as_path()]).unwrap();
        go(&renamed, &plugin);
        assert!(store(&root).is_trusted(&plugin));

        let lib = plugin.join("src").join("lib.rs");
        go(&lib, &plugin.join("src").join("other.rs"));
        assert!(store(&root).is_trusted(&plugin), "nor does moving a file inside it ask again");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_name_cannot_leave_the_plugins_folder() {
        for good in ["lumen", "my-plugin", "Water2", "a_b"] {
            assert!(valid_name(good), "{good}");
        }
        for bad in ["", "..", "../x", "a/b", "a\\b", "C:", "2d", "a b", "bevy", "nul", "fn", "self", ".hidden"] {
            assert!(!valid_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_name_comes_from_the_package_section() {
        let (root, plugin) = project("name");
        let named = |text: &str| {
            std::fs::write(plugin.join("Cargo.toml"), text).unwrap();
            package_name(&plugin)
        };
        assert_eq!(named("[lib]\nname = \"no\"\n[package]\nname = \"glow\" # it\n"), Some("glow".into()));
        assert_eq!(named("[package]\nversion = \"1\"\n[lib]\nname = \"no\"\n"), None);
        assert_eq!(named("[package]\nname = \"../up\"\n"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn copying_a_plugin_takes_the_source_and_leaves_the_builds() {
        let (root, plugin) = project("copy");
        // From an install, whose `build/` is output.
        let installed = root.join("editor").join("plugins").join("lumen");
        for dir in ["build", "target", "src/build", ".git"] {
            std::fs::create_dir_all(installed.join(dir)).unwrap();
        }
        std::fs::write(installed.join("src").join("lib.rs"), "// new").unwrap();
        std::fs::write(installed.join("src").join("build").join("a.rs"), "").unwrap();

        assert!(copy_source(&installed, &plugin, false).is_err(), "it does not replace unasked");
        assert_eq!(std::fs::read_to_string(plugin.join("src").join("lib.rs")).unwrap(), "// one");
        copy_source(&installed, &plugin, true).unwrap();
        assert_eq!(std::fs::read_to_string(plugin.join("src").join("lib.rs")).unwrap(), "// new");
        assert!(plugin.join("src").join("build").join("a.rs").is_file() && plugin.join(".git").is_dir());
        assert!(!plugin.join("build").exists() && !plugin.join("target").exists());

        assert!(copy_source(&plugin, &plugin, true).is_err(), "onto itself");
        assert!(plugin.join("src").join("lib.rs").is_file());
        assert!(copy_source(&root, &plugin, true).is_err(), "into itself");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_broken_trust_file_trusts_nothing() {
        let (root, plugin) = project("broken");
        std::fs::write(root.join("trust.json"), "{ not json").unwrap();
        assert!(!store(&root).is_trusted(&plugin));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn moving_a_boundary_between_files_changes_the_hash() {
        let (root, plugin) = project("boundary");
        std::fs::write(plugin.join("a"), "bc").unwrap();
        let one = digest(&plugin).unwrap();
        std::fs::remove_file(plugin.join("a")).unwrap();
        std::fs::write(plugin.join("ab"), "c").unwrap();
        assert_ne!(one, digest(&plugin).unwrap());
        assert_eq!(digest_without(&plugin, &["ab"]).unwrap(), {
            std::fs::remove_file(plugin.join("ab")).unwrap();
            digest(&plugin).unwrap()
        });
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_build_folder_follows_the_source_and_the_engine() {
        let (root, plugin) = project("paths");
        let cache = root.join("cache");
        let at = |stamp| build_paths_in(&cache, &root, &plugin, stamp);
        let one = at(Some("engine-a"));
        assert_eq!(one, at(Some("engine-a")));
        assert_ne!(one.out, at(Some("engine-b")).out);
        assert!(!one.out.starts_with(&plugin), "nothing is built inside the project");

        std::fs::write(plugin.join("src").join("lib.rs"), "// two").unwrap();
        let two = at(Some("engine-a"));
        assert_ne!(one.out, two.out);
        assert_eq!(one.deps, two.deps, "dependencies survive an edit");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn old_builds_go_and_the_current_one_and_deps_stay() {
        let (root, _) = project("old");
        let cache = root.join("cache");
        for i in 0..8 {
            std::fs::create_dir_all(cache.join(format!("{i:032x}"))).unwrap();
        }
        std::fs::create_dir_all(cache.join("deps")).unwrap();
        let current = cache.join(format!("{:032x}", 0));
        drop_old_builds(&cache, &current);
        assert!(current.is_dir() && cache.join("deps").is_dir());
        assert_eq!(std::fs::read_dir(&cache).unwrap().count(), KEPT_BUILDS + 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn builds_of_a_deleted_project_are_swept() {
        let (root, _) = project("sweep");
        let cache = root.join("cache");
        for (name, project) in [("kept", root.clone()), ("gone", root.join("deleted"))] {
            std::fs::create_dir_all(cache.join(name)).unwrap();
            std::fs::write(cache.join(name).join(PROJECT_FILE), project.display().to_string()).unwrap();
        }
        sweep_in(&cache);
        assert!(cache.join("kept").is_dir());
        assert!(!cache.join("gone").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
