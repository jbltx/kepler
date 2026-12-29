//! Effect documents from end to end: their errors, the measured run, the targets, and the shaders
//! that the graphics card runs.

use kepler_math::Vec3;
use kepler_vfx::{
    Blend, Effect, LONGEST, Measure, Modifier, Position, Run, STEP, Target, Velocity, check,
    measure, sim,
};

/// A small fountain that every test changes a little.
const FOUNTAIN: &str = r##"
name = "fountain"
about = "a blue fountain"
seed = 3
capacity = 512

[spawn]
rate = 200
duration = 0.5
bursts = [{ at = 0.0, count = 20 }]

[init]
position = { shape = "point", at = [0, 0, 0] }
velocity = { shape = "cone", axis = [0, 1, 0], angle = 10, speed = "random(4, 5)" }
life = "random(0.8, 1.0)"
size = 0.1
color = "#4080ff"

[[update]]
modifier = "gravity"

[render]
color = [[0.0, "#ffffff"], [1.0, "#ffffff00"]]
"##;

fn effect(text: &str) -> Effect {
    Effect::parse(text).unwrap_or_else(|e| panic!("{e}"))
}

/// The fountain with the lines of `lines` in `[section]`, each in place of the line of the same key.
/// The section `""` is the top of the document.
fn with(section: &str, lines: &str) -> String {
    let key = |l: &str| l.split('=').next().unwrap_or("").trim().to_owned();
    let keys: Vec<String> = lines.lines().map(key).collect();
    let mut out = vec![];
    let mut inside = section.is_empty();
    let mut found = section.is_empty();
    if inside {
        out.push(lines.to_owned());
    }
    for l in FOUNTAIN.lines() {
        if l.starts_with('[') {
            inside = l == format!("[{section}]");
            if inside {
                found = true;
                out.push(l.to_owned());
                out.push(lines.to_owned());
                continue;
            }
        }
        if inside && !l.is_empty() && keys.contains(&key(l)) {
            continue;
        }
        out.push(l.to_owned());
    }
    if !found {
        out.push(format!("[{section}]\n{lines}"));
    }
    out.join("\n")
}

fn error(text: &str) -> kepler_vfx::Error {
    Effect::parse(text).expect_err("an error")
}

#[test]
fn a_document_reads_with_its_defaults() {
    let e = effect(FOUNTAIN);
    assert_eq!((e.name.as_str(), e.seed, e.capacity), ("fountain", 3, 512));
    assert_eq!(e.spawn.bursts, vec![(0.0, 20)]);
    assert!(matches!(e.init.position, Position::Point { at } if at == Vec3::ZERO));
    assert!(matches!(e.init.velocity, Velocity::Cone { .. }));
    assert_eq!(
        e.update,
        vec![Modifier::Gravity(Vec3::new(0.0, -9.81, 0.0))]
    );
    assert_eq!(e.render.blend, Blend::Additive);
    assert!(!e.render.sort, "additive needs no order");
    assert_eq!(e.view, kepler_vfx::default_view());
    assert!(e.targets.is_empty());
    let alpha = effect(&with("render", "blend = \"alpha\""));
    assert!(alpha.render.sort, "alpha sorts unless told not to");
    let unsorted = effect(&with("render", "blend = \"alpha\"\nsort = false"));
    assert!(!unsorted.render.sort);
}

#[test]
fn every_shape_and_modifier_reads() {
    let text = r##"
name = "all"
[spawn]
rate = 10
[init]
position = { shape = "box", at = [1, 2, 3], half = [0.5, 0.5, 0.5] }
velocity = { shape = "vector", value = [1, "random(0, 1)", "time"] }
color = "#ff000080"
[[update]]
modifier = "drag"
amount = "0.5 + ratio"
[[update]]
modifier = "attractor"
at = [0, 1, 0]
strength = 3
[[update]]
modifier = "accelerate"
value = ["sin(time)", 0, 0]
[[update]]
modifier = "floor"
height = -1
bounce = 0.5
[render]
size = 0.2
color = "#00ff00"
[view]
eye = [0, 0, 10]
target = [0, 0, 0]
angle = 60
"##;
    let e = effect(text);
    assert!(matches!(e.init.position, Position::Box { .. }));
    assert!(matches!(e.init.velocity, Velocity::Vector(_)));
    assert_eq!(e.init.color[3], 128.0 / 255.0);
    assert_eq!(e.update.len(), 4);
    assert_eq!(e.render.color.len(), 1);
    assert_eq!(e.view.eye, Vec3::new(0.0, 0.0, 10.0));
    let sphere = effect(
        &with(
            "init",
            "position = { shape = \"sphere\", radius = 1, surface = true }",
        )
        .replace(
            "shape = \"cone\", axis = [0, 1, 0], angle = 10,",
            "shape = \"sphere\",",
        ),
    );
    assert!(matches!(sphere.init.velocity, Velocity::Sphere { .. }));
    // Everything runs, on the CPU and as shaders.
    for e in [&e, &sphere] {
        measure(e).unwrap();
        validate(&kepler_vfx::shader::simulate(e));
        validate(&kepler_vfx::shader::draw(e));
    }
}

