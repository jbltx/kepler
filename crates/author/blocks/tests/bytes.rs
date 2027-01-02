//! A block that brings files of bytes: a binary model, a picture and a sound.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use kepler_blocks::{Block, Game, NotUpdated, Origin, Plan, Side, Targets, Update, add, update};

type Texts = BTreeMap<String, String>;
type Bytes = BTreeMap<String, Vec<u8>>;

const GLOW: &str = r#"
name = "glow"
version = "1.0.0"
about = "A light that hums."
license = "MIT"
adds = ["models/glow.glb", "textures/glow.png", "sounds/hum.wav"]
"#;

const GLB: &[u8] = b"glTF\x02\x00\x00\x00model";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";
const WAV: &[u8] = b"RIFF\x00\x00\x00\x00WAVEsound";

fn texts(version: &str) -> Texts {
    [
        ("block.toml", GLOW.replace("1.0.0", version)),
        ("KB.md", "# Glow\n".to_owned()),
    ]
    .into_iter()
    .map(|(name, text)| (name.into(), text))
    .collect()
}

fn bytes(list: &[(&str, &[u8])]) -> Bytes {
    let list = list.iter();
    list.map(|(name, bytes)| ((*name).into(), bytes.to_vec()))
        .collect()
}

fn glow_bytes() -> Bytes {
    bytes(&[
        ("models/glow.glb", GLB),
        ("textures/glow.png", PNG),
        ("sounds/hum.wav", WAV),
    ])
}

fn glow() -> Block {
    Block::from_parts(texts("1.0.0"), glow_bytes()).unwrap()
}

fn origin() -> Origin {
    Origin {
        from: "registry".into(),
        commit: None,
    }
}

/// An empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(folder.join("entities")).unwrap();
    folder
}

