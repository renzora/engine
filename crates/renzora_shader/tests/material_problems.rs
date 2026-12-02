//! End-to-end: a broken material must be visible, and repairing it must clear.
//! Drives the real `MaterialResolverPlugin` against files on disk, so what is
//! asserted is what the editor's Problems panel shows.

use bevy::prelude::*;
use renzora_diagnostics_api::content_problems::{ContentProblems, ProblemSeverity};
use renzora_shader::material::graph::{MaterialDomain, MaterialGraph, PinValue};
use renzora_shader::material::material_ref::MaterialRef;
use renzora_shader::material::resolver::{MaterialCache, MaterialResolved};

/// Pump until Bevy's shader libraries have finished streaming in.
///
/// The validator composes a material against the libraries Bevy registers as
/// ASSETS, and those arrive over several frames through the shared IO task pool.
/// Until they are all present the composer resolves no imports, so every
/// material — healthy or not — comes back covered in
/// `required import 'bevy_pbr::pbr_fragment' not found`.
///
/// That is not a subtle failure, it is an inverted one: a test asserting "the
/// healthy material must be clean" sees a healthy material reporting errors, and
/// a test asserting "repairing clears the report" sees the report survive the
/// repair. Both read as the Problems panel being broken.
///
/// It only shows up where the pool is contended, which is CI and not a
/// developer's machine — four tests in this file failed that way across three
/// runs, each having independently guessed at a frame count in `pump`.
///
/// So the wait lives in the fixture, once, on the condition that actually has to
/// hold. Waiting on "the library count stopped growing" is NOT enough: a partial
/// set holds still just as convincingly as a complete one, which is how the same
/// bug survived a first fix in `validate.rs`.
fn wait_for_shader_libraries(app: &mut App) {
    // `pbr_fragment` specifically, not just any library: it is the one the
    // generated surface shaders import and the one CI reported missing.
    // `mesh_bindings` too: Bevy loads it apart from the embedded libraries,
    // with settings that depend on the device, so it can arrive frames after
    // them, and `pbr_fragment` imports it through `mesh_functions`.
    const REQUIRED: [&str; 3] = [
        "bevy_pbr::render::pbr_functions",
        "bevy_pbr::render::pbr_fragment",
        "bevy_pbr::render::mesh_bindings",
    ];
    let present = |app: &App| {
        let shaders = app.world().resource::<Assets<Shader>>();
        REQUIRED.iter().all(|want| {
            shaders.iter().any(|(_, s)| {
                matches!(&s.import_path, bevy::shader::ShaderImport::Custom(name) if name == want)
            })
        })
    };
    for _ in 0..500 {
        if present(app) {
            return;
        }
        app.update();
    }
    panic!(
        "Bevy's shader libraries did not finish loading in 500 frames; every \
         material would be reported broken for unresolved imports"
    );
}

/// A graph whose only node is a `custom/code` snippet driving `base_color`.
///
/// `custom/code` is the one node that still lets a user write arbitrary WGSL,
/// which makes it the only way to author a graph that codegen accepts and the
/// shader compiler rejects — exactly the case the panel exists for. Returns
/// the snippet node's id so a test can assert errors land on it.
///
/// Every call gets shader text no other call has, through a numbered comment
/// after the snippet. A shader's id comes from its text, and the resolver keeps
/// each id's source in one table shared by every `App` in the process. When
/// one test repaired its `BROKEN` material, that removed `BROKEN`'s source from
/// the table while other tests running at the same time still needed it, and
/// their broken material then got no verdict at all. The editor has one `App`
/// per process, so this only ever happened here.
fn graph_with_snippet(name: &str, code: &str) -> (MaterialGraph, u64) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tag = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut graph = MaterialGraph::new(name, MaterialDomain::Surface);
    let node = graph.add_node("custom/code", [0.0, 0.0]);
    graph
        .get_node_mut(node)
        .unwrap()
        .input_values
        .insert("code".to_string(), PinValue::String(format!("{code}\n    // test graph {tag}")));
    let output = graph.output_node().unwrap().id;
    graph.connect(node, "result", output, "base_color");
    (graph, node)
}

struct Fixture {
    app: App,
    dir: std::path::PathBuf,
    /// Project-relative, the key the panel reports under.
    rel: String,
}

impl Fixture {
    fn new(test_name: &str) -> Self {
        Self::with_session(test_name, true)
    }

    /// A fixture that is not an editor — what a shipped game looks like.
    fn game(test_name: &str) -> Self {
        Self::with_session(test_name, false)
    }

