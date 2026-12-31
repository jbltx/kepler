//! Each block of the graph against a reference: the response of a filter at set frequencies, the pan
//! law, the impulse response of a delay, the curve of an envelope.

use kepler_audio::dsp::{Biquad, Delay, Envelope, Limiter, Shape, decibels, pan};
use kepler_audio::{Graph, MASTER, Play, Steer};
use std::f64::consts::{FRAC_1_SQRT_2, TAU};

const RATE: u32 = 48_000;

/// What a filter does to a sine at `frequency`, in dB: the loudness of its second second against the
/// sine's, once the filter has settled.
fn response(mut filter: Biquad, frequency: f64) -> f64 {
    let rate = f64::from(RATE);
    let sine = |i: u32| (TAU * frequency * f64::from(i) / rate).sin() as f32;
    let (mut into, mut out) = (0.0_f64, 0.0_f64);
    for i in 0..2 * RATE {
        let x = sine(i);
        let y = filter.process(x);
        if i >= RATE {
            into += f64::from(x * x);
            out += f64::from(y * y);
        }
    }
    10.0 * (out / into).log10()
}

fn near(got: f64, want: f64, within: f64, what: &str) {
    assert!(
        (got - want).abs() <= within,
        "{what}: {got:.3}, not {want:.3}"
    );
}

/// The response of an analog second-order filter, which the bilinear transform keeps at the corner
/// and maps closely well below it.
#[test]
fn a_low_pass_is_flat_below_its_frequency_and_falls_12_db_an_octave_above() {
    let q = FRAC_1_SQRT_2 as f32;
    let filter = Biquad::new(Shape::LowPass, 1000.0, q, RATE);
    near(response(filter, 50.0), 0.0, 0.05, "50 Hz");
    near(response(filter, 1000.0), -3.01, 0.05, "the corner");
    // Butterworth: 10 log10(1 + (f/fc)^4), less near Nyquist, where the transform squeezes.
    near(response(filter, 4000.0), -24.1, 0.5, "two octaves up");
    assert!(response(filter, 20_000.0) < -50.0, "near Nyquist");
}

#[test]
fn a_high_pass_is_the_mirror() {
    let q = FRAC_1_SQRT_2 as f32;
    let filter = Biquad::new(Shape::HighPass, 1000.0, q, RATE);
    near(response(filter, 10_000.0), 0.0, 0.1, "10 kHz");
    near(response(filter, 1000.0), -3.01, 0.05, "the corner");
    near(response(filter, 250.0), -24.1, 0.1, "two octaves down");
}

#[test]
fn a_band_pass_peaks_at_0_db_and_is_3_db_down_at_the_edges_of_its_band() {
    // With a q of 2 the edges are where f/fc - fc/f = ±1/2.
    let filter = Biquad::new(Shape::BandPass, 2000.0, 2.0, RATE);
    near(response(filter, 2000.0), 0.0, 0.05, "the centre");
    let root = 4.25_f64.sqrt();
    let (low, high) = (1000.0 * (root - 0.5), 1000.0 * (root + 0.5));
    // The bilinear transform squeezes the band a little, more at the top.
    near(response(filter, low), -3.01, 0.15, "the lower edge");
    near(response(filter, high), -3.01, 0.3, "the upper edge");
    assert!(response(filter, 200.0) < -20.0);
}

#[test]
fn a_shelf_lifts_its_side_and_half_as_much_at_its_frequency() {
    let q = FRAC_1_SQRT_2 as f32;
    let low = Biquad::new(Shape::LowShelf(6.0), 500.0, q, RATE);
    near(response(low, 30.0), 6.0, 0.05, "low shelf, below");
    near(response(low, 500.0), 3.0, 0.05, "low shelf, at");
    near(response(low, 15_000.0), 0.0, 0.05, "low shelf, above");
    let high = Biquad::new(Shape::HighShelf(-12.0), 4000.0, q, RATE);
    near(response(high, 100.0), 0.0, 0.05, "high shelf, below");
    near(response(high, 4000.0), -6.0, 0.05, "high shelf, at");
    near(response(high, 22_000.0), -12.0, 0.1, "high shelf, above");
}

