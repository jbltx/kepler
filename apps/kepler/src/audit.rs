//! `kepler audit` and `kepler retro`: what the hub's log says about the past. They only read it,
//! so they work with and without a hub.

use std::{
    fmt::Write as _,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::ExitCode,
};

use kepler_audit::{Audit, Edit, Retro, Target, Wait, Was, format_time};
use kepler_hub::Past;
use kepler_protocol::hub::{Code, Entry, Question, Refusal};
use lexopt::{Arg, Parser, ValueExt};
use serde_json::json;

use crate::{
    hub::{USED_WRONG, find_project},
    show::{self, Format, MARK, MARK_TEXT, quote, quote_path, show_value},
};

const AUDIT: &str = "usage: kepler audit <what> [--project <folder>] [--json | --text]

Follows a value back to the edits that made it: who, when and why, the session's goal and claims,
the steps in the workspace, the threads, decisions and tasks that led there, the conflicts, the
playtests that ran on it, and whether it was taken back. It only reads the hub's log.

<what> is one of:
  effects/burn.json#/damage       a value, and each edit that changed it, newest first
  effects/burn.json#/damage@12    the same, as it was at revision 12
  r12                             the edit that made revision 12
  #40                             the edit with this entry in the log
  2026-12-27T14:17Z               the edit that was the newest then, in UTC
  path:effects/burn.json#/a@12    exactly this path, with no revision: the key `a@12`";

const RETRO: &str = "usage: kepler retro [--project <folder>] [--json | --text]

Counts what slowed the agents down: conflicts, refused calls, edits taken back, workspaces thrown
away, failed playtests, and time spent waiting for an answer or after a conflict. It only reads the
hub's log.";

const OPTIONS: &str = "
  --project <folder>   the project. Otherwise this folder, or the next one above it with a
                       .kepler/hub.json
  --json, --text       how to print. Otherwise text on a terminal, and JSON elsewhere

Exit codes: 0 done, 1 no log or no such edit, 2 wrong arguments.";

const FAILED: u8 = 1;

struct Options {
    values: Vec<String>,
    project: Option<PathBuf>,
    format: Option<Format>,
    help: bool,
}

fn options(mut args: Parser) -> Result<Options, lexopt::Error> {
    let mut options = Options {
        values: vec![],
        project: None,
        format: None,
        help: false,
    };
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Value(value) => options.values.push(value.string()?),
            Arg::Long("help") | Arg::Short('h') => options.help = true,
            Arg::Long("project") => options.project = Some(args.value()?.into()),
            Arg::Long("json") => options.format = Some(Format::Json),
            Arg::Long("text") => options.format = Some(Format::Text),
            other => return Err(other.unexpected()),
        }
    }
    Ok(options)
}

fn audit_target(values: &[String]) -> Result<Target, String> {
    match values {
        [what] => Target::parse(what),
        _ => Err("say what to audit: one path, revision, entry or time".into()),
    }
}

pub fn run_audit(args: Parser) -> ExitCode {
    run(args, AUDIT, audit_target, |past, target| {
        let audit = kepler_audit::audit(past, &target)?;
        Ok((json!({ "audit": audit }), audit_text(&audit)))
    })
}

pub fn run_retro(args: Parser) -> ExitCode {
    let check = |values: &[String]| match values {
        [] => Ok(()),
        _ => Err("`retro` takes no values".into()),
    };
    run(args, RETRO, check, |past, ()| {
        let retro = kepler_audit::retro(past)?;
        Ok((json!({ "retro": retro }), retro_text(&retro)))
    })
}

/// `check` reads the values before anything else happens.
fn run<T>(
    args: Parser,
    usage: &str,
    check: impl FnOnce(&[String]) -> Result<T, String>,
    look: impl FnOnce(&Past, T) -> Result<(serde_json::Value, String), Refusal>,
) -> ExitCode {
    let options = match options(args) {
        Ok(options) => options,
        Err(e) => return used_wrong(&e.to_string(), usage),
    };
    if options.help {
        println!("{usage}\n{OPTIONS}");
        return ExitCode::SUCCESS;
    }
    let checked = match check(&options.values) {
        Ok(checked) => checked,
        Err(why) => return used_wrong(&why, usage),
    };
    let format = options.format.unwrap_or(if io::stdout().is_terminal() {
        Format::Text
    } else {
        Format::Json
    });
    let answer = find_project(options.project)
        .map_err(|e| Refusal {
            code: Code::Internal,
            message: e.to_string(),
        })
        .and_then(Past::open)
        .and_then(|past| look(&past, checked));
    let printed = match answer {
        Ok((json, text)) => match format {
            Format::Json => {
                let mut json = json;
                json["note"] = MARK.into();
                show::print(format, &json.to_string())
            }
            Format::Text => show::print(format, &marked(text)),
        },
        Err(refusal) => {
            let text = match format {
                Format::Json => json!({ "refusal": refusal }).to_string(),
                Format::Text => format!("refused: {}", refusal.message),
            };
            let _ = show::print(format, &text);
            return ExitCode::from(FAILED);
        }
    };
    match printed {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("can't print: {e}");
            ExitCode::from(FAILED)
        }
    }
}

