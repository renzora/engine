//! `<camera_view camera="lobby_cam">`: a scene camera's picture, live, inside
//! the UI.
//!
//! This is how a lobby shows the player's character standing beside the menu,
//! or a loadout screen turns a weapon on a stand: the model and a camera
//! aimed at it live in the scene like anything else, and the UI shows what
//! that camera sees. The camera renders into an image the size of the box (in
//! physical pixels, so it stays sharp at any window size) instead of the
//! window, and the box draws that image.
//!
//! The background is clear by default, so the model stands over whatever the
//! UI draws behind it; `background="..."`-style fills behind the box show
//! through. Write `transparent="false"` to keep the camera's own clear colour.
//!
//! The camera keeps drawing everything it can see. Put the model somewhere the
//! rest of the level is out of shot (a small stage of its own), or give the
//! camera and the model their own render layer.

use bevy::camera::{ClearColorConfig, RenderTarget};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureFormat, TextureUsages};

/// A box showing the named camera's view.
#[derive(Component, Clone, Debug)]
pub struct CameraView {
    /// The camera entity's `Name`.
    pub camera: String,
    pub transparent: bool,
    /// The render target, once made, and the size it was made at.
    image: Option<(Handle<Image>, UVec2)>,
    /// The camera last pointed at this box.
    bound: Option<Entity>,
}

impl CameraView {
    pub fn new(camera: String, transparent: bool) -> Self {
        Self { camera, transparent, image: None, bound: None }
    }
}

fn target_image(size: UVec2) -> Image {
    let mut image = Image { data: None, ..default() };
    image.texture_descriptor.size = Extent3d {
        width: size.x,
        height: size.y,
        depth_or_array_layers: 1,
    };
    image.texture_descriptor.format = TextureFormat::Bgra8UnormSrgb;
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    image
}

/// Keep each view's image the size of its box, and its camera drawing into it.
pub(crate) fn drive_camera_views(
    mut views: Query<(&mut CameraView, &ComputedNode, &mut ImageNode)>,
    mut cameras: Query<(Entity, &Name, &mut Camera, Option<&RenderTarget>)>,
    mut images: ResMut<Assets<Image>>,
    mut commands: Commands,
    mut warned: Local<bevy::platform::collections::HashSet<String>>,
) {
    for (mut view, computed, mut node_image) in &mut views {
        let size = computed.size().max(Vec2::ONE).round().as_uvec2();

        // An image the size of the box; remade when the box is resized.
        let handle = match &view.image {
            Some((h, made_at)) if *made_at == size => h.clone(),
            Some((h, _)) => {
                if let Some(mut img) = images.get_mut(h) {
                    img.resize(Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 });
                }
                let h = h.clone();
                view.image = Some((h.clone(), size));
                h
            }
            None => {
                let h = images.add(target_image(size));
                view.image = Some((h.clone(), size));
                h
            }
        };
        if node_image.image != handle {
            node_image.image = handle.clone();
        }

        let Some((cam_entity, _, mut camera, target)) =
            cameras.iter_mut().find(|(_, name, _, _)| name.as_str() == view.camera)
        else {
            if warned.insert(view.camera.clone()) {
                warn!("renzora_ui: <camera_view camera=\"{}\"> finds no camera with that name", view.camera);
            }
            continue;
        };
        let aimed_here = matches!(target, Some(RenderTarget::Image(t)) if t.handle == handle);
        if !aimed_here {
            // Marked so the engine's one-active-camera rule leaves it running
            // and never takes it for the game's view.
            commands
                .entity(cam_entity)
                .insert((RenderTarget::Image(handle.clone().into()), renzora_scene_api::UiViewCamera));
        }
        if !camera.is_active {
            camera.is_active = true;
        }
        if view.transparent && !matches!(camera.clear_color, ClearColorConfig::Custom(c) if c == Color::NONE) {
            camera.clear_color = ClearColorConfig::Custom(Color::NONE);
        }
        view.bound = Some(cam_entity);
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        drive_camera_views
            .after(bevy::ui::UiSystems::Layout)
            .run_if(any_with_component::<CameraView>),
    );
}
