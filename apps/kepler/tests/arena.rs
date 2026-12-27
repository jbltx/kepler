//! The commands on arena, from a playtest to the reason for a value.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

const ARENA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../games/arena");

/// Exit code, standard output and standard error.
fn kepler(args: &[&str]) -> (i32, String, String) {
    let program = env!("CARGO_BIN_EXE_kepler");
    let output = Command::new(program).args(args).output().unwrap();
    let Output {
        status,
        stdout,
        stderr,
    } = output;
    let [stdout, stderr] = [stdout, stderr].map(|text| String::from_utf8(text).unwrap());
    (status.code().unwrap(), stdout, stderr)
}

/// Standard output of a command that works.
fn done(args: &[&str]) -> String {
    let (code, out, err) = kepler(args);
    assert_eq!((code, &err[..]), (0, ""), "{args:?}: {out}");
    out
}

/// The error of a command that is used wrongly.
fn wrong(args: &[&str]) -> String {
    let (code, out, err) = kepler(args);
    assert_eq!((code, &out[..]), (2, ""), "{args:?}: {err}");
    err
}

/// An empty folder for one test.
struct Folder(PathBuf);

impl Folder {
    fn new(test: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("arena-{test}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_str().unwrap().to_owned()
    }

    fn write(&self, name: &str, text: &str) -> String {
        fs::write(self.0.join(name), text).unwrap();
        self.path(name)
    }

    /// Records a playtest of arena.
    fn record(&self, playtest: &str) -> String {
        let (script, out) = (
            format!("{ARENA}/playtests/{playtest}.json"),
            self.path(playtest),
        );
        done(&[
            "play", "--game", "arena", "--script", &script, "--out", &out,
        ]);
        out
    }

    /// A copy of the documents with one change.
    fn documents(&self, name: &str, file: &str, from: &str, to: &str) -> String {
        let copy = self.0.join(name);
        fs::create_dir(&copy).unwrap();
        for document in fs::read_dir(format!("{ARENA}/entities")).unwrap() {
            let document = document.unwrap();
            fs::copy(document.path(), copy.join(document.file_name())).unwrap();
        }
        let text = fs::read_to_string(copy.join(file)).unwrap();
        assert!(text.contains(from), "{file} has no {from:?}");
        fs::write(copy.join(file), text.replacen(from, to, 1)).unwrap();
        self.path(name)
    }

    fn strong_fireball(&self) -> String {
        self.documents("strong", "damage_by_level_curve.yaml", "out: 25", "out: 40")
    }
}

#[test]
fn a_playtest_becomes_a_replay_that_plays_again() {
    let folder = Folder::new("check");
    let script = format!("{ARENA}/playtests/cast-fireball.json");
    let out = folder.path("fire.replay");
    let said = done(&[
        "play", "--game", "arena", "--script", &script, "--out", &out,
    ]);
    assert!(
        said.starts_with("@0 start\n@6 casting\n@36 hit\n"),
        "{said}"
    );
    assert!(done(&["replay", "check", &out]).starts_with("the run is the same: 378 ticks"));

    // The same documents from a folder, and then other ones.
    let same = format!("{ARENA}/entities");
    done(&["replay", "check", &out, "--documents", &same]);
    let strong = folder.strong_fireball();
    let (code, _, err) = kepler(&["replay", "check", &out, "--documents", &strong]);
    assert_eq!(code, 1);
    assert!(
        err.contains("the replay was recorded with content"),
        "{err}"
    );
}

#[test]
fn why_names_the_shot_and_the_lava() {
    let folder = Folder::new("why");
    let fire = folder.record("cast-fireball");
    assert_eq!(
        done(&["replay", "why", &fire, "goblin-1.Health", "@200"]),
        "goblin-1.Health is 35 at tick 200\n\
         base value 35, from 60 at tick 0:\n  \
         tick 31: -25 from SimpleDamageEffect, applied by FireballAbility of player-1, cast at tick 0 \
         by an input -> 35\n\
         no active effect modifies it\n"
    );
    let lava = folder.record("walk-into-lava");
    let why = done(&["replay", "why", &lava, "player-1.Health", "@80", "--json"]);
    let why: Value = serde_json::from_str(&why).unwrap();
    let by = &why["base"]["changes"][0]["by"];
    assert_eq!(by["effect"], "LavaBurnEffect");
    assert_eq!(
        by["source"],
        serde_json::json!({"kind": "region", "name": "LavaPit"})
    );
}

#[test]
fn a_branch_with_a_stronger_fireball_differs_in_the_health_it_hits() {
    let folder = Folder::new("branch");
    let (fire, strong) = (folder.record("cast-fireball"), folder.strong_fireball());
    let branch = folder.path("strong.replay");
    let args = [
        "replay", "branch", &fire, "@3", "--scene", &strong, "--out", &branch,
    ];
    assert!(done(&args).contains("with other content"));
    done(&["replay", "check", &branch, "--documents", &strong]);

    // One folder is enough: the program has the documents of the other run.
    let (code, diff, _) = kepler(&["replay", "diff", &fire, &branch, "--documents", &strong]);
    assert_eq!(code, 1, "{diff}");
    assert!(diff.contains("first difference at tick 31\n"), "{diff}");
    assert!(
        diff.contains("\ngoblin-1.Health: 35 in a, 20 in b\n"),
        "{diff}"
    );
    // Without the folder, it still says when.
    let (code, diff, _) = kepler(&["replay", "diff", &fire, &branch]);
    assert_eq!(code, 1, "{diff}");
    assert!(diff.contains("first difference at tick 31\n"), "{diff}");
    assert!(
        diff.contains("give the content with --documents to see what differs"),
        "{diff}"
    );

    let far = folder.documents("far", "arena_scene.yaml", "[5, 0, 3]", "[6, 0, 3]");
    let err = wrong(&["replay", "branch", &fire, "@3", "--scene", &far]);
    assert!(
        err.contains("can't change the placements or regions of the scene"),
        "{err}"
    );
}

#[test]
fn steps_take_over_with_all_keys_up() {
    let folder = Folder::new("steps");
    // At tick 30, the hero is on its way to the lava.
    let walk = folder.record("walk-into-lava");
    let steps = r#"[{"advance": 2}, {"observe": "stood"}, {"set": {"Mouse.LeftButton": 1}}, {"advance": 1}]"#;
    let steps = folder.write("steps.json", steps);
    let out = folder.path("stood");
    let said = done(&[
        "replay", "branch", &walk, "@30", "--steps", &steps, "--out", &out,
    ]);
    assert!(said.starts_with("@150 stood\n"), "{said}");
    let health = |value| done(&["replay", "why", &out, value, "@210"]);
    assert!(health("player-1.Health").starts_with("player-1.Health is 100 "));
    assert!(health("goblin-1.Health").starts_with("goblin-1.Health is 35 "));
}

#[test]
fn a_playtest_fails_if_arena_is_not_as_it_expects() {
    let folder = Folder::new("expect");
    let out = folder.path("out.replay");
    let play = |expects: &str| {
        let script = format!(
            r#"{{"steps": [{{"set": {{"Mouse.LeftButton": 1}}}}, {{"advance": 0.1}}, {expects}, {{"observe": "end"}}]}}"#
        );
        let script = folder.write("script.json", &script);
        kepler(&[
            "play", "--game", "arena", "--script", &script, "--out", &out,
        ])
    };
    let (code, said, err) = play(
        r#"{"expect": "goblin-1"},
           {"expect": "player-1", "attributes": {"Mana": 75, "Health": 100},
            "tags": ["State.Casting", "State"], "without": ["State.Dead"]}"#,
    );
    assert_eq!((code, &err[..]), (0, ""), "{said}");
    assert!(said.starts_with("@6 end\nrecorded 6 ticks"), "{said}");

    let (code, said, err) = play(
        r#"{"expect": "goblin-1", "attributes": {"Health": 60}},
           {"expect": "player-1", "attributes": {"Mana": 80, "Health": 100},
            "tags": ["State.Dead"], "without": ["State"]}"#,
    );
    assert_eq!((code, &err[..]), (1, ""), "{said}");
    let expected = "@6 step 4: Mana of player-1 is 75, expected 80\n\
                    @6 step 4: player-1 is without the tag State.Dead, expected with it\n\
                    @6 step 4: player-1 is with the tag State, expected without it\n\
                    @6 end\nrecorded 6 ticks";
    assert!(said.starts_with(expected), "{said}");
}

#[test]
fn a_script_that_arena_cannot_run_is_refused_with_its_step() {
    let folder = Folder::new("refused");
    let out = folder.path("out.replay");
    for (step, why) in [
        (
            r#"{"set": {"Key.Q": 1}}"#,
            "step 2: `Key.Q` does nothing in arena",
        ),
        (
            r#"{"set": {"Key.W": [1, 0]}}"#,
            "step 2: `Key.W` takes one number",
        ),
        (
            r#"{"set": {"Key.W": 1}, "player": 1}"#,
            "step 2: arena has only player 0",
        ),
        (
            r#"{"save": "slot"}"#,
            "step 2: arena only takes `set`, `advance`, `observe` and `expect`",
        ),
        (
            r#"{"expect": "goblin-3"}"#,
            "step 2: no instance is named `goblin-3`",
        ),
        (
            r#"{"expect": "player-1", "attributes": {"Heath": 1}}"#,
            "step 2: `player-1` has no attribute `Heath`",
        ),
        (
            r#"{"expect": "player-1", "without": ["State.Deda"]}"#,
            "step 2: the game has no tag `State.Deda`",
        ),
    ] {
        let script = format!(r#"{{"steps": [{{"advance": 1}}, {step}]}}"#);
        let script = folder.write("script.json", &script);
        let err = wrong(&[
            "play", "--game", "arena", "--script", &script, "--out", &out,
        ]);
        assert!(err.contains(why), "{err}");
        assert!(!Path::new(&out).exists());
    }
    let fire = folder.record("cast-fireball");
    let err = wrong(&["replay", "check", &fire, "--script", "x"]);
    assert!(
        err.contains("a replay of `arena` takes --documents, and not --script"),
        "{err}"
    );
}
