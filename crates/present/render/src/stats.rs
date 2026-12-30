//! What a frame cost: the counts that the renderer knows as it draws, and how long its passes took
//! on the graphics card, where the card has timestamps. See [`Renderer::stats`](crate::Renderer::stats).
//!
//! The card answers a few frames late. The counts of the clusters and the times are those of the
//! last frame it answered for.

use crate::cluster::CLUSTERS;
use crate::{Error, Gpu};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// What one frame cost. It only describes: drawing reads nothing from it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// Of things, signs and figures, into the picture and into the shadows. The full-screen
    /// passes of post effects don't count.
    pub draw_calls: u32,
    pub triangles: u64,
    /// Parallel lights, and the lamps whose reach the view sees.
    pub lights: u32,
    /// Views drawn into the shadow atlas: one for each cascade, spot or face of a cube.
    pub shadow_views: u32,
    /// The most lamps that one cluster lists, out of
    /// [`CLUSTER_LIGHTS`](crate::cluster::CLUSTER_LIGHTS). `None` while measuring is off or
    /// before the card answered.
    pub fullest_cluster: Option<u32>,
    /// Bytes of the pictures the renderer draws into: its layers, those of the post effects, the
    /// shadow atlas and the cubes of the light around.
    pub target_bytes: u64,
    pub times: Times,
    /// What culling on the graphics card chose this frame, and what the card said of an earlier
    /// frame that culled.
    pub culling: Culled,
}

/// What culling on the graphics card did. See [`Renderer::set_culling`](crate::Renderer::set_culling).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Culled {
    /// Whether this frame drew the scene in two passes, with culling between them.
    pub on: bool,
    /// Frames that culling still rests, after a frame in which the card said it didn't pay.
    pub resting: u32,
    /// Triangles of the figures it may cull, all their instances counted: the most it can hide.
    pub hideable: u64,
    /// Bytes that the first pass costs, as the estimate counts them: the most hidden triangles
    /// must save more.
    pub cost: u64,
    /// The last answer of the card, of a frame a few frames back. `None` before the first.
    pub heard: Option<Heard>,
}

/// What the card said of a frame that culled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// Instances that the culling could hide, and those that each pass drew. The second pass
    /// draws again those of the first.
    pub instances: u32,
    pub early: u32,
    pub late: u32,
    /// Triangles that neither pass drew, less those that the first pass drew twice.
    pub hidden: u64,
    /// Whether that paid for the first pass. If not, culling rests.
    pub paid: bool,
}

impl Culled {
    fn add(&mut self, other: &Self) {
        self.on |= other.on;
        self.resting = self.resting.max(other.resting);
        self.hideable += other.hideable;
        self.cost += other.cost;
        self.heard = match (self.heard, other.heard) {
            (Some(a), Some(b)) => Some(Heard {
                instances: a.instances + b.instances,
                early: a.early + b.early,
                late: a.late + b.late,
                hidden: a.hidden + b.hidden,
                paid: a.paid && b.paid,
            }),
            (a, b) => a.or(b),
        };
    }
}

/// How long the passes of a frame took on the graphics card.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Times {
    /// Measuring is off, see [`Renderer::set_measured`](crate::Renderer::set_measured).
    #[default]
    Off,
    /// The card has no timestamps, as many phones and some browsers.
    Missing,
    /// Nothing came back yet.
    Waiting,
    /// Milliseconds of each part, in the order they ran, such as clusters, shadows, scene, each
    /// post stage and present. `frame` is from the start of the first to the end of the last.
    /// Past 63 passes, the rest count as one part, `later passes`, from the start of the first of them
    /// to the end of the last.
    Measured {
        parts: Vec<(String, f64)>,
        frame: f64,
    },
}

impl Stats {
    /// Adds the stats of another renderer of the same frame, such as for a second view.
    pub fn add(&mut self, other: &Self) {
        self.draw_calls += other.draw_calls;
        self.triangles += other.triangles;
        self.lights = self.lights.max(other.lights);
        self.shadow_views += other.shadow_views;
        self.fullest_cluster = match (self.fullest_cluster, other.fullest_cluster) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        self.target_bytes += other.target_bytes;
        self.culling.add(&other.culling);
        self.times = match (std::mem::take(&mut self.times), &other.times) {
            (
                Times::Measured { mut parts, frame },
                Times::Measured {
                    parts: more,
                    frame: other,
                },
            ) => {
                for (name, ms) in more {
                    add_part(&mut parts, name, *ms);
                }
                Times::Measured {
                    parts,
                    frame: frame + other,
                }
            }
            (Times::Off, other) => other.clone(),
            (mine, _) => mine,
        };
    }
}

