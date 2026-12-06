//! Every path and example on docs/r1-alpha8/api/bus.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::bus::prelude::*;
use renzora::bus::{
    Bus, BusAppExt, BusCommandsExt, BusError, BusField, BusKind, BusValue, BusWorldExt,
    EventDecl, FromBusValue, ListenerId, ServiceDecl, MAX_DEPTH,
};

mod registering {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::bus::prelude::*;

    fn build(app: &mut App) {
        // combat plugin: says what it emits
        app.declare_event(
            EventDecl::new("combat.damaged")
                .describe("An entity took damage")
                .field("entity", BusKind::Entity)
                .field("amount", BusKind::Float),
        );

        // hud plugin, which never links the combat plugin
        app.on_event("combat.damaged", |world, ev| {
            let entity: Entity = ev.field("entity")?;
            let amount: f32 = ev.field("amount")?;
            Ok(())
        });

        // inventory plugin: answers a service
        app.provide(
            ServiceDecl::new("inventory.add_item")
                .arg("id", BusKind::String)
                .optional_arg("count", BusKind::Int)
                .returns(BusKind::Bool),
            |world, args| {
                let id: String = args.field("id")?;
                let count = args.opt_field::<i64>("count")?.unwrap_or(1);
                Ok(true.into())
            },
        );
    }

    fn with_world(world: &mut World, target: Entity) {
        world.emit("combat.damaged", BusValue::map().with("entity", target).with("amount", 25.0));

        match world.call("inventory.add_item", BusValue::map().with("id", "sword")) {
            Ok(answer) => { let added = answer.as_bool().unwrap_or(false); }
            Err(BusError::NotProvided(_)) => { /* the inventory plugin is not installed */ }
            Err(err) => warn!("{err}"),
        }
    }

    fn from_a_system(mut commands: Commands) {
        commands.emit("combat.damaged", BusValue::map().with("amount", 10.0));
        commands.call_then("inventory.add_item", BusValue::map().with("id", "potion"), |world, answer| {
            // runs when commands are applied, with &mut World
        });
    }
}

mod reading {
    use renzora_sdk as renzora;
    use renzora::bus::{BusValue, BusError};

    fn read(ev: &BusValue) -> Result<(), BusError> {
        let amount: f32 = ev.field("amount")?;
        let crit: Option<bool> = ev.opt_field("crit")?;
        let tags = ev.get("tags").and_then(|v| v.as_list()).unwrap_or(&[]);
        Ok(())
    }
}

mod inspecting {
    use renzora_sdk as renzora;
    use renzora::bevy::prelude::*;
    use renzora::bus::Bus;

    fn inventory_installed(bus: Option<Res<Bus>>) -> bool {
        bus.is_some_and(|bus| bus.has_service("inventory.add_item"))
    }
}

fn examples(world: &mut renzora::bevy::prelude::World, id: ListenerId) {
    let failed = BusError::failed("no such item");
    let ok = BusKind::Float.accepts(&BusValue::Int(25));
    let field = BusField { name: "x".into(), kind: BusKind::Any, optional: true };
    let depth: u32 = MAX_DEPTH;
    let removed = world.unsubscribe(id);
    let _: ListenerId = world.subscribe_all(|_, _, _| Ok(()));
}

#[test]
fn every_documented_path_resolves() {}
