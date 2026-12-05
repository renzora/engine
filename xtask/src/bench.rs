//! `cargo renzora bench`: profile the staged engine on a project, with nobody
//! at the keyboard, and compare against an earlier run.
//!
//! ```text
//! cargo renzora bench --project <dir> [--seconds 10] [--settle 5]
//!                     [--save <name>] [--compare <name>]
//!                     [--sample] [--no-plugins] [--build]
//! ```
//!
//! 1. Copies the project into `target/bench/work/`, so nothing the run does
//!    (the editor saves the open scene on Play, writes its layout, refreshes
//!    thumbnails) reaches the real one.
//! 2. Starts the staged `renzora` with `--bench`: an off-screen window, no
//!    vsync, no frame cap. It records once the project has opened and settled,
//!    screenshots either end, and exits. See `renzora_diagnostics_api::bench`.
//! 3. Runs the staged companion over the capture (`--analyze`), which gives the
//!    same answers the profiler's MCP tools give about a live recording.
//! 4. `--save` keeps the run under a name; `--compare` sets it beside a kept one.
//!
//! The sampling profiler is off unless `--sample` is given, so timings are
//! comparable from run to run; with it, the capture also says which
//! functions took the time, at about 5% of the frame rate.
//!
//! Uses whatever is staged in `dist/`, and builds first only with `--build`:
//! comparing two builds is the point, and a bench that quietly rebuilt would
//! make it easy to compare a build against itself.
//!
//! Everything lands in `target/bench/`: `last/` for the newest run and
//! `saved/<name>/` for kept ones, each holding `capture.rcap` (opens in the
//! companion window), `analysis.json`, `summary.txt`, `start.png`, `end.png`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use crate::{flag_value, Platform};

pub(crate) fn run(repo: &Path, plat: &Platform, argv: &[String]) -> ExitCode {
    match bench(repo, plat, argv) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("[bench] {e}");
            ExitCode::FAILURE
        }
    }
}