fn add_part(parts: &mut Vec<(String, f64)>, name: &str, ms: f64) {
    match parts.iter_mut().find(|(n, _)| n == name) {
        Some((_, sum)) => *sum += ms,
        None => parts.push((name.to_owned(), ms)),
    }
}

/// Timed passes in a frame. The last times all the passes from there on as one, so that the
/// frame still ends with the last pass.
const PASSES: u32 = 64;
/// The part of the passes past the first `PASSES - 1`.
const LATER: &str = "later passes";
/// Frames that may wait for the card at once. One more is not measured.
const SLOTS: usize = 3;
const TIMES_BYTES: u64 = PASSES as u64 * 2 * wgpu::QUERY_SIZE as u64;
const CLUSTER_BYTES: u64 = CLUSTERS as u64 * 4;

const FREE: u8 = 0;
const RECORDED: u8 = 1;
const MAPPING: u8 = 2;
const READY: u8 = 3;
const FAILED: u8 = 4;

/// The timestamps of a frame.
struct Timer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    /// Nanoseconds for each tick.
    period: f64,
}

impl Timer {
    /// # Errors
    /// If the card has no timestamps.
    fn new(gpu: &Gpu) -> Result<Self, Error> {
        if !gpu.has_timestamps() {
            return Err(Error::new(format!(
                "`{}` has no timestamps, so the times of its passes are missing",
                gpu.name()
            )));
        }
        let device = &gpu.device;
        Ok(Self {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("stats"),
                ty: wgpu::QueryType::Timestamp,
                count: PASSES * 2,
            }),
            resolve: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stats resolve"),
                size: TIMES_BYTES,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            period: f64::from(gpu.queue.get_timestamp_period()),
        })
    }
}

/// Where a pass writes its timestamps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Timed {
    /// `None` for a pass past the first of [`LATER`]: those keep the start of the first.
    begin: Option<u32>,
    end: u32,
}

/// A frame's answer on its way back from the card.
struct Slot {
    buffer: wgpu::Buffer,
    /// The number of the frame, to show the newest answer when several come at once.
    frame: u64,
    labels: Vec<String>,
    clusters: bool,
    state: Arc<AtomicU8>,
}

/// Measures frames on the card and reads the answers when they come.
#[derive(Default)]
pub(crate) struct Meter {
    on: bool,
    timer: Option<Timer>,
    slots: Vec<Slot>,
    /// Of the passes timed in this frame.
    labels: Vec<String>,
    /// Frames given to a slot so far.
    frames: u64,
    /// The number of the frame whose answer is shown.
    shown: Option<u64>,
    /// The number of the frame whose cluster counts are shown. Frames that didn't cull have
    /// none, so it may lag behind `shown`.
    shown_clusters: Option<u64>,
    pub fullest: Option<u32>,
    pub times: Times,
}

impl Meter {
    /// Measures from now on. Without timestamps it still reads the clusters.
    pub fn new(gpu: &Gpu) -> Self {
        let timer = Timer::new(gpu).ok();
        let slots = (0..SLOTS)
            .map(|_| Slot {
                buffer: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("stats read"),
                    size: TIMES_BYTES + CLUSTER_BYTES,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                frame: 0,
                labels: vec![],
                clusters: false,
                state: Arc::new(AtomicU8::new(FREE)),
            })
            .collect();
        Self {
            on: true,
            times: if timer.is_some() {
                Times::Waiting
            } else {
                Times::Missing
            },
            timer,
            slots,
            labels: vec![],
            frames: 0,
            shown: None,
            shown_clusters: None,
            fullest: None,
        }
    }

