use crate::codec::{CodecError, Reader, Writer};
use crate::entity::Entities;
use crate::{Column, Entity, Error};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::any::{Any, type_name};
use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::BTreeMap;
use xxhash_rust::xxh3::xxh3_64;

/// Changes whenever the bytes of a snapshot change meaning.
const FORMAT: u32 = 1;
const MAGIC: [u8; 4] = *b"KPLR";
/// No game gets here. A snapshot beyond it is damaged, and would soon overflow the tick.
const MAX_TICK: u64 = u64::MAX / 2;
/// Names the tick and the entity table in errors and hashes, so no part may have it.
const WORLD: &str = "world";
/// The system in an error from outside a tick.
const NO_SYSTEM: &str = "unknown";

/// State attached to entities. The [codec](crate::codec) lists the serde attributes it may not use.
pub trait Component: Serialize + DeserializeOwned + Send + 'static {
    /// Unique and stable: snapshots and replays refer to the type by this name.
    const NAME: &str;
}

/// State there is one of. The [codec](crate::codec) lists the serde attributes it may not use.
pub trait Resource: Serialize + DeserializeOwned + Send + 'static {
    /// Unique and stable, also among components.
    const NAME: &str;
}

/// State that keeps its own storage, such as a physics world. It is `Send` so that a world can move
/// to another core.
pub trait Part: Any + Send {
    /// Writes everything the future of this part depends on, always in the same order.
    /// [`load`](Self::load) must accept these bytes and read all of them: only a load finds out.
    ///
    /// # Errors
    /// If a value can't be encoded, or a float is not finite.
    fn save(&self, out: &mut Writer) -> Result<(), CodecError>;

    /// Replaces the state of this part, whatever it was.
    ///
    /// # Errors
    /// If the bytes don't fit. The part may then be half loaded.
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError>;

    /// Loads into a new part of the same type and leaves this one alone. `None` if the part can't:
    /// a world then calls [`load`](Self::load), and pays for a save first to be able to go back.
    ///
    /// # Errors
    /// If the bytes don't fit.
    fn load_apart(&self, _input: &mut Reader<'_>) -> Result<Option<Box<dyn Part>>, CodecError> {
        Ok(None)
    }

    /// Whether [`save`](Self::save) should look for a NaN after a system ran. Resets the mark.
    fn take_touched(&mut self) -> bool {
        true
    }

    /// Drops what the part holds for a despawned entity. Nothing that [`entities`](Self::entities)
    /// reports may refer to it afterwards.
    fn despawn(&mut self, _entity: Entity) {}

    /// The entities the part refers to. If one of them isn't alive, the world can't be saved, hashed
    /// or loaded.
    fn entities(&self) -> Vec<Entity> {
        vec![]
    }

    /// Looks for a NaN or an infinity, without the cost of a save if the part knows how.
    ///
    /// # Errors
    /// [`CodecError::NonFinite`] if there is one.
    fn check_finite(&self) -> Result<(), CodecError> {
        self.save(&mut Writer::checking())
    }
}

impl<T: Component> Part for Column<T> {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        Column::save(self, out)
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        *self = Column::load(input)?;
        Ok(())
    }
    fn load_apart(&self, input: &mut Reader<'_>) -> Result<Option<Box<dyn Part>>, CodecError> {
        Ok(Some(Box::new(Column::<T>::load(input)?)))
    }
    fn take_touched(&mut self) -> bool {
        self.touched.take()
    }
    fn despawn(&mut self, entity: Entity) {
        self.remove(entity);
    }
    fn entities(&self) -> Vec<Entity> {
        Column::entities(self).to_vec()
    }
}

struct Single<R> {
    value: R,
    /// As in [`Column`], reading counts.
    touched: Cell<bool>,
}

impl<R: Resource> Part for Single<R> {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&self.value)
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.value = input.value()?;
        Ok(())
    }
    fn load_apart(&self, input: &mut Reader<'_>) -> Result<Option<Box<dyn Part>>, CodecError> {
        Ok(Some(Box::new(Self {
            value: input.value()?,
            touched: Cell::new(false),
        })))
    }
    fn take_touched(&mut self) -> bool {
        self.touched.take()
    }
}