/// Each case: a change to the fountain, the field it names and words of the problem.
#[test]
fn errors_name_the_field_and_a_fix() {
    let cases = [
        ("name = [", "document", "not TOML"),
        (&with("", "colour = 1")[..], "colour", "no such field"),
        (
            &FOUNTAIN.replace("name = \"fountain\"", ""),
            "name",
            "missing",
        ),
        (
            &FOUNTAIN.replace("capacity = 512", "capacity = 0"),
            "capacity",
            "at least one",
        ),
        (
            &FOUNTAIN.replace("capacity = 512", "capacity = 99999999"),
            "capacity",
            "whole number",
        ),
        (
            &FOUNTAIN.replace("seed = 3", "seed = \"x\""),
            "seed",
            "found string",
        ),
        (&with("spawn", "rate = -1"), "spawn.rate", "below 0"),
        (&with("spawn", "duration = -1"), "spawn.duration", "below 0"),
        (
            &with("spawn", "rate = 0\nbursts = []"),
            "spawn.rate",
            "nothing spawns",
        ),
        (
            &with("spawn", "bursts = [{ at = -1.0, count = 1 }]"),
            "spawn.bursts[0].at",
            "before",
        ),
        (
            &with("spawn", "bursts = [{ at = 0.0 }]"),
            "spawn.bursts[0].count",
            "missing",
        ),
        (
            &with("spawn", "bursts = [1]"),
            "spawn.bursts",
            "list of tables",
        ),
        (
            &with("spawn", "bursts = 1"),
            "spawn.bursts",
            "list of tables",
        ),
        (
            &with("init", "life = \"age\""),
            "init.life",
            "isn't known yet",
        ),
        (
            &with("init", "life = true"),
            "init.life",
            "expression in quotes",
        ),
        (
            &with("init", "color = \"red\""),
            "init.color",
            "not a colour",
        ),
        (&with("init", "color = 3"), "init.color", "found integer"),
        (
            &with("init", "position = { shape = \"torus\" }"),
            "init.position.shape",
            "no `torus`",
        ),
        (
            &with("init", "position = { shape = \"sphere\" }"),
            "init.position.radius",
            "missing",
        ),
        (
            &with("init", "position = { at = [1, 2] }"),
            "init.position.at",
            "three numbers",
        ),
        (&with("init", "position = 1"), "init.position", "a table"),
        (
            &with("init", "velocity = { shape = \"swirl\" }"),
            "init.velocity.shape",
            "no `swirl`",
        ),
        (
            &with("init", "velocity = { axis = [0, 0, 0] }"),
            "init.velocity.axis",
            "no length",
        ),
        (
            &with("init", "velocity = { angle = 200 }"),
            "init.velocity.angle",
            "from 0 to 180",
        ),
        (
            &with("init", "velocity = { shape = \"vector\", value = [1, 2] }"),
            "init.velocity.value",
            "three numbers",
        ),
        (
            &with(
                "init",
                "velocity = { shape = \"vector\", value = [1, true, 2] }",
            ),
            "init.velocity.value",
            "three numbers",
        ),
        (
            &with(
                "init",
                "velocity = { shape = \"vector\", value = [1, \"age\", 2] }",
            ),
            "init.velocity.value[1]",
            "isn't known",
        ),
        (
            &with("init", "velocity = { shape = \"vector\" }"),
            "init.velocity.value",
            "missing",
        ),
        (
            &format!("{FOUNTAIN}\n[[update]]\nmodifier = \"noise\""),
            "update[1].modifier",
            "comes later",
        ),
        (
            &format!("{FOUNTAIN}\n[[update]]\nmodifier = \"wind\""),
            "update[1].modifier",
            "no `wind`",
        ),
        (
            &format!("{FOUNTAIN}\n[[update]]\nmodifier = \"drag\"\namount = \"random(0, 1)\""),
            "update[1].amount",
            "only works where",
        ),
        (
            &format!("{FOUNTAIN}\n[[update]]\nmodifier = \"gravity\"\nstrength = 1"),
            "update[1].strength",
            "no such field",
        ),
        (
            &with("render", "kind = \"ribbon\""),
            "render.kind",
            "come later",
        ),
        (
            &with("render", "kind = \"sprite\""),
            "render.kind",
            "no `sprite`",
        ),
        (
            &with("render", "blend = \"multiply\""),
            "render.blend",
            "no `multiply`",
        ),
        (
            &with("render", "sort = 1"),
            "render.sort",
            "`true` or `false`",
        ),
        (
            &with("render", "color = [[0.5, \"#fff\"]]"),
            "render.color",
            "not a colour",
        ),
        (
            &with("render", "color = [[0.5, \"#ffffff\"], [0.2, \"#ffffff\"]]"),
            "render.color",
            "out of order",
        ),
        (
            &with("render", "color = [[0.5]]"),
            "render.color",
            "keys such as",
        ),
        (
            &with("render", "color = []"),
            "render.color",
            "keys such as",
        ),
        (&with("render", "color = 1"), "render.color", "keys such as"),
        (
            &with("render", "color = [[\"a\", \"#ffffff\"]]"),
            "render.color",
            "keys such as",
        ),
        (
            &with("render", "color = [[0.0, 1]]"),
            "render.color",
            "keys such as",
        ),
        (
            &with("render", "color = \"#ggg\""),
            "render.color",
            "not a colour",
        ),
        (
            &with("view", "target = [0, 1.5, 6]"),
            "view.target",
            "looks at itself",
        ),
        (
            &with("targets", "height = [2, 1]"),
            "targets.height",
            "is empty",
        ),
        (
            &with("targets", "height = 1"),
            "targets.height",
            "two numbers",
        ),
        (
            &with("targets", "color_to = { within = 0.1 }"),
            "targets.color_to.color",
            "missing",
        ),
        (
            &with("targets", "direction = { way = [0, 0, 0] }"),
            "targets.direction.way",
            "no length",
        ),
        (
            &with("targets", "speed = [1, 2]"),
            "targets.speed",
            "no such field",
        ),
    ];
    for (text, field, problem) in cases {
        let e = error(text);
        assert_eq!(e.field, field, "{e}");
        assert!(e.problem.contains(problem), "{field}: {e}");
        assert!(!e.fix.is_empty(), "{e}");
        assert!(e.to_string().contains("Fix: "), "{e}");
    }
}