    /// Reads what came back. Call it before a frame.
    pub fn read(&mut self, gpu: &Gpu) {
        self.labels.clear();
        if !self.on {
            return;
        }
        // Natively, the callbacks of `map_async` run only here. A browser runs them by itself.
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        // Slots are reused out of order, so the newest answer may sit in any of them. The newest
        // frame may not have culled: then an older one still brings the newest cluster counts.
        let newest = |clusters: bool, shown: Option<u64>| {
            (self.slots.iter())
                .filter(|s| s.state.load(Ordering::Acquire) == READY && (s.clusters || !clusters))
                .map(|s| s.frame)
                .max()
                .filter(|&n| shown.is_none_or(|shown| n > shown))
        };
        let (newest, newest_clusters) =
            (newest(false, self.shown), newest(true, self.shown_clusters));
        for slot in &mut self.slots {
            match slot.state.load(Ordering::Acquire) {
                READY => {
                    let (show_times, show_clusters) = (
                        newest == Some(slot.frame),
                        newest_clusters == Some(slot.frame),
                    );
                    if (show_times || show_clusters)
                        && let Ok(bytes) = slot.buffer.slice(..).get_mapped_range()
                    {
                        if show_times {
                            self.shown = newest;
                            if let Some(timer) = &self.timer {
                                let ticks: &[u64] =
                                    bytemuck::cast_slice(&bytes[..TIMES_BYTES as usize]);
                                self.times = times(ticks, &slot.labels, timer.period);
                            }
                        }
                        if show_clusters {
                            self.shown_clusters = newest_clusters;
                            let counts: &[u32] =
                                bytemuck::cast_slice(&bytes[TIMES_BYTES as usize..]);
                            self.fullest = counts.iter().copied().max();
                        }
                    }
                    slot.buffer.unmap();
                    slot.state.store(FREE, Ordering::Release);
                }
                FAILED => slot.state.store(FREE, Ordering::Release),
                _ => {}
            }
        }
    }

    /// Where a pass timed as `label` writes its timestamps, if the card has them. Past the first
    /// `PASSES - 1`, all passes count as [`LATER`].
    pub fn pass(&mut self, label: &str) -> Option<Timed> {
        self.timer.as_ref()?;
        let n = u32::try_from(self.labels.len()).expect("at most PASSES");
        let last = PASSES - 1;
        if n < last {
            self.labels.push(label.to_owned());
            return Some(Timed {
                begin: Some(2 * n),
                end: 2 * n + 1,
            });
        }
        // Each later pass writes the same end, so the last of them ends the frame.
        let first = n == last;
        if first {
            self.labels.push(LATER.to_owned());
        }
        Some(Timed {
            begin: first.then_some(2 * last),
            end: 2 * last + 1,
        })
    }

    pub fn render(&self, pass: Option<Timed>) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let (timer, pass) = (self.timer.as_ref()?, pass?);
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &timer.set,
            beginning_of_pass_write_index: pass.begin,
            end_of_pass_write_index: Some(pass.end),
        })
    }

    pub fn compute(&self, pass: Option<Timed>) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let (timer, pass) = (self.timer.as_ref()?, pass?);
        Some(wgpu::ComputePassTimestampWrites {
            query_set: &timer.set,
            beginning_of_pass_write_index: pass.begin,
            end_of_pass_write_index: Some(pass.end),
        })
    }

    /// Copies the frame's answers to a free slot, with the count of each cluster if `clusters`
    /// is given. If all slots wait for the card, this frame isn't measured.
    pub fn finish(&mut self, encoder: &mut wgpu::CommandEncoder, clusters: Option<&wgpu::Buffer>) {
        if !self.on {
            return;
        }
        let Some(slot) = self
            .slots
            .iter_mut()
            .find(|s| s.state.load(Ordering::Acquire) == FREE)
        else {
            return;
        };
        if let Some(timer) = &self.timer
            && !self.labels.is_empty()
        {
            let queries = 2 * u32::try_from(self.labels.len()).expect("at most PASSES");
            encoder.resolve_query_set(&timer.set, 0..queries, &timer.resolve, 0);
            let bytes = u64::from(queries) * wgpu::QUERY_SIZE as u64;
            encoder.copy_buffer_to_buffer(&timer.resolve, 0, &slot.buffer, 0, bytes);
        }
        if let Some(clusters) = clusters {
            encoder.copy_buffer_to_buffer(clusters, 0, &slot.buffer, TIMES_BYTES, CLUSTER_BYTES);
        }
        self.frames += 1;
        slot.frame = self.frames;
        slot.labels = std::mem::take(&mut self.labels);
        slot.clusters = clusters.is_some();
        slot.state.store(RECORDED, Ordering::Release);
    }

    /// Asks for the slot of the frame just sent.
    pub fn submitted(&mut self) {
        for slot in &self.slots {
            if slot.state.load(Ordering::Acquire) != RECORDED {
                continue;
            }
            slot.state.store(MAPPING, Ordering::Release);
            let state = slot.state.clone();
            slot.buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    let to = if result.is_ok() { READY } else { FAILED };
                    state.store(to, Ordering::Release);
                });
        }
    }
}