/// The state of a game. Everything a tick depends on is in here, and a snapshot holds all of it.
#[derive(Default)]
pub struct World {
    tick: u64,
    entities: Entities,
    /// By name, so that registration order never shows. The world owns a name that a program
    /// chose at run time, so a process that makes many worlds keeps no name after a world drops.
    parts: BTreeMap<Cow<'static, str>, RefCell<Box<dyn Part>>>,
    /// Whether the last check failed. The marks it took are gone, so the next one looks at every
    /// part. Not state: it only decides where to look for an error.
    suspect: bool,
    /// A part that a refused snapshot left half loaded. Nothing may take it for a good state.
    lost: Option<Cow<'static, str>>,
}

fn cast<P: Part>(part: &dyn Part, name: &str) -> bool {
    let fits = (part as &dyn Any).is::<P>();
    assert!(
        fits,
        "`{name}` is registered with another type than {}",
        type_name::<P>()
    );
    fits
}

impl World {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Finished ticks.
    #[must_use]
    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub(crate) fn advance(&mut self) {
        self.tick += 1;
    }

    /// Makes a component type known. A world and its snapshots must know the same types.
    ///
    /// # Panics
    /// If the name is taken.
    pub fn register<T: Component>(&mut self) {
        self.add_part(T::NAME, Column::<T>::default());
    }

    /// Adds a resource, or replaces its value.
    pub fn set_resource<R: Resource>(&mut self, value: R) {
        if self.parts.contains_key(R::NAME) {
            *self.resource_mut::<R>() = value;
        } else {
            self.add_part(
                R::NAME,
                Single {
                    value,
                    touched: Cell::new(true),
                },
            );
        }
    }

    /// Adds state that keeps its own storage. The name can be a `&'static str` or, for a name only
    /// known at run time such as one from a project file, a `String` that the world then owns.
    ///
    /// # Panics
    /// If the name is taken, or is `world`.
    pub fn add_part<P: Part>(&mut self, name: impl Into<Cow<'static, str>>, part: P) {
        let name = name.into();
        assert!(name != WORLD, "`{WORLD}` names the world's own state");
        // Checked first: `insert` would already have dropped the other part.
        assert!(
            !self.parts.contains_key(&*name),
            "`{name}` was registered twice"
        );
        self.parts.insert(name, RefCell::new(Box::new(part)));
    }

    /// Whether a part of this type has the name. Code that only knows a name, such as a script,
    /// asks this before [`part`](Self::part), which panics.
    #[must_use]
    pub fn has_part<P: Part>(&self, name: &str) -> bool {
        self.parts.get(name).is_some_and(|cell| {
            cell.try_borrow()
                .is_ok_and(|p| (p.as_ref() as &dyn Any).is::<P>())
        })
    }

    fn cell(&self, name: &str) -> &RefCell<Box<dyn Part>> {
        self.parts
            .get(name)
            .unwrap_or_else(|| panic!("`{name}` is not registered"))
    }

