//! Aligns the game library for phones with 16 KB memory pages.
//!
//! Google Play refuses an app targeting Android 15 or later whose native
//! libraries are laid out for 4 KB pages, and a phone running with 16 KB pages
//! cannot load one at all. NDK r27 still defaults to 4 KB, so ask explicitly.
//! Done here rather than in `RUSTFLAGS`, which would rebuild every dependency
//! and which each build script and container would have to remember to set.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
    }
}
