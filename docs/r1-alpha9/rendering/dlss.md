# DLSS

NVIDIA DLSS appears in the engine in two roles:

- **Ray Reconstruction** denoises (and optionally upscales) [Solari](/docs/r1-alpha9/rendering/solari)'s
  ray-traced lighting. Attached by `renzora_solari` (`src/dlss.rs`).
- **Super Resolution** is an anti-aliasing and upscaling method a camera can
  pick without Solari (the **DLSS** entry of the camera's anti-aliasing method,
  in `renzora_antialiasing`). See [Camera](/docs/r1-alpha9/rendering/camera).

Both come from Bevy's `bevy::anti_alias::dlss` (`Dlss<DlssRayReconstructionFeature>`,
`Dlss<DlssSuperResolutionFeature>`), which wraps `dlss_wgpu` 7 from crates.io. DLSS
is NVIDIA's proprietary SDK, so it is compiled in only where the SDK is
installed, and every path falls back cleanly where it is missing: Solari to its
built-in denoiser, anti-aliasing to a warning on the dropdown entry.

## Three conditions, three places they are decided

| Condition | Decided by | When |
|---|---|---|
| The binary has DLSS code | the `dlss` cargo feature | build time |
| The GPU, driver and renderer support it | Bevy's DLSS plugin (`DlssRayReconstructionSupported`, `DlssSuperResolutionSupported`) | in the plugin's `finish`, while the GPU starts |
| NVIDIA's runtime libraries can be found | `dlss_wgpu`'s loader | while the GPU starts |

`renzora_solari` folds the first two into one contract resource,
`renzora_solari_api::DlssSupport { compiled, ray_reconstruction, super_resolution }`,
inserted in `Startup` (after Bevy's DLSS plugin has finished deciding). The
inspector and the anti-aliasing plugin read only that, because Bevy's own DLSS
types do not exist in a build without the feature. `ray_reconstruction` is also
false on a GPU that cannot ray trace, since there is no Solari image to work on;
Super Resolution can still be reported there.

Because support is decided while the GPU starts, anything that changes it (an
install, a driver update) takes effect on the next launch.

## The `dlss` feature

The feature chain is:

```toml
# Cargo.toml (root)
dlss = ["runtime", "renzora_runtime/dlss"]
# crates/renzora_runtime/Cargo.toml
dlss = ["solari", "renzora_solari/dlss", "bevy/dlss", "renzora_xr?/dlss", "renzora_antialiasing?/dlss"]
# crates/renzora_solari/Cargo.toml
dlss = ["bevy/dlss", "dep:renzora_viewport_api"]
# crates/renzora_antialiasing/Cargo.toml
dlss = ["bevy/dlss"]
```

It is never in a default feature set. `dlss_wgpu`'s build script needs the DLSS
SDK (`DLSS_SDK`), the Vulkan SDK (`VULKAN_SDK`) and clang for bindgen, and
panics without them, so a default `dlss` would break CI and every machine
without the SDK.

### How `cargo renzora` decides

Every `cargo renzora` build calls `xtask/src/dlss.rs::detect()` and adds
`--features dlss` when it returns a path. It returns `None`, printing why, when:

- `RENZORA_DLSS=0` is set;
- the host is not x86_64 Windows or Linux (the only platforms NVIDIA ships DLSS for);
- `DLSS_SDK` is unset, not absolute, or has no `include/`;
- `lib/<Windows_x86_64|Linux_x86_64>` (and `x64/` under it on Windows) is missing;
- the SDK is not release **310.9.16** (`REQUIRED`). On Windows the version is
  read from `nvngx_dlss.dll`'s `VS_FIXEDFILEINFO`; on Linux the versioned
  library file name is the check. A different release compiles bindings that
  do not match its libraries, so it is refused rather than trusted;
- `VULKAN_SDK` is not an existing directory.

The build prints `[xtask] DLSS: on (<path>)` or `[xtask] DLSS: off (<reason>)`.
Clang is not checked by xtask; a missing clang fails in `dlss_wgpu`'s build
script.

```powershell
$env:DLSS_SDK = "C:\sdk\DLSS"   # a clone of github.com/NVIDIA/DLSS at v310.9.16
cargo renzora dist
```

Switching the feature on or off changes Bevy's feature set, so the next build
recompiles Bevy and installed native plugins rebuild against it on their next
load (their stamp moves; see [Native plugins](/docs/r1-alpha9/extending/native-plugins)).

### Staging the libraries

After a successful build, `dlss::stage` copies the two runtime libraries and
the SDK's `LICENSE.txt` (as `DLSS_LICENSE.txt`) into `dist/<platform>/`:

| Platform | Files |
|---|---|
| Windows x64 | `nvngx_dlss.dll`, `nvngx_dlssd.dll`, `DLSS_LICENSE.txt` |
| Linux x64 | `libnvidia-ngx-dlss.so.310.9.16`, `libnvidia-ngx-dlssd.so.310.9.16`, `DLSS_LICENSE.txt` |

The first is Super Resolution, the second Ray Reconstruction. A missing one is a
warning, not an error: the engine falls back at run time. `RENZORA_DLSS_LIBS=0`
compiles DLSS in but skips this step.

### Official builds

`.github/workflows/build-engine.yml` sparse-clones NVIDIA's DLSS repository at
the pinned release on the Windows x64 and Linux x64 lanes, sets `DLSS_SDK`, and
sets `RENZORA_DLSS_LIBS=0`. A DLSS lane fails if the build log does not contain
`[xtask] DLSS: on`, so a missing piece cannot silently publish a download
without DLSS. The downloads therefore carry DLSS code but not NVIDIA's roughly
107 MB of libraries, which only help on an RTX GPU.

## Installing the libraries from the editor

`crates/api/renzora_platform_api/src/dlss_runtime.rs` and
`crates/renzora_solari/editor/src/dlss_install.rs` fill that gap.

`dlss_wgpu` looks for the libraries beside the executable and under
`$DLSS_SDK/lib/<platform>/rel`, nowhere else. Beside the executable is not
always writable (a Linux AppImage is a read-only mount), so the editor installs
into `~/.renzora/dlss/310.9.16/lib/<platform>/rel`, laid out like the SDK, and
`main` calls `dlss_runtime::point_env_at_install()` before any thread starts,
setting `DLSS_SDK` to that root when the install is complete and nothing has set
the variable already. A developer with the real SDK keeps theirs.

The Solari inspector shows an **Install DLSS** button only when
`install_offered` holds: `DlssSupport::compiled`, Ray Reconstruction not
available, an NVIDIA adapter (PCI vendor `0x10DE`), and the libraries not found
beside the executable, in the install, or under `DLSS_SDK`. The download runs on
a thread from `raw.githubusercontent.com/NVIDIA/DLSS/v310.9.16/...`, each library
is written to a `.partial` file, checked against the SHA-256 compiled into
`dlss_runtime::libraries()`, and deleted rather than kept if it does not match.
NVIDIA's licence is saved beside them. Progress shows in a read-only **DLSS**
row; when done, **Restart Editor** relaunches the process.

## Ray Reconstruction on Solari cameras

`SolariGi::denoiser` (`SolariDenoiser`) picks what removes Solari's noise:

| Choice | Label | Meaning |
|---|---|---|
| `Auto` (default) | DLSS (if available) | Ray Reconstruction where it runs, the built-in denoiser elsewhere. |
| `BuiltIn` | Built-in | Never DLSS. |
| `Off` | Off (raw) | No denoiser. |

Read it through `SolariGi::denoiser_choice()`, which maps the two superseded
booleans (`denoise`, `dlss`) of older scenes onto the same choice.

`dlss::imp::sync_dlss_cameras` runs in `Update` after `sync_solari_cameras` and,
per routed camera, attaches `Dlss<DlssRayReconstructionFeature>` only when all
of these hold:

- Solari is enabled on the camera's source and the choice wants DLSS;
- `DlssSupport::ray_reconstruction`;
- the camera has `SolariLighting`;
- its output is at least 128 pixels on the shorter side (`MIN_OUTPUT_SIZE`):
  a just-created Game panel window starts at 1x1, and DLSS sizes its render
  target from the output;
- no Solari diagnostics view and no virtual geometry debug view is showing on
  it. Both paint into the frame DLSS would take as noisy lighting and rebuild;
- the ray-traced scene has at least one instance. With none, Solari's lighting
  pass does not run and does not write the guide images DLSS reads, and DLSS
  would keep rebuilding the previous scene from stale guides.

Bevy's Solari skips the built-in denoiser on a camera carrying that component,
so attaching it is the whole switch. When it goes, the built-in denoiser takes
over on the next frame. Renzora's copy of `bevy_solari` also creates and removes
DLSS's guide textures every frame to follow the component (`sync_dlss_rr_textures`
in `realtime/prepare.rs`); otherwise a same-size switch left them behind and
both denoisers stood aside.