    /// # Panics
    /// If the part is unknown, has another type or is being written.
    #[must_use]
    pub fn part<P: Part>(&self, name: &str) -> Ref<'_, P> {
        Ref::map(self.cell(name).borrow(), |p| {
            cast::<P>(p.as_ref(), name);
            (p.as_ref() as &dyn Any)
                .downcast_ref()
                .expect("checked by `cast`")
        })
    }

    /// # Panics
    /// If the part is unknown, has another type or is in use.
    #[must_use]
    pub fn part_mut<P: Part>(&self, name: &str) -> RefMut<'_, P> {
        RefMut::map(self.cell(name).borrow_mut(), |p| {
            cast::<P>(p.as_ref(), name);
            (p.as_mut() as &mut dyn Any)
                .downcast_mut()
                .expect("checked by `cast`")
        })
    }

    /// All components of a type, to read.
    ///
    /// # Panics
    /// If the type isn't registered or is being written.
    #[must_use]
    pub fn read<T: Component>(&self) -> Ref<'_, Column<T>> {
        self.part(T::NAME)
    }

    /// All components of a type, to change. Other types stay available meanwhile.
    ///
    /// # Panics
    /// If the type isn't registered or is in use.
    #[must_use]
    pub fn write<T: Component>(&self) -> RefMut<'_, Column<T>> {
        self.part_mut(T::NAME)
    }

    /// # Panics
    /// If the resource was never set or is being written.
    #[must_use]
    pub fn resource<R: Resource>(&self) -> Ref<'_, R> {
        Ref::map(self.part::<Single<R>>(R::NAME), |s| {
            s.touched.set(true);
            &s.value
        })
    }

    /// # Panics
    /// If the resource was never set or is in use.
    #[must_use]
    pub fn resource_mut<R: Resource>(&self) -> RefMut<'_, R> {
        RefMut::map(self.part_mut::<Single<R>>(R::NAME), |s| {
            s.touched.set(true);
            &mut s.value
        })
    }

    pub fn spawn(&mut self) -> Entity {
        self.entities.spawn()
    }

    /// Removes the entity and its components. `false` if it was gone already.
    pub fn despawn(&mut self, entity: Entity) -> bool {
        let alive = self.entities.despawn(entity);
        if alive {
            for part in self.parts.values_mut() {
                part.get_mut().despawn(entity);
            }
        }
        alive
    }

    #[must_use]
    pub fn contains(&self, entity: Entity) -> bool {
        self.entities.contains(entity)
    }

    #[must_use]
    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    /// Adds or replaces a component and returns the old one.
    ///
    /// # Panics
    /// If the entity is gone or the type isn't registered.
    pub fn insert<T: Component>(&mut self, entity: Entity, value: T) -> Option<T> {
        assert!(self.contains(entity), "entity {entity} is gone");
        self.write::<T>().insert(entity, value)
    }

    /// # Panics
    /// If the type isn't registered.
    pub fn remove<T: Component>(&mut self, entity: Entity) -> Option<T> {
        self.write::<T>().remove(entity)
    }

    /// Looks for NaN and infinity in everything that was used since the last check.
    pub(crate) fn check(&mut self, system: &str) -> Result<(), Error> {
        self.check_lost(system)?;
        let suspect = std::mem::replace(&mut self.suspect, true);
        for (name, part) in &mut self.parts {
            let part = part.get_mut();
            if part.take_touched() || suspect {
                part.check_finite().map_err(|e| at(name, e, system))?;
            }
        }
        self.suspect = false;
        Ok(())
    }

    fn check_lost(&self, system: &str) -> Result<(), Error> {
        match &self.lost {
            Some(part) => Err(Error::Codec {
                system: system.into(),
                part: part.to_string(),
                error: CodecError::Invalid("a refused snapshot left it half loaded".into()),
            }),
            None => Ok(()),
        }
    }

    /// What the world holds besides its parts.
    fn head(&self) -> Result<Writer, Error> {
        self.check_lost(NO_SYSTEM)?;
        let mut out = Writer::new();
        check_head(self.tick, &self.entities)
            .and_then(|()| out.value(&self.tick))
            .and_then(|()| out.value(&self.entities))
            .map_err(|e| at(WORLD, e, NO_SYSTEM))?;
        Ok(out)
    }

    fn body(&self) -> Result<Writer, Error> {
        let mut out = self.head()?;
        for (name, part) in &self.parts {
            part_bytes(part.borrow().as_ref(), &self.entities)
                .and_then(|bytes| {
                    out.value(name)?;
                    out.bytes(bytes.as_bytes())
                })
                .map_err(|e| at(name, e, NO_SYSTEM))?;
        }
        Ok(out)
    }

    /// One number for the whole state. Equal states give equal hashes on every platform.
    ///
    /// # Errors
    /// If the state can't be saved, see [`save`](Self::save).
    pub fn hash(&self) -> Result<u64, Error> {
        Ok(xxh3_64(self.body()?.as_bytes()))
    }

    /// The hash of each part, to find out where two states differ. `world` stands for the tick and
    /// the entity table, whose free list decides future ids. If [`hash`](Self::hash) differs
    /// between two worlds, something differs here too.
    ///
    /// # Errors
    /// If the state can't be saved, see [`save`](Self::save).
    pub fn part_hashes(&self) -> Result<BTreeMap<String, u64>, Error> {
        let head = self.head()?;
        let mut hashes = BTreeMap::from([(WORLD.to_owned(), xxh3_64(head.as_bytes()))]);
        for (name, part) in &self.parts {
            let bytes = part_bytes(part.borrow().as_ref(), &self.entities)
                .map_err(|e| at(name, e, NO_SYSTEM))?;
            hashes.insert(name.to_string(), xxh3_64(bytes.as_bytes()));
        }
        Ok(hashes)
    }

    /// The whole state as bytes, equal on every platform.
    ///
    /// # Errors
    /// If [`load`](Self::load) would refuse the bytes: the state holds a NaN, an infinity or a value
    /// that the [codec](crate::codec) refuses, or a part refers to an entity that isn't alive.
    pub fn save(&self) -> Result<Vec<u8>, Error> {
        let body = self.body()?;
        let mut bytes = Vec::with_capacity(body.as_bytes().len() + 16);
        bytes.extend(MAGIC);
        bytes.extend(FORMAT.to_le_bytes());
        bytes.extend(xxh3_64(body.as_bytes()).to_le_bytes());
        bytes.extend(body.as_bytes());
        Ok(bytes)
    }

    /// Puts the world in the saved state, whatever it holds now. Only accepts the exact bytes that
    /// [`save`](Self::save) writes for that state.
    ///
    /// # Errors
    /// If the bytes are damaged, or come from a world with other parts. With [`Error::Codec`] a type
    /// changed its shape since the save, or no save wrote these bytes. The world is unchanged.
    ///
    /// There is one exception: a part without [`Part::load_apart`] that couldn't be saved before,
    /// such as one with a NaN. There is no way back to that, so the world can't be saved, hashed or
    /// ticked until a load succeeds.
    pub fn load(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let (header, body) = bytes.split_at_checked(16).ok_or(Error::NotASnapshot)?;
        let mut expected = [0; 16];
        expected[..4].copy_from_slice(&MAGIC);
        expected[4..8].copy_from_slice(&FORMAT.to_le_bytes());
        expected[8..].copy_from_slice(&xxh3_64(body).to_le_bytes());
        if header != expected {
            return Err(Error::NotASnapshot);
        }

        let mut input = Reader::new(body);
        let codec = |part: &str| {
            let part = part.to_owned();
            move |error| Error::Codec {
                system: NO_SYSTEM.into(),
                part,
                error,
            }
        };
        let tick: u64 = input.value().map_err(codec(WORLD))?;
        let entities: Entities = input.value().map_err(codec(WORLD))?;
        check_head(tick, &entities).map_err(|_| Error::NotASnapshot)?;
        let mut saved = BTreeMap::<String, &[u8]>::new();
        while !input.is_empty() {
            let name: String = input.value().map_err(codec(WORLD))?;
            let bytes = input.bytes().map_err(codec(&name))?;
            // A save writes each part once, by name.
            if saved
                .last_key_value()
                .is_some_and(|(last, _)| *last >= name)
            {
                return Err(Error::NotASnapshot);
            }
            saved.insert(name, bytes);
        }
        let missing: Vec<String> = self
            .parts
            .keys()
            .filter(|n| !saved.contains_key(n.as_ref()))
            .map(|n| n.to_string())
            .collect();
        let unknown: Vec<String> = saved
            .keys()
            .filter(|n| !self.parts.contains_key(n.as_str()))
            .cloned()
            .collect();
        if !missing.is_empty() || !unknown.is_empty() {
            return Err(Error::OtherParts { missing, unknown });
        }

        // These change nothing yet, so they go first.
        let (mut apart, mut in_place) = (vec![], vec![]);
        for (name, part) in &mut self.parts {
            let bytes = saved[&**name];
            let mut input = part_reader(bytes, &entities);
            let new = part.get_mut().load_apart(&mut input).map_err(codec(name))?;
            if let Some(new) = new {
                check_loaded(new.as_ref(), &input, bytes, &entities).map_err(codec(name))?;
                apart.push((name.clone(), new));
            } else {
                in_place.push((name.clone(), bytes));
            }
        }
        self.load_in_place(&in_place, &entities)?;

        // Nothing fails from here on.
        for (name, new) in apart {
            self.parts.insert(name, RefCell::new(new));
        }
        self.tick = tick;
        self.entities = entities;
        self.lost = None;
        Ok(())
    }

    /// Loads all these parts, or puts them back as they were.
    fn load_in_place(
        &mut self,
        saved: &[(Cow<'static, str>, &[u8])],
        entities: &Entities,
    ) -> Result<(), Error> {
        let mut before = vec![];
        for (name, bytes) in saved {
            let part = self.parts.get_mut(name).expect("a known part").get_mut();
            before.push((name.clone(), part_bytes(part.as_ref(), &self.entities)));
            if let Err(error) = load_part(part.as_mut(), bytes, entities) {
                self.put_back(before);
                return Err(Error::Codec {
                    system: NO_SYSTEM.into(),
                    part: name.to_string(),
                    error,
                });
            }
        }
        Ok(())
    }

    fn put_back(&mut self, before: Vec<(Cow<'static, str>, Result<Writer, CodecError>)>) {
        for (name, old) in before {
            let part = self.parts.get_mut(&*name).expect("a known part").get_mut();
            let back = old.and_then(|old| load_part(part.as_mut(), old.as_bytes(), &self.entities));
            if back.is_err() {
                self.lost = Some(name);
            }
        }
    }
}

fn part_reader<'a>(bytes: &'a [u8], entities: &Entities) -> Reader<'a> {
    let mut input = Reader::new(bytes);
    input.index_limit = entities.index_count();
    input
}