#[test]
fn the_same_seed_gives_the_same_run_and_another_seed_another() {
    let a = measure(&effect(FOUNTAIN)).unwrap();
    assert_eq!(a, measure(&effect(FOUNTAIN)).unwrap());
    let b = measure(&effect(&FOUNTAIN.replace("seed = 3", "seed = 4"))).unwrap();
    assert_ne!(a.height, b.height);
    assert_eq!(
        a.peak_alive, b.peak_alive,
        "the count doesn't depend on the seed here"
    );
}

#[test]
fn a_run_measures_what_the_particles_did() {
    let report = measure(&effect(FOUNTAIN)).unwrap();
    // Thrown up at 4 to 5 m/s, they rise v²/2g: about 0.8 to 1.3 m.
    assert!((0.7..1.35).contains(&report.height), "{report:?}");
    assert!(report.spread < 0.8 * report.height, "a narrow cone");
    // A burst of 20 and 100 from the rate, all alive at once at 0.5 s.
    assert_eq!(report.peak_alive, 120);
    assert!(
        report.ended && (1.3..1.55).contains(&report.duration),
        "{report:?}"
    );
    assert_eq!(
        report.alive[0], 23,
        "the burst and the rate's, in the first step"
    );
    assert_eq!(report.dropped, 0);
    // They die before they fall as fast as they rose, and sideways cancels out.
    assert!(report.direction.y > 0.9, "{:?}", report.direction);
    // Blue times white, then blue fading.
    assert_eq!(report.colors()[0], "#4080ff");
    assert!(
        report.coverage > 0.0 && report.coverage < 0.2,
        "{}",
        report.coverage
    );
    let [low, high] = report.bounds;
    assert!(low.y >= -2.0 && high.y > 0.7, "{low:?} {high:?}");
    let summary = report.summary();
    assert!(summary.starts_with("120 particles, blue"), "{summary}");
    assert!(summary.contains("gone by 1."), "{summary}");
}

