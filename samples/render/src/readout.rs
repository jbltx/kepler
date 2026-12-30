//! The stats over the picture, at the top right: the frame rate with a graph of the last seconds,
//! the times on the processor and on the graphics card, and what the renderer drew. F shows and
//! hides it. The numbers come from the renderer's `Stats`, which a game can show too.

use kepler_render::cluster::CLUSTER_LIGHTS;
use kepler_render::{Frame, Gpu, Overlay, Stats, Times};
use kepler_ui::{Align, AtlasChange, Color, Direction, Painter, Shown, ShownContent};
use std::collections::VecDeque;
use std::time::Duration;
use web_time::Instant;
use wgpu::TextureFormat;

const WHITE: Color = Color([255, 255, 255, 255]);
const DIM: Color = Color([255, 255, 255, 160]);
const BACK: Color = Color([16, 18, 24, 200]);
const GRAPH_BACK: Color = Color([0, 0, 0, 120]);
/// Frames that fit 60, 30 and fewer in a second.
const FAST: Color = Color([140, 230, 140, 255]);
const SLOW: Color = Color([240, 200, 90, 255]);
const SLOWER: Color = Color([255, 120, 100, 255]);

/// Seconds that the graph shows.
pub const SECONDS: f64 = 4.0;
/// Bars of the graph, each the slowest frame of its share of [`SECONDS`].
pub const BARS: usize = 120;
/// Milliseconds at the top of the graph, unless a frame took longer.
const GRAPH_MS: f64 = 1000.0 / 30.0;
/// In points.
const GRAPH: [f32; 2] = [240.0, 40.0];

/// One frame, as the window saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tick {
    /// Seconds since the start.
    at: f64,
    /// Milliseconds since the frame before.
    interval: f64,
    /// Milliseconds the processor spent drawing it.
    cpu: f64,
}

/// Times the frames of a window or of `--picture`, for [`History`].
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    start: Instant,
    /// When the last frame started, and the milliseconds the processor took to draw it.
    last: Option<(Instant, f64)>,
}

impl Clock {
    #[must_use]
    pub fn new(start: Instant) -> Self {
        Self { start, last: None }
    }

    /// A frame starts at `now`. Gives the frame before, for `Drawer::tick`: seconds from the
    /// start, milliseconds since the frame before it, and milliseconds it took to draw.
    #[must_use]
    pub fn start(&self, now: Instant) -> Option<(f64, f64, f64)> {
        let (before, cpu) = self.last?;
        let at = now.saturating_duration_since(self.start).as_secs_f64();
        Some((at, ms(now.saturating_duration_since(before)), cpu))
    }

    /// The frame that started at `now` took `cpu` milliseconds to draw.
    pub fn drawn(&mut self, now: Instant, cpu: f64) {
        self.last = Some((now, cpu));
    }

    /// Forgets the last frame, such as when the stats were hidden meanwhile.
    pub fn forget(&mut self) {
        self.last = None;
    }
}

/// In milliseconds.
#[must_use]
pub fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The frames of the last [`SECONDS`].
#[derive(Clone, Debug, Default)]
pub struct History {
    ticks: VecDeque<Tick>,
}

impl History {
    /// A frame at `at` seconds, `interval` milliseconds after the one before, that took `cpu`
    /// milliseconds to draw.
    pub fn push(&mut self, at: f64, interval: f64, cpu: f64) {
        self.ticks.push_back(Tick { at, interval, cpu });
        while self.ticks.front().is_some_and(|t| t.at < at - SECONDS) {
            self.ticks.pop_front();
        }
    }

    /// Frames in each second, over the last one.
    #[must_use]
    pub fn rate(&self) -> Option<f64> {
        let last = self.ticks.back()?.at;
        let recent: Vec<&Tick> = self.ticks.iter().filter(|t| t.at > last - 1.0).collect();
        let ms: f64 = recent.iter().map(|t| t.interval).sum();
        (ms > 0.0).then(|| recent.len() as f64 * 1000.0 / ms)
    }

    /// Milliseconds on the processor, on average over the last second.
    #[must_use]
    pub fn cpu(&self) -> Option<f64> {
        let last = self.ticks.back()?.at;
        let recent: Vec<f64> = self
            .ticks
            .iter()
            .filter(|t| t.at > last - 1.0)
            .map(|t| t.cpu)
            .collect();
        Some(recent.iter().sum::<f64>() / recent.len() as f64)
    }

    /// For each bar from the oldest, the slowest frame in it, in milliseconds: 0 for none.
    #[must_use]
    pub fn bars(&self) -> Vec<f64> {
        let mut bars = vec![0.0; BARS];
        let Some(last) = self.ticks.back().map(|t| t.at) else {
            return bars;
        };
        let start = last - SECONDS;
        for t in &self.ticks {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Within BARS.
            let i = (((t.at - start) / SECONDS * BARS as f64) as usize).min(BARS - 1);
            bars[i] = f64::max(bars[i], t.interval);
        }
        bars
    }
}

