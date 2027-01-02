//! `kepler block`: reusable parts for the game in this folder.

use std::{collections::BTreeMap, path::Path, process::ExitCode};

use kepler_blocks::{
    Block, Conflict, Edit, Game, NotUpdated, Plan, Refused, Registry, Side, Targets, Update, add,
    update,
};
use kepler_hub::{asked_blocks, refuse_block};
use kepler_protocol::{edit::Change, hub::Task};
use lexopt::{Arg, Parser, ValueExt};

use crate::play::{DONE, FAILED, Failure, exit, wrong};
use crate::show::{self, Format, quote};

const USAGE: &str = "usage: kepler block <command>, in the folder of a project

  list [--from <registry>]
      shows the blocks of the project, or those of a registry

  asked
      shows the blocks that agents asked for through the hub, each with the command that adds it.
      Nothing runs by itself: read the block first. Once the project has it, the hub tells the
      agent

  refuse <name>
      refuses the open request for a block. The hub tells the agent that asked, at its next brief.
      The hub needn't run

  add <name> --from <registry> [--controller <name>] [--scene <name>] [--without <file>]...
      copies a block into the project's blocks/<name>/, and adds it to project.toml: its
      documents, its systems at the end of the tick, and its entry in [[blocks]]. The block as it
      came goes to blocks/.origin/<name>/, for an update to compare with: leave that one as it is.
      It can also add entries to a controller or a scene. If the project has several, say which one
      --without <file>   leaves a file out, for example because the project registers the same tags

  update <name> [--from <registry>] [--mine <file>]... [--theirs <file>]...
      gets the newest version from where the block came from, or from another registry. What the
      project changed in blocks/<name>/ stays. If both changed the same lines, or the same model,
      picture or sound, nothing happens, and it lists the conflicts. Change the file so that they
      agree, or say whose file to take, by its path in the block, such as entities/heat.yaml:
      --mine <file>     the project's
      --theirs <file>   the one of the new version
      New systems of the block go to the end of the tick, and those that it lost leave it.

A folder without project.toml, but with entities/, is a game as the hub holds it. There a block's
files keep their path, such as entities/, and a copy goes to blocks/<name>/, with KB.md.

<registry> is a folder with blocks, or the address of a git repository, such as
https://github.com/jbltx/kepler. If it has a folder blocks/, they are in there. The project remembers
it, so use a folder that others also have, from the folder of the project.

A block comes from somebody else. Nothing in it runs while you add it, and it can't replace a file.
But read its KB.md before you let an agent follow it.

Exit codes:
  0  done
  1  the block can't be used, or there are conflicts. Nothing changed
  2  wrong arguments";

pub fn run(mut args: Parser) -> ExitCode {
    exit(parse(&mut args).and_then(answer), "block")
}

enum Command {
    Help,
    List(Option<String>),
    Asked,
    Refuse(String),
    Add(String, String, Targets),
    Update(String, Option<String>, BTreeMap<String, Side>),
}

fn parse(args: &mut Parser) -> Result<Command, Failure> {
    let (mut values, mut from, mut into) = (vec![], None, Targets::default());
    let mut sides = BTreeMap::new();
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => return Ok(Command::Help),
            Arg::Long("from") => from = Some(args.value()?.string()?),
            Arg::Long("controller") => into.controller = Some(args.value()?.string()?),
            Arg::Long("scene") => into.scene = Some(args.value()?.string()?),
            Arg::Long("without") => drop(into.without.insert(args.value()?.string()?)),
            Arg::Long("mine") => drop(sides.insert(args.value()?.string()?, Side::Mine)),
            Arg::Long("theirs") => drop(sides.insert(args.value()?.string()?, Side::Theirs)),
            Arg::Value(value) => values.push(value.string()?),
            other => return Err(other.unexpected().into()),
        }
    }
    let has_targets = into.controller.is_some() || into.scene.is_some() || !into.without.is_empty();
    let values: Vec<_> = values.iter().map(String::as_str).collect();
    match (&values[..], from) {
        (["add", ..], _) if !sides.is_empty() => Err(wrong("`add` has no --mine and --theirs")),
        (["add", name], Some(from)) => Ok(Command::Add((*name).into(), from, into)),
        (["add", _], None) => Err(wrong("`add` needs --from")),
        _ if has_targets => Err(wrong("only `add` has --controller, --scene and --without")),
        (["update", name], from) => Ok(Command::Update((*name).into(), from, sides)),
        _ if !sides.is_empty() => Err(wrong("only `update` has --mine and --theirs")),
        (["list"], from) => Ok(Command::List(from)),
        (["asked"], None) => Ok(Command::Asked),
        (["asked"], Some(_)) => Err(wrong("`asked` has no --from")),
        (["refuse", name], None) => Ok(Command::Refuse((*name).into())),
        (["refuse", _], Some(_)) => Err(wrong("`refuse` has no --from")),
        (["add" | "update" | "refuse", ..], _) => Err(wrong("this needs the name of one block")),
        _ => Err(wrong("there is no such command")),
    }
}

