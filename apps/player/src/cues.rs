//! What the ticks tell the person: each cue once, also when a tick runs again.
//!
//! A run that guesses, with [peers](crate::peers) or ahead of a [server](crate::join), runs ticks
//! again with what really happened. So a cue can come twice, never have happened, or come late. One
//! rule covers them all: a [`Log`] has the cues of the last ticks as the run has them now, and
//! [`Cues`] compares it with what it told before.

use crate::player::WINDOW;
use kepler_audio::Cue;
use kepler_ecs::{Entity, World};
use kepler_ugas::{CueKind, EffectId, Event, EventKind, TagId, Time};
use std::collections::BTreeMap;

/// A cue that the person gets to know of, or that never happened after all.
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    /// The same number names the cue when it is taken back.
    pub id: u64,
    pub cue: Cue,
    pub is_taken_back: bool,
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

/// The cue events of the last [`WINDOW`] ticks of a run, each with its tick, in order. It isn't
/// state: a game writes it down after each tick, and a tick that runs again replaces what it had.
#[derive(Clone, Default)]
pub struct Log(Vec<(u64, Event)>);

impl Log {
    /// After a tick, and after a load of a state that this run didn't make.
    pub fn record(&mut self, world: &World) {
        let tick = world.tick();
        // UGAS keeps the events from the start of the last tick on. One right at the start can be
        // of the tick before, so it counts as that one's, whenever it is seen.
        let before = tick.saturating_sub(1);
        let start = Time::from_ticks(before);
        let oldest = tick.saturating_sub(WINDOW);
        self.0
            .retain(|(tick, event)| *tick >= oldest && event.at < start);
        let events = world.resource::<kepler_ugas::Events>();
        let cues = events.as_slice().iter().filter(|e| key(e).is_some());
        self.0
            .extend(cues.map(|e| (if e.at <= start { before } else { tick }, *e)));
    }

    /// The cues that the run has now. A snapshot has only the events of its own tick, so a wrong
    /// guess in a tick before it can't be seen in them. But what an entity shows now can: the last
    /// `Add` or `Remove` of a cue must agree with it, and each one before with the next.
    fn cues(&self, world: &World) -> Vec<(u64, Key)> {
        let mut shows: Vec<((Entity, TagId), Option<bool>)> = vec![];
        let mut cues = vec![];
        for (tick, event) in self.0.iter().rev() {
            let Some(key) = key(event) else {
                continue;
            };
            if key.kind != CueKind::Execute {
                let of = (key.target, key.tag);
                let at = shows.iter().position(|(other, _)| *other == of);
                let at = at.unwrap_or_else(|| {
                    let view = kepler_ugas::view(world, key.target);
                    let is_on = |view: kepler_ugas::View<'_>| {
                        view.active_cues().iter().any(|cue| cue.tag == key.tag)
                    };
                    shows.push((of, view.map(is_on)));
                    shows.len() - 1
                });
                // One that is gone says nothing of its last cues.
                if let Some(is_on) = &mut shows[at].1 {
                    if *is_on != (key.kind == CueKind::Add) {
                        continue;
                    }
                    *is_on = !*is_on;
                }
            }
            cues.push((*tick, key));
        }
        cues.reverse();
        cues
    }
}

/// What the person was told of the last [`WINDOW`] ticks. Older ones are settled.
#[derive(Default)]
pub struct Cues {
    told: BTreeMap<u64, Vec<(Key, u64)>>,
    next: u64,
    news: Vec<Told>,
    /// Whether another run than before shows: what it told before now is nothing new.
    is_other: bool,
}

impl Cues {
    /// Another run shows from now on.
    pub fn forget(&mut self) {
        self.told.clear();
        self.news.clear();
        self.is_other = true;
    }

    /// Since the last call.
    pub fn news(&mut self) -> Vec<Told> {
        std::mem::take(&mut self.news)
    }

    /// Compares the cues of the run with those told: new ones are told, late if the tick ran again,
    /// and those that are gone are taken back.
    pub fn listen(&mut self, log: &Log, world: &World) {
        let now = world.tick();
        let is_other = std::mem::take(&mut self.is_other);
        let mut before = self.told.split_off(&now.saturating_sub(WINDOW));
        self.told.clear();
        let mut new = vec![];
        for (tick, key) in log.cues(world) {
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
        let gone = before.into_values().flatten();
        // Nobody heard of those yet.
        let gone = gone.filter(|(_, id)| {
            let at = self.news.iter().position(|told| told.id == *id);
            at.map(|at| self.news.remove(at)).is_none()
        });
        let (ends, rest): (Vec<_>, Vec<_>) = gone.partition(|(key, _)| key.kind == CueKind::Remove);
        // What goes on first and what ends last, so that a loop whose start only moved to another
        // tick never stops in between.
        let content = kepler_ugas::content_of(world);
        for (cues, is_taken_back) in [(ends, true), (new, false), (rest, true)] {
            for (key, id) in cues {
                let Some(effect) = content.effect(key.effect) else {
                    continue;
                };
                let Some(tag) = effect.cues.iter().find(|cue| cue.id() == key.tag) else {
                    continue;
                };
                let kind = match key.kind {
                    CueKind::Execute => kepler_audio::Kind::Execute,
                    CueKind::Add => kepler_audio::Kind::Add,
                    CueKind::Remove => kepler_audio::Kind::Remove,
                };
                let cue = Cue::new(tag.name(), &effect.name, kind).from(key.target.to_bits());
                self.news.push(Told {
                    id,
                    cue,
                    is_taken_back,
                });
            }
        }
    }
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

    /// What was told and never taken back, sorted, and how many were taken back.
    #[derive(Default)]
    struct Ear(BTreeMap<u64, Cue>, usize);

    impl Ear {
        fn hear(&mut self, told: Vec<Told>) {
            for told in told {
                if told.is_taken_back {
                    assert_eq!(self.0.remove(&told.id), Some(told.cue), "told before");
                    self.1 += 1;
                } else {
                    assert_eq!(self.0.insert(told.id, told.cue), None, "told once");
                }
            }
        }

        fn sorted(&self) -> Vec<String> {
            let mut cues: Vec<_> = self.0.values().map(|cue| format!("{cue:?}")).collect();
            cues.sort();
            cues
        }

        /// How often the glow goes on now: once or not at all.
        fn glows(&self) -> i32 {
            let glows = self.0.values().filter(|cue| cue.tag.ends_with("Glow"));
            let one = |cue: &Cue| match cue.kind {
                kepler_audio::Kind::Add => 1,
                kepler_audio::Kind::Remove => -1,
                kepler_audio::Kind::Execute => 0,
            };
            glows.map(one).sum()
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
                assert_eq!(ear.glows(), i32::from(glows(game)), "at {at}");
                assert!(
                    game.log()
                        .0
                        .iter()
                        .all(|(t, _)| t + WINDOW >= player.ticks())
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
        let news = show.heard();
        assert_eq!(news.len(), 1, "{news:?}");
        assert!(!news[0].is_taken_back);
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
            assert_eq!(told.glows(), i32::from(glows(player.game())), "at {tick}");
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
