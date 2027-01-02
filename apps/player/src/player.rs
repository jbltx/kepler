//! Plays a game: runs its ticks in time, and says what to draw in between.

use crate::{
    Result,
    clock::Clock,
    join::Server,
    live::{Link, Live, Then},
    peers::Peers,
    show::{Controls, Seen, Show},
};
use kepler_ecs::Entity;
use kepler_math::{Quat, Transform, Vec3};
use kepler_render::{Figure, Thing};
use kepler_replay::Game;
use std::{collections::BTreeMap, time::Duration};
use web_time::Instant;

/// The most ticks that a frame predicts, so that a player that fell behind the server catches up
/// over a few frames rather than in one long one. As [`kepler_client::Config::DEFAULT`].
const MOST_PREDICTED: u64 = kepler_client::Config::DEFAULT.most_ticks;
/// The most ticks that the player predicts past the newest snapshot. Past them the server is gone,
/// or far behind, and the player waits for it.
pub(crate) const WINDOW: u64 = kepler_client::Config::DEFAULT.window;
/// As [`Clock`], for the time that the others take between two snapshots.
const TICKS_PER_SECOND: f32 = 60.0;

type Input<S> = <<S as Show>::Game as Game>::Input;

pub struct Player<S: Show> {
    /// What shows, unless the run is shared: then the peers have the game, see [`shown`].
    game: S::Game,
    show: S,
    clock: Clock,
    /// `None` if the time since then doesn't count.
    last_frame: Option<Instant>,
    paused: bool,
    /// By the tick that applies them. Together with the game they give the same states again. In a
    /// run that a server owns, the person's own, from the newest snapshot on.
    inputs: BTreeMap<u64, Vec<Input<S>>>,
    /// Where all was at the tick before the last. The screen is up to one tick behind, because a
    /// position between two known ones is never wrong.
    before: BTreeMap<(Entity, u16), Transform>,
    now: Vec<Seen>,
    /// The host whose run this shows, if a host owns it.
    live: Option<Live<Input<S>>>,
    /// The server whose snapshots this shows, if a server owns the run.
    server: Option<Box<dyn Server<Input<S>>>>,
    /// The run that this player shares with others, if it does.
    peers: Option<Box<dyn Peers<S::Game>>>,
    /// Whether a snapshot of the server came.
    loaded: bool,
    /// The tick and state hash of each snapshot of the server that was restored, in that order.
    restored: Vec<(u64, u64)>,
    /// Whether another player started a new round since [`started_again`](Self::started_again),
    /// so the sounds of the last round must stop. Enter knows that itself.
    again: bool,
    /// Whether the game runs ahead of the server's snapshots with the person's own inputs, because
    /// the person drives.
    predicting: bool,
    /// The hash of each tick that the player predicted, from the newest snapshot on.
    predicted: BTreeMap<u64, u64>,
    /// How far each part of the own character is shown from where it is predicted, after a
    /// correction.
    offsets: BTreeMap<(Entity, u16), kepler_client::Offset>,
    /// While predicting, where the others are shown: slightly in the past, between the server's
    /// snapshots, never predicted. The own character is the only one that the person's inputs move
    /// at once, so a move that the server refuses never shows on the others.
    others: kepler_client::Delayed<Entity>,
    /// Where each character is at each tick that the player predicted, from the newest snapshot
    /// on. A snapshot that confirms a tick has these places.
    places: BTreeMap<u64, BTreeMap<Entity, [f32; 3]>>,
    /// The tick that the player predicted last, and the state before it. A second input in that
    /// tick runs it again, so that it shows on the next frame too.
    rewind: Option<(u64, Vec<u8>)>,
    /// Whether an input went to the tick of [`rewind`](Self::rewind), so that it runs again.
    rewind_due: bool,
    /// The newest snapshot of the server, to go back to when the person stops driving.
    snapshot: Option<Vec<u8>>,
    /// The server's snapshot corrected the prediction in this frame: where each part of the own
    /// character was shown before, and how far the correction moved it at that same tick.
    /// [`predict`](Self::predict) shows it.
    corrected: Option<Corrected>,
}

/// Who else has a part in the run that the player shows.
pub enum Owner<G: Game> {
    /// A host that sends each tick's inputs, such as `kepler play <project> --hub`. Only the page
    /// has a way to one yet.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Host(Box<dyn Link<G::Input>>),
    /// A server that sends snapshots, such as `kepler serve-game`.
    Server(Box<dyn Server<G::Input>>),
    /// Other players, who each run the game too.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))] // The page has no way to them yet.
    Peers(Box<dyn Peers<G>>),
}

/// The game to show: that of the `peers` in a shared run, else the player's own.
fn shown<'a, G: Game>(own: &'a G, peers: &'a Option<Box<dyn Peers<G>>>) -> &'a G {
    peers.as_deref().map_or(own, Peers::game)
}

/// What to draw in a frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picture {
    pub things: Vec<Thing>,
    /// Characters in their pose.
    pub figures: Vec<Figure>,
    /// Where the camera should look, if the game has an opinion.
    pub focus: Option<Vec3>,
    /// How what the camera looks at is turned.
    pub turned: Quat,
    /// Where each one that the camera keeps in the picture is drawn.
    pub framed: Vec<Vec3>,
    /// UI in the world, at points of the world.
    pub tags: Vec<kepler_ui::Tag>,
    /// Where each entity is drawn, by [`Entity::to_bits`](kepler_ecs::Entity::to_bits), for the
    /// sounds that a cue plays from it. See [`kepler_audio::Cue::from`].
    pub emitters: BTreeMap<u64, [f32; 3]>,
}

impl Picture {
    /// The camera of `controls` goes on for `elapsed` to what the picture shows: it follows the
    /// focus, turns as that does, and keeps in the picture what it frames.
    pub fn aim<G: Game>(&self, controls: &mut impl Controls<G>, elapsed: Duration) {
        if let Some(focus) = self.focus {
            controls.follow(focus, elapsed);
            controls.turn(self.turned);
        }
        controls.frame(&self.framed, elapsed);
    }

    /// The camera of `controls` moves for a frame that took `elapsed`. Its own controls act first:
    /// it must fit what it frames from where it looks in this frame, not in the last one.
    pub fn film<G: Game>(&self, controls: &mut impl Controls<G>, elapsed: Duration) {
        controls.drive(elapsed);
        self.aim(controls, elapsed);
    }
}

