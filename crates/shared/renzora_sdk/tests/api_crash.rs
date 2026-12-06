//! Every path and example on docs/r1-alpha8/api/crash.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::recoverable::{catch, panic_will_be_caught, record_location, CaughtPanic};
use renzora::core::recoverable as core_recoverable;

fn run_user_callback(callback: impl FnOnce() -> u32) -> u32 {
    match catch(callback) {
        Ok(value) => value,
        Err(panic) => {
            renzora::clog_error!("MyPlugin", "callback failed: {}", panic);
            0
        }
    }
}

fn examples() {
    let caught: CaughtPanic = catch(|| -> () { panic!("x") }).unwrap_err();
    let _: String = caught.message;
    let _: Option<String> = caught.location;
    let _: bool = panic_will_be_caught();
    record_location("a.rs:1:1".to_string());
    let _ = core_recoverable::catch(|| 1);
}

#[test]
fn every_documented_path_resolves() {}
