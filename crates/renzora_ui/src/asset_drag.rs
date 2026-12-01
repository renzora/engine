//! Asset drag-and-drop state, re-exported from the editor contract.
//!
//! The type moved to `renzora_editor_api` so native plugins can accept drops
//! from the Assets panel; this path keeps every engine caller compiling
//! unchanged.

pub use renzora_editor_api::AssetDragPayload;