fn load_part(part: &mut dyn Part, bytes: &[u8], entities: &Entities) -> Result<(), CodecError> {
    let mut input = part_reader(bytes, entities);
    part.load(&mut input)?;
    check_loaded(part, &input, bytes, entities)
}

/// Whether a part that was just loaded read all of its bytes, and would save the same ones.
fn check_loaded(
    part: &dyn Part,
    input: &Reader<'_>,
    bytes: &[u8],
    entities: &Entities,
) -> Result<(), CodecError> {
    if !input.is_empty() {
        return Err(CodecError::Invalid("bytes left over".into()));
    }
    // Different bytes can decode to one value, such as a map with a repeated key.
    if part_bytes(part, entities)?.as_bytes() != bytes {
        return Err(CodecError::Invalid("not the bytes a save writes".into()));
    }
    Ok(())
}

/// What saving, hashing and loading all require of the world's own state. A new rule goes here or in
/// [`part_bytes`], never into `load` alone: a world would then save what it can't load.
fn check_head(tick: u64, entities: &Entities) -> Result<(), CodecError> {
    if tick > MAX_TICK {
        return Err(CodecError::Invalid(format!("tick {tick} is too high")));
    }
    if !entities.is_valid() {
        return Err(CodecError::Invalid("an impossible entity table".into()));
    }
    Ok(())
}