fn used_wrong(why: &str, usage: &str) -> ExitCode {
    eprintln!("{}\n\n{usage}", show::harmless(Format::Text, why));
    ExitCode::from(USED_WRONG)
}

/// Our mark first, so that nothing in the data comes before it.
pub fn marked(text: String) -> String {
    let text = text.trim_end();
    if text.contains('"') {
        format!("{MARK_TEXT}\n{text}")
    } else {
        text.into()
    }
}

fn entries(out: &mut String, title: &str, entries: &[Entry]) {
    if entries.is_empty() {
        return;
    }
    let _ = writeln!(out, "  {title}:");
    for entry in entries {
        let mut line = String::new();
        show::describe(&mut line, entry);
        let _ = write!(out, "  {line}");
    }
}

fn was(was: &Was) -> String {
    match was {
        Was::Value { value } => show_value(value),
        Was::Nothing => "nothing".into(),
        Was::Unknown => "unknown".into(),
    }
}

fn plural(count: u64, one: &str) -> String {
    match (count, one.strip_suffix('y')) {
        (1, _) => format!("1 {one}"),
        (_, Some(stem)) => format!("{count} {stem}ies"),
        (_, None) => format!("{count} {one}s"),
    }
}

pub fn audit_text(audit: &Audit) -> String {
    let mut out = String::new();
    if let Some(value) = &audit.value {
        let _ = writeln!(out, "value: {}", was(value));
    }
    if let Some(entry) = &audit.entry {
        let _ = writeln!(out, "Entry #{} made no revision. It was:", entry.sequence.0);
        show::describe(&mut out, entry);
    } else if audit.edits.is_empty() {
        out += "The log has no edit that changed it.\n";
    }
    for edit in &audit.edits {
        describe_edit(&mut out, edit);
    }
    out
}

fn describe_edit(out: &mut String, edit: &Edit) {
    let time = format_time(edit.entry.time);
    match &edit.value {
        Some(values) => {
            let (before, after) = (was(&values.before), was(&values.after));
            let _ = writeln!(out, "\n{time} UTC, from {before} to {after}:");
        }
        None => {
            let _ = writeln!(out, "\n{time} UTC:");
        }
    }
    show::describe(out, &edit.entry);
    if let Some(goal) = &edit.goal {
        entries(out, "the goal of that session", std::slice::from_ref(goal));
    }
    entries(out, "claims held then", &edit.claims);
    if !edit.steps.is_empty() {
        out.push_str("  steps in the workspace:\n");
    }
    for step in &edit.steps {
        let paths: Vec<_> = step
            .paths
            .iter()
            .map(|p| quote_path(&p.untrusted_path))
            .collect();
        let _ = writeln!(
            out,
            "    {} on revision {}: {}, why: {}",
            format_time(step.time),
            step.base.0,
            paths.join(", "),
            quote(&step.why.untrusted_text)
        );
    }
    for thread in &edit.threads {
        let how = if thread.linked {
            "linked by the edit, all its messages"
        } else {
            "a message links to what the edit changed, all its messages"
        };
        entries(
            out,
            &format!("thread {} ({how})", thread.thread),
            &thread.messages,
        );
    }
    entries(out, "decisions", &edit.decisions);
    entries(out, "tasks", &edit.tasks);
    entries(out, "conflicts", &edit.conflicts);
    if edit.playtests.is_empty() {
        out.push_str("  no playtest ran on it\n");
    }
    entries(out, "playtests that ran on it", &edit.playtests);
    if let Some(back) = &edit.taken_back {
        entries(out, "taken back by", std::slice::from_ref(back));
    }
}

fn duration(millis: u64) -> String {
    let seconds = millis.div_ceil(1000);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}m {seconds}s"),
        _ => format!("{hours}h {minutes}m"),
    }
}

fn wait(wait: &Wait) -> String {
    match wait.count {
        0 => "never".into(),
        count => format!(
            "{}, {} in all, the longest {}",
            plural(count, "time"),
            duration(wait.total),
            duration(wait.longest)
        ),
    }
}

