//! Time that passed between a save and a load (UGAS §14.5).

use super::{
    Digits, PeriodicState, Reason, Record, Refused, Resumed, Snapshot, check, check_provenance,
    document::MAX_COUNT, in_document_order, last_handle, refuse, timers,
};
use crate::EffectId;
use crate::content::{Config, Content, EffectDef};
use crate::time::Time;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The executions of one effect that didn't happen, because no world was running.
#[derive(Clone, Debug, PartialEq)]
pub struct MissedExecutions {
    /// The effect, as it was in the document before.
    pub record: Record,
    /// Seconds after the save.
    pub first_at: f64,
    /// Seconds from one to the next.
    pub period: f64,
    pub count: u64,
    /// Whether the first one is the execution on application of an effect that had waited.
    pub on_application: bool,
}

/// The effects that would have been applied when another one expired.
#[derive(Clone, Debug, PartialEq)]
pub struct MissedExpiration {
    /// The effect that expired, as it was in the document before.
    pub record: Record,
    /// Seconds after the save.
    pub at: f64,
    pub effects: Vec<String>,
}

/// A document after some time, and what the caller may want to make up for.
#[derive(Clone, Debug, PartialEq)]
pub struct Advanced {
    pub document: Snapshot,
    /// One entry per effect, in the order they became active.
    pub executions: Vec<MissedExecutions>,
    /// In the order they expired.
    pub expirations: Vec<MissedExpiration>,
}

/// An effect that is active during the time to advance by. The clock is at zero when that begins.
struct Active<'c> {
    effect: &'c EffectDef,
    saved: &'c Record,
    record: Record,
    timing: Resumed,
    /// Whether it waited in the document.
    started: bool,
    expired: bool,
}

impl<'c> Active<'c> {
    fn new(content: &'c Content, saved: &'c Record, start: Time) -> Self {
        let effect = content.known(EffectId::of(&saved.effect_class));
        Self {
            effect,
            saved,
            record: saved.clone(),
            timing: Resumed::new(effect, saved, start),
            started: saved.is_waiting(),
            expired: false,
        }
    }

    /// Moves its timers to `now`, or to its end. Returns the executions until then.
    fn pass(&mut self, now: Time) -> Option<MissedExecutions> {
        let schedule = self.effect.schedule(self.timing.start, self.timing.age);
        let before = self.record.periodic_state.map_or(0, |s| s.execution_count);
        let stop = self.timing.end.map_or(now, |end| end.min(now));
        let until = schedule.map_or(before, |s| s.executions_until(before, stop));
        if !self.expired {
            let (elapsed, remaining) = timers(schedule, until, self.timing.end, now);
            self.record.remaining_duration = remaining;
            // The executions didn't happen, so the count stays.
            self.record.periodic_state = elapsed.map(|period_elapsed| PeriodicState {
                period_elapsed,
                execution_count: before,
            });
        }
        let (schedule, period) = (schedule?, self.effect.period?);
        let on_application = self.started && period.execute_on_application;
        let count = until - before + u64::from(on_application);
        let first_at = if on_application {
            self.timing.start
        } else {
            schedule.execution(before + 1)
        };
        (count > 0).then(|| MissedExecutions {
            record: self.saved.clone(),
            first_at: first_at.seconds(),
            period: period.seconds,
            count,
            on_application,
        })
    }
}

/// The time to advance by, while what happens in it is worked out.
struct Gap<'c> {
    content: &'c Content,
    end: Time,
    /// In the order they became active.
    active: Vec<Active<'c>>,
    /// The expiries to come, by time and position in `active`: the order of UGAS §9.3 rule 4.
    expiries: BTreeSet<(Time, usize)>,
    /// The waiting records of each effect.
    queues: BTreeMap<&'c str, VecDeque<&'c Record>>,
    last_rank: i64,
    last_grant: u64,
    expirations: Vec<MissedExpiration>,
}

impl<'c> Gap<'c> {
    fn new(content: &'c Content, document: &'c Snapshot, end: Time) -> Self {
        let records = document.active_effects.iter();
        let (mut waiting, running): (Vec<_>, Vec<_>) = records.partition(|r| r.is_waiting());
        waiting.sort_by_key(|record| record.place());
        let mut queues: BTreeMap<&str, VecDeque<&Record>> = BTreeMap::new();
        for record in waiting {
            let queue = queues.entry(&record.effect_class).or_default();
            queue.push_back(record);
        }
        let ranks = running.iter().filter_map(|r| r.activation_order);
        let mut gap = Self {
            content,
            end,
            active: vec![],
            expiries: BTreeSet::new(),
            queues,
            last_rank: ranks.max().unwrap_or_default(),
            last_grant: document.last_grant(),
            expirations: vec![],
        };
        for record in running {
            gap.begin(Active::new(content, record, Time::ZERO));
        }
        gap
    }

    fn begin(&mut self, new: Active<'c>) {
        // The clock never gets to `MAX`.
        let end = new.timing.end.filter(|end| *end < Time::MAX);
        if let Some(end) = end.filter(|end| *end <= self.end) {
            self.expiries.insert((end, self.active.len()));
        }
        self.active.push(new);
    }