#[test]
fn panning_keeps_the_power_and_the_middle_is_3_db_down_each_side() {
    for step in -10..=10 {
        let (left, right) = pan(step as f32 / 10.0);
        assert!((left * left + right * right - 1.0).abs() < 1e-6, "{step}");
        assert!(left >= 0.0 && right >= 0.0);
    }
    let (left, right) = pan(0.0);
    let db = |g: f32| 20.0 * g.log10();
    assert!((db(left) + 3.01).abs() < 0.01 && (db(right) + 3.01).abs() < 0.01);
    assert_eq!(pan(-1.0), (1.0, 0.0));
    assert!(pan(1.0).0 < 1e-7 && (pan(1.0).1 - 1.0).abs() < 1e-7);
    // Past the edge stays at the edge.
    assert_eq!(pan(-3.0), pan(-1.0));
    assert!((decibels(-6.0) - 0.501_187).abs() < 1e-6);
    assert!((decibels(20.0) - 10.0).abs() < 1e-5);
}

#[test]
fn the_impulse_response_of_a_delay_is_its_echoes() {
    let mut delay = Delay::new(5, 0.5);
    let out: Vec<f32> = (0..16)
        .map(|i| delay.process(if i == 0 { 1.0 } else { 0.0 }))
        .collect();
    let want = [
        0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.25,
    ];
    assert_eq!(out, want);
    // A length of 0 is one sample.
    let mut short = Delay::new(0, 0.0);
    assert_eq!([short.process(1.0), short.process(0.0)], [0.0, 1.0]);
}

#[test]
fn an_envelope_rises_falls_holds_and_lets_go_in_straight_lines() {
    let envelope = Envelope {
        attack: 10,
        decay: 20,
        sustain: 0.5,
        release: 40,
    };
    let held: Vec<f32> = [0, 5, 10, 20, 30, 1000]
        .map(|age| envelope.held(age))
        .to_vec();
    assert_eq!(held, [0.0, 0.5, 1.0, 0.75, 0.5, 0.5]);
    assert_eq!(envelope.released(1000, 0), Some(0.5));
    assert_eq!(envelope.released(1000, 10), Some(0.375));
    assert_eq!(envelope.released(1000, 40), None);
    // Let go during the attack: from where it got to.
    assert_eq!(envelope.released(5, 20), Some(0.25));
    let instant = Envelope {
        attack: 0,
        decay: 0,
        sustain: 1.0,
        release: 0,
    };
    assert_eq!(instant.held(0), 1.0);
    assert_eq!(instant.released(0, 0), None);
}

#[test]
fn a_limiter_holds_the_ceiling_and_gives_the_gain_back() {
    let mut limiter = Limiter::new(1.0, 100);
    // Quiet goes through untouched.
    assert_eq!(limiter.process([0.5, -0.25]), [0.5, -0.25]);
    let loud: Vec<[f32; 2]> = (0..1000)
        .map(|i| {
            let x = 4.0 * (i as f32 * 0.05).sin();
            limiter.process([x, x * 0.5])
        })
        .collect();
    let peak = loud
        .iter()
        .fold(0.0_f32, |m, [l, r]| m.max(l.abs()).max(r.abs()));
    assert!(peak <= 1.0 + 1e-6 && peak > 0.99, "{peak}");
    // Both channels get the same gain.
    for [l, r] in &loud {
        assert!((l * 0.5 - r).abs() < 1e-6);
    }
    // Ten release times later it is nearly back.
    let mut last = [0.0; 2];
    for _ in 0..1000 {
        last = limiter.process([0.5, 0.5]);
    }
    assert!((last[0] - 0.5).abs() < 1e-4, "{last:?}");
}

#[test]
fn a_voice_starts_on_its_sample_and_a_tick_is_a_sample() {
    let mut graph = Graph::new(RATE, 60);
    assert_eq!(graph.sample_of(0), 0);
    assert_eq!(graph.sample_of(1), 800);
    assert_eq!(graph.sample_of(61), 48_800);
    let at = graph.sample_of(2) + 3;
    graph.play(vec![1.0, 0.5].into(), Play::default(), at);
    let mut out = vec![0.0; 2 * 1610];
    graph.render(&mut out);
    let (left, _) = pan(0.0);
    let heard: Vec<usize> = (0..1610).filter(|i| out[2 * i] != 0.0).collect();
    assert_eq!(heard, [1603, 1604]);
    assert_eq!(out[2 * 1603], left);
    assert_eq!(out[2 * 1604], 0.5 * left);
    assert_eq!(graph.voices(), 0, "over at its end");
    // Too late: at the next frame.
    graph.play(vec![1.0].into(), Play::default(), 5);
    graph.render(&mut out[..2]);
    assert_eq!(out[0], left);
}