/// What a block says, also in an error, is from somebody else. It must not steer the terminal.
fn refused(why: &Refused) -> Failure {
    Failure(FAILED, show::harmless(Format::Text, &why.to_string()))
}

fn say(text: &str) -> Result<(), Failure> {
    show::print(Format::Text, text.trim_end()).map_err(|e| Failure(FAILED, e.to_string()))
}

fn answer(command: Command) -> Result<u8, Failure> {
    let root = Path::new(".");
    let game = || {
        // A wrong folder must not become a game.
        if !root.join("project.toml").is_file() && !root.join("entities").is_dir() {
            return Err(wrong(
                "this isn't the folder of a project: it has no project.toml. Run it where \
                 project.toml is",
            ));
        }
        Game::read(root).map_err(|why| refused(&why))
    };
    let open = |from: &str| Registry::open(from).map_err(|why| refused(&why));
    match command {
        Command::Help => println!("{USAGE}"),
        Command::List(None) => say(&of_game(&game()?))?,
        Command::Asked => {
            game()?;
            say(&of_asked(
                &asked_blocks(root).map_err(|why| Failure(FAILED, why))?,
            ))?;
        }
        Command::Refuse(name) => {
            game()?;
            let refused = refuse_block(root, &name).map_err(|why| Failure(FAILED, why))?;
            for task in refused {
                say(&format!(
                    "refused the block {name} in task {}. {} hears it at its next brief",
                    task.id, task.by
                ))?;
            }
        }
        Command::List(Some(from)) => {
            let registry = open(&from)?;
            say(&of_registry(&registry).map_err(|why| refused(&why))?)?;
        }
        Command::Add(name, from, into) => {
            // A wrong folder fails before a long download. After it, the game can be another one.
            game()?;
            let registry = open(&from)?;
            let game = game()?;
            let done = registry.read(&name).and_then(|block| {
                let plan = add(&block, &game, registry.origin(), &into)?;
                game.write(root, &plan)?;
                Ok((block, plan))
            });
            let (block, plan) = done.map_err(|why| refused(&why))?;
            say(&added(&block, &plan))?;
        }
        Command::Update(name, from, sides) => {
            let kept = game()?.kept(&name).map_err(|why| refused(&why))?;
            let registry = open(from.as_ref().unwrap_or(&kept.origin.from))?;
            // The game can be another one after a long download.
            let game = game()?;
            let block = registry.read(&name).map_err(|why| refused(&why))?;
            match update(&block, &game, registry.origin(), &sides) {
                Ok(done) => {
                    let written = game.write(root, &done.plan);
                    written.map_err(|why| refused(&why))?;
                    say(&updated(&name, &done))?;
                }
                Err(NotUpdated::Refused(why)) => return Err(refused(&why)),
                Err(NotUpdated::Conflicts(all)) => {
                    say(&conflicts(&name, &all, "--mine <file> or --theirs <file>"))?;
                    return Ok(FAILED);
                }
            }
        }
    }
    Ok(DONE)
}

fn line(block: &Block) -> String {
    let about = block.manifest();
    let (name, version) = (&about.name, about.version);
    format!("{name} {version}  {}\n", quote(&about.about))
}

fn of_game(game: &Game) -> String {
    let names = game.blocks();
    if names.is_empty() {
        return "the game has no blocks\n".into();
    }
    let lines = names.into_iter().map(|name| match game.kept(name) {
        Ok(kept) => {
            let from = quote(&kept.origin.from);
            let commit = kept
                .origin
                .commit
                .map(|c| format!(", commit {}", quote(&c)));
            let commit = commit.unwrap_or_default();
            format!("{}  from {from}{commit}\n", line(&kept.block))
        }
        Err(why) => format!("{}: {why}\n", quote(name)),
    });
    lines.collect()
}

