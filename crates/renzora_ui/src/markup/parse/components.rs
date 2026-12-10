//! The few components the markup data model names: what a template is given
//! (its properties), an element's event listeners, and how a sprite-sheet image
//! animates.
//!
//! They came from the runtime half of the HTML templating crate this parser was
//! taken from. That runtime is gone (ember's loader builds the UI itself), and
//! these are the only parts of it the loader ever used.

use bevy::platform::collections::HashMap;
use bevy::prelude::*;

/// The `{key}` values a template is built with: its `<property>` defaults with
/// the caller's attributes laid over them.
#[derive(Component, Debug, Clone, Default, Reflect, Deref, DerefMut)]
pub struct TemplateProperties(pub HashMap<String, String>);

impl TemplateProperties {
    pub fn with(mut self, key: &str, value: &str) -> Self {
        self.insert(key.to_string(), value.to_string());
        self
    }
    pub fn set(&mut self, key: &str, value: &str) -> &mut Self {
        self.insert(key.to_string(), value.to_string());
        self
    }
}

/// The functions `on_press="..."` names, run when the element is pressed.
#[derive(Component, Debug, Deref, DerefMut, Reflect)]
pub struct OnUiPress(pub Vec<String>);

/// The functions `on_spawn="..."` names, run once the element is built.
#[derive(Component, Debug, DerefMut, Deref, Reflect)]
pub struct OnUiSpawn(pub Vec<String>);

/// The functions `on_enter="..."` names, run when the pointer moves onto it.
#[derive(Component, Debug, DerefMut, Deref, Reflect)]
pub struct OnUiEnter(pub Vec<String>);

/// The functions `on_exit="..."` names, run when the pointer leaves it.
#[derive(Component, Debug, Deref, DerefMut, Reflect)]
pub struct OnUiExit(pub Vec<String>);

/// The functions `on_change="..."` names, run when a widget's value changes.
#[derive(Component, Debug, Deref, DerefMut, Reflect)]
pub struct OnUiChange(pub Vec<String>);

/// How a sprite-sheet image is cut into frames: `atlas="size columns rows"`.
#[derive(Debug, Clone, Reflect)]
pub struct Atlas {
    pub size: UVec2,
    pub columns: u32,
    pub rows: u32,
    pub padding: Option<UVec2>,
    pub offset: Option<UVec2>,
}

impl Default for Atlas {
    fn default() -> Self {
        Atlas { size: UVec2::ZERO, columns: 0, rows: 0, padding: None, offset: None }
    }
}

/// Which way a sprite-sheet animation plays.
#[derive(Debug, Default, Reflect, PartialEq, Clone, Component)]
pub enum AnimationDirection {
    #[default]
    Forward,
    Reverse,
    AlternateForward,
    AlternateReverse,
}
