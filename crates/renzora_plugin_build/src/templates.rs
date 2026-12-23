//! What File > New Plugin starts from.
//!
//! The templates are real plugins, in `templates/`, that compile as they are: CI
//! builds each one, so a change to the engine cannot quietly leave New Plugin
//! writing code that does not build. Making a plugin from one is copying it with
//! its three names swapped (see [`Template::files`]).
//!
//! Here rather than beside the dialog so its tests need no engine to run.

use std::io;
use std::path::{Path, PathBuf};

use crate::project;

pub struct Template {
    /// What the dialog calls it.
    pub label: &'static str,
    files: &'static [(&'static str, &'static str)],
}

/// Every template has the same manifest, which a test holds them to.
const MANIFEST: (&str, &str) = ("Cargo.toml", include_str!("../templates/empty/Cargo.toml"));

pub const TEMPLATES: &[Template] = &[
    Template {
        label: "Empty: a plugin that does nothing yet",
        files: &[MANIFEST, ("src/lib.rs", include_str!("../templates/empty/src/lib.rs"))],
    },
    Template {
        label: "Component and system: something to add to entities, and the code that runs it",
        files: &[
            MANIFEST,
            ("src/lib.rs", include_str!("../templates/component/src/lib.rs")),
            ("src/editor.rs", include_str!("../templates/component/src/editor.rs")),
        ],
    },
    Template {
        label: "Editor panel: a tool in the editor, left out of the game",
        files: &[MANIFEST, ("src/lib.rs", include_str!("../templates/editor_panel/src/lib.rs"))],
    },
    Template {
        label: "Rendering: a full-screen effect with its own shader",
        files: &[
            MANIFEST,
            ("src/lib.rs", include_str!("../templates/rendering/src/lib.rs")),
            ("src/editor.rs", include_str!("../templates/rendering/src/editor.rs")),
            ("src/effect.wesl", include_str!("../templates/rendering/src/effect.wesl")),
        ],
    },
    Template {
        label: "Script functions: new functions for scripts to call",
        files: &[MANIFEST, ("src/lib.rs", include_str!("../templates/script_functions/src/lib.rs"))],
    },
];

impl Template {
    /// The template's files with its names replaced by the new plugin's.
    fn files(&self, name: &str) -> Vec<(&'static str, String)> {
        let words: Vec<String> = name
            .split(['-', '_'])
            .filter(|w| !w.is_empty())
            .map(|w| w[..1].to_ascii_uppercase() + &w[1..])
            .collect();
        // `WindPlugin`, and `MyPlugin` rather than `MyPluginPlugin`.
        let mut type_name = words.concat();
        if !type_name.ends_with("Plugin") {
            type_name.push_str("Plugin");
        }
        let snake = name.replace('-', "_");
        self.files
            .iter()
            .map(|(path, text)| {
                let text = text
                    // Before the others, which are part of this line.
                    .replace("name = \"my_plugin\"", &format!("name = \"{name}\""))
                    .replace("My Plugin", &words.join(" "))
                    .replace("MyPlugin", &type_name)
                    .replace("my_plugin", &snake)
                    // A checkout on Windows may have given the templates CRLF.
                    .replace("\r\n", "\n");
                (*path, text)
            })
            .collect()
    }
}

/// Why a new plugin in `plugins` cannot have this name, if it cannot.
pub fn refuse(plugins: &Path, name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("Give it a name")
    } else if !project::valid_name(name) {
        Some("Start with a letter and use only letters, digits, - and _. Names Rust or Windows reserve are taken")
    } else if plugins.join(name).exists() {
        Some("This project already has a plugin called that")
    } else {
        None
    }
}

/// Write a new plugin into `plugins` and trust it, since the user has just made
/// it themselves. Returns its folder.
pub fn create(plugins: &Path, name: &str, template: &Template) -> io::Result<PathBuf> {
    if let Some(why) = refuse(plugins, name) {
        return Err(io::Error::other(why));
    }
    let dir = plugins.join(name);
    std::fs::create_dir_all(plugins)?;
    // Not `create_dir_all`, so this folder is known to be new, and removing it
    // when something below fails can only remove what was written here.
    std::fs::create_dir(&dir)?;
    let write = || -> io::Result<()> {
        std::fs::create_dir(dir.join("src"))?;
        for (path, text) in template.files(name) {
            std::fs::write(dir.join(path), text)?;
        }
        // Trust is kept for project plugins only.
        if project::project_of(&dir).is_some() {
            project::trust(&dir)?;
        }
        Ok(())
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(template: &Template, name: &str, path: &str) -> String {
        template.files(name).into_iter().find(|(p, _)| *p == path).unwrap().1
    }

    #[test]
    fn a_template_takes_the_new_name_everywhere() {
        for template in TEMPLATES {
            for (path, text) in template.files("deep-sea") {
                for old in ["my_plugin", "MyPlugin", "My Plugin"] {
                    assert!(!text.contains(old), "{old} is left in {path} of {}", template.label);
                }
            }
            assert!(text(template, "deep-sea", "src/lib.rs").contains("renzora::plugin!(DeepSeaPlugin, "));
            assert!(text(template, "deep-sea", "Cargo.toml").contains("name = \"deep-sea\""));
        }
        assert!(text(&TEMPLATES[0], "my_plugin", "src/lib.rs").contains("struct MyPlugin;"));
        assert!(text(&TEMPLATES[2], "deep-sea", "src/lib.rs").contains("\"deep_sea_panel\""));
    }

    /// The five are separate files so that CI can build each folder as it is.
    #[test]
    fn every_template_folder_is_offered_and_has_the_same_manifest() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
        let folders: Vec<PathBuf> = std::fs::read_dir(root).unwrap().map(|e| e.unwrap().path()).collect();
        assert_eq!(folders.len(), TEMPLATES.len());
        for folder in folders {
            assert!(crate::is_native_source(&folder), "{}", folder.display());
            assert_eq!(std::fs::read_to_string(folder.join("Cargo.toml")).unwrap(), MANIFEST.1, "{}", folder.display());
        }
    }

    #[test]
    fn it_never_writes_over_a_plugin_or_outside_the_folder() {
        let plugins = std::env::temp_dir().join(format!("renzora-new-plugin-{}", std::process::id())).join("plugins");
        let _ = std::fs::remove_dir_all(&plugins);
        let dir = create(&plugins, "wind", &TEMPLATES[1]).unwrap();
        assert!(crate::is_native_source(&dir) && dir.join("src").join("editor.rs").is_file());
        std::fs::write(dir.join("src").join("lib.rs"), "mine").unwrap();
        for name in ["wind", "../wind", "", "bevy"] {
            assert!(create(&plugins, name, &TEMPLATES[0]).is_err(), "{name}");
        }
        assert_eq!(std::fs::read_to_string(dir.join("src").join("lib.rs")).unwrap(), "mine");
        std::fs::remove_dir_all(plugins.parent().unwrap()).unwrap();
    }
}
