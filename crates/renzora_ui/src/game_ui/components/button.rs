//! The button marker markup puts on `<button>` and every clickable node.

use bevy::prelude::*;

/// Marks a game UI node as a button: something that blocks the pointer, tracks
/// hover and press in [`UiInteraction`](crate::UiInteraction), and that gamepad
/// navigation can focus.
///
/// This is what `bevy_ui`'s own `Button` was. Bevy 0.20 deprecated that one
/// and made its type private, so it can no longer be inserted from outside
/// Bevy; its replacement in `bevy_ui_widgets` adds press and activate
/// behaviour of its own that ember's widgets do not expect. This keeps the
/// 0.19 contract (a node that blocks and reports hover and press) under a name
/// ember owns, on picking rather than the deprecated focus system. Not
/// serialized: markup inserts it when it builds a node.
///
/// The block is an insertion hook, not a requirement: `Node` requires a
/// pass-through `Pickable`, and which of two requirements wins depends on
/// bundle order.
#[derive(Component, Clone, Copy, Debug, Default, Reflect)]
#[reflect(Component, Default)]
#[require(Node, crate::UiInteraction, crate::interaction::PadReachable)]
#[component(on_add = block_picking)]
pub struct UiButton;

fn block_picking(mut world: bevy::ecs::world::DeferredWorld, ctx: bevy::ecs::lifecycle::HookContext) {
    world.commands().entity(ctx.entity).insert(crate::interaction::BLOCK);
}
