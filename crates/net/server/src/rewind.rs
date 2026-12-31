//! Lag compensation: the host judges an instant hit, such as a hitscan shot, against the bodies as
//! the shooter saw them, not as they are when the shot arrives.
//!
//! A client shows the others a little in the past: the snapshot took half a round trip to come,
//! and the client draws between two snapshots. So the host keeps the hittable bodies of the last
//! [`Rewind::limit`] ticks, and casts the ray against them at the tick the shot names. A shot that
//! names an older tick is judged at the oldest one kept, so that a client with a slow link, or one
//! that lies, can't reach back further. The history holds copies: a cast reads them only, and
//! never changes the world.
//!
//! It is the same for every game with instant hits. A game says what its bodies are and which of
//! its inputs are shots, with [`Hits`](crate::Hits).

use std::collections::VecDeque;

/// A body that a shot can hit, as a sphere.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Body {
    /// The same body has the same id at each tick.
    pub id: u64,
    pub centre: [f32; 3],
    pub radius: f32,
}

/// A shot, as its input tells it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// The tick of the older of the two snapshots the shooter showed when it fired.
    pub seen: u64,
    /// How far the shooter's view was on the way from `seen` to the tick after it, from 0 to 1.
    pub between: f32,
    pub from: [f32; 3],
    /// The way it goes. Its length doesn't matter.
    pub toward: [f32; 3],
    /// The farthest it reaches.
    pub range: f32,
}

/// What the host judged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Judged {
    /// The tick that the bodies were taken from, after the limit.
    pub tick: u64,
    /// How far on the way to the tick after, after the limit.
    pub between: f32,
    /// Whether the shot named a tick beyond the limit, or one not yet run.
    pub limited: bool,
    pub hit: Option<Hit>,
}

/// The nearest body on a shot's way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub id: u64,
    /// From where the shot starts to where it meets the body.
    pub distance: f32,
}

/// The hittable bodies of the last ticks, as the host saw them.
#[derive(Clone, Debug)]
pub struct Rewind {
    limit: u64,
    /// The oldest first, each with its bodies by id.
    ticks: VecDeque<(u64, Vec<Body>)>,
}

impl Rewind {
    /// A history that reaches `limit` ticks back from the newest, such as 12 for 200 ms at 60
    /// ticks a second. It never holds more than `limit + 1` ticks.
    #[must_use]
    pub fn new(limit: u64) -> Self {
        Rewind {
            limit,
            ticks: VecDeque::new(),
        }
    }

    /// How many ticks back a shot may be judged.
    #[must_use]
    pub fn limit(&self) -> u64 {
        self.limit
    }

