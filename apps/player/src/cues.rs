//! What the ticks tell the person: each cue once, also when a tick runs again.
//!
//! A run that guesses, with [peers](crate::peers) or ahead of a [server](crate::join), runs ticks
//! again with what really happened. So a cue can come twice, never have happened, or come late. One
//! rule covers them all: [`Cues`] compares what the run has now with what it told before. What began
//! in the last ticks is in a [`Log`], and what goes on is in the world itself.

use crate::player::WINDOW;
use kepler_audio::{Cue, Kind};
use kepler_ecs::{Entity, World};
use kepler_ugas::{CueKind, EffectId, Event, EventKind, TagId, Time};
use std::collections::{BTreeMap, BTreeSet};

/// What the person gets to know of a cue.
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    /// The same number names the cue when it is taken back.
    pub id: u64,
    pub cue: Cue,
    pub how: How,
}

/// A cue with an `Add` both [begins](How::Began) and [goes on](How::GoesOn): a sound that plays once
/// follows the first, and a loop the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// It happened: an `Execute` or an `Add`.
    Began,
    /// What began never happened after all.
    TakenBack,
    /// An entity shows it from now on with an `Add`, and no longer with a `Remove`.
    GoesOn,
}

/// What makes two cues of one tick the same. Not the handle of the effect or its level: the person
/// gets to know neither.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    target: Entity,
    effect: EffectId,
    kind: CueKind,
    tag: TagId,
}

fn key(event: &Event) -> Option<Key> {
    let EventKind::Cue { kind, tag } = event.kind else {
        return None;
    };
    Some(Key {
        target: event.target,
        effect: event.effect,
        kind,
        tag,
    })
}

