//! What opening a project has to settle before the editor enters it, when the
//! project brings its own plugins (`<project>/plugins/`).
//!
//! Two things. Whether to run them at all: a plugin can do whatever the user can,
//! and a project may be something they just downloaded, so they are asked first.
//! And whether this process can: plugins are added while the app is being built
//! and cannot be taken out again, so a project with plugins needs an editor that
//! was started for it. A project without any opens right here, as it always did.

use std::collections::BTreeSet;
use std::path::Path;

use bevy::prelude::*;
use renzora_platform_api::PluginInventory;
use renzora_plugin_build::project;

use crate::AppConfig;

/// Settle a project's plugins, and record it in recents.
///
/// `false` when the user backed out. When a different editor process is needed
/// this does not return: it relaunches, and `apply_project_arg` finishes the job.
///
/// Called only where a person chose the project. `--project` on a command line
/// must not come through here, both because there may be nobody to answer and
/// because the relaunch arrives that way: it would relaunch forever.
pub(crate) fn admit(world: &mut World, root: &Path) -> bool {
    if !ask_for_trust(root) {
        return false;
    }
    if let Some(mut config) = world.get_resource_mut::<AppConfig>() {
        config.add_recent_project(root.to_path_buf());
        let _ = config.save();
    }
    renzora_shell_api::set_restart_project(Some(root));

    let same_project = project::session_project()
        .is_some_and(|current| std::fs::canonicalize(current).ok() == std::fs::canonicalize(root).ok());
    if needs_relaunch(&running(world), same_project, &wanted(root)) {
        info!("[splash] relaunching the editor for {}, which has its own plugins", root.display());
        renzora_shell_api::restart_process();
    }
    true
}

/// The project plugins running in this process.
fn running(world: &World) -> BTreeSet<String> {
    world
        .get_resource::<PluginInventory>()
        .map(|inventory| {
            inventory
                .entries
                .iter()
                .filter(|e| e.project && e.state.is_active())
                .map(|e| e.id.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// The plugins an editor started for `root` would try to load.
fn wanted(root: &Path) -> BTreeSet<String> {
    if std::env::args().any(|a| a == "--no-plugins") {
        return BTreeSet::new();
    }
    let untrusted = project::untrusted_in(root);
    let disabled = renzora_project_api::project_disabled_plugins(root);
    project::plugins_in(root)
        .iter()
        .filter(|dir| !untrusted.contains(dir))
        .filter_map(|dir| Some(dir.file_name()?.to_str()?.to_string()))
        .filter(|id| !disabled.contains(id))
        .collect()
}

/// Whether the plugins in this process are the wrong ones for the project.
///
/// Another project's plugins of the same names are still the wrong ones, which
/// is why the names alone do not answer it.
fn needs_relaunch(running: &BTreeSet<String>, same_project: bool, wanted: &BTreeSet<String>) -> bool {
    running != wanted || (!same_project && !running.is_empty())
}

/// Ask about the plugins the user has not agreed to run. `false` is Cancel.
///
/// The operating system's own message box, whose buttons say Yes, No and Cancel
/// on Windows whatever they are asked to say, so the text spells out what each
/// one does.
fn ask_for_trust(root: &Path) -> bool {
    let untrusted = project::untrusted_in(root);
    if untrusted.is_empty() {
        return true;
    }
    let names: Vec<String> = untrusted
        .iter()
        .filter_map(|dir| Some(dir.file_name()?.to_string_lossy().into_owned()))
        .collect();
    let answer = rfd::MessageDialog::new()
        .set_title(renzora_lang_api::t("splash.trust.title"))
        .set_description(renzora_lang_api::t_args("splash.trust.body", &[("names", &names.join(", "))]))
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNoCancel)
        .show();
    match answer {
        rfd::MessageDialogResult::Yes => {
            if let Err(e) = project::TrustStore::load().trust(untrusted.iter().map(|p| p.as_path())) {
                // Opening goes on without them, exactly as if the answer was no.
                error!("[splash] could not record that this project's plugins are trusted: {e}");
            }
            true
        }
        rfd::MessageDialogResult::No => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_project_without_plugins_opens_in_place() {
        assert!(!needs_relaunch(&set(&[]), false, &set(&[])));
        assert!(!needs_relaunch(&set(&["a"]), true, &set(&["a"])), "already running them");
    }

    #[test]
    fn different_plugins_need_a_new_process() {
        assert!(needs_relaunch(&set(&[]), false, &set(&["a"])));
        assert!(needs_relaunch(&set(&["a"]), false, &set(&[])), "the last project's are still loaded");
        assert!(needs_relaunch(&set(&["a"]), false, &set(&["a"])), "same name, another project's code");
    }
}