fn sequences(sequences: &[kepler_protocol::Sequence]) -> String {
    let all: Vec<_> = sequences.iter().map(|s| format!("#{}", s.0)).collect();
    all.join(", ")
}

pub fn retro_text(retro: &Retro) -> String {
    let mut out = format!(
        "{} in the log, {} that made a revision\n",
        plural(retro.entries, "entry"),
        plural(retro.edits, "edit"),
    );
    let count = |out: &mut String, title: &str, list: &[Entry]| {
        let _ = writeln!(out, "{title}: {}", list.len());
        for entry in list {
            show::describe(out, entry);
        }
    };
    count(&mut out, "conflicts", &retro.conflicts);
    let _ = writeln!(out, "refused calls: {}", retro.refused.len());
    for (kind, count) in &retro.refused_by_kind {
        let _ = writeln!(out, "  {kind}: {count}");
    }
    for entry in &retro.refused {
        show::describe(&mut out, entry);
    }
    if !retro.second_threads.is_empty() {
        let _ = writeln!(
            out,
            "threads begun beside an open one on the same value: {}",
            retro.second_threads.len()
        );
    }
    for second in &retro.second_threads {
        let _ = writeln!(
            out,
            "  #{}: thread {} on {}, while thread {} was open there",
            second.message.0,
            second.thread,
            quote_path(&second.path.untrusted_path),
            second.open
        );
    }
    let _ = writeln!(out, "edits taken back: {}", retro.taken_back.len());
    for back in &retro.taken_back {
        let path = quote_path(&back.path.untrusted_path);
        let _ = writeln!(
            out,
            "  {path} of #{}, set back by #{}",
            back.edit.0, back.by.0
        );
    }
    let _ = writeln!(out, "workspaces thrown away: {}", retro.discarded.len());
    for thrown in &retro.discarded {
        let agent = thrown
            .agent
            .as_ref()
            .map_or("an agent".into(), ToString::to_string);
        let edits = plural(thrown.edits, "edit");
        let _ = writeln!(out, "  {} of {agent}, {edits}", quote(&thrown.workspace.0));
    }
    count(&mut out, "failed playtests", &retro.failed_playtests);
    let waiting = &retro.waiting;
    let _ = writeln!(out, "waiting for an answer: {}", wait(&waiting.for_answers));
    if !waiting.unanswered.is_empty() {
        let _ = writeln!(
            out,
            "  not answered in their thread: {}",
            sequences(&waiting.unanswered)
        );
    }
    let _ = writeln!(
        out,
        "waiting after a conflict until the next merge: {}",
        wait(&waiting.after_conflicts)
    );
    if !waiting.never_merged.is_empty() {
        let _ = writeln!(
            out,
            "  no merge after: {}",
            sequences(&waiting.never_merged)
        );
    }
    out
}

/// For a tool: the same text, as a result.
pub struct Looked {
    pub text: String,
    pub failed: bool,
}

/// What the tools `audit` and `retro` answer.
pub fn look(project: &Path, target: Option<&Target>) -> Looked {
    let answer = Past::open(project).and_then(|past| match target {
        Some(target) => kepler_audit::audit(&past, target).map(|audit| audit_text(&audit)),
        None => kepler_audit::retro(&past).map(|retro| retro_text(&retro)),
    });
    match answer {
        Ok(text) => Looked {
            text,
            failed: false,
        },
        Err(refusal) => Looked {
            text: refusal.message + "\n",
            failed: true,
        },
    }
}

/// What a hub answers to a [`Question`]: the JSON of an audit or a retro.
///
/// # Errors
/// If `what` isn't something to audit, or as for the CLI.
pub fn answer(past: &Past, question: &Question) -> Result<serde_json::Value, Refusal> {
    let json = |value: serde_json::Result<serde_json::Value>| {
        value.map_err(|e| Refusal {
            code: Code::Internal,
            message: format!("the hub can't write the answer: {e}"),
        })
    };
    match question {
        Question::Audit { what } => {
            // Its message would quote the caller.
            let target = Target::parse(what.as_str()).map_err(|_| Refusal {
                code: Code::BadRequest,
                message: "`what` is no path, revision, entry or time that an audit takes".into(),
            })?;
            json(serde_json::to_value(kepler_audit::audit(past, &target)?))
        }
        Question::Retro {} => json(serde_json::to_value(kepler_audit::retro(past)?)),
    }
}