    fn with_session(test_name: &str, is_editor: bool) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "renzora_material_problems_{}_{}",
            std::process::id(),
            test_name
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("materials")).unwrap();

        let mut app = renzora_test_harness::headless_app_with(|app| {
            // The resolver alone resolves nothing: a graph material needs the
            // asset type and its pipeline registered before it can be built.
            app.add_plugins((
                renzora_shader::ShaderPlugin,
                renzora_shader::material::runtime::GraphMaterialPlugin,
                renzora_shader::material::resolver::MaterialResolverPlugin,
            ));
        });
        app.insert_resource(renzora_project_api::CurrentProject {
            path: dir.clone(),
            config: Default::default(),
        });
        // The Problems-panel validator only runs in an editor session, so a
        // fixture that asserts on its output has to be one. `renzora_runtime`
        // inserts this in a real app; a headless test has no runtime setup.
        app.insert_resource(renzora_project_api::EditorSession(is_editor));

        wait_for_shader_libraries(&mut app);

        Self {
            app,
            dir,
            rel: "materials/t.material".to_string(),
        }
    }

    /// Write the graph, embedding the compiled artifact the way an editor
    /// save does. Returns the snippet node's id.
    fn write(&mut self, code: &str) -> u64 {
        let fs_path = self.dir.join(&self.rel);
        let (mut graph, node) = graph_with_snippet("t", code);
        let (json, _) = renzora_shader::material::precompiled::save_compiled_and_serialize(
            &mut graph, &fs_path,
        )
        .unwrap();
        std::fs::write(&fs_path, json).unwrap();
        node
    }

    /// Write the graph JSON with no embedded artifact, so the resolver runs
    /// its live codegen path — the one that owns codegen warnings.
    fn write_raw(&mut self, graph: &MaterialGraph) {
        let fs_path = self.dir.join(&self.rel);
        let json = serde_json::to_string_pretty(graph).unwrap();
        std::fs::write(&fs_path, json).unwrap();
    }

    fn spawn_user(&mut self) {
        self.app.world_mut().spawn(MaterialRef(self.rel.clone()));
    }

    /// Drop everything cached for the material and let the resolver run again —
    /// the same two steps the editor performs after a save.
    fn recompile(&mut self) {
        let rel = self.rel.clone();
        self.app
            .world_mut()
            .resource_mut::<MaterialCache>()
            .invalidate(&rel);
        let entities: Vec<Entity> = self
            .app
            .world_mut()
            .query_filtered::<Entity, With<MaterialResolved>>()
            .iter(self.app.world())
            .collect();
        for entity in entities {
            self.app
                .world_mut()
                .entity_mut(entity)
                .remove::<MaterialResolved>();
        }
        self.pump();
    }

    /// The validator is built from shader libraries that arrive as assets, so a
    /// single frame is not always enough for the first resolve. Validation then
    /// waits for the library set to settle and runs on a background task, so
    /// after the fixed frames this waits until no material is still owed a
    /// verdict.
    fn pump(&mut self) {
        for _ in 0..8 {
            self.app.update();
        }
        for _ in 0..2000 {
            let pending = self
                .app
                .world()
                .get_resource::<renzora_shader::material::resolver::MaterialValidationPending>()
                .map_or(0, |p| p.0);
            if pending == 0 {
                return;
            }
            self.app.update();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// Pump until `done` holds, giving up after a budget.
    ///
    /// Eight frames is enough for anything that lands in a resource — the
    /// resolver writes `ContentProblems` directly, so it is there the moment the
    /// compile finishes. It is NOT enough for anything that has to travel
    /// through the tracing layer into the Console buffer, which is a frame or
    /// more behind and depends on how quickly the shader libraries streamed in.
    ///
    /// On a developer's machine the difference never shows; on a contended CI
    /// runner it did, as an assertion that the console had heard nothing. Waiting
    /// on the condition rather than on a frame count removes the guess: the fast
    /// case still costs one frame, and the slow case is allowed to be slow.
    fn pump_until(&mut self, mut done: impl FnMut() -> bool) {
        for _ in 0..240 {
            self.app.update();
            if done() {
                return;
            }
        }
    }

    /// How many times the resolver has compiled the material — the number that
    /// tells a settled material apart from one being rebuilt every frame.
    fn compile_count(&self) -> u64 {
        self.app
            .world()
            .resource::<renzora_shader::material::perf::MaterialPerfStats>()
            .per_path
            .get(&self.rel)
            .map(|p| p.compile_count)
            .unwrap_or(0)
    }

    fn problems(&self) -> Vec<renzora_diagnostics_api::content_problems::ContentProblem> {
        self.app
            .world()
            .resource::<ContentProblems>()
            .get(&self.rel)
            .to_vec()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

const GOOD: &str = "result = vec4<f32>(1.0, 0.0, 0.0, 1.0);";
/// `no_such_symbol` parses as WGSL and passes codegen; only the shader compiler
/// knows it is not a thing.
const BROKEN: &str = "result = vec4<f32>(no_such_symbol, 0.0, 0.0, 1.0);";

/// A graph with `params` uniquely-named `param/float` nodes, chained through
/// `math/add` so the fast path cannot claim it and every parameter gets a
/// slot. Past `MAX_PARAMETER_SLOTS` unique names, codegen warns.
fn graph_with_many_params(name: &str, params: usize) -> MaterialGraph {
    let mut graph = MaterialGraph::new(name, MaterialDomain::Surface);
    let output = graph.output_node().unwrap().id;
    // (node, its output pin) — param/float emits "value", math/add "result".
    let mut acc: Option<(u64, &'static str)> = None;
    for i in 0..params {
        let param = graph.add_node("param/float", [i as f32 * 10.0, 0.0]);
        graph
            .get_node_mut(param)
            .unwrap()
            .input_values
            .insert("name".to_string(), PinValue::String(format!("P{i}")));
        acc = Some(match acc {
            None => (param, "value"),
            Some((prev, prev_pin)) => {
                let add = graph.add_node("math/add", [i as f32 * 10.0, 50.0]);
                graph.connect(prev, prev_pin, add, "a");
                graph.connect(param, "value", add, "b");
                (add, "result")
            }
        });
    }
    let (last, pin) = acc.unwrap();
    graph.connect(last, pin, output, "base_color");
    graph
}

#[test]
fn a_healthy_material_reports_nothing() {
    let mut f = Fixture::new("healthy");
    f.write(GOOD);
    f.spawn_user();
    f.pump();

    assert!(
        f.problems().is_empty(),
        "a material that compiles must report nothing, got {:?}",
        f.problems()
    );
}

/// A mesh whose material its own system owns (a particle effect's draw) is
/// never given a resolved material, even with a `MaterialRef` on it. Putting a
/// graph material on a group that held a particle effect gave the particle
/// mesh two materials, and reloading the graph material then crashed the
/// renderer with a draw that paired one material's pipeline with the other's
/// bind group.
#[test]
fn an_owned_mesh_is_not_given_a_second_material() {
    let mut f = Fixture::game("owned");
    f.write(GOOD);
    let rel = f.rel.clone();
    let plain = f.app.world_mut().spawn(MaterialRef(rel.clone())).id();
    let owned = f
        .app
        .world_mut()
        .spawn((MaterialRef(rel), renzora_material_api::MaterialOwned))
        .id();
    f.pump();

    let world = f.app.world();
    assert!(world.get::<MaterialResolved>(plain).is_some(), "the plain mesh must resolve");
    assert!(world.get::<MaterialResolved>(owned).is_none(), "the owned mesh must be left alone");
    assert!(
        world
            .get::<MeshMaterial3d<renzora_shader::material::runtime::GraphMaterial>>(owned)
            .is_none(),
        "the owned mesh must not be given the graph material"
    );
}

/// A Dithered material's shader carries its dither step, and the shader
/// compiler accepts it: the step reads `in.position` and `globals`, which every
/// pipeline the shader is built for has to provide.
#[test]
fn a_dithered_material_compiles() {
    let mut f = Fixture::new("dithered");
    let fs_path = f.dir.join(&f.rel);
    let (mut graph, _) = graph_with_snippet("t", GOOD);
    graph.alpha_mode = renzora_shader::material::graph::AlphaMode::DITHERED_DEFAULT;
    let (json, _) =
        renzora_shader::material::precompiled::save_compiled_and_serialize(&mut graph, &fs_path).unwrap();
    assert!(json.contains("dither_noise"), "the shader has no dither step");
    std::fs::write(&fs_path, json).unwrap();
    f.spawn_user();
    f.pump();

    assert!(
        f.problems().is_empty(),
        "a dithered material must compile, got {:?}",
        f.problems()
    );
}

/// A shipped game must not run the validator, whatever the `editor` feature
/// says. `xtask` builds both executables with one `cargo build --workspace`,
/// so cargo unifies `renzora_shader/editor` on from `renzora_material_editor`
/// and the runtime binary is compiled with it too — the feature cannot be the
/// gate. `EditorSession` is, and this is the test that says so: same broken
/// material as the test below, same asserts, one resource different.
#[test]
fn a_game_session_never_validates() {
    let mut f = Fixture::game("game_session");
    f.write(BROKEN);
    f.spawn_user();
    f.pump();

    assert!(
        f.problems().is_empty(),
        "a game reported material problems it has no panel for: {:?}",
        f.problems()
    );
}

#[test]
fn a_broken_material_is_reported_against_its_own_path() {
    let mut f = Fixture::new("broken");
    let node = f.write(BROKEN);
    f.spawn_user();
    f.pump();

    let problems = f.problems();
    assert_eq!(
        problems.len(),
        1,
        "expected exactly one report, got {problems:?}"
    );
    assert_eq!(problems[0].severity, ProblemSeverity::Error);
    assert!(
        problems[0].message.contains("no_such_symbol"),
        "the report must name what is actually wrong, got {:?}",
        problems[0].message
    );
    // Attribution: the error belongs to the snippet's line and its node —
    // what the graph editor marks.
    assert!(problems[0].line.is_some(), "the report must carry a line");
    assert_eq!(
        problems[0].node_id,
        Some(node),
        "the report must land on the custom/code node"
    );
}

/// The Console panel's buffer must hear a broken material too — the Problems
/// panel alone leaves anyone watching the console blind.
#[test]
fn a_broken_material_reaches_the_console() {
    renzora_log_api::init_global_log_buffer();
    let buffer = renzora_log_api::get_global_log_buffer().unwrap();

    let mut f = Fixture::new("console");
    f.write(BROKEN);
    f.spawn_user();

    // The entry has to cross the tracing layer to reach the buffer, so this is
    // the one assertion here that cannot rely on a fixed frame count. The guard
    // is scoped inside the closure so the lock is released between frames — held
    // across `app.update()` it would deadlock against the layer trying to append.
    let reached_console = || {
        let entries = buffer.0.lock().expect("console buffer");
        entries.iter().any(|e| {
            e.level == renzora_log_api::LogLevel::Error
                && e.category == "Material"
                && e.message.contains("t.material")
                && e.message.contains("no_such_symbol")
        })
    };
    f.pump_until(reached_console);

    assert!(reached_console(), "no Material error in the console buffer");
}

/// The one the user asked for: a repaired material must stop being reported.
#[test]
fn repairing_a_material_clears_its_report() {    let mut f = Fixture::new("repair");
    f.write(BROKEN);
    f.spawn_user();
    f.pump();
    assert!(!f.problems().is_empty(), "the break must register first");

    f.write(GOOD);
    f.recompile();

    assert!(
        f.problems().is_empty(),
        "a repaired material must clear, still reporting {:?}",
        f.problems()
    );
}

/// A material nobody touched must not be recompiled.
///
/// A material that recompiles on a timer rebuilds its pipelines on a timer,
/// which is what a flickering surface looks like. This measures the resolver's
/// half of that: whether the compile itself repeats.
#[test]
fn an_untouched_material_is_compiled_once() {
    let mut f = Fixture::new("stable");
    f.write(GOOD);
    f.spawn_user();
    f.pump();
    assert_eq!(f.compile_count(), 1, "the first resolve must compile once");

    for _ in 0..30 {
        f.app.update();
    }
    assert_eq!(
        f.compile_count(),
        1,
        "nothing changed, so nothing may be compiled again"
    );
}

/// Breaking one material must not silence another, and must not report against
/// the wrong file.
#[test]
fn one_broken_material_does_not_hide_a_healthy_one() {
    let mut f = Fixture::new("two");
    f.write(BROKEN);
    f.spawn_user();

    let other = "materials/other.material".to_string();
    let other_fs = f.dir.join(&other);
    let (mut graph, _) = graph_with_snippet("other", GOOD);
    let (json, _) = renzora_shader::material::precompiled::save_compiled_and_serialize(
        &mut graph, &other_fs,
    )
    .unwrap();
    std::fs::write(&other_fs, json).unwrap();
    f.app.world_mut().spawn(MaterialRef(other.clone()));
    f.pump();

    let all = f.app.world().resource::<ContentProblems>();
    assert_eq!(all.get(&other).len(), 0, "the healthy material must be clean");
    assert_eq!(all.error_count(), 1, "only the broken one may be reported");
}

/// The one warning codegen produces — more unique parameter names than the
/// parameter buffer has slots — must reach the panel as a Warning row, and
/// repairing the graph must clear it.
#[test]
fn a_parameter_overflow_warns_and_a_repair_clears_it() {
    let mut f = Fixture::new("overflow");
    let over = renzora_shader::material::codegen::MAX_PARAMETER_SLOTS + 1;
    f.write_raw(&graph_with_many_params("t", over));
    f.spawn_user();
    f.pump();

    let problems = f.problems();
    assert_eq!(
        problems.len(),
        1,
        "one overflow, one row — got {problems:?}"
    );
    assert_eq!(problems[0].severity, ProblemSeverity::Warning);
    assert!(
        problems[0].message.contains("exceeds"),
        "the row must say what overflowed, got {:?}",
        problems[0].message
    );

    f.write_raw(&graph_with_many_params("t", 2));
    f.recompile();

    assert!(
        f.problems().is_empty(),
        "a repaired graph must clear its warning, still reporting {:?}",
        f.problems()
    );
}
