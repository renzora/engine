//! The table behind [`ScriptVariables`](crate::component::ScriptVariables),
//! shared between copies until one of them changes.
//!
//! Scripts read each other through clones of whole variable tables: the borrow
//! of the world has to end before the script can go on. In a game with 17
//! scripts reading a handful of 40-entry tables each, those clones were several
//! thousand string allocations a frame and a third of all script time, for
//! tables nobody changed. Here a clone is a reference count, and the first
//! write to a table that is still shared makes the real copy.
//!
//! To reflection and serde it is the same map it always was, so scenes read and
//! write as before.

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy::reflect::{
    map::{map_apply, map_partial_eq, map_try_apply, Map, MapInfo},
    utility::NonGenericTypeInfoCell,
    ApplyError, FromReflect, GetTypeRegistration, PartialReflect, Reflect, ReflectCloneError,
    ReflectFromPtr, ReflectFromReflect, ReflectKind, ReflectMut, ReflectOwned, ReflectRef,
    TypeInfo, TypePath, TypeRegistration, TypeRegistry, Typed,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::component::ScriptValue;

type Inner = BTreeMap<String, ScriptValue>;

/// A map from variable names to values whose clones share one table.
#[derive(Clone, Default, TypePath)]
pub struct SharedMap(Arc<Inner>);

impl SharedMap {
    /// The table, to read.
    pub fn get(&self) -> &Inner {
        &self.0
    }

    /// The table, to change: this copy's own from here on.
    pub fn make_mut(&mut self) -> &mut Inner {
        Arc::make_mut(&mut self.0)
    }
}

impl Serialize for SharedMap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SharedMap {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Inner::deserialize(deserializer).map(|map| Self(Arc::new(map)))
    }
}

impl Map for SharedMap {
    fn get(&self, key: &dyn PartialReflect) -> Option<&dyn PartialReflect> {
        Map::get(&*self.0, key)
    }

    fn get_mut(&mut self, key: &dyn PartialReflect) -> Option<&mut dyn PartialReflect> {
        Map::get_mut(self.make_mut(), key)
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn iter(&self) -> Box<dyn Iterator<Item = (&dyn PartialReflect, &dyn PartialReflect)> + '_> {
        Map::iter(&*self.0)
    }

    fn drain(&mut self) -> Vec<(Box<dyn PartialReflect>, Box<dyn PartialReflect>)> {
        Map::drain(self.make_mut())
    }

    fn retain(&mut self, f: &mut dyn FnMut(&dyn PartialReflect, &mut dyn PartialReflect) -> bool) {
        Map::retain(self.make_mut(), f);
    }

    fn insert_boxed(
        &mut self,
        key: Box<dyn PartialReflect>,
        value: Box<dyn PartialReflect>,
    ) -> Option<Box<dyn PartialReflect>> {
        Map::insert_boxed(self.make_mut(), key, value)
    }

    fn remove(&mut self, key: &dyn PartialReflect) -> Option<Box<dyn PartialReflect>> {
        Map::remove(self.make_mut(), key)
    }
}

impl PartialReflect for SharedMap {
    fn get_represented_type_info(&self) -> Option<&'static TypeInfo> {
        Some(<Self as Typed>::type_info())
    }

    fn into_partial_reflect(self: Box<Self>) -> Box<dyn PartialReflect> {
        self
    }

    fn as_partial_reflect(&self) -> &dyn PartialReflect {
        self
    }

    fn as_partial_reflect_mut(&mut self) -> &mut dyn PartialReflect {
        self
    }

    fn try_into_reflect(self: Box<Self>) -> Result<Box<dyn Reflect>, Box<dyn PartialReflect>> {
        Ok(self)
    }

    fn try_as_reflect(&self) -> Option<&dyn Reflect> {
        Some(self)
    }

    fn try_as_reflect_mut(&mut self) -> Option<&mut dyn Reflect> {
        Some(self)
    }

    fn reflect_kind(&self) -> ReflectKind {
        ReflectKind::Map
    }

    fn reflect_ref(&self) -> ReflectRef<'_> {
        ReflectRef::Map(self)
    }

    fn reflect_mut(&mut self) -> ReflectMut<'_> {
        ReflectMut::Map(self)
    }

    fn reflect_owned(self: Box<Self>) -> ReflectOwned {
        ReflectOwned::Map(self)
    }

    fn reflect_clone(&self) -> Result<Box<dyn Reflect>, ReflectCloneError> {
        Ok(Box::new(self.clone()))
    }

    fn reflect_partial_eq(&self, value: &dyn PartialReflect) -> Option<bool> {
        map_partial_eq(self, value)
    }

    fn apply(&mut self, value: &dyn PartialReflect) {
        map_apply(self, value);
    }

    fn try_apply(&mut self, value: &dyn PartialReflect) -> Result<(), ApplyError> {
        map_try_apply(self, value)
    }
}