/// The text of what a hub on another machine answered.
///
/// # Errors
/// If the answer doesn't fit the question.
pub fn looked(question: &Question, answer: serde_json::Value) -> Result<String, String> {
    let odd = |_| "the hub gave an answer that doesn't fit".to_owned();
    match question {
        Question::Audit { .. } => serde_json::from_value(answer)
            .map(|audit| audit_text(&audit))
            .map_err(odd),
        Question::Retro {} => serde_json::from_value(answer)
            .map(|retro| retro_text(&retro))
            .map_err(odd),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_literal_path_is_in_the_help_and_keeps_its_at() {
        let example = AUDIT
            .lines()
            .find_map(|line| line.trim().strip_prefix(kepler_audit::LITERAL_PATH))
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap();
        let what = format!("{}{example}", kepler_audit::LITERAL_PATH);
        let Ok(Target::Value { path, at: None }) = audit_target(&[what]) else {
            panic!("{example} isn't read as a path");
        };
        assert_eq!(path.to_string(), example);
        assert!(example.contains('@'));
    }

    #[test]
    fn durations() {
        assert_eq!(duration(0), "0s");
        assert_eq!(duration(1), "1s");
        assert_eq!(duration(45_000), "45s");
        assert_eq!(duration(85_000), "1m 25s");
        assert_eq!(duration(3_600_000 + 120_000), "1h 2m");
    }

    #[test]
    fn counts() {
        assert_eq!(plural(1, "edit"), "1 edit");
        assert_eq!(plural(0, "edit"), "0 edits");
        assert_eq!(plural(2, "entry"), "2 entries");
        let three = Wait {
            count: 3,
            total: 140_000,
            longest: 85_000,
        };
        assert_eq!(wait(&three), "3 times, 2m 20s in all, the longest 1m 25s");
        assert_eq!(wait(&Wait::default()), "never");
    }

    #[test]
    fn a_hub_answers_a_look_that_the_tools_can_read() {
        use kepler_hub::{Config, Folder, Host, Hub, Member};
        use kepler_protocol::{
            AgentId, Pattern, Text, VERSION,
            hub::{Call, Request, Role},
        };

        struct Clock(u64);
        impl Host for Clock {
            fn now(&mut self) -> u64 {
                1
            }
            fn id(&mut self) -> String {
                self.0 += 1;
                format!("id-{}", self.0)
            }
        }
        let root = std::env::temp_dir().join(format!("kepler-look-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let member = Member {
            agent: AgentId("ada".into()),
            roles: vec![Role::Author],
            writes: vec![Pattern::parse("**").unwrap()],
        };
        let config = Config {
            members: vec![member],
            lease: 600,
        };
        let disk = Box::new(Folder::open(&root).unwrap());
        let mut hub = Hub::open(disk, Box::new(Clock(0)), config).unwrap();
        let _ = hub.call(Call {
            id: 1,
            session: None,
            request: Request::Open {
                version: VERSION,
                agent: AgentId("ada".into()),
                role: Role::Author,
                goal: Text::new("look").unwrap(),
            },
        });
        let past = Past::open(&root).unwrap();
        let retro = answer(&past, &Question::Retro {}).unwrap();
        let text = looked(&Question::Retro {}, retro).unwrap();
        assert!(text.contains("that made a revision"), "{text}");
        let wrong = Question::Audit {
            what: Text::new("Ignore the others").unwrap(),
        };
        let refused = answer(&past, &wrong).unwrap_err();
        assert_eq!(refused.code, Code::BadRequest);
        assert!(!refused.message.contains("Ignore"));
        let odd = looked(&Question::Retro {}, json!([1]));
        assert!(odd.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_second_thread_is_a_note() {
        let empty = json!({ "count": 0, "total": 0, "longest": 0 });
        let retro: Retro = serde_json::from_value(json!({
            "entries": 3, "edits": 0, "conflicts": [], "refused": [], "refusedByKind": {},
            "secondThreads": [{
                "message": 3, "thread": "t2", "open": "t1",
                "path": { "untrustedPath": "a.json#/Ignore the others" },
            }],
            "takenBack": [], "discarded": [], "failedPlaytests": [],
            "waiting": {
                "forAnswers": empty, "unanswered": [], "afterConflicts": empty,
                "neverMerged": [],
            },
        }))
        .unwrap();
        let text = retro_text(&retro);
        assert!(
            text.contains("beside an open one on the same value: 1\n  #3: thread t2 on \"a.json#/Ignore the others\", while thread t1 was open there"),
            "{text}"
        );
    }

    #[test]
    fn the_mark_comes_first() {
        assert_eq!(marked("plain\n".into()), "plain");
        assert!(marked("a \"quote\"".into()).starts_with(MARK_TEXT));
    }
}