#[test]
fn the_summary_says_how_they_move() {
    let rise = with("init", "life = 0.5").replace("[[update]]\nmodifier = \"gravity\"\n", "");
    let report = measure(&effect(&rise)).unwrap();
    assert!(report.summary().contains("rising"), "{}", report.summary());
    let fall = rise.replace("axis = [0, 1, 0]", "axis = [0, -1, 0]");
    assert!(
        measure(&effect(&fall))
            .unwrap()
            .summary()
            .contains("falling")
    );
    let across = rise.replace("axis = [0, 1, 0]", "axis = [1, 0, 0]");
    assert!(
        measure(&effect(&across))
            .unwrap()
            .summary()
            .contains("drifting")
    );
    let still = rise.replace("speed = \"random(4, 5)\"", "speed = 0");
    let report = measure(&effect(&still)).unwrap();
    assert!(
        report.summary().contains("standing"),
        "{}",
        report.summary()
    );
    assert_eq!(report.direction, Vec3::ZERO);
    let red = with("init", "color = \"#ff0000\"").replace("#ffffff00", "#ffffff");
    assert!(measure(&effect(&red)).unwrap().summary().contains(", red,"));
    let none = with("init", "life = 0");
    let report = measure(&effect(&none)).unwrap();
    assert_eq!(
        report.peak_alive, 23,
        "the burst and the rate's, alive for the step they start in"
    );
    let never = with("spawn", "bursts = [{ at = 30.0, count = 1 }]\nrate = 0");
    let report = measure(&effect(&never)).unwrap();
    assert_eq!(report.summary(), "nothing: no particle lived");
    assert_eq!(report.bounds, [Vec3::ZERO; 2]);
}

#[test]
fn a_run_ends_at_the_longest_and_says_so() {
    let report = measure(&effect(&with("init", "life = 100"))).unwrap();
    assert!(!report.ended);
    assert!(report.duration >= LONGEST && report.duration < LONGEST + 2.0 * STEP);
    assert!(report.summary().contains("still alive at 20 s"));
}

#[test]
fn particles_beyond_the_capacity_are_dropped_and_counted() {
    let e = effect(&FOUNTAIN.replace("capacity = 512", "capacity = 50"));
    let report = measure(&e).unwrap();
    assert_eq!(report.peak_alive, 50);
    assert_eq!(report.dropped, 70);
}

#[test]
fn a_number_that_isnt_finite_names_its_field() {
    let e = effect(&with("init", "size = \"sqrt(0 - 1)\""));
    let err = measure(&e).unwrap_err();
    assert_eq!(err.field, "init.size");
    let e = effect(&format!(
        "{FOUNTAIN}\n[[update]]\nmodifier = \"accelerate\"\nvalue = [\"1 / (age - age)\", 0, 0]"
    ));
    assert_eq!(measure(&e).unwrap_err().field, "update[1]");
    let e = effect(&with(
        "init",
        "velocity = { shape = \"vector\", value = [\"pow(0 - 1, 0.5)\", 0, 0] }",
    ));
    assert_eq!(measure(&e).unwrap_err().field, "init.velocity");
    let e = effect(&with("init", "life = \"1 / 0\""));
    assert_eq!(measure(&e).unwrap_err().field, "init.life");
}

