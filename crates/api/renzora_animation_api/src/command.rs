//! Requests to the skeletal animator: play, stop, pause, crossfade, set a
//! state-machine parameter.
//!
//! The vocabulary lives here and the system that carries the requests out
//! lives in `renzora_animation` (`process_animation_commands`), so anything
//! can ask an animator to do something without linking the animation crate.
//! A native plugin is the case that needs it: the ragdoll plugin pauses a
//! skeleton's animator while the physics owns its bones, and a plugin can only
//! reach the contract.

use bevy::prelude::*;

/// Animation command to be processed this frame.
#[derive(Debug)]
pub enum AnimationCommand {
    Play {
        entity: Entity,
        name: String,
        looping: bool,
        speed: f32,
    },
    Stop {
        entity: Entity,
    },
    Pause {
        entity: Entity,
    },
    Resume {
        entity: Entity,
    },
    SetSpeed {
        entity: Entity,
        speed: f32,
    },
    /// Seek playback to an absolute time (seconds).
    Seek {
        entity: Entity,
        time: f32,
    },
    /// Crossfade to a new clip with explicit duration.
    Crossfade {
        entity: Entity,
        name: String,
        duration: f32,
        looping: bool,
    },
    /// Set a float parameter on the state machine.
    SetParam {
        entity: Entity,
        name: String,
        value: f32,
    },
    /// Set a bool parameter on the state machine.
    SetBoolParam {
        entity: Entity,
        name: String,
        value: bool,
    },
    /// Fire a trigger parameter on the state machine.
    Trigger {
        entity: Entity,
        name: String,
    },
    /// Set a layer's weight.
    SetLayerWeight {
        entity: Entity,
        layer_name: String,
        weight: f32,
    },
    /// Play a clip on a layer, crossfading from whatever the layer played.
    PlayOnLayer {
        entity: Entity,
        layer_name: String,
        name: String,
    },
    /// Fade a layer's clip out, leaving the layers below it.
    StopLayer {
        entity: Entity,
        layer_name: String,
    },
}

/// Resource that collects animation commands each frame.
#[derive(Resource, Default)]
pub struct AnimationCommandQueue {
    pub commands: Vec<AnimationCommand>,
}

impl AnimationCommandQueue {
    pub fn push(&mut self, command: AnimationCommand) {
        self.commands.push(command);
    }
}
