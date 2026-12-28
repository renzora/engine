//! Building the app that Play installs: the game library, compiled with the
//! project's scripts and plugins in it, inside a small Android app shell.
//!
//! The project's own files are not in it. They are copied to the phone
//! separately, so changing a scene does not mean installing the app again.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::SystemTime;

use sha2::{Digest, Sha256};

use crate::templates::Platform;

/// What a kind of phone needs its library built as.
pub struct Arch {
    pub platform: Platform,
    /// Android's name for it, and the folder the library goes in.
    pub abi: &'static str,
    triple: &'static str,
}

const ARCHES: [Arch; 2] = [
    Arch { platform: Platform::AndroidArm64, abi: "arm64-v8a", triple: "aarch64-linux-android" },
    Arch { platform: Platform::AndroidX86_64, abi: "x86_64", triple: "x86_64-linux-android" },
];

/// The architecture for a device's `ro.product.cpu.abi`.
pub fn arch_for(abi: &str) -> Option<&'static Arch> {
    ARCHES.iter().find(|a| a.abi == abi)
}

/// The oldest Android the shell installs on (`minSdk` in its Gradle file), which
/// is also the API level the library is linked against.
pub const MIN_API: u32 = 30;

/// What goes into the app besides the engine.
pub struct Contents {
    pub engine_dir: PathBuf,
    pub project_dir: PathBuf,
    /// The runtime plugins the project uses, by id.
    pub plugins: Vec<String>,
}

/// Compile the game library for `arch` and return where it is.
pub fn compile(
    contents: &Contents,
    arch: &Arch,
    cancel: &Arc<AtomicBool>,
    status: &mut dyn FnMut(String),
    note: &mut dyn FnMut(String),
) -> Result<PathBuf, String> {
    let ndk = find_ndk()?;
    let engine_dir = &contents.engine_dir;

    let roots = crate::build::plugin_source_roots(Some(&contents.project_dir));
    let wanted: Vec<(String, bool)> = contents.plugins.iter().map(|id| (id.clone(), false)).collect();
    let plan = crate::build::resolve_static_plugins(&roots, &wanted, Some(arch.triple));
    for (ids, why) in [
        (&plan.no_source, "there is no source for it here to compile"),
        (&plan.unsupported, "it cannot be built for Android"),
    ] {
        if !ids.is_empty() {
            note(format!("Left out {}: {why}", ids.join(", ")));
        }
    }
    for plugin in &plan.linked {
        let Some(dir) = roots.iter().map(|r| r.join(&plugin.dir)).find(|d| d.is_dir()) else { continue };
        if let Some(hit) = crate::build::editor_code_outside_editor_module(&dir, engine_dir) {
            return Err(format!(
                "The plugin {} can't be compiled into a game: {hit}. Its editor code has to live \
                 in src/editor.rs or src/editor/.",
                plugin.id
            ));
        }
    }

    status("Preparing the build".into());
    let (ws, features) = crate::build::prepare_android_workspace(
        engine_dir,
        &contents.project_dir,
        &roots,
        &plan.linked,
        &mut |line| bevy::log::info!("[device play] {line}"),
    )?;

    let editor_dir = crate::build::editor_dir().unwrap_or_else(|| engine_dir.clone());
    let toolchain = crate::toolchain::ensure_rust(&editor_dir, status)?;
    crate::toolchain::ensure_target(&toolchain, &ws, arch.triple, status)?;

    let target_dir = engine_dir.join("target").join("android-play").join("build");
    let mut cmd = toolchain.cargo_command();
    cmd.current_dir(&ws)
        .args(["build", "--profile", "dist", "-p", "renzora-android", "--target", arch.triple])
        .args(["--features", &format!("editor_play,{features}")])
        .arg("--target-dir")
        .arg(&target_dir)
        // The engine's crates are in a copy nobody edits by hand; the cache
        // would be gigabytes spent on nothing.
        .env("CARGO_INCREMENTAL", "0");
    ndk.wire(&mut cmd, arch.triple);
    renzora_native_build::hide_console(&mut cmd);

    status("Building the game for Android".into());
    let mut crates = 0usize;
    crate::build::run_piped(cmd, cancel, &mut |line| {
        if let Some(krate) = line.trim_start().strip_prefix("Compiling ") {
            crates += 1;
            let name = krate.split_whitespace().next().unwrap_or(krate);
            status(format!("Building the game for Android: {name} ({crates})"));
        }
    })?;
    let lib = target_dir.join(arch.triple).join("dist").join("libmain.so");
    if !lib.is_file() {
        return Err(format!("The build finished but left no {}", lib.display()));
    }
    Ok(lib)
}

/// The compiler and linker of an installed Android NDK.
struct Ndk {
    bin: PathBuf,
    sysroot: PathBuf,
}