    /// The ticks it holds now, the oldest first.
    pub fn ticks(&self) -> impl Iterator<Item = u64> + '_ {
        self.ticks.iter().map(|(tick, _)| *tick)
    }

    /// The bodies of a tick that it still holds, by id.
    #[must_use]
    pub fn bodies(&self, tick: u64) -> Option<&[Body]> {
        self.ticks
            .iter()
            .find(|(t, _)| *t == tick)
            .map(|(_, bodies)| bodies.as_slice())
    }

    /// Keeps the bodies of a tick, and forgets the ticks past the limit. A tick that isn't newer
    /// than the newest one kept, such as after a restart, replaces it and those after it.
    pub fn save(&mut self, tick: u64, bodies: impl IntoIterator<Item = Body>) {
        while self.ticks.back().is_some_and(|(t, _)| *t >= tick) {
            self.ticks.pop_back();
        }
        // The oldest tick's room is used again, so that a long run doesn't allocate each tick.
        let mut room = if self.ticks.len() as u64 > self.limit {
            self.ticks
                .pop_front()
                .map(|(_, room)| room)
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        room.clear();
        room.extend(bodies);
        room.sort_by_key(|body| body.id);
        self.ticks.push_back((tick, room));
        let oldest = tick.saturating_sub(self.limit);
        while self.ticks.front().is_some_and(|(t, _)| *t < oldest) {
            self.ticks.pop_front();
        }
    }

    /// Casts a shot against the bodies at the tick it names, within the limit. `None` before any
    /// tick was saved.
    #[must_use]
    pub fn cast(&self, shot: &Shot) -> Option<Judged> {
        let (&(newest, _), &(front, _)) = (self.ticks.back()?, self.ticks.front()?);
        let oldest = front.max(newest.saturating_sub(self.limit));
        let between = if shot.between.is_finite() {
            shot.between.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (mut tick, mut between, limited) = if shot.seen < oldest {
            (oldest, 0.0, true)
        } else if shot.seen >= newest {
            (newest, 0.0, shot.seen > newest)
        } else {
            (shot.seen, between, false)
        };
        // All the way is the tick after: its bodies count, the born ones and the gone ones too, so
        // that (seen, 1) and (seen + 1, 0) give the same.
        if between >= 1.0 && self.bodies(tick + 1).is_some() {
            (tick, between) = (tick + 1, 0.0);
        }
        let before = self.bodies(tick).unwrap_or_default();
        let after = self.bodies(tick + 1).unwrap_or_default();
        let hit = before
            .iter()
            .map(|body| {
                let centre = match after.binary_search_by_key(&body.id, |b| b.id) {
                    Ok(i) => lerp(body.centre, after[i].centre, between),
                    Err(_) => body.centre,
                };
                Body { centre, ..*body }
            })
            .filter_map(|body| {
                ray_sphere(shot, &body).map(|distance| Hit {
                    id: body.id,
                    distance,
                })
            })
            // The first of the nearest: the bodies go by id.
            .fold(None, |nearest: Option<Hit>, hit| match nearest {
                Some(n) if n.distance <= hit.distance => Some(n),
                _ => Some(hit),
            });
        Some(Judged {
            tick,
            between,
            limited,
            hit,
        })
    }
}

fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Where the shot first meets the sphere, as a distance from its start, or from inside it 0.
/// `sqrt` is rounded exactly by IEEE 754, so it gives the same bits everywhere.
fn ray_sphere(shot: &Shot, body: &Body) -> Option<f32> {
    let length = dot(shot.toward, shot.toward).sqrt();
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let way = shot.toward.map(|x| x / length);
    let offset = [0, 1, 2].map(|i| body.centre[i] - shot.from[i]);
    let along = dot(offset, way);
    let squared = body.radius * body.radius;
    // The part of the offset across the way, taken before squaring: the difference of two near
    // squares, far away, loses it and turns a near miss into a hit.
    let across = [0, 1, 2].map(|i| offset[i] - way[i] * along);
    let aside = dot(across, across);
    if aside.is_nan() || aside > squared {
        return None;
    }
    let half = (squared - aside).sqrt();
    let distance = if along - half >= 0.0 {
        along - half
    } else if along + half >= 0.0 {
        0.0
    } else {
        return None;
    };
    (distance <= shot.range).then_some(distance)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One body of radius 1 on the x axis, at x = tick.
    fn walking(limit: u64, ticks: std::ops::Range<u64>) -> Rewind {
        let mut rewind = Rewind::new(limit);
        for tick in ticks {
            rewind.save(
                tick,
                [Body {
                    id: 1,
                    centre: [tick as f32, 0.0, 10.0],
                    radius: 0.5,
                }],
            );
        }
        rewind
    }

    /// From the origin straight ahead, along z, offset on x.
    fn at(x: f32, seen: u64, between: f32) -> Shot {
        Shot {
            seen,
            between,
            from: [x, 0.0, 0.0],
            toward: [0.0, 0.0, 2.0],
            range: 100.0,
        }
    }

    #[test]
    fn a_shot_meets_the_body_where_it_was_seen() {
        let rewind = walking(12, 0..30);
        let judged = rewind.cast(&at(20.0, 20, 0.0)).unwrap();
        assert_eq!(
            judged,
            Judged {
                tick: 20,
                between: 0.0,
                limited: false,
                hit: Some(Hit {
                    id: 1,
                    distance: 9.5
                })
            }
        );
        assert_eq!(rewind.cast(&at(29.0, 20, 0.0)).unwrap().hit, None, "now");
        assert_eq!(rewind.cast(&at(21.0, 20, 0.0)).unwrap().hit, None);
    }

    #[test]
    fn a_shot_between_two_ticks_meets_the_body_between_them() {
        let rewind = walking(12, 0..30);
        let judged = rewind.cast(&at(20.75, 20, 0.75)).unwrap();
        assert_eq!(judged.hit.map(|h| h.id), Some(1));
        assert_eq!(rewind.cast(&at(20.75, 20, 0.0)).unwrap().hit, None);
        let wild = rewind.cast(&at(21.0, 20, f32::NAN)).unwrap();
        assert_eq!((wild.between, wild.hit), (0.0, None), "NaN is 0");
        let all_the_way = rewind.cast(&at(21.0, 20, 7.0)).unwrap();
        assert_eq!(
            (all_the_way.tick, all_the_way.between),
            (21, 0.0),
            "1 is the tick after"
        );
    }

    #[test]
    fn a_shot_older_than_the_limit_is_judged_at_the_limit() {
        let rewind = walking(12, 0..30);
        let judged = rewind.cast(&at(17.0, 3, 0.5)).unwrap();
        assert_eq!(
            (judged.tick, judged.between, judged.limited),
            (17, 0.0, true)
        );
        assert!(judged.hit.is_some(), "at tick 17 it was at x = 17");
        let ahead = rewind.cast(&at(29.0, 40, 0.5)).unwrap();
        assert_eq!(
            (ahead.tick, ahead.limited, ahead.hit.is_some()),
            (29, true, true)
        );
    }

    #[test]
    fn it_holds_the_limit_and_one_tick_more() {
        let mut rewind = walking(12, 0..1000);
        assert_eq!(
            rewind.ticks().collect::<Vec<_>>(),
            (987..1000).collect::<Vec<_>>()
        );
        assert_eq!(rewind.bodies(986), None);
        assert_eq!(rewind.cast(&at(0.0, 0, 0.0)).unwrap().tick, 987);
        rewind.save(990, []);
        assert_eq!(
            rewind.ticks().last(),
            Some(990),
            "a restart forgets what came after"
        );
        assert_eq!(rewind.ticks().count(), 4);
        rewind.save(2000, []);
        assert_eq!(
            rewind.ticks().collect::<Vec<_>>(),
            [2000],
            "a jump forgets the old"
        );
        assert_eq!(
            Rewind::new(3).cast(&at(0.0, 0, 0.0)),
            None,
            "nothing saved yet"
        );
    }

    #[test]
    fn the_nearest_body_is_hit_and_the_range_counts() {
        let mut rewind = Rewind::new(4);
        let body = |id, z| Body {
            id,
            centre: [0.0, 0.0, z],
            radius: 1.0,
        };
        rewind.save(
            0,
            [body(3, 20.0), body(2, 10.0), body(1, -5.0), body(4, 10.0)],
        );
        let mut shot = at(0.0, 0, 0.0);
        let hit = rewind.cast(&shot).unwrap().hit.unwrap();
        assert_eq!(
            (hit.id, hit.distance),
            (2, 9.0),
            "the nearest, then the lower id"
        );
        shot.range = 8.5;
        assert_eq!(rewind.cast(&shot).unwrap().hit, None, "out of range");
        shot.from = [0.0, 0.0, 10.5];
        let inside = rewind.cast(&shot).unwrap().hit.unwrap();
        assert_eq!((inside.id, inside.distance), (2, 0.0), "from inside");
        shot.toward = [0.0; 3];
        assert_eq!(rewind.cast(&shot).unwrap().hit, None, "no way");
        shot.toward = [0.0, 1.0, 0.0];
        shot.from = [0.0, -5.0, 0.0];
        assert_eq!(rewind.cast(&shot).unwrap().hit, None, "beside");
        shot.from = [0.0, 0.0, 30.0];
        shot.toward = [0.0, 0.0, 1.0];
        assert_eq!(rewind.cast(&shot).unwrap().hit, None, "behind");
    }

    #[test]
    fn a_body_that_appears_in_the_tick_after_was_not_there_yet() {
        let mut rewind = Rewind::new(4);
        rewind.save(0, []);
        rewind.save(
            1,
            [Body {
                id: 1,
                centre: [0.0, 0.0, 10.0],
                radius: 1.0,
            }],
        );
        assert_eq!(rewind.cast(&at(0.0, 0, 0.9)).unwrap().hit, None);
        assert!(rewind.cast(&at(0.0, 1, 0.0)).unwrap().hit.is_some());
    }

    #[test]
    fn all_the_way_to_the_tick_after_takes_its_bodies() {
        let mut rewind = Rewind::new(4);
        let body = |id, radius| Body {
            id,
            centre: [0.0, 0.0, 10.0],
            radius,
        };
        rewind.save(0, [body(1, 1.0), body(3, 0.1)]);
        rewind.save(1, [body(2, 1.0), body(3, 1.0)]);
        let mut shot = at(0.5, 0, 1.0);
        let same = |rewind: &Rewind, shot: &Shot| {
            let next = Shot {
                seen: shot.seen + 1,
                between: 0.0,
                ..*shot
            };
            assert_eq!(rewind.cast(shot), rewind.cast(&next));
            rewind.cast(shot).unwrap()
        };
        let judged = same(&rewind, &shot);
        assert_eq!((judged.tick, judged.between), (1, 0.0));
        assert_eq!(judged.hit.map(|h| h.id), Some(2), "born, and 1 is gone");
        rewind.save(1, [body(3, 1.0)]);
        assert_eq!(
            same(&rewind, &shot).hit.map(|h| h.id),
            Some(3),
            "the new radius"
        );
        shot.between = 0.99;
        assert_eq!(
            rewind.cast(&shot).unwrap().hit.map(|h| h.id),
            Some(1),
            "not yet: the bodies of tick 0"
        );
    }

    #[test]
    fn a_far_near_miss_misses() {
        let mut rewind = Rewind::new(4);
        rewind.save(
            0,
            [Body {
                id: 1,
                centre: [0.15, 0.0, 1000.0],
                radius: 0.1,
            }],
        );
        let shot = Shot {
            range: 2000.0,
            ..at(0.0, 0, 0.0)
        };
        assert_eq!(rewind.cast(&shot).unwrap().hit, None);
        let near = Shot {
            from: [0.1, 0.0, 0.0],
            ..shot
        };
        assert!(rewind.cast(&near).unwrap().hit.is_some());
    }
}
