//! Audio's part in load groups (`renzora::assets`).
//!
//! Sounds are not Bevy assets: they are decoded into the audio backend the
//! first time they play, which is a synchronous decode on the frame a
//! footstep or a music track starts, and the hitch a loading screen exists to
//! hide. So audio registers an [`AssetKindHandler`] and a load group that
//! names an `.ogg` decodes it into the [`SoundCache`] up front.
//!
//! Unloading only evicts a sound a group was the one to decode, and only once
//! no other group holds it: a sound the game had already played before the
//! group asked for it belongs to the game, and evicting it would make its next
//! play decode again, the exact hitch preloading is for.

use std::collections::HashMap;
use std::sync::Mutex;

use bevy::prelude::*;
use renzora_asset_api::{AssetKindHandler, AssetKindHandlers, HandlerLoad};

use crate::link::AudioLink;
use crate::runtime::SoundCache;

const AUDIO_EXTENSIONS: &[&str] = &["ogg", "wav", "mp3", "flac"];

pub(crate) fn register(app: &mut App) {
    app.world_mut()
        .get_resource_or_insert_with(AssetKindHandlers::default)
        .register(AudioPreload::default());
}

#[derive(Default)]
struct AudioPreload {
    /// Per path: how many groups hold it, and whether a group decoded it.
    held: Mutex<HashMap<String, (u32, bool)>>,
}

impl AssetKindHandler for AudioPreload {
    fn handles(&self, ext: &str) -> bool {
        AUDIO_EXTENSIONS.contains(&ext)
    }

    fn load(&self, world: &mut World, path: &str) -> HandlerLoad {
        let already = world.get_resource::<SoundCache>().is_some_and(|c| c.contains(path));
        let mut decoded_here = false;
        if !already {
            let active = world.get_resource::<AudioLink>().is_some_and(|l| l.is_active());
            if !active {
                // No backend (a headless server, or the audio plugin missing):
                // nothing to decode into, and the sound loads on first play if
                // one appears. Not a failure.
                return HandlerLoad::Loaded;
            }
            let ok = world.resource_scope(|world, mut cache: Mut<SoundCache>| {
                world.resource_scope(|world, mut link: Mut<AudioLink>| {
                    let project = world.get_resource::<renzora_project_api::CurrentProject>();
                    cache.get_or_load(&mut link, project, path).is_some()
                })
            });
            if !ok {
                return HandlerLoad::Failed("the sound could not be read or decoded".into());
            }
            decoded_here = true;
        }
        let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
        let entry = held.entry(path.to_string()).or_insert((0, false));
        entry.0 += 1;
        entry.1 |= decoded_here;
        HandlerLoad::Loaded
    }

    fn unload(&self, world: &mut World, path: &str) {
        let evict = {
            let mut held = self.held.lock().unwrap_or_else(|e| e.into_inner());
            match held.get_mut(path) {
                Some(entry) if entry.0 > 1 => {
                    entry.0 -= 1;
                    false
                }
                Some(_) => held.remove(path).is_some_and(|(_, ours)| ours),
                None => false,
            }
        };
        if evict && world.contains_resource::<SoundCache>() && world.contains_resource::<AudioLink>() {
            world.resource_scope(|world, mut cache: Mut<SoundCache>| {
                cache.unload(&mut world.resource_mut::<AudioLink>(), path);
            });
        }
    }
}