#[test]
fn a_loop_plays_until_its_release_ends() {
    let mut graph = Graph::new(RATE, 60);
    let play = Play {
        looping: true,
        pitch: 1.0,
        pan: -1.0,
        gain: 0.5,
        envelope: Some(Envelope {
            attack: 0,
            decay: 0,
            sustain: 1.0,
            release: 4,
        }),
        ..Play::default()
    };
    let voice = graph.play(vec![1.0, -1.0, 0.0].into(), play, 0);
    graph.stop(voice, 7);
    let mut out = vec![0.0; 2 * 12];
    graph.render(&mut out);
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    assert_eq!(
        left,
        [
            0.5, -0.5, 0.0, 0.5, -0.5, 0.0, 0.5, -0.5, 0.0, 0.25, -0.125, 0.0
        ]
    );
    assert!(out.iter().skip(1).step_by(2).all(|r| r.abs() < 1e-7));
    assert_eq!(graph.voices(), 0);
}

#[test]
fn buses_feed_their_output_and_send_to_older_buses() {
    let mut graph = Graph::new(RATE, 60);
    let echo = graph.bus(MASTER);
    graph.delay(echo, 3, 0.0);
    let dry = graph.bus(MASTER);
    graph.set_gain(dry, 0.5);
    graph.send(dry, echo, 0.25).unwrap();
    assert!(graph.send(echo, dry, 1.0).is_err(), "a loop");
    let play = Play {
        bus: dry,
        pan: -1.0,
        ..Play::default()
    };
    graph.play(vec![1.0].into(), play, 0);
    let mut out = vec![0.0; 2 * 6];
    graph.render(&mut out);
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    // The dry half now, and a quarter of it three samples later.
    assert_eq!(left, [0.5, 0.0, 0.0, 0.125, 0.0, 0.0]);
}

#[test]
fn a_filter_on_a_bus_filters_what_plays_into_it() {
    let mut graph = Graph::new(RATE, 60);
    let bus = graph.bus(MASTER);
    graph.filter(bus, Biquad::new(Shape::LowPass, 100.0, 0.7, RATE));
    let fast: Vec<f32> = (0..RATE / 10)
        .map(|i| if i % 2 == 0 { 0.5 } else { -0.5 })
        .collect();
    let play = Play {
        bus,
        ..Play::default()
    };
    graph.play(fast.into(), play, 0);
    let mut out = vec![0.0; 2 * RATE as usize / 10];
    graph.render(&mut out);
    let peak = out[out.len() / 2..]
        .iter()
        .fold(0.0_f32, |m, s| m.max(s.abs()));
    assert!(peak < 1e-4, "{peak}");
}

#[test]
fn the_master_never_goes_past_1() {
    let mut graph = Graph::new(RATE, 60);
    let loud: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.03).sin()).collect();
    for _ in 0..8 {
        graph.play(loud.clone().into(), Play::default(), 0);
    }
    let mut out = vec![0.0; 2 * 4800];
    graph.render(&mut out);
    let peak = out.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    assert!(peak <= 1.0 + 1e-6 && peak > 0.99, "{peak}");
}

#[path = "../examples/graph_digest.rs"]
mod graph_digest;

/// The same number came out of `examples/graph_digest.rs` as wasm, see there. If you change the
/// graph or a block, take the new number from both.
#[test]
fn a_fixed_graph_gives_the_same_bits_natively_and_as_wasm() {
    let out = graph_digest::render();
    assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 1.0 + 1e-6));
    assert!(out.iter().any(|s| s.abs() > 0.1), "it plays");
    assert_eq!(
        format!("{:016x}", graph_digest::graph_digest()),
        "832a6b8932afdf96"
    );
}