#[test]
fn modifiers_change_the_particles_as_they_say() {
    // Those that moved at least a tenth of a second, after `steps`.
    let after = |text: &str, steps: u32| {
        let e = effect(text);
        let mut run = Run::new(&e);
        for _ in 0..steps {
            run.step().unwrap();
        }
        let alive: Vec<_> = run.alive().filter(|p| p.age >= 0.1).copied().collect();
        assert!(!alive.is_empty());
        alive
    };
    let run = |text: &str| after(text, 30);
    let speed = |ps: &[sim::Particle]| ps.iter().map(|p| p.velocity().length()).sum::<f32>();
    let plain = after(FOUNTAIN, 10);
    let dragged = after(
        &format!("{FOUNTAIN}\n[[update]]\nmodifier = \"drag\"\namount = 2"),
        10,
    );
    assert!(speed(&dragged) < 0.8 * speed(&plain));
    let floor = run(&format!(
        "{FOUNTAIN}\n[[update]]\nmodifier = \"floor\"\nheight = 0.5\nbounce = 0.5"
    ));
    assert!(floor.iter().all(|p| p.position[1] >= 0.5));
    let pulled = run(&format!(
        "{FOUNTAIN}\n[[update]]\nmodifier = \"attractor\"\nat = [5, 0, 0]\nstrength = 20"
    ));
    assert!(pulled.iter().all(|p| p.velocity[0] > 1.0));
    let wind = run(&format!(
        "{FOUNTAIN}\n[[update]]\nmodifier = \"accelerate\"\nvalue = [0, 0, \"-30 * time\"]"
    ));
    assert!(wind.iter().all(|p| p.velocity[2] < 0.0));
    let ball = run(&with(
        "init",
        "position = { shape = \"sphere\", at = [0, 10, 0], radius = 2 }",
    ));
    let spread = ball.iter().map(|p| p.position[0].abs()).fold(0.0, f32::max);
    assert!(spread > 0.5 && spread <= 2.0, "{spread}");
    let weightless = |text: String| text.replace("[[update]]\nmodifier = \"gravity\"\n", "");
    let shell = run(&weightless(with(
        "init",
        "position = { shape = \"sphere\", radius = 2, surface = true }\nvelocity = { speed = 0 }",
    )));
    assert!(
        shell
            .iter()
            .all(|p| (p.position().length() - 2.0).abs() < 1e-3)
    );
    let boxed = run(&with(
        "init",
        "position = { shape = \"box\", half = [1, 0, 1] }\nvelocity = { speed = 0 }",
    ));
    assert!(
        boxed
            .iter()
            .all(|p| p.position[0].abs() <= 1.0 && p.position[2].abs() <= 1.0)
    );
}

#[test]
fn the_rate_spawns_its_count_over_its_duration() {
    let e = effect(&with("spawn", "bursts = []\nrate = 90\nduration = 1.0"));
    let total: u32 = (0..120).map(|s| sim::due(&e, s)).sum();
    assert_eq!(total, 90);
    assert_eq!(sim::due(&e, 60), 0, "after its duration");
}

#[test]
fn random_numbers_are_spread_and_repeat() {
    let n = 10_000;
    let mean = (0..n).map(|i| sim::random(1, i, 0)).sum::<f32>() / n as f32;
    assert!((mean - 0.5).abs() < 0.01, "{mean}");
    assert!((0..n).all(|i| (0.0..1.0).contains(&sim::random(1, i, 2))));
    assert_eq!(sim::random(5, 6, 7), sim::random(5, 6, 7));
    assert_ne!(sim::random(5, 6, 7), sim::random(5, 6, 8));
    // Known bits, so the shaders' copy of the hash can be checked against them.
    assert_eq!(sim::hash(0), 129_708_002);
}