impl Ndk {
    /// Point cargo, the C compiler wrapper and bindgen at this NDK for `triple`.
    fn wire(&self, cmd: &mut Command, triple: &str) {
        let script = if cfg!(windows) { ".cmd" } else { "" };
        let exe = if cfg!(windows) { ".exe" } else { "" };
        let clang = self.bin.join(format!("{triple}{MIN_API}-clang{script}"));
        let under = triple.replace('-', "_");
        cmd.env(format!("CC_{under}"), &clang)
            .env(format!("CXX_{under}"), self.bin.join(format!("{triple}{MIN_API}-clang++{script}")))
            .env(format!("AR_{under}"), self.bin.join(format!("llvm-ar{exe}")))
            .env(format!("CARGO_TARGET_{}_LINKER", under.to_uppercase()), &clang)
            // Forward slashes: bindgen splits this like a shell would, and a
            // shell drops a lone backslash.
            .env(
                format!("BINDGEN_EXTRA_CLANG_ARGS_{under}"),
                format!("\"--sysroot={}\"", self.sysroot.display().to_string().replace('\\', "/")),
            );
    }
}

/// The NDK the environment names, else the newest one in the SDK.
fn find_ndk() -> Result<Ndk, String> {
    let named = ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT"].into_iter().filter_map(std::env::var_os).map(PathBuf::from);
    let mut installed: Vec<(Vec<u32>, PathBuf)> = super::adb::sdk_root()
        .and_then(|sdk| std::fs::read_dir(sdk.join("ndk")).ok())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| (version_key(&e.file_name().to_string_lossy()), e.path()))
        .collect();
    installed.sort();
    named
        .chain(installed.into_iter().rev().map(|(_, dir)| dir))
        .find_map(|ndk| {
            // One folder in here, named after the computer it runs on.
            let host = std::fs::read_dir(ndk.join("toolchains/llvm/prebuilt")).ok()?.flatten().next()?.path();
            let (bin, sysroot) = (host.join("bin"), host.join("sysroot"));
            (bin.is_dir() && sysroot.is_dir()).then_some(Ndk { bin, sysroot })
        })
        .ok_or_else(|| {
            "Building a game for a phone needs the Android NDK. Install \"NDK (Side by side)\" from \
             Android Studio's SDK Manager, under SDK Tools, then try again."
                .to_string()
        })
}

/// `27.2.12479018` as numbers, so 27 sorts after 9.
fn version_key(name: &str) -> Vec<u32> {
    name.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// The app shell: everything in the APK but the game library. Built with Gradle
/// the first time, and again when its sources change.
pub fn shell(
    engine_dir: &Path,
    cancel: &Arc<AtomicBool>,
    status: &mut dyn FnMut(String),
) -> Result<PathBuf, String> {
    let template = engine_dir.join("templates").join("android");
    let apk = template.join("app/build/outputs/apk/play/debug/app-play-debug.apk");
    let sources = [
        "app/src/main/java",
        "app/src/main/AndroidManifest.xml",
        "app/src/play",
        "app/build.gradle.kts",
        "build.gradle.kts",
        "settings.gradle.kts",
        "gradle.properties",
        "gradle/wrapper/gradle-wrapper.properties",
    ];
    let newest = sources.iter().filter_map(|s| newest_change(&template.join(s))).max();
    let built = std::fs::metadata(&apk).and_then(|m| m.modified()).ok();
    if built.is_some() && built >= newest {
        return Ok(apk);
    }
    if !template.join("app").is_dir() {
        return Err(format!("The Android app template is missing from {}", template.display()));
    }

    status("Building the Android app shell (first time only)".into());
    let java = find_java().ok_or(
        "Building the Android app needs a Java development kit, version 17 to 23. Install Android \
         Studio, which includes one, or set JAVA_HOME, then try again.",
    )?;
    let sdk = super::adb::sdk_root().ok_or(
        "Building the Android app needs the Android SDK. Install Android Studio, or set \
         ANDROID_HOME, then try again.",
    )?;
    let mut cmd = if cfg!(windows) {
        Command::new(template.join("gradlew.bat"))
    } else {
        // Through `sh`: a downloaded engine source may have lost the file's
        // executable bit.
        let mut c = Command::new("sh");
        c.arg(template.join("gradlew"));
        c
    };
    // No daemon: it would stay behind for hours to speed up a build that
    // happens once.
    cmd.current_dir(&template)
        .args(["--no-daemon", "--console=plain", ":app:assemblePlayDebug"])
        .env("JAVA_HOME", java)
        .env("ANDROID_HOME", sdk);
    renzora_native_build::hide_console(&mut cmd);
    crate::build::run_piped(cmd, cancel, &mut |line| bevy::log::info!("[gradle] {line}"))?;
    // Gradle leaves an unchanged APK's date alone, which would run it again on
    // every Play after a source was only touched.
    if let Ok(file) = std::fs::File::options().append(true).open(&apk) {
        let _ = file.set_modified(SystemTime::now());
    }
    apk.is_file().then_some(apk).ok_or_else(|| "Gradle finished but left no app".to_string())
}

/// When the file, or anything in the folder, last changed.
fn newest_change(path: &Path) -> Option<SystemTime> {
    if path.is_dir() {
        return std::fs::read_dir(path).ok()?.flatten().filter_map(|e| newest_change(&e.path())).max();
    }
    std::fs::metadata(path).ok()?.modified().ok()
}

/// A JDK this version of Gradle runs on: `JAVA_HOME`'s if it is one, else one
/// in the usual places.
fn find_java() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = std::env::var_os("JAVA_HOME").map(PathBuf::from).into_iter().collect();
    let children = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    if cfg!(windows) {
        let programs = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_default();
        candidates.push(programs.join("Android/Android Studio/jbr"));
        for vendor in ["Microsoft", "Eclipse Adoptium", "Java", "Zulu", "Amazon Corretto"] {
            candidates.extend(children(programs.join(vendor)));
        }
    } else if cfg!(target_os = "macos") {
        candidates.push("/Applications/Android Studio.app/Contents/jbr/Contents/Home".into());
        candidates.extend(children("/Library/Java/JavaVirtualMachines".into()).map(|d| d.join("Contents/Home")));
    } else {
        candidates.extend(["/opt/android-studio/jbr".into(), "/snap/android-studio/current/jbr".into()]);
        candidates.extend(children("/usr/lib/jvm".into()));
    }
    candidates.into_iter().find(|dir| {
        // A `release` file is in every JDK, but a plain runtime has one too.
        dir.join("bin").join(if cfg!(windows) { "javac.exe" } else { "javac" }).is_file()
            && std::fs::read_to_string(dir.join("release"))
                .ok()
                .and_then(|text| java_major(&text))
                .is_some_and(|v| (17..=23).contains(&v))
    })
}

