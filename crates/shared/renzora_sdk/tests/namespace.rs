//! Every path `docs/<version>/api/namespace.md` shows, compiled.
//!
//! The namespace a plugin or Rust script sees as `renzora` is assembled from
//! two dozen layers, some as modules and some flattened onto the root, so a
//! path in the docs is easy to get wrong and nothing else would notice. This
//! file is the page's examples as `use` lines: a renamed or moved item fails
//! here, which says the page needs the same change.
//!
//! Keep it in the page's order. Default features only, the set a plugin gets.

#![allow(unused_imports)]

use renzora_sdk as renzora;

// Scripts.
use renzora::{script, ScriptCtx, ScriptHook};
use renzora::{ActionState, InputMap, InputBinding};
use renzora::script_extension::{Bind, ParamKind, ScriptExtension, ScriptExtensions};

// Scenes and entities.
use renzora::{unique_entity_name, HideInHierarchy, Persistent, EditorHidden};
use renzora::prefab;

// The project and the game's settings.
use renzora::{CurrentProject, ProjectConfig, PlayModeState, GameUiScale};
use renzora::viewport_types::GraphicsQuality;

// Loading, saving, the plugin bus.
use renzora::assets::{AssetLoads, LoadProgress, SceneActivation};
use renzora::save;
use renzora::ScriptValue;
use renzora::bus::{Bus, BusValue};
use renzora::SceneLoadWork;

// Physics.
use renzora::physics::{PhysicsBodyData, CollisionShapeData, PhysicsSettings, PhysicsContacts, BodyVelocity};
use renzora::vehicle;
use renzora::scene_query;
use renzora::slide;

// Animation, particles, audio.
use renzora::{AnimClip, SpriteImages};
use renzora::particles::{ParticleSystem, ParticlePlayback};
use renzora::ui::shape::{Shape2d, Shape2dKind};
use renzora::audio::{SoundId, VoiceId};

// World and rendering.
use renzora::{WorldEnvironment, Sun, WindState};
use renzora::{MaterialRef, PostEffects, SolariLit};
use renzora::shader_source;

// Networking and HTTP.
use renzora::network::{Rpc, RpcTarget, NetOutbox};
use renzora::net::{fetch, Request, Response};

// Text, logging, diagnostics.
use renzora::lang::t;
use renzora::{clog_info, clog_warn};
use renzora::probes;

// Plugins.
use renzora::plugin;
use renzora::{serde, serde_json};
use renzora::bevy;

/// The page's code examples, type-checked. Never run: they would write a save.
#[allow(dead_code)]
fn examples() {
    renzora::save::set("coins", renzora::ScriptValue::Int(10));
}

#[test]
fn every_documented_path_resolves() {}
