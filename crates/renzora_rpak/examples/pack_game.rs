//! Pack a project into a game's `.rpak` the way the editor's export does,
//! without the editor: every file the main scene reaches, editor-only
//! components stripped from scenes, compressed at the export's default level.
//!
//! ```text
//! cargo run --profile dist -p renzora_rpak --example pack_game -- <project> <out.rpak> [level]
//! ```
//!
//! For benchmarking a shipped game against the editor on the same project. It
//! leaves out what the export adds around the archive (plugins, scripts, the
//! files list from the Files tab, mesh optimisation of `.glb` files), so put
//! those beside the binary by hand if the project needs them.

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(project), Some(out)) = (args.next(), args.next()) else {
        eprintln!("usage: pack_game <project> <out.rpak> [compression level, default 3]");
        std::process::exit(2);
    };
    let level: i32 = args.next().and_then(|l| l.parse().ok()).unwrap_or(3);

    let mut packer = match renzora_rpak::pack_project(&PathBuf::from(&project), None) {
        Ok(packer) => packer,
        Err(e) => {
            eprintln!("cannot pack {project}: {e}");
            std::process::exit(1);
        }
    };
    let files = packer.len();
    packer.strip_for_runtime();
    if let Err(e) = packer.write_to_file(&PathBuf::from(&out), level) {
        eprintln!("cannot write {out}: {e}");
        std::process::exit(1);
    }
    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    println!("packed {files} files into {out} ({:.1} MB)", size as f64 / 1_048_576.0);
}
