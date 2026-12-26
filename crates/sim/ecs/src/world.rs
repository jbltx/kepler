use crate::codec::{CodecError, Reader, Writer};
use crate::entity::Entities;
use crate::{Column, Entity, Error};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::any::{Any, type_name};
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
    ///
    /// # Errors
    /// If a value can't be encoded, or a float is not finite.
    fn save(&self, out: &mut Writer) -> Result<(), CodecError>;

    /// Replaces the state of this part, whatever it was.
    ///
    /// # Errors
    /// If the bytes don't fit. The part may then be half loaded.
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError>;

    /// Whether [`save`](Self::save) should look for a NaN after a system ran. Resets the mark.
    fn take_touched(&mut self) -> bool {
        true
    }

    /// Drops what the part holds for a despawned entity.
    fn despawn(&mut self, _entity: Entity) {}

    /// The entities the part refers to. A snapshot is refused if one of them isn't alive.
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
    fn take_touched(&mut self) -> bool {
        self.touched.take()
    }
}

/// The state of a game. Everything a tick depends on is in here, and a snapshot holds all of it.
#[derive(Default)]
pub struct World {
    tick: u64,
    entities: Entities,
    /// By name, so that registration order never shows.
    parts: BTreeMap<&'static str, RefCell<Box<dyn Part>>>,
    /// Whether the last check failed. The marks it took are gone, so the next one looks at every
    /// part. Not state: it only decides where to look for an error.
    suspect: bool,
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

    /// Adds state that keeps its own storage.
    ///
    /// # Panics
    /// If the name is taken, or is `world`.
    pub fn add_part<P: Part>(&mut self, name: &'static str, part: P) {
        assert!(name != WORLD, "`{WORLD}` names the world's own state");
        // Checked first: `insert` would already have dropped the other part.
        assert!(
            !self.parts.contains_key(name),
            "`{name}` was registered twice"
        );
        self.parts.insert(name, RefCell::new(Box::new(part)));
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

    /// What the world holds besides its parts.
    fn head(&self, system: &str) -> Result<Writer, Error> {
        let mut out = Writer::new();
        out.value(&self.tick)
            .and_then(|()| out.value(&self.entities))
            .map_err(|e| at(WORLD, e, system))?;
        Ok(out)
    }

    fn body(&self, system: &str) -> Result<Writer, Error> {
        let mut out = self.head(system)?;
        for (name, part) in &self.parts {
            let mut bytes = Writer::new();
            part.borrow()
                .save(&mut bytes)
                .map_err(|e| at(name, e, system))?;
            out.value(name)
                .and_then(|()| out.bytes(bytes.as_bytes()))
                .map_err(|e| at(name, e, system))?;
        }
        Ok(out)
    }

    /// One number for the whole state. Equal states give equal hashes on every platform.
    ///
    /// # Errors
    /// If the state holds a NaN or an infinity.
    pub fn hash(&self) -> Result<u64, Error> {
        Ok(xxh3_64(self.body("unknown")?.as_bytes()))
    }

    /// The hash of each part, to find out where two states differ. `world` stands for the tick and
    /// the entity table, whose free list decides future ids. If [`hash`](Self::hash) differs
    /// between two worlds, something differs here too.
    ///
    /// # Errors
    /// If the state holds a NaN or an infinity.
    pub fn part_hashes(&self) -> Result<BTreeMap<&'static str, u64>, Error> {
        let head = self.head("unknown")?;
        let mut hashes = BTreeMap::from([(WORLD, xxh3_64(head.as_bytes()))]);
        for (name, part) in &self.parts {
            let mut out = Writer::new();
            part.borrow()
                .save(&mut out)
                .map_err(|e| at(name, e, "unknown"))?;
            hashes.insert(name, xxh3_64(out.as_bytes()));
        }
        Ok(hashes)
    }

    /// The whole state as bytes, equal on every platform.
    ///
    /// # Errors
    /// If the state holds a NaN or an infinity.
    pub fn save(&self) -> Result<Vec<u8>, Error> {
        let body = self.body("unknown")?;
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
    /// If the bytes are damaged, or come from a world with other parts: the world is unchanged
    /// then. With [`Error::Codec`] a type changed its shape since the save, or no save wrote these
    /// bytes. The world may be half loaded: drop it.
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
            move |error| Error::Codec { part, error }
        };
        let tick: u64 = input.value().map_err(codec(WORLD))?;
        let entities: Entities = input.value().map_err(codec(WORLD))?;
        if !entities.is_valid() || tick > MAX_TICK {
            return Err(Error::NotASnapshot);
        }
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
            .filter(|n| !saved.contains_key(**n))
            .map(|n| (*n).to_owned())
            .collect();
        let unknown: Vec<String> = saved
            .keys()
            .filter(|n| !self.parts.contains_key(n.as_str()))
            .cloned()
            .collect();
        if !missing.is_empty() || !unknown.is_empty() {
            return Err(Error::OtherParts { missing, unknown });
        }

        for (name, part) in &mut self.parts {
            let part = part.get_mut();
            let mut input = Reader::new(saved[*name]);
            input.index_limit = entities.index_count();
            part.load(&mut input).map_err(codec(name))?;
            if !input.is_empty() {
                return Err(codec(name)(CodecError::Invalid("bytes left over".into())));
            }
            if let Some(gone) = part.entities().iter().find(|e| !entities.contains(**e)) {
                return Err(codec(name)(CodecError::Invalid(format!(
                    "entity {gone} isn't alive"
                ))));
            }
            // Different bytes can decode to one value, such as a map with a repeated key.
            let mut again = Writer::new();
            part.save(&mut again).map_err(codec(name))?;
            if again.as_bytes() != saved[*name] {
                return Err(codec(name)(CodecError::Invalid(
                    "not the bytes a save writes".into(),
                )));
            }
        }
        self.tick = tick;
        self.entities = entities;
        Ok(())
    }
}

fn at(part: &str, error: CodecError, system: &str) -> Error {
    match error {
        CodecError::NonFinite => Error::NonFinite {
            system: system.into(),
            part: part.into(),
        },
        error => Error::Codec {
            part: part.into(),
            error,
        },
    }
}
