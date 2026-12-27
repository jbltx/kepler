use crate::{Error, World};

pub type System = fn(&mut World);

/// The systems of a tick, in the order they run.
#[derive(Default)]
pub struct Schedule {
    systems: Vec<(&'static str, System)>,
}

impl Schedule {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `name` shows up in errors and in replay analysis.
    ///
    /// # Panics
    /// If the name is taken.
    pub fn add(&mut self, name: &'static str, system: System) -> &mut Self {
        assert!(
            self.systems.iter().all(|s| s.0 != name),
            "system `{name}` was added twice"
        );
        self.systems.push((name, system));
        self
    }

    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        self.systems.iter().map(|s| s.0)
    }

    /// Runs every system once, then advances the tick.
    ///
    /// # Errors
    /// If a system left a value that can't be saved, such as a NaN or an infinity. The error names
    /// that system. The tick stops there, so the world holds the bad value and should be restored
    /// or dropped.
    pub fn tick(&self, world: &mut World) -> Result<(), Error> {
        world.check("before the tick")?;
        for (name, system) in &self.systems {
            system(world);
            world.check(name)?;
        }
        world.advance();
        Ok(())
    }
}