impl<S: Show> Player<S> {
    pub fn new(mut show: S) -> Self {
        let game = show.start();
        Self {
            now: show.see(&game),
            game,
            show,
            clock: Clock::default(),
            last_frame: None,
            paused: false,
            inputs: BTreeMap::new(),
            before: BTreeMap::new(),
            live: None,
            server: None,
            peers: None,
            loaded: false,
            again: false,
            restored: vec![],
            predicting: false,
            predicted: BTreeMap::new(),
            offsets: BTreeMap::new(),
            others: kepler_client::Delayed::default(),
            places: BTreeMap::new(),
            rewind: None,
            rewind_due: false,
            snapshot: None,
            corrected: None,
        }
    }

    /// Shows a run that somebody else owns, or plays its own without an owner.
    pub fn owned(mut show: S, owner: Option<Owner<S::Game>>) -> Self {
        match owner {
            Some(Owner::Host(link)) => Self::live(show, link),
            Some(Owner::Server(server)) => Self::joined(show, server),
            Some(Owner::Peers(peers)) => {
                // The seats are given already, so the picture is that of the seat's camera, also
                // while the run waits for its start.
                let (viewer, role) = peers.seat().unzip();
                show.seat(viewer, role.as_deref());
                Self {
                    now: vec![],
                    peers: Some(peers),
                    ..Self::new(show)
                }
                .seen()
            }
            None => Self::new(show),
        }
    }

    /// Shows the run of a server, from its snapshots.
    pub fn joined(show: S, server: Box<dyn Server<Input<S>>>) -> Self {
        Self {
            server: Some(server),
            ..Self::new(show)
        }
    }

    /// Shows the game as it is, without blending.
    fn seen(mut self) -> Self {
        self.before.clear();
        self.now = self.show.see(shown(&self.game, &self.peers));
        self
    }

    /// Whether others have a part in the run, so that its time isn't this player's alone: nobody
    /// pauses it, steps it or starts it again here.
    pub fn is_owned(&self) -> bool {
        self.live.is_some() || self.server.is_some() || self.peers.is_some()
    }