/// The lines of the stats, from the top.
#[must_use]
pub fn lines(history: &History, stats: &Stats) -> Vec<(String, Color)> {
    let mut lines = vec![];
    let rate = history
        .rate()
        .map_or_else(|| "-".to_owned(), |r| format!("{r:.0}"));
    lines.push((format!("{rate} frames a second"), WHITE));
    let cpu = history
        .cpu()
        .map_or_else(|| "-".to_owned(), |ms| format!("{ms:.2} ms"));
    let gpu = match &stats.times {
        Times::Measured { frame, .. } => format!("{frame:.2} ms"),
        Times::Missing => "no timestamps on this card".to_owned(),
        Times::Waiting | Times::Off => "-".to_owned(),
    };
    lines.push((format!("CPU {cpu}   GPU {gpu}"), WHITE));
    if let Times::Measured { parts, .. } = &stats.times {
        for (name, ms) in parts {
            lines.push((format!("    {name} {ms:.2} ms"), DIM));
        }
    }
    lines.push((
        format!(
            "{} draw calls   {} triangles",
            stats.draw_calls,
            thousands(stats.triangles)
        ),
        WHITE,
    ));
    lines.push((
        format!(
            "{} lights in sight   {} shadow views",
            stats.lights, stats.shadow_views
        ),
        WHITE,
    ));
    let fullest = stats
        .fullest_cluster
        .map_or_else(|| "-".to_owned(), |n| n.to_string());
    lines.push((
        format!("Fullest cluster {fullest} of {CLUSTER_LIGHTS} lamps"),
        WHITE,
    ));
    #[allow(clippy::cast_precision_loss)] // Bytes of a few GiB at most.
    let mib = stats.target_bytes as f64 / f64::from(1 << 20);
    lines.push((format!("Targets {mib:.1} MiB"), WHITE));
    lines.push(("F hides the stats".to_owned(), DIM));
    lines
}

/// `12 345` rather than `12345`.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// The height and colour of each bar, from its milliseconds.
#[must_use]
#[allow(clippy::cast_possible_truncation)] // Points.
pub fn graph(bars: &[f64]) -> Vec<(f32, Color)> {
    let top = bars.iter().copied().fold(GRAPH_MS, f64::max);
    bars.iter()
        .map(|&ms| {
            let color = if ms <= 1000.0 / 59.0 {
                FAST
            } else if ms <= 1000.0 / 29.0 {
                SLOW
            } else {
                SLOWER
            };
            ((ms / top) as f32 * GRAPH[1], color)
        })
        .collect()
}

/// Draws [`lines`] and the graph in a box at the top right.
pub struct Readout {
    pub history: History,
    painter: Painter,
    overlay: Overlay,
}

impl Readout {
    #[must_use]
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        Self {
            history: History::default(),
            painter: Painter::new(),
            overlay: Overlay::new(gpu, format),
        }
    }

    /// `scale` is pixels per point, as a window's scale factor.
    pub fn draw(&mut self, gpu: &Gpu, frame: &Frame, stats: &Stats, scale: f32) {
        let bars = graph(&self.history.bars())
            .into_iter()
            .map(|(height, color)| Shown {
                width: Some(GRAPH[0] / BARS as f32),
                height: Some(height),
                grow: 0.0,
                padding: 0.0,
                background: Some(color),
                content: boxes(Direction::Row, Align::Start, vec![]),
            })
            .collect();
        let mut children = vec![Shown {
            width: Some(GRAPH[0]),
            height: Some(GRAPH[1]),
            grow: 0.0,
            padding: 0.0,
            background: Some(GRAPH_BACK),
            content: boxes(Direction::Row, Align::End, bars),
        }];
        for (text, color) in lines(&self.history, stats) {
            children.push(Shown::text(&text, 14.0, color));
        }
        let panel = Shown {
            width: Some(GRAPH[0] + 24.0),
            height: None,
            grow: 0.0,
            padding: 12.0,
            background: Some(BACK),
            content: boxes(Direction::Column, Align::Start, children),
        };
        let root = Shown {
            width: None,
            height: None,
            grow: 0.0,
            padding: 12.0,
            background: None,
            content: boxes(Direction::Column, Align::End, vec![panel]),
        };
        let overlay = &mut self.overlay;
        let quads = self
            .painter
            .paint(Some(&root), frame.size(), scale, |change| match change {
                AtlasChange::Resize(size) => overlay.resize_atlas(gpu, size),
                AtlasChange::Write { at, size, pixels } => {
                    overlay.write_atlas(gpu, at, size, pixels);
                }
            });
        overlay.draw(gpu, frame, &quads);
    }
}