#[test]
fn targets_pass_and_each_miss_names_a_fix() {
    let text = with(
        "targets",
        "duration = [1.3, 1.6]\npeak_alive = [100, 130]\nheight = [0.7, 1.4]\nspread = [0.5, 1.0]\n\
         coverage = [0.0001, 0.3]\ncolor_from = { color = \"#4080ff\" }\n\
         color_to = { color = \"#4080ff\", within = 0.2 }",
    );
    let e = effect(&text);
    assert_eq!(e.targets.len(), 7);
    let report = measure(&e).unwrap();
    let found = check(&e.targets, &report);
    assert!(found.is_empty(), "{found:?}");
    // Too high and too low: each names its target and a field to change.
    let misses = [
        (
            "duration = [0.1, 0.2]",
            "targets.duration",
            "lower `init.life`",
        ),
        ("duration = [3, 4]", "targets.duration", "raise `init.life`"),
        (
            "peak_alive = [1, 2]",
            "targets.peak_alive",
            "lower `spawn.rate`",
        ),
        (
            "peak_alive = [500, 600]",
            "targets.peak_alive",
            "raise `spawn.rate`",
        ),
        ("height = [3, 4]", "targets.height", "raise the speed"),
        ("height = [0, 0.1]", "targets.height", "lower the speed"),
        ("spread = [2, 3]", "targets.spread", "widen"),
        ("spread = [0, 0.001]", "targets.spread", "narrow"),
        (
            "coverage = [0.5, 1]",
            "targets.coverage",
            "raise `render.size`",
        ),
        (
            "coverage = [0, 0.0001]",
            "targets.coverage",
            "lower `render.size`",
        ),
        (
            "color_from = { color = \"#ff0000\" }",
            "targets.color_from",
            "first keys",
        ),
        (
            "color_to = { color = \"#ff0000\", within = 0.1 }",
            "targets.color_to",
            "last keys",
        ),
        (
            "direction = { way = [1, 0, 0], within = 10 }",
            "targets.direction",
            "axis",
        ),
    ];
    for (line, target, fix) in misses {
        let e = effect(&with("targets", line));
        let found = check(&e.targets, &report);
        assert_eq!(found.len(), 1, "{line}");
        assert_eq!(found[0].target, target);
        assert!(found[0].fix.contains(fix), "{}", found[0]);
        assert!(found[0].to_string().contains("measured"), "{}", found[0]);
    }
    let up = effect(&with(
        "targets",
        "direction = { way = [0, 1, 0], within = 90 }",
    ));
    assert!(check(&up.targets, &report).is_empty());
    assert!(matches!(
        up.targets[0],
        Target::Direction { within, .. } if within == 90.0
    ));
    let range = Target::Range {
        measure: Measure::Height,
        low: 0.0,
        high: 1.0,
    };
    assert_eq!(Measure::Height.name(), "height");
    assert!(range.check(&report).is_none() || report.height > 1.0);
}

#[test]
fn colours_convert_both_ways() {
    let c = kepler_vfx::parse_hex("#ff8000").unwrap();
    assert_eq!(c[3], 1.0);
    let srgb = [0, 1, 2].map(|i| kepler_vfx::to_srgb(c[i]));
    assert_eq!(kepler_vfx::hex(srgb), "#ff8000");
    assert!(kepler_vfx::parse_hex("ff8000").is_none());
    assert!(kepler_vfx::parse_hex("#ff80").is_none());
    assert!(kepler_vfx::parse_hex("#ff80zz").is_none());
    assert!(kepler_vfx::parse_hex("#ff80é").is_none());
    assert_eq!(kepler_vfx::to_linear(0.0), 0.0);
    assert_eq!(kepler_vfx::to_srgb(2.0), kepler_vfx::to_srgb(1.0));
}

#[test]
fn the_gradient_goes_through_its_keys() {
    let e = effect(&with(
        "render",
        "color = [[0.0, \"#000000\"], [0.5, \"#ffffff\"], [0.5, \"#ff0000\"], [1.0, \"#ff000000\"]]",
    ));
    let g = |t| e.render.gradient(t);
    assert_eq!(g(0.0), [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(g(0.25)[1], 0.5);
    assert_eq!(g(0.75), [1.0, 0.0, 0.0, 0.5]);
    assert_eq!(g(1.0)[3], 0.0);
    validate(&kepler_vfx::shader::draw(&e));
}

fn validate(source: &str) {
    use wgpu::naga;
    let module = naga::front::wgsl::parse_str(source)
        .unwrap_or_else(|e| panic!("{}\n{source}", e.emit_to_string(source)));
    naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{e:?}\n{source}"));
}

#[test]
fn the_shaders_of_every_expression_are_valid_wgsl() {
    let text = format!(
        "{}\n[[update]]\nmodifier = \"drag\"\namount = \"curve(ratio, 0, 1, 4) + clamp(speed, 0, 1) + fract(time)\"",
        with(
            "render",
            "size = \"size * smoothstep(0, 1, ratio) * mix(1, 2, abs(sin(age)))\"\nblend = \"alpha\""
        )
    );
    let e = effect(&text);
    validate(&kepler_vfx::shader::simulate(&e));
    validate(&kepler_vfx::shader::draw(&e));
    validate(&kepler_vfx::shader::sort());
    let wgsl = kepler_vfx::shader::simulate(&e);
    assert!(wgsl.contains("fn curve_3("), "{wgsl}");
    assert!(wgsl.contains("const SEED: u32 = 3u;"));
}