/// The cue events of the last [`WINDOW`] ticks of a run, in order. It isn't state: a game writes it
/// down after each tick, and a tick that runs again replaces what it had.
#[derive(Clone, Default)]
pub struct Log(Vec<Entry>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Entry {
    tick: u64,
    event: Event,
    /// Whether the run that counts had it too, such as a server's. Else it can be a wrong guess.
    is_sure: bool,
}

impl Log {
    /// After a tick of this run.
    pub fn record(&mut self, world: &World) {
        let tick = world.tick();
        // UGAS keeps the events from the start of the last tick on. One right at the start can be
        // of the tick before, so it counts as that one's, whenever it is seen.
        let before = tick.saturating_sub(1);
        let start = Time::from_ticks(before);
        let oldest = tick.saturating_sub(WINDOW);
        let is_kept = |entry: &Entry| entry.event.at < start;
        let (kept, again): (Vec<_>, Vec<_>) = self.0.iter().partition(|entry| is_kept(entry));
        self.0 = kept;
        self.0.retain(|entry| entry.tick >= oldest);
        let events = world.resource::<kepler_ugas::Events>();
        let cues = events.as_slice().iter().filter(|e| key(e).is_some());
        self.0.extend(cues.map(|event| Entry {
            tick: if event.at <= start { before } else { tick },
            event: *event,
            is_sure: again.iter().any(|old| old.is_sure && old.event == *event),
        }));
    }

    /// After a load of a state of the run that counts, which this one only guesses. It has the
    /// events of its own tick alone. But what an entity shows in it must follow from the last `Add`
    /// or `Remove` of the cue, and what it showed before that from the one before. A guessed `Add`
    /// that doesn't fit never happened. Of an entity that is gone nobody can say.
    pub fn loaded(&mut self, world: &World) {
        self.record(world);
        let mut shows: BTreeMap<(Entity, TagId), Option<bool>> = BTreeMap::new();
        let start = Time::from_ticks(world.tick().saturating_sub(1));
        let mut fits = vec![];
        for entry in self.0.iter().rev() {
            let Some(key) = key(&entry.event).filter(|key| key.kind != CueKind::Execute) else {
                fits.push(true);
                continue;
            };
            let is_on = (shows.entry((key.target, key.tag))).or_insert_with(|| {
                let view = kepler_ugas::view(world, key.target)?;
                Some(view.active_cues().iter().any(|cue| cue.tag == key.tag))
            });
            let is_add = key.kind == CueKind::Add;
            let is_right = entry.is_sure || entry.event.at >= start;
            let fit = is_right || is_on.is_none_or(|is_on| is_on == is_add);
            if fit {
                *is_on = is_on.map(|_| !is_add);
            }
            fits.push(fit);
        }
        let mut fits = fits.into_iter().rev();
        self.0.retain(|_| fits.next().expect("one for each"));
        for entry in &mut self.0 {
            entry.is_sure = true;
        }
    }

    /// The run that counts had the state of this run at the end of `tick`, so there was no wrong
    /// guess up to there.
    pub fn confirmed(&mut self, tick: u64) {
        // One right at the end can be of the next tick.
        let end = Time::from_ticks(tick);
        for entry in self.0.iter_mut().filter(|entry| entry.event.at < end) {
            entry.is_sure = true;
        }
    }

    /// What began in each tick, in order. The end of a cue isn't here: [`Cues`] sees in the world
    /// what goes on.
    fn cues(&self) -> impl Iterator<Item = (u64, Key)> {
        let cues = self
            .0
            .iter()
            .filter_map(|entry| Some((entry.tick, key(&entry.event)?)));
        cues.filter(|(_, key)| key.kind != CueKind::Remove)
    }
}

/// What the person was told.
#[derive(Default)]
pub struct Cues {
    /// What began in the last [`WINDOW`] ticks. Older ones are settled.
    told: BTreeMap<u64, Vec<(Key, u64)>>,
    /// The cues that go on, as the person knows them: as many as entities show, however long ago
    /// they began.
    on: BTreeMap<(Entity, TagId, EffectId), Cue>,
    next: u64,
    news: Vec<Told>,
    /// Whether another run than before shows: what began before now is nothing new.
    is_other: bool,
}

impl Cues {
    /// Another run shows from now on.
    pub fn forget(&mut self) {
        self.told.clear();
        self.on.clear();
        self.news.clear();
        self.is_other = true;
    }

    /// Since the last call.
    pub fn news(&mut self) -> Vec<Told> {
        std::mem::take(&mut self.news)
    }

    /// Compares what the run has now with what was told. `placed` are the entities that may show a
    /// cue that began where this run couldn't see it, such as before a join.
    pub fn listen(&mut self, log: &Log, world: &World, placed: &[Entity]) {
        self.began(log, world);
        self.goes_on(log, world, placed);
    }

    /// New cues are told, late if the tick ran again, and those that are gone are taken back.
    fn began(&mut self, log: &Log, world: &World) {
        let now = world.tick();
        let is_other = std::mem::take(&mut self.is_other);
        let mut before = self.told.split_off(&now.saturating_sub(WINDOW));
        self.told.clear();
        let mut new = vec![];
        for (tick, key) in log.cues() {
            let same = before.get_mut(&tick).and_then(|told| {
                let at = told.iter().position(|(other, _)| *other == key)?;
                Some(told.remove(at).1)
            });
            let id = same.unwrap_or_else(|| {
                self.next += 1;
                // What an input does at the start of the last tick counts as the tick before.
                if !is_other || tick + 1 >= now {
                    new.push((key, self.next));
                }
                self.next
            });
            self.told.entry(tick).or_default().push((key, id));
        }
        let gone: Vec<_> = before.into_values().flatten().collect();
        for (cues, how) in [(gone, How::TakenBack), (new, How::Began)] {
            for (key, id) in cues {
                // Nobody heard of it yet.
                if let Some(at) = self.news.iter().position(|told| told.id == id) {
                    self.news.remove(at);
                    continue;
                }
                let kind = match key.kind {
                    CueKind::Add => Kind::Add,
                    _ => Kind::Execute,
                };
                if let Some(cue) = cue(world, key.target, (key.effect, key.tag), kind) {
                    self.news.push(Told { id, cue, how });
                }
            }
        }
    }

    /// A cue that goes on starts once an entity shows it, and ends once it doesn't, or is gone. The
    /// same tag of another effect is another cue: it can have a sound of its own. What
    /// entities show is state, so this is right after any jump, also when nobody saw the events.
    fn goes_on(&mut self, log: &Log, world: &World, placed: &[Entity]) {
        let of_log = log.cues().map(|(_, key)| key.target);
        let known = self.on.keys().map(|(entity, ..)| *entity);
        let entities: BTreeSet<Entity> =
            of_log.chain(known).chain(placed.iter().copied()).collect();
        let mut before = std::mem::take(&mut self.on);
        for entity in entities {
            let Some(view) = kepler_ugas::view(world, entity) else {
                continue;
            };
            for active in view.active_cues() {
                let of = (entity, active.tag, active.effect);
                let cue = before.remove(&of).or_else(|| {
                    let cue = cue(world, entity, (active.effect, active.tag), Kind::Add)?;
                    self.tell_on(cue.clone());
                    Some(cue)
                });
                self.on.extend(cue.map(|cue| (of, cue)));
            }
        }
        // The ends come last: a loop that only goes over to another entity or effect doesn't stop in
        // between.
        for cue in before.into_values() {
            self.tell_on(Cue {
                kind: Kind::Remove,
                ..cue
            });
        }
    }

    fn tell_on(&mut self, cue: Cue) {
        // A start and an end that nobody heard of yet are nothing, in any order.
        let undone = self.news.iter().position(|told| {
            told.how == How::GoesOn
                && told.cue.kind != cue.kind
                && (&told.cue.tag, &told.cue.effect, told.cue.from)
                    == (&cue.tag, &cue.effect, cue.from)
        });
        if let Some(at) = undone {
            self.news.remove(at);
            return;
        }
        self.next += 1;
        self.news.push(Told {
            id: self.next,
            cue,
            how: How::GoesOn,
        });
    }
}

/// The cue `tag` of `effect`, from `entity`. `None` if the content lacks it.
fn cue(world: &World, entity: Entity, (effect, tag): (EffectId, TagId), kind: Kind) -> Option<Cue> {
    let content = kepler_ugas::content_of(world);
    let effect = content.effect(effect)?;
    let tag = effect.cues.iter().find(|cue| cue.id() == tag)?;
    Some(Cue::new(tag.name(), &effect.name, kind).from(entity.to_bits()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::join::{Remote, tests::Sim};
    use crate::peers::{
        Shared,
        tests::{LAG, Net, ROOM, TICK},
    };
    use crate::player::{Owner, Player};
    use crate::project::{
        Played,
        tests::{copy, show_of},
    };
    use crate::show::Show;
    use kepler_netsim::{Chance, Impairments, Network, Side};
    use kepler_replay::Game;
    use kepler_runtime::{Actions, Input};
    use std::{
        cell::{Cell, RefCell},
        path::PathBuf,
        rc::Rc,
        time::Duration,
    };

    /// While `Hum` is held, `thing-1` hums at each tick and glows, for a twentieth of a second
    /// more: a cue that comes once, and one that goes on.
    const HUM: &str = "kind: TagRegistry
tags:
  - tag: GameplayCue.Field.Hum
    allowMultiple: false
  - tag: GameplayCue.Field.Glow
    allowMultiple: false
---
kind: GameplayEffect
name: Hummed
durationPolicy: Instant
gameplayCues: [GameplayCue.Field.Hum]
modifiers:
  - attribute: Speed
    operation: Add
    magnitude:
      type: ScalableFloat
      value: 1.0
---
kind: GameplayEffect
name: Glowing
durationPolicy: HasDuration
duration:
  type: ScalableFloat
  value: 0.05
gameplayCues: [GameplayCue.Field.Glow]
---
kind: GameplayEffect
name: Shining
durationPolicy: Infinite
gameplayCues: [GameplayCue.Field.Glow]
---
kind: GameplayAbility
name: HumAbility
tasks:
  - type: ApplyEffectToOwner
    params:
      effectClass: Hummed
  - type: ApplyEffectToOwner
    params:
      effectClass: Glowing
";

    fn humming(name: &str) -> PathBuf {
        let folder = copy(name, "blocks/drift/drift.wasm");
        std::fs::write(folder.join("entities/hum.yaml"), HUM).unwrap();
        let change = |file: &str, from: &str, to: &str| {
            let text = std::fs::read_to_string(folder.join(file)).unwrap();
            assert!(text.contains(from));
            std::fs::write(folder.join(file), text.replacen(from, to, 1)).unwrap();
        };
        change(
            "entities/field.yaml",
            "  - name: ThingSet\n---",
            "  - name: ThingSet\nabilities:\n  - abilityClass: HumAbility\n    inputId: Hum\n---",
        );
        change(
            "input/actions.yaml",
            "  - Push\n",
            "  - Push\n  - Hum\n---\nkind: InputAction\nname: Hum\nvalueType: Digital\n\
             triggerBehavior: WhileHeld\n",
        );
        folder
    }

    fn hum(is_held: bool) -> Vec<Input> {
        let values = BTreeMap::from([("Hum".to_owned(), f64::from(u8::from(is_held)))]);
        vec![Actions { player: 0, values }.into()]
    }

    /// What was told and never taken back, how many were taken back, and what goes on.
    #[derive(Default)]
    struct Ear(BTreeMap<u64, Cue>, usize, Vec<Cue>);

    impl Ear {
        fn hear(&mut self, told: Vec<Told>) {
            for told in told {
                match (told.how, told.cue.kind) {
                    (How::Began, _) => {
                        assert_eq!(self.0.insert(told.id, told.cue), None, "told once");
                    }
                    (How::TakenBack, _) => {
                        assert_eq!(self.0.remove(&told.id), Some(told.cue), "told before");
                        self.1 += 1;
                    }
                    (How::GoesOn, Kind::Add) => {
                        assert!(!self.2.contains(&told.cue), "it starts once");
                        self.2.push(told.cue);
                    }
                    (How::GoesOn, kind) => {
                        assert_eq!(kind, Kind::Remove);
                        let add = Cue {
                            kind: Kind::Add,
                            ..told.cue
                        };
                        let at = self.2.iter().position(|cue| *cue == add);
                        self.2.remove(at.expect("it started"));
                    }
                }
            }
        }

        fn sorted(&self) -> Vec<String> {
            let mut cues: Vec<_> = self.0.values().map(|cue| format!("{cue:?}")).collect();
            cues.sort();
            cues
        }
    }

    fn glows(game: &Played) -> bool {
        let thing = game.runtime().entity("thing-1").unwrap();
        let view = kepler_ugas::view(game.world(), thing).unwrap();
        !view.active_cues().is_empty()
    }

    /// The player with no keys guesses those of the other, 100 ms away, and is wrong at each press
    /// and release. In the end each was told what a run tells that has every input in time.
    #[test]
    fn peers_are_told_what_a_run_without_guesses_tells() {
        let folder = humming("hum-peers");
        let mut net = Net::new(LAG);
        let mut player = |me| {
            let mut show = show_of(&folder);
            let shared = Shared::new(&mut show, net.connect(), ROOM, (me, 2)).unwrap();
            Player::owned(show, Some(Owner::Peers(Box::new(shared))))
        };
        let mut players = [player(0), player(1)];
        let mut ears = [Ear::default(), Ear::default()];
        for at in 0..500 {
            net.tick();
            // Of all lengths, and nothing at the end, so that the last guesses are settled.
            players[0].input(hum(at < 400 && at % 37 < at % 11));
            for (player, ear) in players.iter_mut().zip(&mut ears) {
                player.advance(Duration::from_micros(TICK)).unwrap();
                ear.hear(player.heard());
                let game = player.game();
                assert_eq!(ear.2.len(), usize::from(glows(game)), "at {at}");
                assert!(
                    game.log()
                        .0
                        .iter()
                        .all(|entry| entry.tick + WINDOW >= player.ticks())
                );
                let told = &player.show().cues().told;
                assert!(told.len() as u64 <= WINDOW + 1);
            }
        }
        let run = players[1].peers().unwrap().confirmed();
        assert!(run.ticks > 420, "{}", run.ticks);
        let mut show = show_of(&folder);
        let mut game = show.start();
        let mut ear = Ear::default();
        show.see(&game);
        for tick in 0..run.ticks {
            for input in run.inputs.get(&tick).into_iter().flatten() {
                game.input(input).unwrap();
            }
            game.tick().unwrap();
            show.see(&game);
            ear.hear(show.heard());
        }
        assert_eq!(game.world().hash().unwrap(), run.hash);
        assert_eq!(ear.1, 0);
        assert!(ear.0.len() > 50, "{}", ear.0.len());
        for heard in &ears {
            assert!(heard.sorted() == ear.sorted());
        }
        assert!(ears[1].1 > 10, "{} taken back", ears[1].1);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Who stops to play goes back to the server's state, and doesn't run again what they guessed:
    /// that is taken back. What nobody heard yet is never told. Another run tells only what is new.
    #[test]
    fn what_was_guessed_past_a_state_is_taken_back() {
        let folder = humming("hum-back");
        let mut show = show_of(&folder);
        let mut game = show.start();
        let seat = kepler_runtime::Seat {
            seat: 0,
            role: Some("pilot".into()),
        };
        game.input(&Input::Seat(seat)).unwrap();
        game.input(&hum(true)[0]).unwrap();
        show.see(&game);
        let mut ear = Ear::default();
        let run = |game: &mut Played, show: &mut crate::project::ProjectShow, ticks| {
            for _ in 0..ticks {
                game.tick().unwrap();
                show.see(game);
            }
        };
        run(&mut game, &mut show, 5);
        ear.hear(show.heard());
        let (state, settled) = (game.world().save().unwrap(), ear.sorted());
        assert_eq!(settled.len(), 6, "a hum at each tick, and the glow starts");
        run(&mut game, &mut show, 3);
        ear.hear(show.heard());
        assert_eq!(ear.sorted().len(), 9);
        // Nobody hears these before the way back.
        run(&mut game, &mut show, 2);
        game.world_mut().load(&state).unwrap();
        show.loaded(&mut game);
        show.rewind();
        show.see(&game);
        ear.hear(show.heard());
        assert_eq!((ear.sorted(), ear.1), (settled, 3));

        // The last tick of the same state is news to who sees it as another run.
        show.forget();
        show.see(&game);
        let news: Vec<How> = show.heard().iter().map(|told| told.how).collect();
        assert_eq!(news, [How::Began, How::GoesOn]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A loop that began longer ago than the log goes back ends with the next state, also if the
    /// ticks around its end were never seen, or its entity is gone. And who sees a state in the
    /// middle of it, without its start, hears it.
    #[test]
    fn a_long_loop_follows_what_the_entity_shows() {
        let folder = humming("hum-long");
        for is_despawned in [false, true] {
            let mut theirs = show_of(&folder);
            let mut host = theirs.start();
            let seat = kepler_runtime::Seat {
                seat: 0,
                role: Some("pilot".into()),
            };
            host.input(&Input::Seat(seat)).unwrap();
            host.input(&hum(true)[0]).unwrap();
            // One sees each state from the start, and the other only comes after the window.
            let watch = || {
                let mut show = show_of(&folder);
                let game = show.start();
                (show, game, Ear::default())
            };
            let see = |(show, game, ear): &mut (_, Played, Ear), host: &Played| {
                let show: &mut crate::project::ProjectShow = show;
                let state = host.world().save().unwrap();
                game.world_mut().load(&state).unwrap();
                show.loaded(game);
                show.see(game);
                ear.hear(show.heard());
            };
            let (mut first, mut late) = (watch(), watch());
            for _ in 0..2 * WINDOW {
                host.tick().unwrap();
                see(&mut first, &host);
                assert_eq!(first.2.2.len(), 1);
            }
            assert!(
                first
                    .1
                    .log()
                    .cues()
                    .all(|(_, key)| key.kind != CueKind::Add),
                "its start is long gone"
            );
            // It glows for a while after the last hum, so no event names the entity any more.
            host.input(&hum(false)[0]).unwrap();
            for _ in 0..2 {
                host.tick().unwrap();
            }
            see(&mut late, &host);
            assert_eq!(late.1.log().0.len(), 0);
            assert_eq!(late.2.2, first.2.2, "it goes on for both");
            assert_eq!(late.2.2.len(), 1);

            // Nobody sees the next states.
            for _ in 0..20 {
                host.tick().unwrap();
            }
            if is_despawned {
                // While it glows again.
                host.input(&hum(true)[0]).unwrap();
                host.tick().unwrap();
                let thing = host.runtime().entity("thing-1").unwrap();
                host.world_mut().despawn(thing);
            }
            for watcher in [&mut first, &mut late] {
                see(watcher, &host);
                assert_eq!(watcher.2.2, [], "it ended, despawned: {is_despawned}");
                assert!(watcher.0.cues().on.is_empty());
            }
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The pilot of a new run, who can hum.
    fn start(folder: &std::path::Path) -> (crate::project::ProjectShow, Played) {
        let mut show = show_of(folder);
        let mut game = show.start();
        let seat = kepler_runtime::Seat {
            seat: 0,
            role: Some("pilot".into()),
        };
        game.input(&Input::Seat(seat)).unwrap();
        show.see(&game);
        (show, game)
    }

    fn run(show: &mut crate::project::ProjectShow, game: &mut Played, is_held: bool, ticks: u32) {
        game.input(&hum(is_held)[0]).unwrap();
        for _ in 0..ticks {
            game.tick().unwrap();
            show.see(game);
        }
    }

    /// The glow starts only in the guess, and the next state that comes is several ticks later.
    /// That its start never happened follows from what the entity shows, unless it ended since, the
    /// entity is gone, or the server had it too.
    #[test]
    fn a_guessed_start_is_taken_back_by_a_later_state() {
        let folder = humming("hum-start");
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Case {
            Wrong,
            EndedInLog,
            Gone,
            Confirmed,
            Loaded,
        }
        for case in [
            Case::Wrong,
            Case::EndedInLog,
            Case::Gone,
            Case::Confirmed,
            Case::Loaded,
        ] {
            let (mut show, mut game) = start(&folder);
            let (mut theirs, mut host) = start(&folder);
            run(&mut show, &mut game, false, 5);
            run(&mut show, &mut game, true, 2);
            match case {
                Case::EndedInLog => run(&mut show, &mut game, false, 10),
                Case::Confirmed => show.confirmed(&mut game, 7),
                Case::Loaded => show.loaded(&mut game),
                Case::Wrong | Case::Gone => {}
            }
            let mut ear = Ear::default();
            ear.hear(show.heard());
            let adds = |ear: &Ear| ear.0.values().filter(|c| c.kind == Kind::Add).count();
            assert_eq!(adds(&ear), 1);
            if case == Case::Gone {
                let thing = host.runtime().entity("thing-1").unwrap();
                host.world_mut().despawn(thing);
            }
            run(&mut theirs, &mut host, false, 20);
            let state = host.world().save().unwrap();
            game.world_mut().load(&state).unwrap();
            show.loaded(&mut game);
            show.see(&game);
            ear.hear(show.heard());
            assert_eq!(adds(&ear), usize::from(case != Case::Wrong), "{case:?}");
            assert_eq!(ear.1, usize::from(case == Case::Wrong), "{case:?}");
            assert_eq!(ear.2, [], "{case:?}: no loop goes on");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A correction gives the entity the cue from another effect, which can have a sound of its own.
    /// If both have the same one, it goes on without a break.
    #[test]
    fn a_loop_of_another_effect_is_another_loop() {
        use kepler_audio::{Action, Sounds, Voices};
        let folder = humming("hum-other");
        let (mut show, mut game) = start(&folder);
        let (mut theirs, mut host) = start(&folder);
        run(&mut show, &mut game, true, 7);
        let mut ear = Ear::default();
        let mut news = show.heard();
        ear.hear(news.clone());
        assert_eq!(ear.2[0].effect, "Glowing");
        let thing = host.runtime().entity("thing-1").unwrap();
        let shining = kepler_ugas::EffectSpec::new(EffectId::of("Shining"));
        kepler_ugas::apply(host.world_mut(), thing, shining).unwrap();
        run(&mut theirs, &mut host, false, 7);
        let state = host.world().save().unwrap();
        game.world_mut().load(&state).unwrap();
        show.loaded(&mut game);
        show.see(&game);
        let change = show.heard();
        ear.hear(change.clone());
        assert_eq!(ear.2.len(), 1);
        assert_eq!(ear.2[0].effect, "Shining");

        news.extend(change);
        let acts = |sounds: &str| {
            let mut voices = Voices::new(Sounds::new(sounds).unwrap());
            let loops = news.iter().filter(|told| told.how == How::GoesOn);
            let acts = loops.filter_map(|told| voices.cue(&told.cue));
            let name = |act| match act {
                Action::Play(sound) => format!("play {}", sound.file),
                Action::Start(sound) => format!("start {}", sound.file),
                Action::Stop(sound) => format!("stop {}", sound.file),
            };
            acts.map(name).collect::<Vec<_>>()
        };
        let entry = |more: &str| {
            format!(
                "[[sound]]\ntag = \"GameplayCue.Field.Glow\"\nplaceholder = \"drone\"\n\
                 looping = true\n{more}\n"
            )
        };
        assert_eq!(acts(&entry("file = \"a.wav\"")), ["start a.wav"]);
        let each = entry("file = \"a.wav\"\neffect = \"Glowing\"")
            + &entry("file = \"b.wav\"\neffect = \"Shining\"");
        assert_eq!(acts(&each), ["start a.wav", "start b.wav", "stop a.wav"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Several ticks can run before anybody asks for the news: what started and ended in between is
    /// nothing, and what ended and started goes on.
    #[test]
    fn a_loop_that_ends_unheard_never_starts() {
        let folder = humming("hum-unheard");
        let mut show = show_of(&folder);
        let mut game = show.start();
        let seat = kepler_runtime::Seat {
            seat: 0,
            role: Some("pilot".into()),
        };
        game.input(&Input::Seat(seat)).unwrap();
        show.see(&game);
        let mut run = |presses: &[(bool, u32)]| {
            for &(is_held, ticks) in presses {
                game.input(&hum(is_held)[0]).unwrap();
                for _ in 0..ticks {
                    game.tick().unwrap();
                    show.see(&game);
                }
            }
            let news = show.heard().into_iter();
            let loops = news.filter(|told| told.how == How::GoesOn);
            loops.map(|told| told.cue.kind).collect::<Vec<_>>()
        };
        assert_eq!(run(&[(true, 3), (false, 20)]), []);
        assert_eq!(run(&[(true, 3)]), [Kind::Add]);
        assert_eq!(run(&[(false, 20), (true, 3)]), []);
        assert_eq!(run(&[(false, 20)]), [Kind::Remove]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A player who predicts ahead of a server, whose inputs come too late at times, so that the
    /// server runs other ticks than the player guessed. Gives what the player was told, and the
    /// server.
    fn joined(folder: &std::path::Path, link: Impairments) -> (Ear, Ear) {
        use kepler_server::{Config, Host};
        let mut theirs = show_of(folder);
        let config = Config {
            holds: true,
            ..Config::DEFAULT
        };
        let game = theirs.start();
        let header = game.runtime().header();
        let mut host = Host::new(game, header, config).unwrap();
        let seat = kepler_runtime::Seat {
            seat: 0,
            role: Some("pilot".into()),
        };
        host.input(Input::Seat(seat)).unwrap();
        let network = Rc::new(RefCell::new(Network::symmetric(7, link)));
        let mut link = Sim(network.clone(), Side::A);
        let id = host.connect();
        let now = Rc::new(Cell::new(0));
        let clock = now.clone();
        let remote = Remote::join(Sim(network.clone(), Side::B)).unwrap();
        let remote = remote.with_clock(move || clock.get());
        let server = Some(Owner::Server(Box::new(remote)));
        let mut player = Player::owned(show_of(folder), server);
        let (mut told, mut truth) = (Ear::default(), Ear::default());
        for tick in 0..500_u64 {
            now.set(now.get() + TICK);
            network.borrow_mut().advance_to(now.get());
            // It hears nothing for a while, and the inputs of that while come late.
            if tick % 60 < 40 || tick > 400 {
                host.receive(id, &mut link, now.get()).unwrap();
            }
            host.tick(now.get()).unwrap();
            theirs.see(host.game());
            truth.hear(theirs.heard());
            if host.players().next().is_some() {
                host.send(id, &mut link).unwrap();
            }
            if tick > 20 && tick < 400 && tick % 13 == 0 {
                player.input(hum(tick % 26 == 0));
            }
            if tick == 400 {
                player.input(hum(false));
            }
            player.advance(Duration::from_micros(TICK)).unwrap();
            told.hear(player.heard());
            assert_eq!(told.2.len(), usize::from(glows(player.game())), "at {tick}");
        }
        assert!(player.ticks() >= host.next(), "it predicts");
        (told, truth)
    }

    /// The same rule serves a server's corrections.
    #[test]
    fn a_player_of_a_server_is_told_what_the_server_ran() {
        let folder = humming("hum-server");
        let (told, truth) = joined(&folder, Impairments::NONE);
        assert!(truth.0.len() > 50, "{}", truth.0.len());
        assert!(
            told.sorted() == truth.sorted(),
            "{} {} {}",
            told.0.len(),
            truth.0.len(),
            told.1
        );
        assert!(told.1 > 10, "{} taken back", told.1);
        // Lost snapshots hide single cues, but never leave a loop that goes on for ever.
        let lossy = Impairments {
            loss: Chance::percent(30),
            ..LAG
        };
        let (told, _) = joined(&folder, lossy);
        assert!(told.1 > 10, "{} taken back", told.1);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