    /// The run that this player shares with others, if it does.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn peers(&self) -> Option<&dyn Peers<S::Game>> {
        self.peers.as_deref()
    }

    /// Shows the run of a host, from the state that it sends first.
    pub fn live(show: S, link: Box<dyn Link<Input<S>>>) -> Self {
        Self {
            live: Some(Live::new(link)),
            ..Self::new(show)
        }
    }

    /// Whether the state of the host came, if a host owns the run.
    #[cfg(test)]
    pub fn is_joined(&self) -> bool {
        self.live.as_ref().is_none_or(|live| live.is_joined)
    }

    /// Runs the ticks that are due in a frame at this time. Gives the time since the frame before,
    /// or nothing after a [`rest`](Self::rest).
    pub fn frame(&mut self, now: Instant) -> Result<Option<Duration>> {
        let last = self.last_frame.replace(now);
        let elapsed = last.map(|last| now.saturating_duration_since(last));
        self.advance(elapsed.unwrap_or_default())?;
        Ok(elapsed)
    }

    /// There are no frames for a while. The next one goes on from here, however long it takes.
    pub fn rest(&mut self) {
        self.last_frame = None;
    }

    /// Nobody can see a frame at this time, such as while another window covers this one. The
    /// others of a shared run would wait for this player, so that one goes on. Any other rests.
    pub fn hidden(&mut self, now: Instant) -> Result {
        if self.peers.is_some() {
            self.frame(now)?;
        } else {
            self.rest();
        }
        Ok(())
    }

    /// Runs the ticks that are due after this much time.
    pub(crate) fn advance(&mut self, elapsed: Duration) -> Result {
        if self.peers.is_some() {
            return self.share(elapsed, &mut |_| vec![]);
        }
        if self.live.is_some() {
            return self.follow(elapsed);
        }
        if self.server.is_some() {
            return self.mirror(elapsed);
        }
        if self.paused {
            return Ok(());
        }
        for _ in 0..self.clock.advance(elapsed) {
            self.tick()?;
        }
        Ok(())
    }

    fn tick(&mut self) -> Result {
        if self.ticks() == 0
            && !self.is_owned()
            && let Some(seat) = self.show.sit()
        {
            self.game.input(&seat).map_err(|e| e.to_string())?;
        }
        for input in self.inputs.get(&self.ticks()).into_iter().flatten() {
            self.game.input(input).map_err(|e| e.to_string())?;
        }
        self.game.tick()?;
        let before = self.now.drain(..);
        self.before = before.map(|seen| (seen.key, seen.thing.at)).collect();
        self.now = self.show.see(&self.game);
        Ok(())
    }

    /// One frame of a run shared with others: takes what they sent, runs the ticks that are due and
    /// sends the person's inputs. When a guess was wrong, each thing is shown where it was and
    /// moves to where it is a step a frame. `inputs` gives what the person does before a tick,
    /// for a script: a slow frame runs several ticks.
    pub(crate) fn share(
        &mut self,
        elapsed: Duration,
        inputs: &mut dyn FnMut(u64) -> Vec<Input<S>>,
    ) -> Result {
        let Some(peers) = &mut self.peers else {
            return Ok(());
        };
        peers.receive();
        let (viewer, role) = peers.seat().unzip();
        self.show.seat(viewer, role.as_deref());
        let due = self.clock.advance(elapsed.mul_f32(peers.pace()));
        for _ in 0..due {
            let Some(peers) = &mut self.peers else {
                break;
            };
            if peers.correct()? {
                // The same tick, as it should have been: what differs is the correction.
                let was = self.now.drain(..);
                let was = was.map(|seen| (seen.key, seen.thing.at.position));
                let was = was.collect();
                self.now = self.show.see(peers.game());
                self.correct(&Corrected { was, moved: None });
            }
            let Some(peers) = &mut self.peers else {
                break;
            };
            peers.input(inputs(peers.game().world().tick()));
            // A tick that waits shows the last one as it is, without blending to it again.
            self.before.clear();
            if peers.advance()? {
                let before = self.now.drain(..);
                self.before = before.map(|seen| (seen.key, seen.thing.at)).collect();
                self.now = self.show.see(peers.game());
            }
        }
        if let (Some(peers), true) = (&mut self.peers, due > 0) {
            peers.send();
        }
        self.settle();
        Ok(())
    }

    /// Takes in what the host sent, and runs the ticks that it ran. The clock only paces them.
    fn follow(&mut self, elapsed: Duration) -> Result {
        let Some(live) = &mut self.live else {
            return Ok(());
        };
        for heard in live.link.heard() {
            let live = self.live.as_mut().expect("a host");
            if let Then::Load(bytes, start) = live.hear(heard)? {
                self.load(&bytes, start.start, start.hash)?;
            }
        }
        let live = self.live.as_mut().expect("a host");
        // As with a server: the outcome and the camera are those of the seat.
        let (viewer, role) = live.seat.clone().unzip();
        self.show.seat(viewer, role.as_deref());
        let due = self.clock.advance(elapsed);
        let live = self.live.as_mut().expect("a host");
        for _ in 0..live.ticks(due) {
            let live = self.live.as_mut().expect("a host");
            let step = live.steps.pop_front().expect("as many as ticks");
            if step.tick != self.ticks() {
                let (want, have) = (step.tick, self.ticks());
                return Err(
                    format!("the host sent tick {want}, and this page is at {have}").into(),
                );
            }
            // Not kept: the host has the journal.
            for input in &step.inputs {
                self.game.input(input).map_err(|e| e.to_string())?;
                if self.show.is_again(input) {
                    self.show.forget();
                    self.again = true;
                    // Nobody slides from where the last round left them.
                    self.now.clear();
                }
            }
            self.tick()?;
            let hash = self.hash()?;
            if hash != step.hash {
                return Err(format!(
                    "tick {}: the host has the state hash {:016x}, and this page {hash:016x}. The \
                     page shows another run, so it stops",
                    step.tick, step.hash
                )
                .into());
            }
        }
        let live = self.live.as_mut().expect("a host");
        if live.is_over() {
            let why = live.over.clone().unwrap_or_default();
            let (tick, hash) = (self.ticks(), self.hash()?);
            let live = self.live.as_mut().expect("a host");
            live.link.ended(tick, hash, &why);
        }
        Ok(())
    }

    /// Shows the newest snapshot of the server. While the person drives, runs the game ahead of it
    /// with the person's own inputs. Else the clock only blends from the one before.
    fn mirror(&mut self, elapsed: Duration) -> Result {
        let Some(server) = &mut self.server else {
            return Ok(());
        };
        let newest = server.newest();
        let ahead = server.ahead();
        // The person's own outcome is the seat's, and nobody's while they watch.
        let seat = server.seat();
        let viewer = if server.watches() {
            None
        } else {
            Some(seat.as_ref().map_or(0, |(player, _)| *player))
        };
        let role = seat.as_ref().map(|(_, role)| role.as_str());
        self.show.seat(viewer, role.filter(|_| viewer.is_some()));
        let was_predicting = self.predicting;
        self.predicting = ahead.is_some() && (self.loaded || newest.is_some());
        if was_predicting && !self.predicting {
            // The person watches now: what was predicted of their inputs is over.
            self.inputs.clear();
            self.predicted.clear();
            self.offsets.clear();
            self.others.clear();
            self.places.clear();
            self.rewind = None;
            self.rewind_due = false;
            self.corrected = None;
            // What was shown was the guess, so the server's state doesn't blend from it. The show
            // goes back too: the server's state is older than what the show remembers, such as
            // a predicted hit.
            self.now.clear();
            self.show.rewind();
            // The WATCH can come on a frame without a snapshot: show the server's state, not
            // the guess.
            if newest.is_none()
                && let Some(state) = self.snapshot.take()
            {
                self.show_again(&state)?;
                self.snapshot = Some(state);
            }
        }
        // The person drives now, and the game holds the server's newest state: the others start
        // there.
        if !was_predicting && self.predicting && newest.is_none() {
            self.others.snapshot(self.ticks(), self.places_now());
        }
        let due = self.clock.advance(elapsed);
        // A tick went by without a new one: show it as it is, without blending.
        if due > 0 || self.predicting {
            self.before.clear();
        }
        if self.predicting {
            self.others
                .advance(elapsed.as_secs_f32() * TICKS_PER_SECOND);
        }
        if let Some(state) = newest {
            self.restore(&state)?;
            self.snapshot = Some(state);
        }
        if let (true, Some(ahead)) = (self.predicting, ahead) {
            self.predict(ahead)?;
        }
        Ok(())
    }

    /// The newest snapshot of the server. While predicting: if the game predicted that state, it
    /// goes on. Else it loads it and runs the person's inputs since then again, and the own
    /// character is shown where it was and moves to where it is a step a frame.
    fn restore(&mut self, state: &[u8]) -> Result {
        if self.predicting
            && let Some(hash) = kepler_client::snapshot_hash(state)
            && let Some(tick) = self
                .predicted
                .iter()
                .find_map(|(tick, have)| (*have == hash).then_some(*tick))
        {
            self.restored.push((tick, hash));
            if let Some(places) = self.places.remove(&tick) {
                self.others.snapshot(tick, places);
            }
            self.forget_before(tick);
            self.show.confirmed(&mut self.game, tick);
            return Ok(());
        }
        // Where each part of the own character was predicted, to show it there after the
        // correction. The others are the server's anyway.
        let focus = self.focus();
        // Where the character was predicted at the tick that the player runs to again, to measure
        // the correction there: what it goes on to do on this frame's new ticks is no correction.
        let from = focus.and_then(|focus| self.places_now().get(&focus).copied());
        let was: BTreeMap<_, _> = if self.predicting && self.loaded {
            self.now
                .iter()
                .filter(|seen| Some(seen.key.0) == focus)
                .map(|seen| (seen.key, seen.thing.at.position))
                .collect()
        } else {
            BTreeMap::new()
        };
        let to = self.ticks();
        self.game.world_mut().load(state)?;
        self.show.loaded(&mut self.game);
        self.game.check()?;
        let (tick, hash) = (self.ticks(), self.hash()?);
        self.restored.push((tick, hash));
        self.predicted.clear();
        self.predicted.insert(tick, hash);
        self.places.clear();
        self.forget_before(tick);
        self.rewind = None;
        if self.predicting {
            self.others.snapshot(tick, self.places_now());
            while self.ticks() < to {
                self.predict_tick()?;
            }
            self.rewind_due = false;
        }
        // The first state, or a new round: what showed before is another game's, or the last
        // round's, as a restart is for the live path.
        if !self.loaded || self.show.is_new_round(&self.game) {
            self.loaded = true;
            self.show.forget();
            // The new world never removes the loops of the last one.
            self.again = true;
            // Nobody slides from where the last round left them.
            self.now.clear();
        }
        if !self.predicting {
            let before = self.now.drain(..);
            self.before = before.map(|seen| (seen.key, seen.thing.at)).collect();
            self.clock = Clock::default();
        }
        if self.predicting {
            // `predict` shows it, once in the frame: the others' way on the screen goes on from the
            // frame before.
            // A snapshot newer than the prediction runs nothing again: its place is at another tick
            // than `from`, and the way between them is no correction.
            let moved = if self.ticks() == to {
                let now = focus.and_then(|focus| self.places_now().get(&focus).copied());
                from.zip(now)
                    .map(|(from, now)| std::array::from_fn(|i| from[i] - now[i]))
            } else {
                Some([0.0; 3])
            };
            self.corrected = Some(Corrected { was, moved });
        } else {
            self.now = self.see();
            self.correct(&Corrected::default());
        }
        Ok(())
    }

    /// Shows each part of the own character where it was before the correction that the game shows
    /// now, and moves it to where it is a step a frame.
    fn correct(&mut self, corrected: &Corrected) {
        let smoothing = kepler_client::Smoothing::DEFAULT;
        let was = &corrected.was;
        let mut offsets = std::mem::take(&mut self.offsets);
        // Something new, or gone, has no place to be shown from.
        offsets.retain(|key, _| was.contains_key(key));
        for seen in &self.now {
            if let Some(was) = was.get(&seen.key) {
                let offset = offsets.entry(seen.key).or_default();
                match corrected.moved {
                    // Measured at one tick: the ticks that ran since move it as they should.
                    Some(moved) => offset.correct(&smoothing, moved, [0.0; 3]),
                    // A show without places: what was shown against what is predicted now.
                    None => offset.correct(&smoothing, array(*was), array(seen.thing.at.position)),
                }
            }
        }
        offsets.retain(|_, offset| *offset != kepler_client::Offset::default());
        self.offsets = offsets;
    }

    /// The server's state again, which it already restored, without what was predicted.
    fn show_again(&mut self, state: &[u8]) -> Result {
        self.game.world_mut().load(state)?;
        self.show.loaded(&mut self.game);
        self.game.check()?;
        self.rewind = None;
        self.before.clear();
        self.now = self.show.see(&self.game);
        self.clock = Clock::default();
        Ok(())
    }

    /// Runs the game up to the tick that an input sent now arrives in time for, or one past it if
    /// an input waits there, so that the person sees it on the next frame. Never further: an input
    /// on each frame, faster than the ticks, must not make the game run faster than the server.
    /// An input for the tick that ran last runs it again.
    fn predict(&mut self, ahead: u64) -> Result {
        let mut ran = 0;
        if std::mem::take(&mut self.rewind_due)
            && let Some((tick, state)) = self.rewind.take()
        {
            self.game.world_mut().load(&state)?;
            self.game.check()?;
            debug_assert_eq!(self.ticks(), tick);
            self.predict_tick()?;
            ran += 1;
        }
        let next = self.ticks();
        let last_input = self.inputs.keys().next_back().map_or(0, |tick| tick + 1);
        let target = ahead.max(last_input).min(ahead.saturating_add(1));
        let confirmed = self.predicted.keys().next().copied().unwrap_or(next);
        let target = target.min(confirmed.saturating_add(WINDOW));
        while self.ticks() < target && ran < MOST_PREDICTED {
            self.predict_tick()?;
            ran += 1;
        }
        let corrected = self.corrected.take();
        if ran > 0 || corrected.is_some() {
            self.now = self.see();
        }
        if let Some(corrected) = corrected {
            self.correct(&corrected);
        }
        self.settle();
        Ok(())
    }

    /// Shows a step of what is left of each correction. Once a frame.
    fn settle(&mut self) {
        for offset in self.offsets.values_mut() {
            offset.frame(&kepler_client::Smoothing::DEFAULT);
        }
        self.offsets
            .retain(|_, offset| *offset != kepler_client::Offset::default());
    }

    /// One tick with the person's inputs for it, and its hash.
    fn predict_tick(&mut self) -> Result {
        let tick = self.ticks();
        self.rewind = Some((tick, self.game.world().save()?));
        for input in self.inputs.get(&tick).into_iter().flatten() {
            // The server refuses what the game refuses, so the prediction stays right.
            let _ = self.game.input(input);
            if self.show.is_again(input) {
                self.show.forget();
                // Nobody slides from where the last round left them.
                self.now.clear();
            }
        }
        self.game.tick()?;
        self.predicted.insert(tick + 1, self.hash()?);
        self.places.insert(tick + 1, self.places_now());
        Ok(())
    }

    /// What there is to see now. While predicting, the others turn and walk on the way that they
    /// are shown on, where the server had them, so that a move that the server refuses never shows
    /// on them: not in their place, and not in where they face.
    fn see(&mut self) -> Vec<Seen> {
        if !self.predicting {
            return self.show.see(&self.game);
        }
        let focus = self.focus();
        let shown = (self.places_now().into_keys())
            .filter(|entity| Some(*entity) != focus)
            .filter_map(|entity| {
                let [x, y, z] = self.others.at(&entity)?;
                let [dx, dy, dz] = self.others.velocity(&entity)?;
                let place = crate::show::Place {
                    at: Vec3::new(x, y, z),
                    per_tick: Vec3::new(dx, dy, dz),
                };
                Some((entity, place))
            })
            .collect();
        self.show.see_shown(&self.game, &shown)
    }

    /// Where each character is in the game now.
    fn places_now(&self) -> BTreeMap<Entity, [f32; 3]> {
        let places = self.show.places(&self.game).into_iter();
        places.map(|(entity, at)| (entity, array(at))).collect()
    }

    /// The entity of the own character, which the camera follows.
    fn focus(&self) -> Option<Entity> {
        self.now
            .iter()
            .find(|seen| seen.is_focus)
            .map(|seen| seen.key.0)
    }

    /// The server's snapshot of `tick` came: what is older is settled.
    fn forget_before(&mut self, tick: u64) {
        self.inputs = self.inputs.split_off(&tick);
        self.predicted = self.predicted.split_off(&tick);
        self.places = self.places.split_off(&tick);
    }

    /// The state of the host, at the tick where it goes on.
    fn load(&mut self, bytes: &[u8], tick: u64, hash: u64) -> Result {
        self.game.world_mut().load(bytes)?;
        self.show.loaded(&mut self.game);
        self.game.check()?;
        let have = self.hash()?;
        if have != hash || self.ticks() != tick {
            let ticks = self.ticks();
            return Err(format!(
                "the host sent tick {tick} with the state hash {hash:016x}, and this page has tick \
                 {ticks} with {have:016x}"
            )
            .into());
        }
        self.inputs.clear();
        self.before.clear();
        self.now = self.show.see(&self.game);
        self.rest();
        Ok(())
    }

    /// Pauses, and runs one tick. The host owns the time of a live run.
    pub fn step(&mut self) -> Result {
        if self.is_owned() {
            return Ok(());
        }
        self.paused = true;
        self.tick()
    }

    pub fn pause_or_go_on(&mut self) {
        if self.is_owned() {
            return;
        }
        self.paused = !self.paused;
        if !self.paused {
            // A pause shows the last tick. So go on from there, and not from a bit before it.
            self.clock.hurry();
            self.rest();
        }
    }

    /// Goes back to the first tick. A pause stays. In a run that a host owns, the host starts the
    /// game again at its tick, if the game can.
    pub fn restart(&mut self) {
        if self.is_owned() {
            if let Some(again) = self.show.again() {
                self.input(vec![again]);
            }
            return;
        }
        self.game = self.show.start();
        self.now = self.show.see(&self.game);
        self.before.clear();
        self.inputs.clear();
        self.clock = Clock::default();
        self.rest();
    }

    /// What the person holds now, such as the keys that are down. Nothing goes to a server again:
    /// the server of a project holds the last input of each player until the next one.
    pub fn hold(&mut self, _held: Vec<Input<S>>) {}

    /// The next tick applies them.
    pub fn input(&mut self, inputs: Vec<Input<S>>) {
        if let Some(peers) = &mut self.peers {
            peers.input(inputs);
            return;
        }
        if let Some(live) = &mut self.live {
            if !inputs.is_empty() && live.over.is_none() {
                live.link.send(inputs);
            }
            return;
        }
        if let Some(server) = &mut self.server {
            if !inputs.is_empty() && server.over().is_none() {
                // While predicting, they go to the tick that the game ran last, if the server
                // takes them that early, and into the game's own run: that tick runs again.
                let next = self.game.world().tick();
                let last = self.rewind.as_ref().map(|(tick, _)| *tick);
                let at = self
                    .predicting
                    .then(|| last.filter(|tick| tick + 1 == next).unwrap_or(next));
                let sent = server.send(inputs.clone(), at);
                if let (Some(tick), true) = (sent, self.predicting) {
                    self.inputs.entry(tick).or_default().extend(inputs);
                    if tick < next {
                        self.rewind_due = true;
                    }
                }
            }
            return;
        }
        if !inputs.is_empty() {
            let tick = self.ticks();
            self.inputs.entry(tick).or_default().extend(inputs);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// What shows the game, to read.
    #[cfg(test)]
    pub fn show(&self) -> &S {
        &self.show
    }

    /// The game as the last tick left it, to read.
    #[cfg(test)]
    pub fn game(&self) -> &S::Game {
        shown(&self.game, &self.peers)
    }

    pub fn ticks(&self) -> u64 {
        shown(&self.game, &self.peers).world().tick()
    }

    pub fn hash(&self) -> Result<u64> {
        Ok(shown(&self.game, &self.peers).world().hash()?)
    }

    /// The player's number and role that the server or the host gave the person, once it gave
    /// them, or that the peers gave out.
    pub fn seat(&self) -> Option<(u32, String)> {
        if let Some(peers) = &self.peers {
            return peers.seat();
        }
        if let Some(live) = &self.live {
            return live.seat.clone();
        }
        self.server.as_ref()?.seat()
    }

    /// Whether the person only watches the run of others: they gave them no seat.
    pub fn watches(&self) -> bool {
        if let Some(peers) = &self.peers {
            return peers.seat().is_none();
        }
        match (&self.live, &self.server) {
            (Some(live), _) => live.seat.is_none(),
            (None, Some(server)) => server.watches(),
            (None, None) => false,
        }
    }

    /// Whether a server owns the run, so that it has [`restored`](Self::restored) hashes.
    pub fn has_server(&self) -> bool {
        self.server.is_some()
    }

    /// The tick and state hash of each snapshot of the server that was restored, for `kepler
    /// replay check --hashes`.
    pub fn restored(&self) -> &[(u64, u64)] {
        &self.restored
    }

    /// All ticks since the start, as a replay file. It plays them again, because a hash in each live
    /// tick would cost everybody who never saves one. Of a shared run, those whose inputs all came.
    pub fn replay(&self) -> Result<Vec<u8>> {
        let (inputs, ticks, hash) = match &self.peers {
            Some(peers) => {
                let run = peers.confirmed();
                (run.inputs, run.ticks, run.hash)
            }
            None if self.is_owned() => {
                return Err("the host writes the replay of a live run".into());
            }
            // Those of the current tick come later: the next tick applies them.
            None => (&self.inputs, self.ticks(), self.hash()?),
        };
        if ticks == 0 && self.peers.is_some() {
            return Err("the run hasn't started, so there is no replay".into());
        }
        let replay = self.show.replay(inputs, ticks);
        let (bytes, end) = replay.ok_or("this game writes no replay")??;
        if end != hash {
            return Err("the run is another one when it plays again, so there is no replay".into());
        }
        Ok(bytes)
    }

    pub fn status(&self) -> String {
        let status = self.run_status();
        match self.round_end() {
            Some(end) => format!("{status} | {end}"),
            None => status,
        }
    }

    fn run_status(&self) -> String {
        if let Some(peers) = &self.peers {
            let status = self.show.status(peers.game());
            return match self.notice() {
                Some((what, why)) => format!("{status} | {what}: {why}"),
                None => status,
            };
        }
        if let Some(server) = &self.server {
            return match server.over() {
                Some(why) => format!("{} | {why}", self.show.status(&self.game)),
                None if !self.loaded => "waiting for the server".into(),
                None => self.show.status(&self.game),
            };
        }
        match &self.live {
            Some(live) if !live.is_joined => "waiting for the host".into(),
            Some(Live {
                over: Some(why), ..
            }) => format!("{} | {why}", self.show.status(&self.game)),
            _ => self.show.status(&self.game),
        }
    }

    /// What a shared run has to say to the person: whom it waits for, or why it stopped.
    fn notice(&self) -> Option<(String, String)> {
        let peers = self.peers.as_deref()?;
        if let Some(why) = peers.over() {
            return Some(("the run stopped".into(), why));
        }
        let what = format!("waiting for {}", peers.waits_for()?);
        let why = if peers.confirmed().ticks == 0 {
            "the run starts once everybody is here"
        } else {
            "the run goes on once it hears from them"
        };
        Some((what, why.into()))
    }

    /// Once the round ended, its result and what starts the next one. The game's own screens can't
    /// know who drives a run that a server owns, so this says it: also to a player that joined
    /// after the end. `None` once the run itself is over, because nothing starts a round then.
    pub fn round_end(&self) -> Option<String> {
        let (result, next) = self.end()?;
        Some(format!("{result} · {next}"))
    }

    /// The result of the round, and what starts the next one.
    fn end(&self) -> Option<(String, &'static str)> {
        if self.peers.is_some() {
            // The project's own screens say it, and nobody here starts a round for the others.
            return None;
        }
        let result = self.show.result(&self.game)?;
        let over = match (&self.live, &self.server) {
            (Some(live), _) => !live.is_joined || live.over.is_some(),
            (_, Some(server)) => !self.loaded || server.over().is_some(),
            _ => false,
        };
        if over {
            return None;
        }
        let next = if self.server.as_ref().is_some_and(|server| server.watches()) {
            WAITING
        } else {
            NEW_ROUND
        };
        Some((result, next))
    }

    /// Whether the show forgot the last round since the last call, without Enter: a host or a
    /// server started a new one. Then the sounds that still play are the last round's.
    pub fn started_again(&mut self) -> bool {
        std::mem::take(&mut self.again)
    }

    /// The cues since the last call, for the sounds.
    pub fn heard(&mut self) -> Vec<crate::cues::Told> {
        self.show.heard()
    }

    /// What the screens show now. In a run that another program owns, the end of a round is
    /// [`round_end`](Self::round_end)'s: the game's screen would tell one who watches that Enter
    /// starts again.
    pub fn values(&self) -> kepler_ui::Values {
        let mut values = self.show.values(shown(&self.game, &self.peers));
        if (self.live.is_some() || self.server.is_some()) && self.show.result(&self.game).is_some()
        {
            values.set_flag("won", false);
            values.set_flag("lost", false);
        }
        values
    }

    /// What to draw now.
    pub fn picture(&self) -> Picture {
        let part = if self.paused { 1.0 } else { self.clock.part() };
        let mut picture = Picture::default();
        let focus = self.focus();
        // Where the others are in the predicted game, to show them where the server had them.
        let here = if self.predicting {
            self.places_now()
        } else {
            BTreeMap::new()
        };
        for seen in &self.now {
            let mut thing = seen.thing;
            // The entity itself, which a part that is new moves with.
            let whole = (seen.key.0, 0);
            if let Some(before) = self.before.get(&seen.key) {
                thing.at = blend(*before, thing.at, part);
            } else if let Some(before) = self.before.get(&whole)
                && let Some(now) = self.now.iter().find(|s| s.key == whole)
            {
                let now = now.thing.at;
                thing.at.position += blend(*before, now, part).position - now.position;
            }
            // A correction shows a step a frame.
            let offset = self.offsets.get(&seen.key);
            if let Some(offset) = offset.or_else(|| self.offsets.get(&whole)) {
                let [x, y, z] = offset.shown(array(thing.at.position));
                thing.at.position = Vec3::new(x, y, z);
            }
            // Each part of another one moves with it, such as its bars.
            let entity = seen.key.0;
            if Some(entity) != focus
                && let (Some(&[x, y, z]), Some(was)) = (here.get(&entity), self.others.at(&entity))
            {
                thing.at.position += Vec3::new(was[0] - x, was[1] - y, was[2] - z);
            }
            picture
                .emitters
                .entry(entity.to_bits())
                .or_insert_with(|| array(thing.at.position));
            if seen.is_focus {
                picture.focus = Some(thing.at.position);
                picture.turned = thing.at.rotation;
            }
            if seen.framed {
                picture.framed.push(thing.at.position);
            }
            picture
                .tags
                .extend(seen.tags.iter().map(|tag| kepler_ui::Tag {
                    at: thing.at.position + tag.at,
                    ..tag.clone()
                }));
            if let Some(posed) = &seen.figure {
                picture.figures.extend(posed.figures(thing.at, part));
                continue;
            }
            picture.things.push(thing);
        }
        // A cue of one that nothing draws still plays from where it is.
        for (entity, at) in self.show.emitters(shown(&self.game, &self.peers)) {
            (picture.emitters.entry(entity.to_bits())).or_insert_with(|| array(at));
        }
        if self.is_owned()
            && let (Some(focus), Some((result, next))) = (picture.focus, self.end())
        {
            picture.tags.push(end_tag(focus, &result, next));
        }
        if let Some((what, why)) = self.notice() {
            // Who watches may look at nothing: then it shows at the edge.
            let at = picture.focus.unwrap_or(Vec3::ZERO);
            picture.tags.push(end_tag(at, &what, &why));
        }
        picture
    }
}

/// What starts the next round, for the one who drives and for one who watches. The server doesn't
/// say who drives yet.
pub const NEW_ROUND: &str = "Enter: new round";
pub const WAITING: &str = "waiting for the driver to start a new round";

/// The end of a round over what the camera follows, as large as the game's own screen for it, or
/// what a shared run has to say.
/// It stays on the frame.
fn end_tag(at: Vec3, result: &str, next: &str) -> kepler_ui::Tag {
    use kepler_ui::{Align, Color, Direction, Shown, ShownContent, WHITE};
    let shown = Shown {
        padding: 28.0,
        background: Some(Color([24, 26, 34, 208])),
        content: ShownContent::Boxes {
            direction: Direction::Column,
            gap: 10.0,
            align: Align::Center,
            justify: Align::Start,
            children: vec![
                Shown::text(result, 64.0, WHITE),
                Shown::text(next, 22.0, WHITE),
            ],
        },
        ..Shown::text("", 0.0, WHITE)
    };
    kepler_ui::Tag {
        at,
        lift: 0.0,
        wrap: 640.0,
        shown,
        edges: kepler_ui::Edges::Clamp { margin: 12.0 },
        occlusion: kepler_ui::Occlusion::Ignore,
    }
}

/// A correction of the own character by a snapshot of the server.
#[derive(Default)]
struct Corrected {
    /// Where each part of the character was shown before.
    was: BTreeMap<(Entity, u16), Vec3>,
    /// How far the correction moved the character, from where it was predicted to where it is, at
    /// the same tick. `None` if the show doesn't say where the character is.
    moved: Option<[f32; 3]>,
}

fn array(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// `part` goes from 0 for `a` to 1 for `b`.
fn blend(a: Transform, b: Transform, part: f32) -> Transform {
    let (p, q) = (a.rotation, b.rotation);
    // Two opposite quaternions are the same rotation. Take the one on the short way.
    let near = p.x * q.x + p.y * q.y + p.z * q.z + p.w * q.w >= 0.0;
    let q_part = if near { part } else { -part };
    let mix = |p: f32, q: f32| p * (1.0 - part) + q * q_part;
    Transform {
        position: a.position.lerp(b.position, part),
        rotation: Quat {
            x: mix(p.x, q.x),
            y: mix(p.y, q.y),
            z: mix(p.z, q.z),
            w: mix(p.w, q.w),
        }
        .normalized(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        orbit::Orbit,
        scene::{Pile, Scene, Throw},
        show::Controls,
    };
    use kepler_math::Vec3;
    use kepler_render::{Canvas, Gpu, Renderer};
    use std::{f32::consts::PI, io::Write};

    const TICKS: u64 = 600;
    const BODIES: u16 = 60;

    fn pile(bodies: u16) -> Player<Pile> {
        Player::new(Pile { bodies })
    }

    fn ball(i: u16) -> Throw {
        Throw {
            from: Vec3::new(f32::from(i) - 5.0, 3.0, 20.0),
            velocity: Vec3::Z * -25.0,
        }
    }

    /// Plays to tick 600 and looks at each frame. The frames take turns with these lengths.
    fn play(
        inputs: &BTreeMap<u64, Vec<Throw>>,
        frames: &[Duration],
        mut look: impl FnMut(&Player<Pile>),
    ) -> u64 {
        let mut player = pile(BODIES);
        player.inputs.clone_from(inputs);
        for frame in frames.iter().cycle() {
            for _ in 0..player.clock.advance(*frame) {
                // The last frame may have more ticks than we want.
                if player.ticks() == TICKS {
                    return player.hash().unwrap();
                }
                player.tick().unwrap();
            }
            look(&player);
        }
        unreachable!("the frames go on forever")
    }

    #[test]
    fn the_frame_rate_does_not_change_the_state() {
        // Somebody plays, and throws a ball in some frames.
        let mut live = pile(BODIES);
        for frame in 0_u16.. {
            if frame % 100 == 30 {
                live.input(vec![ball(frame / 100)]);
            }
            live.advance(Duration::from_micros(6944)).unwrap();
            live.picture();
            if live.ticks() == TICKS {
                break;
            }
        }
        let want = live.hash().unwrap();
        let inputs = live.inputs;
        assert!(inputs.len() > 5);

        let mut alone = Scene::new(BODIES);
        for tick in 0..TICKS {
            for throw in inputs.get(&tick).into_iter().flatten() {
                alone.input(throw).unwrap();
            }
            alone.tick().unwrap();
        }
        assert_eq!(alone.world().hash().unwrap(), want, "without any frames");
        let ms = Duration::from_millis;
        for frames in [
            &[ms(33)][..],
            &[ms(16), ms(17)],
            &[ms(8)],
            &[ms(1), ms(70), ms(500), ms(0)],
        ] {
            let hash = play(&inputs, frames, |player| {
                player.picture();
            });
            assert_eq!(hash, want, "{frames:?}");
        }
        // The test would also pass if inputs did nothing.
        assert_ne!(play(&BTreeMap::new(), &[ms(16)], |_| ()), want);

        match pollster::block_on(Gpu::new()) {
            Ok(gpu) => {
                let canvas = Canvas::new(&gpu, [64, 64]);
                let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
                let view = Orbit::new(BODIES).view();
                let hash = play(&inputs, &[ms(33)], |player| {
                    renderer.draw(&gpu, &canvas.frame(), &view, &player.picture().things);
                });
                gpu.wait().unwrap();
                assert_eq!(hash, want, "with a picture for each frame");
            }
            // `eprintln!` would be hidden, because the test passes.
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "SKIPPED the part that draws: {e}");
            }
        }
    }

    /// The height of the only ball.
    fn height(player: &Player<Pile>) -> f32 {
        let things = player.picture().things;
        assert_eq!(things.len(), 2, "the floor and a ball");
        things[1].at.position.y
    }

    #[test]
    fn a_frame_between_two_ticks_is_between_them() {
        let mut player = pile(0);
        player.input(vec![Throw {
            from: Vec3::Y * 50.0,
            velocity: Vec3::Y * -60.0,
        }]);
        let quarter = Duration::from_nanos(1_000_000_000 / 240 + 1);
        // The first tick makes the ball, so it takes two to have a way.
        for _ in 0..8 {
            player.advance(quarter).unwrap();
        }
        assert_eq!(player.ticks(), 2);
        let mut last = height(&player);
        for _ in 0..12 {
            player.advance(quarter).unwrap();
            let next = height(&player);
            let way = last - next;
            // It falls about 1 m a tick, so a quarter of that a frame.
            assert!((0.24..0.27).contains(&way), "{way}");
            last = next;
        }
    }

    #[test]
    fn a_new_part_moves_with_its_entity_from_its_first_frame() {
        let mut player = pile(0);
        player.input(vec![Throw {
            from: Vec3::Y * 50.0,
            velocity: Vec3::Y * -60.0,
        }]);
        let tick = Duration::from_secs(1) / 60;
        player.advance(tick * 4 + tick / 2).unwrap();
        // It appeared in the last tick, a metre over the ball.
        let ball = player.now[1].clone();
        let mut mark = Seen::thing(ball.key.0, 1, ball.thing);
        mark.thing.at.position += Vec3::Y;
        player.now.push(mark);
        let over = |player: &Player<Pile>| {
            let things = player.picture().things;
            things[2].at.position.y - things[1].at.position.y
        };
        let shown = player.picture().things[1].at.position.y;
        assert!(shown - ball.thing.at.position.y > 0.2, "between two ticks");
        assert!((over(&player) - 1.0).abs() < 1e-4, "{}", over(&player));

        // And with a correction of the entity that began before.
        let mut offset = kepler_client::Offset::default();
        let smoothing = kepler_client::Smoothing::DEFAULT;
        offset.correct(&smoothing, [0.3, 0.0, 0.0], [0.0; 3]);
        player.offsets.insert(ball.key, offset);
        let things = player.picture().things;
        let [ball, mark] = [1, 2].map(|i| things[i].at.position.x);
        assert!(ball > 0.1 && (ball - mark).abs() < 1e-4, "{ball} {mark}");
    }

    #[test]
    fn a_pause_shows_the_last_tick_and_goes_on_from_there() {
        let mut player = pile(0);
        player.input(vec![Throw {
            from: Vec3::Y * 50.0,
            velocity: Vec3::Y * -60.0,
        }]);
        let tick = Duration::from_secs(1) / 60;
        player.advance(tick * 4 + tick / 2).unwrap();
        let (ticks, moving) = (player.ticks(), height(&player));
        player.pause_or_go_on();
        let paused = height(&player);
        assert!(paused < moving);
        player.advance(tick * 3).unwrap();
        assert_eq!((player.ticks(), height(&player)), (ticks, paused));
        player.step().unwrap();
        assert_eq!(player.ticks(), ticks + 1);
        let stepped = height(&player);
        assert!(stepped < paused - 0.9);
        player.pause_or_go_on();
        player.advance(Duration::ZERO).unwrap();
        assert!((height(&player) - stepped).abs() < 1e-4, "no step back");
    }

    #[test]
    fn time_without_frames_does_not_count() {
        let mut now = Instant::now();
        let mut player = pile(0);
        player.input(vec![Throw {
            from: Vec3::Y * 90.0,
            velocity: Vec3::Y * -60.0,
        }]);
        let frame = Duration::from_millis(10);
        for _ in 0..10 {
            now += frame;
            player.frame(now).unwrap();
        }
        // Shorter than a slow frame, longer than one, and a night.
        for long in [40, 300, 30_000_000].map(Duration::from_millis) {
            // Nobody can see the window.
            let (ticks, seen) = (player.ticks(), height(&player));
            player.rest();
            now += long;
            assert_eq!(player.frame(now).unwrap(), None);
            assert_eq!((player.ticks(), height(&player)), (ticks, seen), "{long:?}");
            now += frame;
            assert_eq!(player.frame(now).unwrap(), Some(frame));
            // It falls about 1 m a tick.
            let way = seen - height(&player);
            assert!((0.5..0.8).contains(&way), "{long:?}: {way}");

            // Paused, with a frame at its start and one when the mouse moves.
            player.pause_or_go_on();
            player.frame(now + frame).unwrap();
            player.frame(now + long / 2).unwrap();
            let (ticks, seen) = (player.ticks(), height(&player));
            player.pause_or_go_on();
            now += long;
            assert_eq!(player.frame(now).unwrap(), None);
            assert_eq!(player.ticks(), ticks + 1, "{long:?}");
            assert!((height(&player) - seen).abs() < 1e-4, "{long:?}");
            now += frame;
            player.frame(now).unwrap();
            let way = seen - height(&player);
            assert!((0.5..0.8).contains(&way), "{long:?}: {way}");
        }
        // The system stopped us without a word.
        let (ticks, seen) = (player.ticks(), height(&player));
        now += Duration::from_secs(30);
        player.frame(now).unwrap();
        assert_eq!(player.ticks(), ticks + 1);
        assert!(seen - height(&player) < 1.2);
    }

    #[test]
    fn a_restart_gives_the_first_tick_again() {
        let mut player = pile(BODIES);
        let (hash, things) = (player.hash().unwrap(), player.picture());
        player.input(vec![ball(1)]);
        player.advance(Duration::from_millis(70)).unwrap();
        assert_ne!(player.hash().unwrap(), hash);
        player.restart();
        assert_eq!(player.hash().unwrap(), hash);
        // Nothing slides back from where it was, and the ball isn't thrown again.
        assert_eq!(player.picture(), things);
        assert!(player.inputs.is_empty());
    }

    #[test]
    fn a_rotation_takes_the_short_way() {
        let turn = |angle| Transform {
            rotation: Quat::from_axis_angle(Vec3::Y, angle),
            ..Transform::default()
        };
        let mut to = turn(PI - 0.1);
        to.rotation = to.rotation * turn(0.2).rotation;
        let q = to.rotation;
        // The same rotation, written the other way.
        let same = Transform {
            rotation: Quat {
                x: -q.x,
                y: -q.y,
                z: -q.z,
                w: -q.w,
            },
            ..to
        };
        for to in [to, same] {
            let x = blend(turn(PI - 0.1), to, 0.5).rotation.rotate(Vec3::X);
            assert!((x + Vec3::X).length() < 1e-3, "{x:?}");
        }
    }

    /// A page that joins a server shows its own keys to everybody, also to those who watch. Enter
    /// starts nothing there, so the page must not promise it.
    #[test]
    fn the_page_that_joins_promises_no_new_start() {
        let page = include_str!("../web/index.html");
        let (_, own) = page.split_once("const own = ").expect("the page's keys");
        let (owned, alone) = own.split_once(": (text").expect("those without an owner");
        assert!(!owned.contains("Enter"), "{owned}");
        assert!(alone.contains("Enter start again"), "{alone}");
    }
}
