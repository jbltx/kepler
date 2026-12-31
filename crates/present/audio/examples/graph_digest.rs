//! A fixed graph with every block and a sound heard from where it is, for comparing platforms. `tests/dsp.rs` pins its number natively;
//! `cargo run -p kepler-audio --example graph_digest` prints it.
//!
//! As wasm, it needs an export, which needs `#[unsafe(no_mangle)]` on [`graph_digest`] and a line in
//! `gates/rules/unsafe.txt`. With one, built for `wasm32-unknown-unknown` in debug and in release,
//! it gave the same number as natively. rodio's build for the browser brings imports of
//! wasm-bindgen that the graph never calls: empty functions can stand in for them.
//!
//! With a goblin that moves past a moving listener (`space`, `steer` and a pitch between samples),
//! a `cdylib` outside the workspace that includes this file and exports `graph_digest` gave
//! `832a6b8932afdf96` under node, in debug and in release, as natively: the same bits, so within
//! any tolerance.

use kepler_audio::dsp::{Biquad, Envelope, Shape};
use kepler_audio::space::{Listener, Scene, Space};
use kepler_audio::{Graph, MASTER, Play, Steer};
use std::collections::BTreeMap;

const RATE: u32 = 48_000;

/// White noise from xorshift32, made from integers only.
fn noise(seed: u32, samples: usize) -> Vec<f32> {
    let mut x = seed;
    (0..samples)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as f32 / (1 << 23) as f32 - 1.0
        })
        .collect()
}

/// Two seconds of the graph, left and right in turn.
#[must_use]
pub fn render() -> Vec<f32> {
    let mut graph = Graph::new(RATE, 60);
    let echo = graph.bus(MASTER);
    graph.delay(echo, 7_919, 0.4);
    graph.filter(
        echo,
        Biquad::new(Shape::HighShelf(-6.0), 3_000.0, 0.7, RATE),
    );
    let low = graph.bus(MASTER);
    graph.filter(low, Biquad::new(Shape::LowPass, 800.0, 0.9, RATE));
    graph.filter(low, Biquad::new(Shape::LowShelf(4.0), 120.0, 0.7, RATE));
    graph.send(low, echo, 0.3).expect("older");
    let high = graph.bus(MASTER);
    graph.filter(high, Biquad::new(Shape::HighPass, 2_000.0, 0.7, RATE));
    graph.filter(high, Biquad::new(Shape::BandPass, 5_000.0, 3.0, RATE));
    graph.set_gain(high, 0.8);
    graph.send(high, echo, 0.5).expect("older");

    let envelope = Envelope {
        attack: 480,
        decay: 2_400,
        sustain: 0.6,
        release: 4_800,
    };
    let hum = graph.play(
        noise(0x9e37_79b9, 12_000).into(),
        Play {
            bus: low,
            gain: 3.0,
            pan: -0.4,
            looping: true,
            pitch: 1.0,
            envelope: Some(envelope),
        },
        graph.sample_of(3),
    );
    graph.stop(hum, graph.sample_of(70));
    for (i, tick) in [10, 25, 26, 80].into_iter().enumerate() {
        let play = Play {
            bus: high,
            gain: 2.5,
            pan: 0.7 - 0.45 * i as f32,
            envelope: Some(envelope),
            ..Play::default()
        };
        graph.play(
            noise(0x2545_f491 + i as u32, 9_000).into(),
            play,
            graph.sample_of(tick),
        );
    }
    // A goblin runs past a listener who walks the other way, heard from where it is: its gain, its
    // pan and a Doppler pitch between samples follow the scene each frame of 60.
    let space = Space {
        speed_of_sound: 40.0,
        ..Space::default()
    };
    let mut scene = Scene::new(space);
    const GOBLIN: u64 = 1;
    let frame = RATE as usize / 60;
    let at = |i: usize| {
        let t = i as f32 / 60.0;
        let listener = Listener::looking([-2.0 * t, 1.5, 3.0], [-2.0 * t, 0.0, -1.0]);
        (
            listener,
            BTreeMap::from([(GOBLIN, [12.0 * t - 12.0, 0.0, -2.0])]),
        )
    };
    let (listener, goblins) = at(0);
    scene.place(listener, &goblins, 0.0);
    let steer = |scene: &Scene| scene.hear(GOBLIN).expect("placed");
    let first = steer(&scene);
    let run = graph.play(
        noise(0x1b87_3593, 7_000).into(),
        Play {
            gain: 3.0 * first.gain,
            pan: first.pan,
            pitch: first.pitch,
            looping: true,
            envelope: Some(envelope),
            ..Play::default()
        },
        graph.sample_of(1),
    );
    let frames = 2 * RATE as usize / frame;
    let mut out = vec![0.0; 2 * frame * frames];
    for (i, chunk) in out.chunks_mut(2 * frame).enumerate() {
        if i > 0 {
            let (listener, goblins) = at(i);
            scene.place(listener, &goblins, 1.0 / 60.0);
            let heard = steer(&scene);
            graph.steer(
                run,
                Steer {
                    gain: 3.0 * heard.gain,
                    ..heard
                },
            );
        }
        graph.render(chunk);
    }
    out
}

/// One number for every sample (FNV-1a over their bits).
#[must_use]
pub fn graph_digest() -> u64 {
    render()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, sample| {
            (hash ^ u64::from(sample.to_bits())).wrapping_mul(0x100_0000_01b3)
        })
}

#[allow(dead_code)]
fn main() {
    println!("{:016x}", graph_digest());
}