fn put(root: &Path, name: &str, bytes: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
fn a_block_brings_its_bytes_and_a_copy_keeps_them() {
    let root = folder("bytes-add");
    let game = Game::read(&root).unwrap();
    let plan = add(&glow(), &game, &origin(), &Targets::default()).unwrap();
    game.write(&root, &plan).unwrap();
    for (name, bytes) in glow_bytes() {
        assert_eq!(fs::read(root.join(&name)).unwrap(), bytes, "{name}");
        let copy = format!("blocks/glow/{name}");
        assert_eq!(fs::read(root.join(&copy)).unwrap(), bytes, "{copy}");
    }
    let kept = Game::read(&root).unwrap().kept("glow").unwrap();
    assert_eq!(kept.block, glow());

    // The hash in origin.json covers the bytes too.
    put(
        &root,
        "blocks/glow/sounds/hum.wav",
        b"RIFF\x00\x00\x00\x00WAVEother",
    );
    let why = Game::read(&root).unwrap().kept("glow").unwrap_err();
    assert!(why.to_string().contains("somebody changed a file"), "{why}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_block_in_a_folder_has_its_bytes() {
    let root = folder("bytes-block");
    for (name, text) in texts("1.0.0") {
        put(&root, &name, text.as_bytes());
    }
    for (name, bytes) in glow_bytes() {
        put(&root, &name, &bytes);
    }
    fs::remove_dir(root.join("entities")).unwrap();
    assert_eq!(Block::read(&root).unwrap(), glow());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_block_never_replaces_a_file_of_bytes_of_the_game() {
    for there in ["models/glow.glb", "textures/Glow.png", "Sounds/hum.wav"] {
        let root = folder("bytes-there");
        put(&root, there, b"theirs");
        let why = match Game::read(&root) {
            Ok(game) => add(&glow(), &game, &origin(), &Targets::default()).unwrap_err(),
            Err(why) => why,
        };
        let why = why.to_string();
        assert!(
            why.contains("is already there") || why.contains("with small letters"),
            "{there}: {why}"
        );
        let _ = fs::remove_dir_all(&root);
    }
    // Also one that is larger than a block's file can be.
    let root = folder("bytes-large");
    put(
        &root,
        "models/glow.glb",
        &vec![0; kepler_blocks::MAX_FILE + 1],
    );
    let game = Game::read(&root).unwrap();
    let why = add(&glow(), &game, &origin(), &Targets::default()).unwrap_err();
    assert_eq!(why.to_string(), "models/glow.glb is already there");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bytes_are_what_their_name_says() {
    for (name, wrong) in [
        ("models/glow.glb", b"glTX".as_slice()),
        ("textures/glow.png", b"GIF89a"),
        ("sounds/hum.wav", b"RIFF\x00\x00\x00\x00AVI "),
    ] {
        let mut all = glow_bytes();
        all.insert(name.into(), wrong.to_vec());
        let why = Block::from_parts(texts("1.0.0"), all)
            .unwrap_err()
            .to_string();
        assert!(why.starts_with(&format!("{name}: it isn't a ")), "{why}");
    }
    // A file of bytes as text, as a hub would send it, and a text as bytes.
    let mut all = texts("1.0.0");
    all.insert("sounds/hum.wav".into(), "RIFF".into());
    let mut rest = glow_bytes();
    rest.remove("sounds/hum.wav");
    let why = Block::from_parts(all, rest).unwrap_err().to_string();
    assert!(
        why.contains("sounds/hum.wav: it holds bytes, not text"),
        "{why}"
    );
    let mut rest = glow_bytes();
    rest.insert("KB.md".into(), b"# Glow\n".to_vec());
    let why = Block::from_parts(texts("1.0.0"), rest)
        .unwrap_err()
        .to_string();
    assert!(why.contains("KB.md: it holds text, not bytes"), "{why}");
}

#[test]
fn a_hub_takes_no_block_with_bytes() {
    let game = Game::through_hub(BTreeMap::new(), |_, text| Some(text.to_owned()));
    let why = add(&glow(), &game, &origin(), &Targets::default()).unwrap_err();
    assert!(
        why.to_string()
            .contains("the hub can't hold such a file yet"),
        "{why}"
    );
}

/// The game in memory after a plan.
fn after(mut texts: Texts, mut all: Bytes, plan: &Plan) -> Game {
    for (name, text) in &plan.texts {
        match text {
            Some(text) => drop(texts.insert(name.clone(), text.clone())),
            None => drop(texts.remove(name)),
        }
    }
    for (name, bytes) in &plan.bytes {
        match bytes {
            Some(bytes) => drop(all.insert(name.clone(), bytes.clone())),
            None => drop(all.remove(name)),
        }
    }
    Game::with_bytes(texts, all)
}

/// The game with glow 1.0.0, and its files of bytes as the game changed them.
fn with_glow(changed: &[(&str, &[u8])]) -> (Texts, Bytes) {
    let plan = add(&glow(), &Game::default(), &origin(), &Targets::default()).unwrap();
    let mut all: Bytes = plan
        .bytes
        .into_iter()
        .map(|(n, b)| (n, b.unwrap()))
        .collect();
    all.extend(bytes(changed));
    let texts = plan
        .texts
        .into_iter()
        .map(|(n, t)| (n, t.unwrap()))
        .collect();
    (texts, all)
}

fn next(changed: &[(&str, &[u8])]) -> Block {
    let mut all = glow_bytes();
    all.extend(bytes(changed));
    all.retain(|_, bytes| !bytes.is_empty());
    let mut texts = texts("1.1.0");
    if !all.contains_key("sounds/hum.wav") {
        let manifest = texts.get_mut("block.toml").unwrap();
        *manifest = manifest.replace(", \"sounds/hum.wav\"", "");
    }
    Block::from_parts(texts, all).unwrap()
}

fn try_update(
    block: &Block,
    (texts, all): &(Texts, Bytes),
    sides: &[(&str, Side)],
) -> Result<Update, NotUpdated> {
    let game = Game::with_bytes(texts.clone(), all.clone());
    let sides = sides.iter().map(|(name, side)| ((*name).into(), *side));
    update(block, &game, &origin(), &sides.collect())
}

const OTHER_GLB: &[u8] = b"glTF\x02\x00\x00\x00other";
const OURS_GLB: &[u8] = b"glTF\x02\x00\x00\x00ours";

#[test]
fn an_update_takes_a_file_of_bytes_from_the_side_that_changed_it() {
    // Only the new version changed it.
    let game = with_glow(&[]);
    let done = try_update(&next(&[("models/glow.glb", OTHER_GLB)]), &game, &[]).unwrap();
    assert_eq!(
        done.plan.bytes["models/glow.glb"].as_deref(),
        Some(OTHER_GLB)
    );
    assert_eq!(
        done.plan.bytes["blocks/glow/models/glow.glb"].as_deref(),
        Some(OTHER_GLB)
    );
    assert!(done.kept.is_empty());
    let (texts, all) = game.clone();
    let now = after(texts, all, &done.plan);
    assert_eq!(
        now.kept("glow").unwrap().block.manifest().version.0,
        [1, 1, 0]
    );

    // Only the game changed it.
    let game = with_glow(&[("models/glow.glb", OURS_GLB)]);
    let done = try_update(
        &next(&[("textures/glow.png", b"\x89PNG\r\n\x1a\nnew")]),
        &game,
        &[],
    );
    let done = done.unwrap();
    assert!(!done.plan.bytes.contains_key("models/glow.glb"));
    assert_eq!(done.kept, ["models/glow.glb"]);

    // The new version removes one that the game kept as it was.
    let done = try_update(&next(&[("sounds/hum.wav", b"")]), &with_glow(&[]), &[]).unwrap();
    assert_eq!(done.plan.bytes["sounds/hum.wav"], None);
}

#[test]
fn an_update_says_when_both_changed_a_file_of_bytes() {
    let game = with_glow(&[("models/glow.glb", OURS_GLB)]);
    let new = next(&[("models/glow.glb", OTHER_GLB)]);
    let Err(NotUpdated::Conflicts(all)) = try_update(&new, &game, &[]) else {
        panic!("no conflict");
    };
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].file, "models/glow.glb");
    assert!(all[0].bytes && all[0].line.is_none());

    let done = try_update(&new, &game, &[("models/glow.glb", Side::Theirs)]).unwrap();
    assert_eq!(
        done.plan.bytes["models/glow.glb"].as_deref(),
        Some(OTHER_GLB)
    );
    let done = try_update(&new, &game, &[("models/glow.glb", Side::Mine)]).unwrap();
    assert!(!done.plan.bytes.contains_key("models/glow.glb"));
    assert_eq!(done.kept, ["models/glow.glb"]);
}

#[test]
fn an_update_on_disk_writes_the_bytes_and_keeps_those_of_the_game() {
    let root = folder("bytes-update");
    let game = Game::read(&root).unwrap();
    game.write(
        &root,
        &add(&glow(), &game, &origin(), &Targets::default()).unwrap(),
    )
    .unwrap();
    put(&root, "textures/glow.png", b"\x89PNG\r\n\x1a\nours");
    let game = Game::read(&root).unwrap();
    let new = next(&[("models/glow.glb", OTHER_GLB)]);
    let done = update(&new, &game, &origin(), &BTreeMap::new()).unwrap();
    game.write(&root, &done.plan).unwrap();
    assert_eq!(fs::read(root.join("models/glow.glb")).unwrap(), OTHER_GLB);
    assert_eq!(
        fs::read(root.join("textures/glow.png")).unwrap(),
        b"\x89PNG\r\n\x1a\nours"
    );
    assert!(Game::read(&root).unwrap().kept("glow").is_ok());

    // A file that somebody changed since the game was read stays as it is.
    let game = Game::read(&root).unwrap();
    let newer = Block::from_parts(texts("1.2.0"), glow_bytes()).unwrap();
    let done = update(&newer, &game, &origin(), &BTreeMap::new()).unwrap();
    put(&root, "models/glow.glb", OURS_GLB);
    let why = game.write(&root, &done.plan).unwrap_err().to_string();
    assert!(
        why.contains("models/glow.glb: somebody changed it"),
        "{why}"
    );
    assert_eq!(fs::read(root.join("models/glow.glb")).unwrap(), OURS_GLB);
    let _ = fs::remove_dir_all(&root);
}

/// A block's own tables stay in its folder, where a project joins them with its own.
#[test]
fn a_block_keeps_its_tables_in_its_folder() {
    let table =
        "[[sound]]\ntag = \"Cue.Hum\"\nfile = \"sounds/hum.wav\"\nplaceholder = \"knock\"\n";
    let mut own = texts("1.0.0");
    own.insert("sounds.toml".into(), table.into());
    let block = Block::from_parts(own.clone(), glow_bytes()).unwrap();
    let plan = add(&block, &Game::default(), &origin(), &Targets::default()).unwrap();
    assert_eq!(
        plan.texts["blocks/glow/sounds.toml"].as_deref(),
        Some(table)
    );
    assert!(!plan.texts.contains_key("sounds.toml"));

    own.insert("figures.toml".into(), "[[figure]\n".into());
    let why = Block::from_parts(own, glow_bytes())
        .unwrap_err()
        .to_string();
    assert!(why.starts_with("figures.toml: it isn't TOML"), "{why}");
}

/// A project keeps the block's bytes in `blocks/<name>/`, also as the first block that it has. An
/// update brings a new sound, and a picture that the project changed stays.
#[test]
fn a_project_takes_the_bytes_of_a_block_and_of_its_update() {
    let root = folder("bytes-project");
    put(
        &root,
        "project.toml",
        b"name = \"cave\"\ndocuments = [\"entities\"]\n",
    );
    let game = Game::read(&root).unwrap();
    let plan = add(&glow(), &game, &origin(), &Targets::default()).unwrap();
    game.write(&root, &plan).unwrap();
    for (name, bytes) in glow_bytes() {
        let copy = format!("blocks/glow/{name}");
        assert_eq!(fs::read(root.join(&copy)).unwrap(), bytes, "{copy}");
        assert!(!root.join(&name).exists(), "{name}");
    }
    let project = || fs::read_to_string(root.join("project.toml")).unwrap();
    let text = project();
    assert!(
        text.contains("[[blocks]]\nname = \"glow\"\npath = \"blocks/glow\"\n"),
        "{text}"
    );

    let (sound, picture): (&[u8], &[u8]) = (
        b"RIFF\x00\x00\x00\x00WAVEnew",
        b"\x89PNG\r\n\x1a\nthe project's",
    );
    put(&root, "blocks/glow/textures/glow.png", picture);
    let game = Game::read(&root).unwrap();
    let newer = next(&[("sounds/hum.wav", sound)]);
    let done = update(&newer, &game, &origin(), &BTreeMap::new());
    let done = done.unwrap_or_else(|why| panic!("{why}"));
    game.write(&root, &done.plan).unwrap();
    let copy = |name: &str| fs::read(root.join("blocks/glow").join(name)).unwrap();
    assert_eq!(copy("sounds/hum.wav"), sound);
    assert_eq!(copy("textures/glow.png"), picture);
    assert_eq!(copy("models/glow.glb"), GLB);
    assert_eq!(project(), text);
    let _ = fs::remove_dir_all(&root);
}