impl Reflect for SharedMap {
    fn into_any(self: Box<Self>) -> Box<dyn std::any::Any> {
        self
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn into_reflect(self: Box<Self>) -> Box<dyn Reflect> {
        self
    }

    fn as_reflect(&self) -> &dyn Reflect {
        self
    }

    fn as_reflect_mut(&mut self) -> &mut dyn Reflect {
        self
    }

    fn set(&mut self, value: Box<dyn Reflect>) -> Result<(), Box<dyn Reflect>> {
        *self = <dyn Reflect>::take(value)?;
        Ok(())
    }
}

impl Typed for SharedMap {
    fn type_info() -> &'static TypeInfo {
        static CELL: NonGenericTypeInfoCell = NonGenericTypeInfoCell::new();
        CELL.get_or_set(|| TypeInfo::Map(MapInfo::new::<Self, String, ScriptValue>()))
    }
}

impl GetTypeRegistration for SharedMap {
    fn get_type_registration() -> TypeRegistration {
        let mut registration = TypeRegistration::of::<Self>();
        registration.register_type_data::<ReflectFromPtr, Self>();
        registration.register_type_data::<ReflectFromReflect, Self>();
        registration
    }

    fn register_type_dependencies(registry: &mut TypeRegistry) {
        registry.register::<String>();
        registry.register::<ScriptValue>();
    }
}

impl FromReflect for SharedMap {
    fn from_reflect(reflect: &dyn PartialReflect) -> Option<Self> {
        Inner::from_reflect(reflect).map(|map| Self(Arc::new(map)))
    }
}

#[cfg(test)]
mod tests {
    use bevy::reflect::serde::{ReflectDeserializer, ReflectSerializer};
    use serde::de::DeserializeSeed;

    use super::*;
    use crate::component::{ScriptComponent, ScriptVariables};

    /// What the field was before, to compare the saved text with.
    #[derive(Reflect)]
    struct Plain {
        values: Inner,
    }

    fn filled() -> ScriptVariables {
        let mut vars = ScriptVariables::default();
        vars.set("speed", ScriptValue::Float(2.5));
        vars.set("mode", ScriptValue::String("play".into()));
        vars.set("at", ScriptValue::Vec3(bevy::math::Vec3::new(1.0, 2.0, 3.0)));
        vars
    }

    #[test]
    fn a_clone_shares_until_either_changes() {
        let mut a = filled();
        let b = a.clone();
        a.set("speed", ScriptValue::Float(9.0));
        a.set("new", ScriptValue::Bool(true));
        assert_eq!(b.get_float("speed"), Some(2.5), "the copy changed with the original");
        assert!(b.get("new").is_none());
        assert_eq!(a.get_float("speed"), Some(9.0));
        assert_eq!(a.get_string("mode"), Some("play"));
    }

    /// Scenes are saved through reflection: the text must be what the plain
    /// map gave, and reading it back must give the same variables.
    #[test]
    fn a_scene_saves_and_loads_as_before() {
        let mut registry = TypeRegistry::default();
        registry.register::<ScriptComponent>();
        registry.register::<Plain>();
        let vars = filled();
        let plain = Plain { values: vars.iter_all().map(|(k, v)| (k.clone(), v.clone())).collect() };
        let text = |value: &dyn PartialReflect| ron::to_string(&ReflectSerializer::new(value, &registry)).unwrap();
        let body = |t: String| t[t.find("values").unwrap()..].to_string();
        assert_eq!(body(text(&vars)), body(text(&plain)));

        let component = ScriptComponent::from_file("scripts/a.rs".into());
        let mut component = component;
        component.scripts[0].variables = vars;
        let saved = text(&component);
        let mut reader = ron::Deserializer::from_str(&saved).unwrap();
        let read = ReflectDeserializer::new(&registry).deserialize(&mut reader).unwrap();
        let read = ScriptComponent::from_reflect(&*read).unwrap();
        let vars = &read.scripts[0].variables;
        assert_eq!(vars.get_float("speed"), Some(2.5));
        assert_eq!(vars.get_string("mode"), Some("play"));
        assert_eq!(vars.get_vec3("at"), Some(bevy::math::Vec3::new(1.0, 2.0, 3.0)));
        assert_eq!(text(&read), saved);
    }

    /// The live link compares and sends variables through serde.
    #[test]
    fn serde_writes_the_plain_map() {
        let vars = filled();
        let plain: Inner = vars.iter_all().map(|(k, v)| (k.clone(), v.clone())).collect();
        assert_eq!(ron::to_string(&vars).unwrap(), format!("(values:{})", ron::to_string(&plain).unwrap()));
        let back: ScriptVariables = ron::from_str(&ron::to_string(&vars).unwrap()).unwrap();
        assert_eq!(back.get_float("speed"), Some(2.5));
    }

    /// The inspector changes one value in place.
    #[test]
    fn a_change_through_reflection_leaves_the_copy_alone() {
        let mut a = filled();
        let b = a.clone();
        a.apply(&ScriptVariables::from_reflect(&{
            let mut v = ScriptVariables::default();
            v.set("speed", ScriptValue::Float(7.0));
            v
        }).unwrap());
        assert_eq!(a.get_float("speed"), Some(7.0));
        assert_eq!(b.get_float("speed"), Some(2.5));
    }
}