#[test]
fn a_voice_stopped_before_it_starts_is_gone_at_its_stop() {
    let mut graph = Graph::new(RATE, 60);
    let voice = graph.play(vec![1.0].into(), Play::default(), 1_000_000);
    graph.stop(voice, 3);
    let mut out = vec![0.0; 2 * 3];
    graph.render(&mut out);
    assert_eq!(graph.voices(), 1, "waits until its stop");
    graph.render(&mut out[..2]);
    assert_eq!(graph.voices(), 0, "gone at its stop, not at its start");
    assert!(out.iter().all(|s| *s == 0.0));
}

#[test]
#[should_panic(expected = "not whole frames")]
fn half_a_frame_is_refused() {
    Graph::new(RATE, 60).render(&mut [0.0; 3]);
}

#[test]
#[should_panic(expected = "needs 0 < frequency < 24000 Hz")]
fn a_filter_past_nyquist_is_refused() {
    let _ = Biquad::new(Shape::LowPass, 24_000.0, FRAC_1_SQRT_2 as f32, RATE);
}

#[test]
#[should_panic(expected = "needs 0 < frequency")]
fn a_filter_at_0_hz_is_refused() {
    let _ = Biquad::new(Shape::HighPass, 0.0, FRAC_1_SQRT_2 as f32, RATE);
}

#[test]
#[should_panic(expected = "needs 0 < frequency")]
fn a_filter_at_nan_hz_is_refused() {
    let _ = Biquad::new(Shape::HighPass, f32::NAN, FRAC_1_SQRT_2 as f32, RATE);
}

#[test]
#[should_panic(expected = "finite q above 0")]
fn a_filter_with_q_0_is_refused() {
    let _ = Biquad::new(Shape::BandPass, 1000.0, 0.0, RATE);
}

#[test]
#[should_panic(expected = "finite q above 0")]
fn a_filter_with_an_infinite_q_is_refused() {
    let _ = Biquad::new(Shape::BandPass, 1000.0, f32::INFINITY, RATE);
}

#[test]
#[should_panic(expected = "finite gain")]
fn a_shelf_with_a_nan_gain_is_refused() {
    let _ = Biquad::new(
        Shape::HighShelf(f32::NAN),
        1000.0,
        FRAC_1_SQRT_2 as f32,
        RATE,
    );
}

#[test]
#[should_panic(expected = "overflows")]
fn a_filter_with_a_q_that_overflows_alpha_is_refused() {
    let _ = Biquad::new(Shape::BandPass, 12_000.0, f32::from_bits(1), RATE);
}

#[test]
#[should_panic(expected = "overflows")]
fn a_shelf_with_a_gain_that_overflows_is_refused() {
    let _ = Biquad::new(Shape::LowShelf(2_000.0), 1000.0, FRAC_1_SQRT_2 as f32, RATE);
}

#[test]
#[should_panic(expected = "overflows")]
fn a_high_shelf_with_a_gain_that_overflows_is_refused() {
    let _ = Biquad::new(
        Shape::HighShelf(2_000.0),
        1000.0,
        FRAC_1_SQRT_2 as f32,
        RATE,
    );
}

/// At 23 999 Hz the rounded coefficients put a pole on -1: a high-pass there would ring forever.
#[test]
#[should_panic(expected = "unstable")]
fn a_filter_whose_rounded_pole_is_on_the_unit_circle_is_refused() {
    let _ = Biquad::new(Shape::HighPass, 23_999.0, FRAC_1_SQRT_2 as f32, RATE);
}

#[test]
fn a_filter_just_below_nyquist_stays_finite() {
    let mut filter = Biquad::new(Shape::LowPass, 23_990.0, FRAC_1_SQRT_2 as f32, RATE);
    let mut x = 1.0;
    for _ in 0..RATE {
        assert!(filter.process(x).is_finite());
        x = -x;
    }
}

/// At 1 Hz the cosine of the step rounds to 1 in `f32`, and the rounded poles leave the unit circle:
/// the impulse response would grow until it is infinite.
#[test]
#[should_panic(expected = "unstable")]
fn a_filter_whose_rounded_poles_are_unstable_is_refused() {
    let _ = Biquad::new(Shape::HighPass, 1.0, FRAC_1_SQRT_2 as f32, RATE);
}

