//! `cargo renzora api-docs`: regenerate the script function reference.
//!
//! The page is written by the engine itself (`renzora --script-api <file>`,
//! see `renzora_runtime::script_api_doc`), because the list of script
//! functions only exists once every crate's plugin has been built into an app.
//! This runs the staged binary rather than building one: the page describes
//! what you just built, so `cargo renzora dist` comes first.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use crate::Platform;

/// The current docs version, `docs/_versions.json`'s `"default"`.
///
/// Read with a string search because xtask has no dependencies on purpose
/// (see its manifest), and this is the one field needed.
fn docs_version(repo: &Path) -> Result<String, String> {
    let path = repo.join("docs").join("_versions.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let after = text
        .split_once("\"default\"")
        .map(|(_, rest)| rest)
        .ok_or_else(|| format!("{} has no \"default\"", path.display()))?;
    let value = after.split('"').nth(1).filter(|v| !v.is_empty());
    value.map(str::to_string).ok_or_else(|| format!("{}: unreadable \"default\"", path.display()))
}

pub fn run(repo: &Path, plat: &Platform) -> ExitCode {
    let version = match docs_version(repo) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[xtask] error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let staged = repo.join("dist").join(plat.dir);
    let bin = staged.join(format!("renzora{}", plat.exe_suffix));
    if !bin.exists() {
        eprintln!("[xtask] {} is not staged; run `cargo renzora dist` first", bin.display());
        return ExitCode::FAILURE;
    }
    let page: PathBuf = repo.join("docs").join(&version).join("api").join("script-functions.md");
    println!("[xtask] writing {}", page.display());
    // `--no-editor` is belt and braces: the flag is handled before the editor
    // image is looked for, but a page of the engine must never depend on it.
    let output = Command::new(&bin)
        .arg("--no-editor")
        .arg("--script-api")
        .arg(&page)
        .current_dir(&staged)
        .output();
    match output {
        // Captured rather than inherited: on Windows `renzora.exe` is a GUI
        // subsystem program and an inherited console shows nothing.
        Ok(o) if o.status.success() => {
            print!("{}", String::from_utf8_lossy(&o.stdout));
            ExitCode::SUCCESS
        }
        Ok(o) => {
            print!("{}", String::from_utf8_lossy(&o.stdout));
            eprint!("{}", String::from_utf8_lossy(&o.stderr));
            eprintln!("[xtask] {} --script-api exited {}", bin.display(), o.status);
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("[xtask] could not run {}: {e}", bin.display());
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_default_version() {
        let dir = std::env::temp_dir().join(format!("xtask_api_docs_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(
            dir.join("docs").join("_versions.json"),
            "{\n  \"default\": \"r1-alpha8\",\n  \"versions\": []\n}\n",
        )
        .unwrap();
        assert_eq!(docs_version(&dir).as_deref(), Ok("r1-alpha8"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