fn boxes(direction: Direction, align: Align, children: Vec<Shown>) -> ShownContent {
    ShownContent::Boxes {
        direction,
        gap: 4.0 * f32::from(u8::from(matches!(direction, Direction::Column))),
        align,
        justify: Align::Start,
        children,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_gives_each_frame_after_the_next_one_starts() {
        let start = Instant::now();
        let mut clock = Clock::new(start);
        assert_eq!(clock.start(start), None, "no frame before the first");
        clock.drawn(start + Duration::from_millis(500), 3.0);
        let next = start + Duration::from_millis(520);
        let (at, interval, cpu) = clock.start(next).unwrap();
        assert!((at - 0.52).abs() < 1e-9 && (interval - 20.0).abs() < 1e-9);
        assert_eq!(cpu, 3.0);
        clock.forget();
        assert_eq!(clock.start(next), None);
        assert!((ms(Duration::from_micros(1500)) - 1.5).abs() < 1e-12);
    }

    #[test]
    fn the_rate_and_the_cpu_are_those_of_the_last_second() {
        let mut history = History::default();
        assert_eq!((history.rate(), history.cpu()), (None, None));
        // Two seconds at 20 a second, then one at 50.
        for i in 0..40 {
            history.push(f64::from(i) * 0.05, 50.0, 10.0);
        }
        for i in 1..=50 {
            history.push(2.0 + f64::from(i) * 0.02, 20.0, 4.0);
        }
        assert!((history.rate().unwrap() - 50.0).abs() < 1e-9);
        assert!((history.cpu().unwrap() - 4.0).abs() < 1e-9);
        // Older than the graph shows is forgotten.
        history.push(10.0, 20.0, 4.0);
        assert_eq!(history.ticks.len(), 1);
    }

    #[test]
    fn each_bar_keeps_its_slowest_frame() {
        let mut history = History::default();
        assert_eq!(history.bars(), vec![0.0; BARS]);
        history.push(0.0, 16.0, 1.0);
        history.push(0.001, 40.0, 1.0);
        history.push(SECONDS, 10.0, 1.0);
        let bars = history.bars();
        assert_eq!((bars[0], bars[BARS - 1]), (40.0, 10.0));
        assert_eq!(bars[1..BARS - 1].iter().sum::<f64>(), 0.0);
        let shown = graph(&bars);
        // The slowest frame is at the top, and fast ones are green.
        assert_eq!(shown[0], (GRAPH[1], SLOWER));
        assert_eq!(shown[BARS - 1].1, FAST);
        assert_eq!(graph(&[25.0])[0].1, SLOW);
        assert!((graph(&[GRAPH_MS / 2.0])[0].0 - GRAPH[1] / 2.0).abs() < 1e-4);
    }

    #[test]
    fn the_lines_say_each_number_and_what_is_missing() {
        let mut history = History::default();
        history.push(0.0, 20.0, 2.5);
        let stats = Stats {
            draw_calls: 12,
            triangles: 1_234_567,
            lights: 257,
            shadow_views: 11,
            fullest_cluster: Some(87),
            target_bytes: 3 << 20,
            times: Times::Measured {
                parts: vec![("scene".to_owned(), 1.5), ("bloom".to_owned(), 0.25)],
                frame: 2.0,
            },
            ..Stats::default()
        };
        let text: Vec<String> = lines(&history, &stats).into_iter().map(|l| l.0).collect();
        assert_eq!(
            text,
            [
                "50 frames a second",
                "CPU 2.50 ms   GPU 2.00 ms",
                "    scene 1.50 ms",
                "    bloom 0.25 ms",
                "12 draw calls   1 234 567 triangles",
                "257 lights in sight   11 shadow views",
                "Fullest cluster 87 of 128 lamps",
                "Targets 3.0 MiB",
                "F hides the stats",
            ]
        );
        let missing = Stats {
            times: Times::Missing,
            ..Stats::default()
        };
        let text: Vec<String> = lines(&History::default(), &missing)
            .into_iter()
            .map(|l| l.0)
            .collect();
        assert_eq!(text[0], "- frames a second");
        assert_eq!(text[1], "CPU -   GPU no timestamps on this card");
        assert_eq!(text[4], "Fullest cluster - of 128 lamps");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1 000");
    }

    #[test]
    fn the_readout_draws_on_a_device_that_draws_nothing() {
        let gpu = Gpu::noop();
        let canvas = kepler_render::Canvas::new(&gpu, [640, 360]);
        let mut readout = Readout::new(&gpu, kepler_render::Canvas::FORMAT);
        for i in 0..10 {
            readout.history.push(f64::from(i) * 0.016, 16.0, 3.0);
            readout.draw(&gpu, &canvas.frame(), &Stats::default(), 1.0);
        }
    }
}