/// The impulse response of a low filter that is still stable dies away instead of growing.
#[test]
fn the_impulse_response_of_a_low_high_pass_dies_away() {
    for frequency in [5.0, 20.0] {
        let mut filter = Biquad::new(Shape::HighPass, frequency, FRAC_1_SQRT_2 as f32, RATE);
        let mut last = 0.0_f32;
        for i in 0..20 * RATE {
            let y = filter.process(if i == 0 { 1.0 } else { 0.0 });
            assert!(y.abs() <= 1.0, "{frequency} Hz: sample {i} is {y}");
            last = y;
        }
        assert!(last.abs() < 1e-3, "{frequency} Hz: still {last} after 20 s");
    }
}

#[test]
fn a_steered_voice_glides_to_its_new_gain_and_pan_in_a_hundredth_of_a_second() {
    let mut graph = Graph::new(RATE, 60);
    let voice = graph.play(vec![0.5; 4_800].into(), Play::default(), 0);
    let mut out = vec![0.0; 2 * 10];
    graph.render(&mut out);
    let (left, right) = pan(0.0);
    assert_eq!(out[..2], [0.5 * left, 0.5 * right]);
    graph.steer(
        voice,
        Steer {
            gain: 0.25,
            pan: -1.0,
            pitch: 1.0,
        },
    );
    let glide = (RATE / 100) as usize;
    let mut out = vec![0.0; 2 * (glide + 1)];
    graph.render(&mut out);
    // The first frame is as before, then each a step on the way.
    assert_eq!(out[..2], [0.5 * left, 0.5 * right]);
    // Halfway, the gain and the left side are each halfway.
    let half = 2 * (glide / 2);
    assert!(
        (out[half] - 0.5 * 0.625 * (left + 1.0) / 2.0).abs() < 1e-4,
        "{}",
        out[half]
    );
    assert_eq!(out[2 * glide..], [0.125, 0.0]);
    assert!(graph.has(voice));
    // Over, it can't be steered.
    let mut rest = vec![0.0; 2 * 4_800];
    graph.render(&mut rest);
    assert!(!graph.has(voice));
    graph.steer(
        voice,
        Steer {
            gain: 1.0,
            pan: 0.0,
            pitch: 1.0,
        },
    );
}

#[test]
fn a_higher_pitch_plays_faster_and_between_samples_on_a_line() {
    let mut graph = Graph::new(RATE, 60);
    let clip: kepler_audio::Clip = vec![0.0, 0.4, 0.8, 0.4].into();
    let left = pan(-1.0).0;
    let at = |pitch: f32, looping: bool, frames: usize| {
        let mut graph = Graph::new(RATE, 60);
        let play = Play {
            pan: -1.0,
            pitch,
            looping,
            ..Play::default()
        };
        graph.play(clip.clone(), play, 0);
        let mut out = vec![0.0; 2 * frames];
        graph.render(&mut out);
        (
            out.iter().step_by(2).map(|s| s / left).collect::<Vec<_>>(),
            graph.voices(),
        )
    };
    // Twice as fast: every other sample, and over in half the time.
    assert_eq!(at(2.0, false, 3), (vec![0.0, 0.8, 0.0], 0));
    // Half as fast: halfway between, on a line, and back to the start of a loop.
    let (slow, _) = at(0.5, true, 9);
    let expected = [0.0, 0.2, 0.4, 0.6, 0.8, 0.6, 0.4, 0.2, 0.0];
    for (s, e) in slow.iter().zip(expected) {
        assert!((s - e).abs() < 1e-6, "{slow:?}");
    }
    // Past the end of a clip that doesn't loop is silence.
    let (once, _) = at(0.5, false, 8);
    assert!((once[7] - 0.2).abs() < 1e-6, "{once:?}");
    graph.play(clip, Play::default(), 0);
}

#[test]
#[should_panic(expected = "finite pitch above 0")]
fn a_pitch_of_0_is_refused() {
    let mut graph = Graph::new(RATE, 60);
    graph.play(
        vec![1.0].into(),
        Play {
            pitch: 0.0,
            ..Play::default()
        },
        0,
    );
}

#[test]
#[should_panic(expected = "finite pitch above 0")]
fn a_steer_to_a_nan_pitch_is_refused() {
    let mut graph = Graph::new(RATE, 60);
    let voice = graph.play(vec![1.0].into(), Play::default(), 0);
    graph.steer(
        voice,
        Steer {
            gain: 1.0,
            pan: 0.0,
            pitch: f32::NAN,
        },
    );
}
