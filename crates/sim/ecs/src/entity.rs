use serde::{Deserialize, Serialize};

/// A handle to a row of components. It goes stale when the entity despawns and never comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Entity {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

impl Entity {
    /// The entity as one number, for logs, tools and scripts.
    #[must_use]
    pub fn to_bits(self) -> u64 {
        u64::from(self.generation) << 32 | u64::from(self.index)
    }

    #[must_use]
    #[allow(clippy::cast_possible_truncation)] // Splits the number in two halves.
    pub fn from_bits(bits: u64) -> Self {
        Self {
            index: bits as u32,
            generation: (bits >> 32) as u32,
        }
    }
}

impl std::fmt::Display for Entity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}v{}", self.index, self.generation)
    }
}

/// Hands out entities. The free list is state: it decides the ids of future entities.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Entities {
    /// Per index, the generation of the entity that lives there or will next. Odd while alive.
    generations: Vec<u32>,
    free: Vec<u32>,
}

/// An index whose entity had this generation is never used again.
const RETIRED: u32 = u32::MAX - 1;

impl Entities {
    pub fn spawn(&mut self) -> Entity {
        let index = self.free.pop().unwrap_or_else(|| {
            // Before the push, so that a full table stays valid.
            let index = u32::try_from(self.generations.len()).expect("fewer than 2^32 entities");
            self.generations.push(0);
            index
        });
        let generation = &mut self.generations[index as usize];
        *generation += 1;
        Entity {
            index,
            generation: *generation,
        }
    }

    pub fn despawn(&mut self, entity: Entity) -> bool {
        if !self.contains(entity) {
            return false;
        }
        let generation = &mut self.generations[entity.index as usize];
        *generation += 1;
        // An index that ran out of generations retires, so that no handle is ever reused.
        if *generation < RETIRED {
            self.free.push(entity.index);
        }
        true
    }

    pub fn contains(&self, entity: Entity) -> bool {
        is_alive(entity.generation)
            && self.generations.get(entity.index as usize) == Some(&entity.generation)
    }

    pub fn len(&self) -> usize {
        self.generations.iter().filter(|g| is_alive(**g)).count()
    }

    /// How many indices were ever used.
    pub fn index_count(&self) -> usize {
        self.generations.len()
    }

    /// Whether `spawn` and `despawn` can lead here: the free list holds each dead index once,
    /// except the retired ones, and no generation is past the last. None is 0 either: an index
    /// is only added for an entity that lives there at once.
    pub fn is_valid(&self) -> bool {
        let mut free = vec![false; self.generations.len()];
        let distinct = self.free.iter().all(|&i| {
            free.get_mut(i as usize)
                .is_some_and(|seen| !std::mem::replace(seen, true))
        });
        distinct
            && self.generations.iter().zip(free).all(|(&g, free)| {
                (1..=RETIRED).contains(&g) && free == (!is_alive(g) && g < RETIRED)
            })
    }
}

/// Generations are odd while the entity lives.
fn is_alive(generation: u32) -> bool {
    !generation.is_multiple_of(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_retires_after_its_last_generation() {
        let mut entities = Entities {
            generations: vec![RETIRED - 2],
            free: vec![0],
        };
        assert!(entities.is_valid());
        let last = entities.spawn();
        assert!(entities.is_valid());
        assert!(entities.despawn(last));
        assert!(entities.is_valid());
        assert_eq!(entities.spawn().index, 1);
    }

    #[test]
    fn impossible_tables_are_invalid() {
        for (generations, free) in [
            (vec![0], vec![0]),
            (vec![0], vec![]),
            (vec![1, 0], vec![1]),
            (vec![u32::MAX], vec![]),
            (vec![RETIRED], vec![0]),
            (vec![2], vec![]),
            (vec![1], vec![0]),
            (vec![2], vec![0, 0]),
            (vec![2], vec![0, 1]),
        ] {
            let entities = Entities { generations, free };
            assert!(
                !entities.is_valid(),
                "{:?} {:?}",
                entities.generations,
                entities.free
            );
        }
    }
}