    /// Expiries, and the starts of what waited for them. Each record expires at most once.
    fn run(&mut self) {
        while let Some((at, position)) = self.expiries.pop_first() {
            let old = &mut self.active[position];
            old.expired = true;
            let (effect, saved) = (old.effect, old.saved);
            let has_rank = old.record.activation_order.is_some();
            let queue = self.queues.get_mut(saved.effect_class.as_str());
            if let Some(next) = queue.and_then(VecDeque::pop_front) {
                let new = self.start(next, at, has_rank);
                self.begin(new);
            }
            if !effect.expiration_effects.is_empty() {
                let effects = effect.expiration_effects.iter();
                let names = effects.map(|id| self.content.known(*id).name.clone());
                self.expirations.push(MissedExpiration {
                    record: saved.clone(),
                    at: at.seconds(),
                    effects: names.collect(),
                });
            }
        }
    }

    fn start(&mut self, record: &'c Record, at: Time, has_rank: bool) -> Active<'c> {
        let mut new = Active::new(self.content, record, at);
        if has_rank {
            self.last_rank += 1;
            new.record.activation_order = Some(self.last_rank);
        }
        for _ in &new.effect.granted_abilities {
            self.last_grant += 1;
            new.record.grant_handles.push(Digits(self.last_grant));
        }
        new
    }
}

/// Counts the ranks from 1 again if one is too high for a document. Only their order counts (UGAS
/// §14.3.5).
fn renumber(running: &mut [Record]) {
    let ranks = running.iter().filter_map(|r| r.activation_order);
    if ranks.max().is_some_and(|last| last > MAX_COUNT as i64) {
        for (rank, record) in (1..).zip(running) {
            record.activation_order = Some(rank);
        }
    }
}

/// Lets `seconds` pass in a document, for the time that a player was away. The result is what
/// [`capture`](super::capture) would write if the world had run on without calls, except that no
/// Base Value changes: periodic executions and the effects that follow an expiry are only listed.
/// Whether they count is a decision of the game.
///
/// `timestamp` is what the caller's own clock shows now. It takes the place of
/// `capture_timestamp`. But an advance by 0 changes nothing, also not that (UGAS §14.5).
///
/// The work depends on the number of records, not on the time: each record starts and ends at most
/// once, and its executions are counted, not performed.
///
/// # Errors
/// If the time is negative or not finite, or if no controller of this content could load the document
/// before or after. After, that is when there are no more grant handles, or when an effect with a
/// duration outlasts the clock.
///
/// It doesn't compare the copies of the Current Values: only a load does.
pub fn advance(
    content: &Content,
    document: &Snapshot,
    seconds: f64,
    timestamp: Option<f64>,
) -> Result<Advanced, Refused> {
    let Some(now) = Time::from_seconds(seconds) else {
        return refuse(Reason::InvalidTime, format!("can't advance by {seconds} s"));
    };
    if timestamp.is_some_and(|t| !t.is_finite()) {
        return refuse(Reason::InvalidTime, "the timestamp isn't finite");
    }
    let configs: Vec<&Config> = content.controllers().collect();
    // The gap starts at a clock of zero, for a lone document.
    check(content, document, &configs, Time::ZERO)?;
    check_provenance(document)?;
    let mut result = document.clone();
    if seconds == 0.0 {
        return Ok(Advanced {
            document: result,
            executions: vec![],
            expirations: vec![],
        });
    }

    let mut gap = Gap::new(content, document, now);
    gap.run();
    // Each periodic run must end where the clock still tells its executions apart (UGAS §14.5).
    // Beyond, they all fall at the clock's last number, and no list could hold them.
    for active in &gap.active {
        let stop = active.timing.end.map_or(now, |end| end.min(now));
        if let Some(period) = active.effect.period
            && !stop.tells_apart(period.seconds)
        {
            let name = &active.effect.name;
            let detail =
                format!("`{name}` would run to where the clock can't tell its executions apart");
            return refuse(Reason::ClockMismatch, detail);
        }
    }
    let mut active = gap.active;
    let executions = active.iter_mut().filter_map(|a| a.pass(now)).collect();

    let (expired, left): (Vec<_>, Vec<_>) = active.into_iter().partition(|a| a.expired);
    if !expired.is_empty() {
        // The copies are of a state that is gone.
        let sets = result.attribute_sets.iter_mut();
        for attribute in sets.flat_map(|set| &mut set.attributes) {
            attribute.current_value = None;
        }
    }
    let mut running: Vec<Record> = left.into_iter().map(|a| a.record).collect();
    renumber(&mut running);
    result.active_effects = in_document_order(
        running,
        gap.queues.into_values().flatten().cloned().collect(),
        |record| record.execution_policy_state.is_some(),
    );
    result.last_effect_handle = last_handle(document.last_effect());
    result.last_grant_handle = last_handle(gap.last_grant);
    result.capture_timestamp = timestamp;
    check(content, &result, &configs, Time::ZERO).or_else(|why| {
        refuse(
            Reason::NotSupported,
            format!("after that time, {}", why.detail),
        )
    })?;
    Ok(Advanced {
        document: result,
        executions,
        expirations: gap.expirations,
    })
}
