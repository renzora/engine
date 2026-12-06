//! Every path and example on docs/r1-alpha8/api/lang.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;
use renzora::bevy;

use renzora::lang::{
    active_code, available, has_language, parse_pack, register_pack, register_pack_str,
    register_translations, revision, set_active, t, t_args, t_in, t_or, LanguageChanged,
    LocaleMeta, LocalePack, ProjectLanguagePacks, FALLBACK_CODE,
};

fn labels(file: &str) -> (String, String, String) {
    let title = t("menu.file");                                   // "File", or its translation
    let saved = t_args("status.saved", &[("file", file)]);       // "Saved {file}" filled in
    let field = t_or("comp.clouds.coverage", "Coverage");         // "Coverage" if no key
    (title, saved, field)
}

mod plugin_example {
    use super::renzora;
    use renzora::bevy::prelude::*;

    pub struct MyPlugin;

    impl Plugin for MyPlugin {
        fn build(&self, _app: &mut App) {
            // A pack shipped with the plugin, in the same format as the engine's.
            let pack = "[meta]\ncode = \"de\"\nname = \"Deutsch\"\n\n[strings]\n\"myplugin.title\" = \"Mein Plugin\"\n";
            if let Err(e) = renzora::lang::register_pack_str(pack) {
                warn!("my plugin's German pack did not load: {e}");
            }

            // A handful of keys, no file.
            renzora::lang::register_translations("en", [
                ("myplugin.title", "My Plugin"),
                ("myplugin.run", "Run"),
            ]);
        }
    }
}

mod relabel_example {
    use super::renzora;
    use renzora::bevy::prelude::*;
    use renzora::lang::LanguageChanged;

    fn relabel(mut changes: MessageReader<LanguageChanged>, mut last: Local<u64>) {
        for change in changes.read() {
            info!("language is now {}", change.code);
        }
        // Or, without the message:
        let now = renzora::lang::revision();
        if now != *last {
            *last = now;
            // rebuild translated labels here
        }
    }
}

fn examples() {
    let _: String = t_in("de", "menu.file");
    let pack: LocalePack = parse_pack("[meta]\ncode = \"x\"").unwrap();
    let meta: LocaleMeta = pack.meta.clone();
    let _ = (meta.name, meta.code, meta.author, meta.version, &pack.strings);
    register_pack(pack);
    set_active(FALLBACK_CODE);
    let _: String = active_code();
    let _: bool = has_language("en");
    let _: Vec<LocaleMeta> = available();
    let _: u64 = revision();
    let packs = ProjectLanguagePacks::default();
    let _: &Vec<(String, String)> = &packs.sources;
}

#[test]
fn every_documented_path_resolves() {}