/// The milliseconds of each label, from two ticks for each pass.
#[allow(clippy::cast_precision_loss)] // Ticks of one frame.
fn times(ticks: &[u64], labels: &[impl AsRef<str>], period: f64) -> Times {
    let ms = |ticks: u64| ticks as f64 * period / 1e6;
    let mut parts = vec![];
    let (mut first, mut last) = (u64::MAX, 0);
    for (label, &[begin, end]) in labels.iter().zip(ticks.as_chunks::<2>().0) {
        add_part(&mut parts, label.as_ref(), ms(end.saturating_sub(begin)));
        first = first.min(begin);
        last = last.max(end);
    }
    if parts.is_empty() {
        return Times::Waiting;
    }
    Times::Measured {
        parts,
        frame: ms(last.saturating_sub(first)),
    }
}

/// Bytes of `texture`, each level and sample.
pub(crate) fn bytes(texture: &wgpu::Texture) -> u64 {
    let volume = texture.dimension() == wgpu::TextureDimension::D3;
    let layers = texture.depth_or_array_layers();
    let mut sum = 0;
    for level in 0..texture.mip_level_count() {
        let size = wgpu::Extent3d {
            width: (texture.width() >> level).max(1),
            height: (texture.height() >> level).max(1),
            depth_or_array_layers: if volume {
                (layers >> level).max(1)
            } else {
                layers
            },
        };
        sum += texture.format().theoretical_memory_footprint(size);
    }
    sum * u64::from(texture.sample_count())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_add_up_by_label_and_the_frame_spans_all() {
        // One tick is a microsecond.
        let ticks = [0, 1000, 1000, 3000, 3000, 3500, 4000, 6000];
        let Times::Measured { parts, frame } =
            times(&ticks, &["shadows", "scene", "bloom", "bloom"], 1000.0)
        else {
            panic!("measured");
        };
        assert_eq!(
            parts,
            [
                ("shadows".to_owned(), 1.0),
                ("scene".to_owned(), 2.0),
                ("bloom".to_owned(), 2.5)
            ]
        );
        assert!((frame - 6.0).abs() < 1e-9);
        // A card whose clock went back gives 0, not a huge number.
        let Times::Measured { parts, .. } = times(&[5, 2], &["scene"], 1.0) else {
            panic!("measured");
        };
        assert_eq!(parts[0].1, 0.0);
        assert_eq!(times(&[], &[] as &[&str], 1.0), Times::Waiting);
    }

    #[test]
    fn the_stats_of_two_views_add_up() {
        let one = Stats {
            draw_calls: 2,
            triangles: 10,
            lights: 3,
            shadow_views: 4,
            fullest_cluster: Some(7),
            target_bytes: 100,
            times: Times::Measured {
                parts: vec![("scene".to_owned(), 1.0)],
                frame: 1.5,
            },
            ..Stats::default()
        };
        let mut both = Stats::default();
        both.add(&one);
        assert_eq!(both, one);
        let mut other = one.clone();
        other.fullest_cluster = Some(9);
        other.times = Times::Measured {
            parts: vec![("scene".to_owned(), 2.0), ("fxaa".to_owned(), 0.5)],
            frame: 3.0,
        };
        both.add(&other);
        assert_eq!(
            (
                both.draw_calls,
                both.triangles,
                both.lights,
                both.shadow_views
            ),
            (4, 20, 3, 8)
        );
        assert_eq!((both.fullest_cluster, both.target_bytes), (Some(9), 200));
        assert_eq!(
            both.times,
            Times::Measured {
                parts: vec![("scene".to_owned(), 3.0), ("fxaa".to_owned(), 0.5)],
                frame: 4.5,
            }
        );
        let mut missing = Stats {
            times: Times::Missing,
            ..Stats::default()
        };
        missing.add(&one);
        assert_eq!(missing.times, Times::Missing);
    }

    /// Of two views, culling ran if it ran in either, and the counts of the card add up.
    #[test]
    fn the_culling_of_two_views_adds_up() {
        let heard = Heard {
            instances: 10,
            early: 1,
            late: 2,
            hidden: 70,
            paid: true,
        };
        let one = Culled {
            on: true,
            resting: 0,
            hideable: 100,
            cost: 50,
            heard: Some(heard),
        };
        let other = Culled {
            on: false,
            resting: 7,
            hideable: 10,
            cost: 50,
            heard: Some(Heard {
                paid: false,
                ..heard
            }),
        };
        let mut both = Culled::default();
        both.add(&one);
        assert_eq!(both, one);
        both.add(&other);
        let sum = Heard {
            instances: 20,
            early: 2,
            late: 4,
            hidden: 140,
            paid: false,
        };
        assert_eq!(
            both,
            Culled {
                on: true,
                resting: 7,
                hideable: 110,
                cost: 100,
                heard: Some(sum),
            }
        );
        let mut stats = Stats::default();
        stats.add(&Stats {
            culling: one,
            ..Stats::default()
        });
        assert_eq!(stats.culling, one);
    }

    #[test]
    fn a_card_without_timestamps_is_refused_cleanly() {
        let gpu = Gpu::noop_without_timestamps();
        assert!(!gpu.has_timestamps());
        let e = Timer::new(&gpu).err().expect("refused");
        assert!(e.to_string().contains("no timestamps"), "{e}");
        let mut meter = Meter::new(&gpu);
        assert_eq!(meter.times, Times::Missing);
        assert_eq!(meter.pass("scene"), None);
        let timed = Some(Timed {
            begin: Some(0),
            end: 1,
        });
        assert!(meter.render(timed).is_none() && meter.compute(timed).is_none());
        // The clusters still come back.
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let clusters = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: CLUSTER_BYTES,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        meter.finish(&mut encoder, Some(&clusters));
        gpu.queue.submit([encoder.finish()]);
        meter.submitted();
        gpu.wait().unwrap();
        meter.read(&gpu);
        assert_eq!((meter.fullest, &meter.times), (Some(0), &Times::Missing));
    }

    /// Past the room for passes, the later ones still time the end of the frame: the frame with
    /// the most shadow views must not seem to end with the last pass that had room.
    #[test]
    fn a_card_with_timestamps_times_each_pass_and_the_rest_as_one() {
        let gpu = Gpu::noop();
        assert!(gpu.has_timestamps());
        let mut meter = Meter::new(&gpu);
        assert_eq!(meter.times, Times::Waiting);
        for n in 0..PASSES - 1 {
            let timed = Timed {
                begin: Some(2 * n),
                end: 2 * n + 1,
            };
            assert_eq!(meter.pass("shadows"), Some(timed));
        }
        let end = 2 * PASSES - 1;
        let first = Timed {
            begin: Some(end - 1),
            end,
        };
        assert_eq!(meter.pass("shadows"), Some(first));
        let later = Timed { begin: None, end };
        assert_eq!(meter.pass("scene"), Some(later));
        assert_eq!(meter.pass("present"), Some(later));
        assert_eq!(meter.labels.len(), PASSES as usize);
        assert_eq!(meter.labels.last().map(String::as_str), Some(LATER));
        let writes = meter.render(Some(later)).expect("timed");
        let writes = (
            writes.beginning_of_pass_write_index,
            writes.end_of_pass_write_index,
        );
        assert_eq!(writes, (None, Some(end)));
        let writes = meter.compute(Some(first)).expect("timed");
        let writes = (
            writes.beginning_of_pass_write_index,
            writes.end_of_pass_write_index,
        );
        assert_eq!(writes, (Some(end - 1), Some(end)));
        assert!(meter.render(None).is_none() && meter.compute(None).is_none());
        // The frame spans up to the end of the last pass, which the later passes wrote.
        let mut ticks: Vec<u64> = (0..u64::from(2 * PASSES)).collect();
        *ticks.last_mut().unwrap() = 1000;
        let Times::Measured { parts, frame } = times(&ticks, &meter.labels, 1e6) else {
            panic!("measured");
        };
        assert_eq!(frame, 1000.0);
        assert_eq!(parts.last(), Some(&(LATER.to_owned(), 1000.0 - 126.0)));
        // The next frame starts again.
        meter.read(&gpu);
        assert_eq!(meter.pass("clusters").and_then(|t| t.begin), Some(0));
    }

    /// A slot freed early is reused first, so its newer answer may come in a slot before an
    /// older one. The newest is shown, and an older one never replaces it.
    #[test]
    fn the_newest_answer_is_shown() {
        let gpu = Gpu::noop();
        let mut meter = Meter::new(&gpu);
        let frame = |meter: &mut Meter, label: &str| {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let timed = meter.pass(label);
            drop(encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: meter.compute(timed),
            }));
            meter.finish(&mut encoder, None);
            gpu.queue.submit([encoder.finish()]);
            meter.submitted();
            gpu.wait().unwrap();
        };
        let label = |meter: &Meter| match &meter.times {
            Times::Measured { parts, .. } => parts[0].0.clone(),
            other => panic!("{other:?}"),
        };
        for name in ["one", "two", "three"] {
            frame(&mut meter, name);
        }
        // The card answered only for the first frame yet.
        let wait = |meter: &Meter, from, to| {
            for slot in &meter.slots[1..] {
                assert_eq!(slot.state.swap(to, Ordering::AcqRel), from);
            }
        };
        wait(&meter, READY, MAPPING);
        meter.read(&gpu);
        assert_eq!(label(&meter), "one");
        frame(&mut meter, "four");
        assert_eq!(meter.slots[0].frame, 4, "the first slot was free first");
        wait(&meter, MAPPING, READY);
        meter.read(&gpu);
        assert_eq!(label(&meter), "four");
        assert!(
            meter
                .slots
                .iter()
                .all(|s| s.state.load(Ordering::Acquire) == FREE)
        );
        // An older answer that comes late is dropped.
        frame(&mut meter, "five");
        meter.slots[0].frame = 3;
        meter.read(&gpu);
        assert_eq!(label(&meter), "four");
    }

    /// A frame that didn't cull has no cluster counts. When it answers together with an older
    /// frame that culled, the counts of the older one are still shown.
    #[test]
    fn the_newest_cluster_counts_are_shown_when_the_newest_frame_has_none() {
        let gpu = Gpu::noop();
        let mut meter = Meter::new(&gpu);
        let clusters = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: CLUSTER_BYTES,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        for culled in [true, false] {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            meter.finish(&mut encoder, culled.then_some(&clusters));
            gpu.queue.submit([encoder.finish()]);
            meter.submitted();
        }
        gpu.wait().unwrap();
        meter.read(&gpu);
        assert_eq!((meter.shown, meter.shown_clusters), (Some(2), Some(1)));
        assert_eq!(meter.fullest, Some(0));
    }

    #[test]
    fn a_frame_while_every_slot_waits_is_not_measured() {
        let gpu = Gpu::noop();
        let mut meter = Meter::new(&gpu);
        for _ in 0..SLOTS {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            meter.pass("scene");
            meter.finish(&mut encoder, None);
        }
        assert!(meter.labels.is_empty());
        meter.pass("scene");
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        meter.finish(&mut encoder, None);
        assert_eq!(meter.labels, ["scene"], "kept, as no slot took them");
        // Off, it does nothing.
        let mut off = Meter::default();
        off.finish(&mut encoder, None);
        off.read(&gpu);
        assert_eq!(off.times, Times::Off);
    }

    #[test]
    fn bytes_count_each_level_layer_and_sample() {
        let gpu = Gpu::noop();
        let texture = |levels, layers, samples, format| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d {
                    width: 8,
                    height: 4,
                    depth_or_array_layers: layers,
                },
                mip_level_count: levels,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let rgba = wgpu::TextureFormat::Rgba8Unorm;
        assert_eq!(bytes(&texture(1, 1, 1, rgba)), 8 * 4 * 4);
        assert_eq!(bytes(&texture(1, 1, 4, rgba)), 8 * 4 * 4 * 4);
        let depth = wgpu::TextureFormat::Depth32Float;
        assert_eq!(bytes(&texture(1, 1, 1, depth)), 8 * 4 * 4);
        let usage = wgpu::TextureUsages::TEXTURE_BINDING;
        let levels = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 8,
                height: 4,
                depth_or_array_layers: 2,
            },
            mip_level_count: 3,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: rgba,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        assert_eq!(bytes(&levels), (32 + 8 + 2) * 4 * 2);
        let volume = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 4,
            },
            mip_level_count: 2,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: rgba,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        assert_eq!(bytes(&volume), (64 + 8) * 4);
    }
}