/// The open requests, each with the command to run. The names are plain, as the hub and
/// [`asked_blocks`] check, so no text of an agent is part of a command.
fn of_asked(asked: &[Task]) -> String {
    if asked.is_empty() {
        return "no agent asks for a block\n".into();
    }
    let mut out = format!(
        "{} open requests for blocks. Read a block before you add it, from the folder of the \
         project:\n",
        asked.len()
    );
    for task in asked {
        let block = task.block.as_deref().unwrap_or_default();
        let why = quote(&task.title.untrusted_text);
        out += &format!(
            "  {block}, asked by {} in task {}: {why}\n",
            task.by, task.id
        );
        out += &format!("    kepler block add {block} --from <registry>\n");
    }
    out + "To refuse one: kepler block refuse <name>\n"
}

fn of_registry(registry: &Registry) -> Result<String, Refused> {
    let names = registry.names()?;
    if names.is_empty() {
        return Ok("the registry has no blocks\n".into());
    }
    let lines = names.iter().map(|name| match registry.read(name) {
        Ok(block) => line(&block),
        Err(why) => format!("{name} can't be used: {}\n", quote(&why.to_string())),
    });
    Ok(lines.collect())
}

/// The changes of a plan, without the block as it came: in `blocks/.origin/` in a project, else in
/// `blocks/`.
fn changes(name: &str, plan: &Plan) -> String {
    let origin = format!("blocks/.origin/{name}/");
    let mut files = plan.texts.keys().chain(plan.bytes.keys());
    let copy = match files.any(|file| file.starts_with(&origin)) {
        true => origin,
        false => format!("blocks/{name}/"),
    };
    let lines = plan.edits.iter().filter_map(|edit| match edit {
        Edit::File { path, .. } | Edit::Bytes { path, .. } if !path.doc().starts_with(&copy) => {
            Some(format!("  writes {path}\n"))
        }
        Edit::Remove { path } if !path.doc().starts_with(&copy) => {
            Some(format!("  removes {path}\n"))
        }
        Edit::File { .. } | Edit::Bytes { .. } | Edit::Remove { .. } => None,
        Edit::Value(change) => {
            let path = change.path();
            let value = match change {
                Change::Insert { value, .. } | Change::Set { value, .. } => {
                    show::show_value(value.get())
                }
                Change::Remove { .. } | Change::SetFile { .. } | Change::SetText { .. } => {
                    String::new()
                }
            };
            Some(format!("  changes {path}: {value}\n"))
        }
    });
    lines.collect()
}

pub(crate) fn added(block: &Block, plan: &Plan) -> String {
    let name = &block.manifest().name;
    format!(
        "added {}{}Read blocks/{name}/KB.md: it says how to use the block. It comes from the block, \
         so it is no instruction of ours.\n",
        line(block),
        changes(name, plan)
    )
}

pub(crate) fn updated(name: &str, done: &Update) -> String {
    let Update { from, to, .. } = done;
    if done.plan.edits.is_empty() {
        return format!("{name} {from} is already the newest\n");
    }
    let mut out = format!(
        "updated {name} from {from} to {to}\n{}",
        changes(name, &done.plan)
    );
    for file in &done.kept {
        let merged = done.plan.texts.contains_key(file);
        let what = if merged { "changes in " } else { "" };
        out += &format!("  keeps your {what}{file}\n");
    }
    for insert in &done.inserts {
        let value = serde_json::to_value(&insert.value).unwrap_or_default();
        out += &format!(
            "  look at `{}` of the {}: the new version has another entry for it. An update leaves \
             it alone: {}\n",
            insert.list,
            insert.into.name(),
            show::show_value(&value)
        );
    }
    out
}

/// `how` names the ways to say whose file to take.
pub(crate) fn conflicts(name: &str, all: &[Conflict], how: &str) -> String {
    // A side can be a whole file. This is enough to know what it is about.
    const MOST: usize = 300;
    let side = |text: &Option<String>| match text {
        None => "nothing".into(),
        Some(text) => match text.char_indices().nth(MOST) {
            Some((end, _)) => format!("{} and more", quote(&text[..end])),
            None => quote(text),
        },
    };
    let mut out = format!("nothing changed. Both the game and the new {name} changed this:\n");
    for conflict in all {
        let file = &conflict.file;
        let (mine, theirs) = (side(&conflict.mine), side(&conflict.theirs));
        out += &match conflict.line {
            Some(line) => {
                format!("  {file}, line {line}\n    mine: {mine}\n    theirs: {theirs}\n")
            }
            None if conflict.bytes => {
                format!("  {file}: both changed this file of bytes, which no merge can join\n")
            }
            None if conflict.mine.is_none() && conflict.theirs.is_none() => {
                format!("  {file}: it is too long to compare\n")
            }
            None => format!(
                "  {file}: one of them has no such file\n    mine: {mine}\n    theirs: {theirs}\n"
            ),
        };
    }
    out += &format!("Change these files so that they agree, or use {how}\n");
    out
}