fn bench(repo: &Path, plat: &Platform, argv: &[String]) -> Result<(), String> {
    let has = |flag: &str| argv.iter().any(|a| a == flag);
    let project = flag_value(argv, "--project").ok_or(
        "usage: cargo renzora bench --project <dir> [--scenario FILE] [--seconds N] [--settle N] [--save NAME] [--compare NAME] [--sample] [--no-plugins] [--build]",
    )?;
    let project = PathBuf::from(project);
    if !project.join("project.toml").is_file() {
        return Err(format!("{} is not a project (no project.toml)", project.display()));
    }
    let seconds: f32 = flag_value(argv, "--seconds").and_then(|v| v.parse().ok()).unwrap_or(10.0);
    let settle: f32 = flag_value(argv, "--settle").and_then(|v| v.parse().ok()).unwrap_or(5.0);
    // Absolute, because the engine runs from the dist folder.
    let scenario = match flag_value(argv, "--scenario") {
        Some(path) => Some(
            std::fs::canonicalize(&path).map_err(|e| format!("cannot find the scenario {path}: {e}"))?,
        ),
        None => None,
    };
    // Checked before the run, so a typo does not cost one.
    let compare = flag_value(argv, "--compare");
    let root = repo.join("target").join("bench");
    if let Some(name) = &compare {
        let saved = root.join("saved").join(name);
        if !saved.is_dir() {
            return Err(format!("no saved run called '{name}' ({} is missing)", saved.display()));
        }
    }

    let dist = if has("--build") {
        crate::build_and_stage(repo, plat, &[]).map_err(|_| "the build failed".to_string())?
    } else {
        repo.join("dist").join(plat.dir)
    };
    let exe = dist.join(format!("renzora{}", plat.exe_suffix));
    let companion = dist.join(format!("renzora-companion{}", plat.exe_suffix));
    for needed in [&exe, &companion] {
        if !needed.is_file() {
            return Err(format!("{} is not staged; run `cargo renzora dist` (or pass --build)", needed.display()));
        }
    }

    // A fresh copy every run: a run's own writes must not carry into the next.
    let name = project.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "project".into());
    let work = root.join("work").join(&name);
    let out = root.join("last");
    for dir in [&work, &out] {
        if dir.exists() {
            std::fs::remove_dir_all(dir).map_err(|e| format!("cannot clear {}: {e}", dir.display()))?;
        }
    }
    println!("[bench] copying {} to {}", project.display(), work.display());
    copy_dir(&project, &work).map_err(|e| format!("cannot copy the project: {e}"))?;
    std::fs::create_dir_all(&out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;

    println!("[bench] {} s settle, {} s recording", settle, seconds);
    let mut cmd = Command::new(&exe);
    // Timings are taken without the sampling profiler unless `--sample` asks
    // for it: it costs about 5% of the frame rate, which would skew every
    // comparison against a run made without it. An explicit
    // RENZORA_SAMPLE_HZ wins either way.
    if std::env::var_os("RENZORA_SAMPLE_HZ").is_none() && !has("--sample") {
        cmd.env("RENZORA_SAMPLE_HZ", "0");
    }
    cmd.current_dir(&dist)
        // Staging copies the binaries but not their PDBs, which stay in the
        // cargo target folder; the companion names sampled stacks from them
        // when it reads the capture.
        .env("RENZORA_SYMBOL_PATH", repo.join("target").join("dist"))
        .arg("--project")
        .arg(&work)
        .arg("--bench")
        .arg(&out)
        .args(["--bench-seconds", &seconds.to_string(), "--bench-settle", &settle.to_string()]);
    if has("--no-plugins") {
        cmd.arg("--no-plugins");
    }
    if let Some(scenario) = &scenario {
        cmd.arg("--bench-scenario").arg(scenario);
    }
    let mut child = cmd.spawn().map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
    // The engine gives up on its own if the project never opens (180 s); this
    // covers a hang anywhere else, with the run's own time on top. A scenario
    // has many steps, so it gets an hour.
    let limit = Duration::from_secs_f32(if scenario.is_some() { 3600.0 } else { 240.0 + settle + seconds });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > limit => {
                let _ = child.kill();
                return Err(format!("the engine did not finish within {} s and was stopped", limit.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(250)),
            Err(e) => return Err(format!("lost the engine process: {e}")),
        }
    };
    if let Ok(why) = std::fs::read_to_string(out.join("error.txt")) {
        return Err(format!("the run failed: {}", why.trim()));
    }
    // A plain run writes into `out`; a scenario writes a folder per step.
    let steps: Vec<PathBuf> = if scenario.is_some() {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&out)
            .map_err(|e| format!("cannot read {}: {e}", out.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.join("capture.rcap").is_file())
            .collect();
        dirs.sort();
        dirs
    } else {
        vec![out.clone()]
    };
    if !status.success() || steps.is_empty() {
        return Err(format!("the engine exited with {status} and wrote no capture"));
    }

    let mut headlines = Vec::new();
    for dir in &steps {
        let label = if scenario.is_some() {
            dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        } else {
            "run".to_string()
        };
        let analysis = dir.join("analysis.json");
        let summary = dir.join("summary.txt");
        let ok = Command::new(&companion)
            .arg("--analyze")
            .arg(dir.join("capture.rcap"))
            .arg("--out")
            .arg(&analysis)
            .arg("--text")
            .arg(&summary)
            .status()
            .map_err(|e| format!("cannot start {}: {e}", companion.display()))?;
        if !ok.success() || !analysis.is_file() {
            eprintln!("[bench] {label}: the companion could not read the capture");
            continue;
        }
        let text = std::fs::read_to_string(&summary).unwrap_or_default();
        if scenario.is_none() {
            println!("\n{text}");
        }
        headlines.push(format!("  {label:<32} {}", text.lines().next().unwrap_or("")));

        if let Some(name) = &compare {
            // The same step of the saved run: the same folder name under it.
            let saved = root.join("saved").join(name);
            let before = if scenario.is_some() { saved.join(&label) } else { saved }.join("analysis.json");
            if !before.is_file() {
                eprintln!("[bench] {label}: '{name}' has no such step to compare with");
                continue;
            }
            let report = dir.join(format!("compare-{name}.txt"));
            let ok = Command::new(&companion)
                .arg("--compare")
                .arg(&before)
                .arg(&analysis)
                .arg("--out")
                .arg(&report)
                .status()
                .map_err(|e| format!("cannot start {}: {e}", companion.display()))?;
            match std::fs::read_to_string(&report) {
                Ok(text) if ok.success() => println!("{label} compared with '{name}':{text}"),
                _ => eprintln!("[bench] {label}: the comparison with '{name}' failed"),
            }
        }
    }
    if scenario.is_some() {
        println!("\nsteps:\n{}", headlines.join("\n"));
    }

    if let Some(name) = flag_value(argv, "--save") {
        let keep = root.join("saved").join(&name);
        if keep.exists() {
            std::fs::remove_dir_all(&keep).map_err(|e| format!("cannot replace {}: {e}", keep.display()))?;
        }
        copy_dir(&out, &keep).map_err(|e| format!("cannot save the run: {e}"))?;
        println!("[bench] saved as '{name}' in {}", keep.display());
    }
    println!("[bench] run written to {}", out.display());
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}
