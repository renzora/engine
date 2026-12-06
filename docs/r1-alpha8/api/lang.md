# Localization API

The translation table every part of the engine reads. Code asks for a string by key (`t("menu.file")`) and gets it in the player's or editor user's language. Plugins add their own keys, in as many languages as they ship. For the language pack format and the editor side, see [Localization](/docs/r1-alpha8/extending/localization).

**Crate:** `renzora_lang_api` · **Plugins and scripts:** `renzora::lang`

The table is process-wide rather than a Bevy resource, so `t` works anywhere: in a system, a widget builder, an error message or a `Display` impl, with no `World` in hand.

## Looking up a string

Every lookup falls back in the same order: the active language, then English, then a last resort (the key itself, or a default you pass). A missing translation therefore shows readable English, never a blank.

| Name | Kind | What it is |
|---|---|---|
| `renzora::lang::t` | fn | `t(key) -> String`: the key in the active language, else English, else the key itself |
| `renzora::lang::t_or` | fn | `t_or(key, default) -> String`: the same, but the last resort is `default` instead of the key. For labels built from code names, where the key would look ugly but a humanized name reads fine |
| `renzora::lang::t_in` | fn | `t_in(code, key) -> String`: the key in a specific language, for previews or a per-player language, with the same English and key fallback |
| `renzora::lang::t_args` | fn | `t_args(key, &[(name, value)]) -> String`: translates, then replaces each `{name}` in the result. A placeholder with no matching argument is left as written |
| `renzora::lang::FALLBACK_CODE` | const `&str` | `"en"`: the fallback language. Every built-in key exists in it |

```rust
use renzora::lang::{t, t_args, t_or};

fn labels(file: &str) -> (String, String, String) {
    let title = t("menu.file");                                   // "File", or its translation
    let saved = t_args("status.saved", &[("file", file)]);       // "Saved {file}" filled in
    let field = t_or("comp.clouds.coverage", "Coverage");         // "Coverage" if no key
    (title, saved, field)
}
```

## Adding your plugin's strings

Register in your plugin's `build`. Order does not matter: contributions accumulate, and `t` reads the active language each time it is called. A later registration of the same language and key wins, so a pack installed afterwards (or a user's own) can override a built-in string.

| Name | Kind | What it is |
|---|---|---|
| `renzora::lang::register_pack_str` | fn | `register_pack_str(toml) -> Result<(), String>`: parses and registers a whole language pack, usually from `include_str!`. A bad pack returns the parse error instead of panicking |
| `renzora::lang::register_translations` | fn | `register_translations(code, pairs)`: adds `(key, value)` pairs to one language without a toml file. Creates the language if it is new |
| `renzora::lang::register_pack` | fn | `register_pack(pack)`: registers an already parsed `LocalePack`. Merges into an existing language; a pack's empty `meta` fields never blank a name an earlier pack set |
| `renzora::lang::parse_pack` | fn | `parse_pack(toml) -> Result<LocalePack, String>`: reads a `[meta]` + `[strings]` pack. Fails if `[meta].code` is missing |
| `renzora::lang::LocalePack` | struct | A parsed pack: `meta: LocaleMeta` and `strings: HashMap<String, String>` (key to translation) |
| `renzora::lang::LocaleMeta` | struct | A pack's `[meta]` table: `name` (the language's own name, such as `"Français"`), `code` (such as `"fr"` or `"pt-BR"`), `author`, `version` |

```rust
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
```

In a real plugin the first call is usually `register_pack_str(include_str!("../languages/de.toml"))`.

## The active language

| Name | Kind | What it is |
|---|---|---|
| `renzora::lang::set_active` | fn | `set_active(code)`: switches the language. An unknown code is kept anyway, so a pack installed later takes effect without a second call; until then lookups fall back to English |
| `renzora::lang::active_code` | fn | The active language code, such as `"en"` |
| `renzora::lang::has_language` | fn | `has_language(code) -> bool`: whether a pack for that code is registered |
| `renzora::lang::available` | fn | `available() -> Vec<LocaleMeta>`: every registered language, sorted by its own name. What a language picker lists |

## Reacting to a change

UI that caches translated text has to rebuild when the language changes. Either compare `revision()` against a value you stored, or read the `LanguageChanged` message.

| Name | Kind | What it is |
|---|---|---|
| `renzora::lang::revision` | fn | `revision() -> u64`: goes up every time strings are registered or the active language changes. Never goes down |
| `renzora::lang::LanguageChanged` | message | Sent by the localization plugin after the language changes or packs are reloaded. Field `code`: the new language. Read it with `MessageReader<LanguageChanged>` |

```rust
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
```

## Used by the engine

| Name | Kind | What it is |
|---|---|---|
| `renzora::lang::ProjectLanguagePacks` | resource | The project's own `languages/*.toml` packs as text, for a game whose files are packed in an archive. Field `sources: Vec<(String, String)>` is (archive key, toml text). The engine fills it while loading the project, before the localization plugin starts |

## For engine crates

Depend on the layer directly, `renzora_lang_api = { path = "../api/renzora_lang_api" }`, and write `renzora_lang_api::t("...")`.