/// The major version in a JDK's `release` file (`JAVA_VERSION="17.0.20"`).
fn java_major(release: &str) -> Option<u32> {
    let version = release.lines().find_map(|l| l.strip_prefix("JAVA_VERSION="))?;
    version.trim_matches(['"', '\r', ' ']).split(['.', '-', '+']).next()?.parse().ok()
}

/// What identifies an app built from this shell and library, so the phone can
/// say it already has it.
pub fn stamp(shell: &Path, lib: &Path) -> Result<String, String> {
    let mut hash = Sha256::new();
    for path in [shell, lib] {
        let mut file = std::fs::File::open(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        std::io::copy(&mut file, &mut hash).map_err(|e| format!("read {}: {e}", path.display()))?;
    }
    Ok(super::hex(&hash.finalize()))
}

/// Put the library in the shell and sign the result, at `dest`.
pub fn package(shell: &Path, lib: &Path, arch: &Arch, dest: &Path) -> Result<(), String> {
    let bytes = std::fs::read(lib).map_err(|e| format!("read {}: {e}", lib.display()))?;
    let name = format!("lib/{}/libmain.so", arch.abi);
    crate::overlay::repack_apk(shell, dest, belongs_in_app, &[(name.as_str(), bytes.as_slice())])
        .and_then(|()| crate::apk_signer::sign_apk(dest))
        .map_err(|e| format!("could not make the app: {e}"))
}

/// Whether an entry of the shell goes in the finished app. Not its libraries,
/// which are another build's (Gradle packs `jniLibs`, where the template scripts
/// leave theirs), nor Gradle's signature, which does not cover what is added.
fn belongs_in_app(entry: &str) -> bool {
    let signature = entry.starts_with("META-INF/")
        && [".MF", ".SF", ".RSA", ".DSA", ".EC"].iter().any(|ext| entry.ends_with(ext));
    !signature && !entry.starts_with("lib/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_sort_as_numbers() {
        assert!(version_key("27.2.12479018") > version_key("9.9.9"));
        assert!(version_key("27.2.1") > version_key("27.0.9"));
    }

    #[test]
    fn reads_the_java_version() {
        assert_eq!(java_major("IMPLEMENTOR=\"Microsoft\"\r\nJAVA_VERSION=\"17.0.20\"\r\n"), Some(17));
        assert_eq!(java_major("JAVA_VERSION=\"21\"\n"), Some(21));
        assert_eq!(java_major("nothing"), None);
    }

    #[test]
    fn the_shell_loses_its_signature_and_libraries_only() {
        assert!(!belongs_in_app("META-INF/CERT.SF"));
        assert!(!belongs_in_app("lib/arm64-v8a/libmain.so"));
        assert!(belongs_in_app("META-INF/services/kotlinx.coroutines.internal.MainDispatcherFactory"));
        assert!(belongs_in_app("classes.dex"));
    }

    #[test]
    fn only_64_bit_phones_have_a_build() {
        assert_eq!(arch_for("arm64-v8a").map(|a| a.triple), Some("aarch64-linux-android"));
        assert!(arch_for("armeabi-v7a").is_none());
    }
}