/// The bytes of a part, if it fits in a world with these entities. See [`check_head`].
fn part_bytes(part: &dyn Part, entities: &Entities) -> Result<Writer, CodecError> {
    let mut out = Writer::new();
    part.save(&mut out)?;
    // A snapshot stores the length too, so a hash must refuse what is too long for it.
    Writer::checking().bytes(out.as_bytes())?;
    match part.entities().iter().find(|e| !entities.contains(**e)) {
        Some(gone) => Err(CodecError::Invalid(format!("entity {gone} isn't alive"))),
        None => Ok(out),
    }
}

fn at(part: &str, error: CodecError, system: &str) -> Error {
    match error {
        CodecError::NonFinite => Error::NonFinite {
            system: system.into(),
            part: part.into(),
        },
        error => Error::Codec {
            system: system.into(),
            part: part.into(),
            error,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Serialize, Deserialize)]
    struct Number(u8);
    impl Component for Number {
        const NAME: &str = "test.number";
    }
    impl Resource for Number {
        const NAME: &str = "test.number";
    }

    fn column(value: u8) -> Box<dyn Part> {
        let mut column = Column::default();
        column.insert(Entity::from_bits(1 << 32), Number(value));
        Box::new(column)
    }

    fn single(value: u8) -> Box<dyn Part> {
        Box::new(Single {
            value: Number(value),
            touched: Cell::new(false),
        })
    }

    /// A world only uses `load_apart` here, but both are the contract of a [`Part`].
    #[test]
    fn components_and_resources_load_in_place_and_apart() {
        let bytes = |part: &dyn Part| {
            let mut out = Writer::new();
            part.save(&mut out).unwrap();
            out.into_bytes()
        };
        for new in [column, single] {
            let (saved, mut part) = (bytes(new(1).as_ref()), new(2));
            let before = bytes(part.as_ref());
            assert_ne!(before, saved);

            let apart = part.load_apart(&mut Reader::new(&saved)).unwrap();
            assert_eq!(bytes(apart.expect("a new part").as_ref()), saved);
            assert_eq!(bytes(part.as_ref()), before);

            part.load(&mut Reader::new(&saved)).unwrap();
            assert_eq!(bytes(part.as_ref()), saved);
        }
    }

    #[test]
    fn has_part_tells_the_name_and_the_type_without_a_panic() {
        let mut world = World::new();
        world.register::<Number>();
        assert!(world.has_part::<Column<Number>>("test.number"));
        assert!(!world.has_part::<Single<Number>>("test.number"));
        assert!(!world.has_part::<Column<Number>>("test.other"));
        // While it's being written, nobody can look at its type.
        let _written = world.write::<Number>();
        assert!(!world.has_part::<Column<Number>>("test.number"));
    }
}