While Ray Reconstruction is attached, TAA and Super Resolution are removed from
the camera: Ray Reconstruction anti-aliases the image itself, and two passes
resolving one jitter fight. `Dlss` requires `TemporalJitter` and `MipBias`, so
`DlssByRenzora` records whether those were already there and removes them with
DLSS only if they were not. Ray Reconstruction put on by hand is left alone
while Solari lights the camera, and removed once it does not.

`SolariGi::dlss_mode` (`DlssMode`: Auto, DLAA, Quality, Balanced, Performance,
Ultra Performance) maps onto `DlssPerfQualityMode`; changing it resets DLSS's
history. It defaults to **Balanced**, not Auto: at an editor viewport's size
Auto picked close to native, so every Solari pass ran at full resolution for no
visible gain. The inspector shows **DLSS Mode** only while Ray Reconstruction is
actually running, and the built-in denoiser's **Resolution** only while it is
not.

## Exporting with DLSS

`renzora_export::build::export_has_dlss` decides whether an export carries DLSS:

- Only a game that uses Solari. Without it there is nothing for Ray
  Reconstruction to do and NVIDIA's files are never shipped.
- The editor build must be DLSS-capable: the libraries beside it (a local
  `cargo renzora` staged them), or `DlssSupport::compiled` and a complete
  install under `~/.renzora/dlss/`.
- A **copy-based** export ships that build's own executable, so that is enough.
- A **lean** export compiles a new executable, which has DLSS only if built with
  the feature. That additionally needs a native build (not a toolchain
  container, which has no SDK), `DLSS_SDK` with an `include/` folder (the
  editor's own install has none), and `VULKAN_SDK`.

The files listed in `dlss_files(platform)` (the table above) are copied beside
the game from `dlss_source_dir`: beside the editor build, else the editor's
install. They cannot go inside the binary; NVIDIA's runtime loads them from
disk. A game whose DLSS files go missing still runs, on the built-in denoiser.
See [Export system](/docs/r1-alpha9/packaging/export-system).
