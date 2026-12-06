//! Every path and example on docs/r1-alpha8/api/save.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use renzora::save::{
    self, backend_name, clear, default_directory, delete, directory, exists, get, keys, list,
    load, remove, set, set_backend, set_directory, use_memory_slots, write, SaveBackend,
    SaveError, SlotInfo, MAX_SLOT_NAME, SAVE_FORMAT_VERSION,
};
use renzora::ScriptValue;

fn checkpoint(coins: i32) {
    save::set("coins", ScriptValue::Int(coins));
    save::set("level", ScriptValue::String("forest".into()));
    if let Err(e) = save::write("slot1") {
        renzora::clog_error!("Save", "could not save: {e}");
    }
}

fn continue_game() -> i32 {
    if save::load("slot1").is_err() {
        return 0;
    }
    match save::get("coins") {
        Some(ScriptValue::Int(c)) => c,
        _ => 0,
    }
}

fn load_menu() {
    for slot in save::list() {
        renzora::clog_info!("Save", "{} saved at {}", slot.name, slot.saved_at);
    }
}

#[derive(Default)]
struct MemoryBackend(Mutex<BTreeMap<String, String>>);

impl SaveBackend for MemoryBackend {
    fn name(&self) -> &str { "Memory" }
    fn write(&self, slot: &str, text: &str) -> Result<(), SaveError> {
        self.0.lock().map_err(|e| SaveError::Io(e.to_string()))?.insert(slot.into(), text.into());
        Ok(())
    }
    fn read(&self, slot: &str) -> Result<Option<String>, SaveError> {
        Ok(self.0.lock().map_err(|e| SaveError::Io(e.to_string()))?.get(slot).cloned())
    }
    fn delete(&self, slot: &str) -> Result<(), SaveError> {
        self.0.lock().map_err(|e| SaveError::Io(e.to_string()))?.remove(slot);
        Ok(())
    }
    fn slots(&self) -> Result<Vec<String>, SaveError> {
        Ok(self.0.lock().map_err(|e| SaveError::Io(e.to_string()))?.keys().cloned().collect())
    }
}

fn install() {
    save::set_backend(Some(Box::new(MemoryBackend::default())));
}

fn examples() {
    let _: bool = remove("coins");
    clear();
    let _: Vec<String> = keys();
    let _: bool = exists("slot1");
    let _: Result<(), SaveError> = delete("slot1");
    let _: Vec<SlotInfo> = list();
    let _: usize = MAX_SLOT_NAME;
    let _: u32 = SAVE_FORMAT_VERSION;
    let errors = [
        SaveError::InvalidSlot(String::new()),
        SaveError::NoLocation,
        SaveError::NotFound(String::new()),
        SaveError::Io(String::new()),
        SaveError::Corrupt(String::new()),
        SaveError::TooNew { found: 2 },
    ];
    let _: Option<PathBuf> = default_directory("My Game");
    let _: Option<PathBuf> = directory();
    set_directory(None);
    use_memory_slots();
    let _: Option<String> = backend_name();
    set_backend(None);
    let _ = MemoryBackend::default().exists("slot1");
}

#[test]
fn every_documented_path_resolves() {}
