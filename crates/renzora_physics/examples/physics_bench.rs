//! The physics benchmark scenes, run in the same app the conformance cases
//! use: `cargo run --profile dist -p renzora_physics --example physics_bench`
//! (add `-- --stress` for the heavy scenes).

#[path = "../tests/conformance/harness.rs"]
mod harness;
use harness::*;

#[path = "../tests/conformance/bench.rs"]
mod bench;

fn main() {
    bench::main("renzora", |_| {});
}
