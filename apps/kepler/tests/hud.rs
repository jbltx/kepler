//! An agent changes a project's HUD through the hub. The HUD is a document like any other, so this is
//! an edit, and then the player draws other glyphs.

mod support;

use kepler_ui::{Names, Painter, Screen, Shown, ShownContent, Values};
use serde_json::{Value, json};
use support::Project;
use support::mcp::{Client, revision};

const HUD: &str = "ui/hud.json";
/// The first line of the panel at the top left.
const HEALTH: &str = "ui/hud.json#/root/children/0/children/0/text";

const NAMES: Names<'static> = Names {
    numbers: &["health", "maxHealth", "energy", "maxEnergy", "charge"],
    flags: &["ready"],
    texts: &[],
};

/// A panel with two values, their bars and a line that shows when something is ready.
fn hud() -> Value {
    let text = |text: &str| json!({ "text": text, "size": 20, "color": "#56d65c" });
    let bar = |value: &str, max: &str| json!({ "bar": value, "max": max, "width": 240, "height": 10, "color": "#56d65c" });
    json!({
        "kind": "Screen",
        "name": "Hud",
        "root": { "padding": 20, "children": [{ "padding": 14, "gap": 6, "children": [
            text("Health {health} / {maxHealth}"),
            bar("health", "maxHealth"),
            text("Energy {energy} / {maxEnergy}"),
            bar("energy", "maxEnergy"),
            { "text": "Ready", "size": 20, "color": "#ffbe28", "when": "ready" },
            { "bar": "charge", "max": 1, "width": 240, "height": 6, "color": "#ffbe28" },
        ] }] },
    })
}

fn project() -> Project {
    Project::new(&[(HUD, hud())])
}

/// The texts that the HUD shows at the start, and how many glyphs it draws.
fn drawn(text: &str) -> (Vec<String>, usize) {
    let screen = Screen::read(HUD, text, &NAMES).unwrap_or_else(|p| panic!("{p:?}"));
    let mut values = Values::default();
    for name in ["health", "maxHealth", "energy", "maxEnergy"] {
        values.set_number(name, 100.0);
    }
    values.set_number("charge", 1.0);
    values.set_flag("ready", true);
    let shown = screen.show(&values);
    let mut texts = vec![];
    collect(shown.as_ref().unwrap(), &mut texts);
    let quads = Painter::new().paint(shown.as_ref(), [1280, 800], 1.0, |_| {});
    // A quad of one color has no place in the atlas.
    let glyphs = quads.iter().filter(|q| q.uv[0] >= 0.0).count();
    (texts, glyphs)
}

fn collect(shown: &Shown, texts: &mut Vec<String>) {
    match &shown.content {
        ShownContent::Boxes { children, .. } => children.iter().for_each(|c| collect(c, texts)),
        ShownContent::Text { text, .. } => texts.push(text.clone()),
        ShownContent::Bar { .. } => {}
    }
}

#[test]
fn an_agent_changes_the_hud_through_the_hub() {
    let project = project();
    let _hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    let (texts, glyphs) = drawn(&project.text(HUD));
    assert_eq!(texts[0], "Health 100 / 100");

    let read = ada.ok("read", json!({ "paths": [HEALTH] }));
    assert!(read.contains("Health {health} / {maxHealth}"), "{read}");
    let edit = json!({
        "base": revision(&read), "reads": [HEALTH], "why": "a shorter HUD",
        "changes": [{ "do": "set", "path": HEALTH, "value": "HP {health}" }],
    });
    ada.ok("edit", edit);

    let (now, fewer) = drawn(&project.text(HUD));
    assert_eq!(now[0], "HP 100");
    assert_eq!(now[1..], texts[1..]);
    // "Health 100 / 100" has 13 glyphs without its spaces, and "HP 100" has 5.
    assert_eq!(glyphs - fewer, 8);
}

#[test]
fn a_screen_that_names_no_value_is_refused_with_its_place() {
    let project = project();
    let text = project.text(HUD).replace("{maxHealth}", "{maxHelth}");
    let problems = Screen::read(HUD, &text, &NAMES).unwrap_err();
    let problem = problems[0].to_string();
    assert!(problem.starts_with(&format!("{HEALTH}: ")), "{problem}");
    assert!(problem.contains("no value `maxHelth`"), "{problem}");
}
