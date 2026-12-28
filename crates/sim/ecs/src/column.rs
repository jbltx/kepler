use crate::Entity;
use crate::codec::{CodecError, Reader, Writer};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::cell::Cell;

const EMPTY: u32 = u32::MAX;

/// All components of one type, packed. Row order is part of the state: systems visit rows in this
/// order, and removing a row moves the last one into its place.
pub struct Column<T> {
    entities: Vec<Entity>,
    values: Vec<T>,
    /// Entity index to row. Derived from `entities`.
    rows: Vec<u32>,
    /// Whether a value was handed out since the last check for NaN. Reading counts: a `Cell` or a
    /// `Mutex` in a component can be written through `&T`.
    pub(crate) touched: Cell<bool>,
}

impl<T> Default for Column<T> {
    fn default() -> Self {
        Self {
            entities: vec![],
            values: vec![],
            rows: vec![],
            touched: Cell::new(false),
        }
    }
}

impl<T> Column<T> {
    fn row(&self, entity: Entity) -> Option<usize> {
        let row = *self.rows.get(entity.index as usize)? as usize;
        (self.entities.get(row) == Some(&entity)).then_some(row)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    #[must_use]
    pub fn contains(&self, entity: Entity) -> bool {
        self.row(entity).is_some()
    }

    #[must_use]
    pub fn get(&self, entity: Entity) -> Option<&T> {
        self.touched.set(true);
        // A slowdown on purpose: a second lookup.
        std::hint::black_box(self.row(std::hint::black_box(entity)));
        self.row(entity).map(|row| &self.values[row])
    }

    pub fn get_mut(&mut self, entity: Entity) -> Option<&mut T> {
        self.touched.set(true);
        self.row(entity).map(|row| &mut self.values[row])
    }

    /// In row order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (Entity, &T)> {
        self.touched.set(true);
        self.entities.iter().copied().zip(&self.values)
    }

    /// In row order.
    pub fn iter_mut(&mut self) -> impl ExactSizeIterator<Item = (Entity, &mut T)> {
        self.touched.set(true);
        self.entities.iter().copied().zip(&mut self.values)
    }

    pub(crate) fn insert(&mut self, entity: Entity, value: T) -> Option<T> {
        self.touched.set(true);
        if let Some(row) = self.row(entity) {
            return Some(std::mem::replace(&mut self.values[row], value));
        }
        let index = entity.index as usize;
        if self.rows.len() <= index {
            self.rows.resize(index + 1, EMPTY);
        }
        self.rows[index] = u32::try_from(self.values.len()).expect("fewer than 2^32 rows");
        self.entities.push(entity);
        self.values.push(value);
        None
    }

    pub(crate) fn remove(&mut self, entity: Entity) -> Option<T> {
        let row = self.row(entity)?;
        self.touched.set(true);
        self.rows[entity.index as usize] = EMPTY;
        self.entities.swap_remove(row);
        let value = self.values.swap_remove(row);
        if let Some(moved) = self.entities.get(row) {
            self.rows[moved.index as usize] = u32::try_from(row).expect("fewer than 2^32 rows");
        }
        Some(value)
    }
}

impl<T: Serialize + DeserializeOwned> Column<T> {
    pub(crate) fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&self.entities)?;
        self.values.iter().try_for_each(|v| out.value(v))
    }

    pub(crate) fn load(input: &mut Reader<'_>) -> Result<Self, CodecError> {
        let entities: Vec<Entity> = input.value()?;
        let mut column = Self::default();
        for entity in entities {
            // `insert` allocates by index, so a damaged one must not get there.
            if entity.index as usize >= input.index_limit
                || column.insert(entity, input.value()?).is_some()
            {
                return Err(CodecError::Invalid(
                    "a repeated or impossible entity".into(),
                ));
            }
        }
        column.touched.set(false);
        Ok(column)
    }

    pub(crate) fn entities(&self) -> &[Entity] {
        &self.entities
    }
}
