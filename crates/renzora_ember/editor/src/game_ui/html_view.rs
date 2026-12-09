//! The HTML view of a canvas's scene UI, and exporting it as a template.
//!
//! Scene UI is entities, and the scene is the record. HTML is still the
//! quickest way to read a whole layout or change many attributes at once, so a
//! canvas can be opened as HTML in the code editor: the view is generated from
//! the scene (`scene_node::export_html`), and saving it puts what it says back
//! into the scene (`scene_node::replace_markup`), as one undo step.
//!
//! **The view is a generated file, not a document.** It lives under the
//! project's `.cache/ui_views/`, is written fresh each time it is opened, and
//! formatting and comments typed into it are not kept: the next opening writes
//! the scene's own formatting. That was the trade accepted for making the
//! scene the source of truth; two records that both had to survive edits to
//! the other was what made templates fragile.
//!
//! **Polled, not watched.** The project watcher skips dot-folders, by design,
//! and the view's whole lifecycle is "until the editor closes", so a cheap
//! read every half second of the few open views is simpler than a watch root.
//!
//! Export is the same text written to `ui/<canvas>.html`, for a template to
//! reuse or share.

use std::path::{Path, PathBuf};

use bevy::prelude::*;

use renzora_ember::markup::scene_node::{export_html, replace_markup};
use renzora_project_api::SplashState;

/// One open view: the canvas it shows, its file, and what was last read from
/// or written to that file (so a save is told apart from no change).
struct View {
    canvas: Entity,
    path: PathBuf,
    last: String,
}

#[derive(Resource, Default)]
struct HtmlViews(Vec<View>);

pub(crate) fn register(app: &mut App) {
    app.init_resource::<HtmlViews>().add_systems(
        Update,
        read_saved_views
            .run_if(in_state(SplashState::Editor))
            .run_if(|v: Res<HtmlViews>| !v.0.is_empty()),
    );
}

fn slug(world: &World, canvas: Entity) -> String {
    let name = world.get::<Name>(canvas).map(|n| n.as_str().to_string()).unwrap_or_default();
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect::<String>()
        .trim_matches('_')
        .to_string();
    if s.is_empty() { "canvas".into() } else { s }
}

fn project_root(world: &World) -> Option<PathBuf> {
    world.get_resource::<renzora_project_api::CurrentProject>().map(|p| p.path.clone())
}

/// Write the canvas's view and open it in the code editor.
pub(crate) fn open_view(world: &mut World, canvas: Entity) {
    let Some(root) = project_root(world) else { return };
    let html = export_html(world, canvas);
    // The entity's index keeps two canvases of the same name apart.
    let path = root
        .join(".cache")
        .join("ui_views")
        .join(format!("{}_{}.html", slug(world, canvas), canvas.index()));
    if let Err(e) = write(&path, &html) {
        warn!("ui html view: could not write {}: {e}", path.display());
        return;
    }
    let mut views = world.resource_mut::<HtmlViews>();
    views.0.retain(|v| v.canvas != canvas && v.path != path);
    views.0.push(View { canvas, path: path.clone(), last: html });
    world.insert_resource(renzora_project_api::OpenCodeEditorFile { path });
    if let Some(mut focus) = world.get_resource_mut::<renzora_ember::dock::FocusPanelRequest>() {
        focus.0 = Some("code_editor".into());
    }
}

/// Write the canvas's UI to `ui/<canvas>.html` (a free name), as a template.
pub(crate) fn export(world: &mut World, canvas: Entity) {
    let Some(root) = project_root(world) else { return };
    let html = export_html(world, canvas);
    let dir = root.join("ui");
    let stem = slug(world, canvas);
    let stem = std::iter::once(stem.clone())
        .chain((1..10_000).map(|n| format!("{stem}_{n}")))
        .find(|s| !dir.join(format!("{s}.html")).exists())
        .unwrap_or(stem);
    let path = dir.join(format!("{stem}.html"));
    match write(&path, &html) {
        Ok(()) => info!("ui export: wrote ui/{stem}.html"),
        Err(e) => warn!("ui export: could not write {}: {e}", path.display()),
    }
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// Put a saved view back into the scene.
fn read_saved_views(world: &mut World, mut since: Local<f32>) {
    *since += world.resource::<Time>().delta_secs();
    if *since < 0.5 {
        return;
    }
    *since = 0.0;
    let mut saved: Vec<(Entity, String)> = Vec::new();
    {
        let mut views = world.resource_mut::<HtmlViews>();
        // A view whose file has gone is closed.
        views.0.retain(|v| v.path.exists());
        for v in views.0.iter_mut() {
            let Ok(text) = std::fs::read_to_string(&v.path) else { continue };
            if text != v.last {
                v.last = text.clone();
                saved.push((v.canvas, text));
            }
        }
    }
    for (canvas, html) in saved {
        if world.get_entity(canvas).is_err() {
            continue;
        }
        apply(world, canvas, html);
    }
}

/// Replace the canvas's UI with `html`, recording one undo step that swaps
/// the two texts back and forth.
fn apply(world: &mut World, canvas: Entity, html: String) {
    let before = export_html(world, canvas);
    if let Err(err) = replace_markup(world, canvas, &html) {
        // Nothing changed; the file keeps the mistake for the next save to fix.
        warn!("ui html view: not applied, the markup does not parse: {err}");
        return;
    }
    let ctx = renzora_undo::active_context(world);
    renzora_undo::record(
        world,
        ctx.clone(),
        Box::new(renzora_undo::SnapshotCmd {
            label: "Edit UI as HTML".into(),
            before: (canvas, before),
            after: (canvas, html),
            restore: |w, (canvas, html)| {
                if let Err(err) = replace_markup(w, *canvas, html) {
                    warn!("ui html view: undo could not rebuild the UI: {err}");
                }
            },
            merge_key: None,
        }),
    );
    renzora_undo::seal(world, &ctx);
}
