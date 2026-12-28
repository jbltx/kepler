//! The questions of issue 112, answered from a log like that of the M1 demo: two agents, `fire`
//! and `lava`, both want another Health for goblin-1. They talk, conflict and settle on 80. Then
//! some of it is taken back, a workspace is thrown away, and somebody edits a file by hand.

mod support;

use kepler_audit::{Audit, Edit, Target, Was, audit, retro};
use kepler_protocol::{
    Revision, Sequence,
    hub::{Code, Entry, Event},
};
use serde_json::{Value, json};
use support::{Log, Project, untrusted};

const SCENE: &str = "entities/arena_scene.json";
const CURVE: &str = "entities/damage_by_level_curve.json";
const HEALTH: &str = "entities/arena_scene.json#/placements/1/attributeOverrides/Health";
const REGIONS: &str = "entities/arena_scene.json#/regions";
const DAMAGE: &str = "entities/damage_by_level_curve.json#/points/0/out";
const THREAD: &str = "e477921e94f73be7d8afe0f8dbbb5d63";
const TASK: &str = "5c1fb4a0d33e4bb2a1c09e3a7d10a6f2";
const DECISION: &str = "9a4be1d1c7f04f52b8a3e6d6c2f1e0aa";
const FIRE_WS: &str = "1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f1f";
const LAVA_WS: &str = "2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a";
const THROWN: &str = "3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b3b";
const STOPPED: &str = "4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c";

/// The sequences of the entries that the tests look at.
struct Demo {
    project: Project,
    first_merge: Sequence,
    conflict: Sequence,
    second_merge: Sequence,
    regions_back: Sequence,
    by_hand: Sequence,
    stopped: Sequence,
    seqs: Seqs,
}

#[derive(Default)]
struct Seqs {
    lava_asks: Sequence,
    fire_answers: Sequence,
    lava_agrees: Sequence,
    fire_settles: Sequence,
    fire_plays: Sequence,
    lava_fails: Sequence,
    lava_passes: Sequence,
    fire_checks: Sequence,
    crash: Sequence,
    later_check: Sequence,
    task: Sequence,
    task_done: Sequence,
    decided: Sequence,
    lava_goal: Sequence,
    fire_goal: Sequence,
    fire_claim: Sequence,
    lava_claim: Sequence,
}

fn value_link(path: &str, revision: u64) -> Value {
    json!({ "type": "value", "path": path, "revision": revision })
}

fn demo() -> Demo {
    let mut log = Log::default();
    let mut seqs = Seqs::default();
    log.add_as(
        "watch",
        "reviewer",
        json!({ "type": "opened", "goal": untrusted("watch the demo") }),
    );
    seqs.fire_goal = log.add(
        "fire",
        json!({ "type": "opened", "goal": untrusted("fireball 40 at level 1, goblin-1 Health 70") }),
    );
    seqs.lava_goal = log.add(
        "lava",
        json!({ "type": "opened", "goal": untrusted("a second lava region, goblin-1 Health 100") }),
    );
    log.found(
        SCENE,
        json!({
            "placements": [
                { "instanceId": "player-1" },
                { "instanceId": "goblin-1", "attributeOverrides": { "Health": 50 } },
            ],
            "regions": [],
        }),
    );
    log.found(CURVE, json!({ "points": [{ "in": 1, "out": 30 }] }));
    let claim = |id: &str, agent: &str, what: &[&str], why: &str| {
        json!({ "type": "claimed", "claim": {
            "id": id, "agent": agent, "what": what, "why": untrusted(why), "exclusive": false,
        } })
    };
    seqs.fire_claim = log.add(
        "fire",
        claim(
            "c8985b17ae9ed29b08135354ae69cbe1",
            "fire",
            &[CURVE, SCENE],
            "Fireball 40 dmg at level 1, goblin-1 Health 70.",
        ),
    );
    seqs.lava_claim = log.add(
        "lava",
        claim(
            "8878034b2912bc418bc26274324cd9be",
            "lava",
            &[SCENE],
            "Adding a second lava region and goblin-1 Health.",
        ),
    );
    seqs.task = log.add_as(
        "watch",
        "reviewer",
        json!({ "type": "taskAdded", "task": {
            "id": TASK, "by": "watch", "title": untrusted("goblin-1 takes two fireballs"),
            "doneWhen": untrusted("a playtest shows it"), "state": "open",
        } }),
    );
    log.pass(30);
    log.fork(FIRE_WS, "fire");
    log.fork(LAVA_WS, "lava");
    seqs.lava_asks = log.said(
        "lava",
        "fire",
        THREAD,
        "I'm setting goblin-1 Health to 100. You plan 70. What's your reason?",
        json!([value_link(HEALTH, 0)]),
    );
    log.pass(45);
    seqs.fire_answers = log.said(
        "fire",
        "lava",
        THREAD,
        "70 gives two fireballs; 100 would need three. 80 also works.",
        json!([]),
    );
    log.edit_in(
        FIRE_WS,
        &[(DAMAGE, json!(40)), (HEALTH, json!(70))],
        "two fireballs kill goblin-1",
        json!([{ "type": "task", "task": TASK }]),
    );
    seqs.fire_plays = log.played(
        "fire",
        Some("playtests/cast-fireball.json"),
        Some(FIRE_WS),
        None,
    );
    log.edit_in(
        LAVA_WS,
        &[(HEALTH, json!(100)), (REGIONS, json!(["LavaLeft"]))],
        "goblin-1 lasts",
        json!([]),
    );
    seqs.lava_fails = log.played(
        "lava",
        Some("playtests/cast-fireball.json"),
        Some(LAVA_WS),
        Some("Health of goblin-1 is 100, expected 60"),
    );
    log.pass(60);
    let first_merge = log.merge(
        "fire",
        &[(HEALTH, json!(70)), (DAMAGE, json!(40))],
        "Fireball 40 at level 1, goblin-1 Health 70: goblin-1 dies to two fireballs.",
        json!([]),
        Some(FIRE_WS),
    );
    log.pass(5);
    let conflict = log.add(
        "lava",
        json!({
            "type": "conflicted", "workspace": LAVA_WS, "submit": true, "base": 0, "revision": 1,
            "clashes": [{
                "path": { "untrustedPath": HEALTH }, "revision": 1,
                "by": { "type": "agent", "agent": "fire", "why": untrusted("two fireballs") },
            }],
        }),
    );
    log.pass(20);
    seqs.lava_agrees = log.said(
        "lava",
        "fire",
        THREAD,
        "Thanks, 80 works for me.",
        json!([]),
    );
    log.pass(10);
    seqs.fire_settles = log.said(
        "fire",
        "lava",
        THREAD,
        "80 is settled. Update cast-fireball.json too.",
        json!([value_link("playtests/cast-fireball.json", 1)]),
    );
    seqs.decided = log.add_as(
        "watch",
        "reviewer",
        json!({
            "type": "decided", "decision": DECISION, "title": untrusted("goblin-1 Health is 80"),
            "why": untrusted("it lasts, and still dies to two fireballs"),
        }),
    );
    log.edit_in(
        LAVA_WS,
        &[(HEALTH, json!(80))],
        "settled with fire",
        json!([{ "type": "decision", "decision": DECISION }]),
    );
    seqs.lava_passes = log.played(
        "lava",
        Some("playtests/cast-fireball.json"),
        Some(LAVA_WS),
        None,
    );
    log.pass(30);
    let second_merge = log.merge(
        "lava",
        &[(HEALTH, json!(80)), (REGIONS, json!(["LavaLeft"]))],
        "Second lava region on the left; goblin-1 Health 80, settled with fire.",
        json!([{ "type": "thread", "thread": THREAD }]),
        Some(LAVA_WS),
    );
    log.pass(10);
    seqs.fire_checks = log.played("fire", None, None, None);
    seqs.task_done = log.add_as(
        "watch",
        "reviewer",
        json!({ "type": "taskUpdated", "task": TASK, "state": "done" }),
    );
    log.pass(60);
    let regions_back = log.merge(
        "lava",
        &[(REGIONS, json!([]))],
        "too much lava",
        json!([]),
        None,
    );
    log.fork(THROWN, "fire");
    log.edit_in(THROWN, &[(HEALTH, json!(90))], "maybe 90", json!([]));
    seqs.crash = log.crashed("fire", Some(THROWN));
    log.discard(THROWN);
    seqs.later_check = log.played("fire", None, None, None);
    log.pass(60);
    let by_hand = log.outside(&[(DAMAGE, json!(45))]);
    log.fork(STOPPED, "fire");
    log.edit_in(STOPPED, &[(DAMAGE, json!(50))], "hotter", json!([]));
    let stopped = log.add(
        "fire",
        json!({
            "type": "submitStopped", "workspace": STOPPED, "revision": log.revision,
            "why": { "type": "outOfTime", "seconds": 600 },
        }),
    );
    log.discard(STOPPED);
    log.add("lava", json!({ "type": "closed" }));
    log.add("fire", json!({ "type": "closed" }));

    let project = Project::new();
    project.write(&log);
    Demo {
        project,
        first_merge,
        conflict,
        second_merge,
        regions_back,
        by_hand,
        stopped,
        seqs,
    }
}

fn of(project: &Project, target: &str) -> Audit {
    audit(&project.past(), &Target::parse(target).unwrap()).unwrap()
}

fn sequences(entries: &[Entry]) -> Vec<Sequence> {
    entries.iter().map(|entry| entry.sequence).collect()
}

fn value(value: Value) -> Was {
    Was::Value { value }
}

fn agent(entry: &Entry) -> &str {
    &entry.by.as_ref().unwrap().agent.0
}

fn why(edit: &Edit) -> &str {
    match &edit.entry.event {
        Event::Merged { why, .. } => &why.untrusted_text,
        other => panic!("{other:?}"),
    }
}

#[test]
fn who_set_a_value_when_and_why() {
    let demo = demo();
    let audit = of(&demo.project, HEALTH);
    assert_eq!(audit.value, Some(value(json!(80))));
    let [second, first] = &audit.edits[..] else {
        panic!("{:?}", audit.edits)
    };
    assert_eq!(second.entry.sequence, demo.second_merge);
    assert_eq!(agent(&second.entry), "lava");
    assert!(why(second).contains("settled with fire"));
    let values = second.value.as_ref().unwrap();
    assert_eq!(
        (&values.before, &values.after),
        (&value(json!(70)), &value(json!(80)))
    );
    assert_eq!(first.entry.sequence, demo.first_merge);
    assert_eq!(agent(&first.entry), "fire");
    let values = first.value.as_ref().unwrap();
    assert_eq!(values.before, value(json!(50)));
    assert!(first.entry.time < second.entry.time);
    // The steps in the workspace say why too.
    let steps: Vec<_> = second
        .steps
        .iter()
        .map(|s| &*s.why.untrusted_text)
        .collect();
    assert_eq!(steps, ["goblin-1 lasts", "settled with fire"]);
    // And the goals and claims of the authors.
    assert_eq!(second.goal.as_ref().unwrap().sequence, demo.seqs.lava_goal);
    assert_eq!(first.goal.as_ref().unwrap().sequence, demo.seqs.fire_goal);
    assert_eq!(sequences(&second.claims), [demo.seqs.lava_claim]);
    assert_eq!(sequences(&first.claims), [demo.seqs.fire_claim]);
    assert_eq!(second.taken_back, None);

    // As it was at revision 1, and at a moment between the two.
    let then = of(&demo.project, &format!("{HEALTH}@1"));
    assert_eq!(then.value, Some(value(json!(70))));
    assert_eq!(then.edits.len(), 1);
    assert_eq!(then.edits[0].entry.sequence, demo.first_merge);
    let time = first.entry.time + 1000;
    let past = demo.project.past();
    let at_time = audit_at(&past, Target::Time(time));
    assert_eq!(at_time.edits[0].entry.sequence, demo.first_merge);
    assert_eq!(at_time.value, None);
}

fn audit_at(past: &kepler_hub::Past, target: Target) -> Audit {
    audit(past, &target).unwrap()
}

#[test]
fn which_thread_decision_or_task_led_to_it() {
    let demo = demo();
    let audit = of(&demo.project, HEALTH);
    let [second, first] = &audit.edits[..] else {
        panic!()
    };
    // The submit links the thread. The decision comes through the step in the workspace.
    assert_eq!(second.threads.len(), 1);
    let thread = &second.threads[0];
    assert_eq!(thread.thread.0, THREAD);
    assert!(thread.linked);
    let s = &demo.seqs;
    let all = [s.lava_asks, s.fire_answers, s.lava_agrees, s.fire_settles];
    assert_eq!(sequences(&thread.messages), all);
    assert_eq!(sequences(&second.decisions), [s.decided]);
    assert!(second.tasks.is_empty());
    // Fire's merge links nothing, but lava's first message links this value. The whole thread
    // comes, also what was said after the merge. The task comes from fire's step in the workspace.
    let thread = &first.threads[0];
    assert!(!thread.linked);
    assert_eq!(sequences(&thread.messages), all);
    assert_eq!(sequences(&first.tasks), [s.task, s.task_done]);
    assert!(first.decisions.is_empty());
}

#[test]
fn which_playtests_ran_on_it_and_how() {
    let demo = demo();
    let audit = of(&demo.project, HEALTH);
    let [second, first] = &audit.edits[..] else {
        panic!()
    };
    let s = &demo.seqs;
    // Not the failed one in lava's workspace: it ran on 100, before the last step there. Not the
    // crash in a workspace that had set 90.
    assert_eq!(
        sequences(&second.playtests),
        [s.lava_passes, s.fire_checks, s.later_check]
    );
    assert_eq!(sequences(&first.playtests), [s.fire_plays]);
    let failed = |edit: &Edit| {
        edit.playtests.iter().any(|e| match &e.event {
            Event::Played { failure, .. } => failure.is_some(),
            _ => true,
        })
    };
    assert!(!failed(second) && !failed(first));

    // The whole merge played the failed one, before lava changed the Health again.
    let whole = of(&demo.project, "r2");
    let whole = &whole.edits[0];
    assert_eq!(whole.entry.sequence, demo.second_merge);
    assert_eq!(whole.value, None);
    assert_eq!(sequences(&whole.playtests), [s.lava_passes, s.fire_checks]);
}

#[test]
fn which_edits_conflicted_and_which_were_taken_back() {
    let demo = demo();
    let audit = of(&demo.project, HEALTH);
    let [second, first] = &audit.edits[..] else {
        panic!()
    };
    // Lava's submit ran into fire's merge.
    assert_eq!(sequences(&second.conflicts), [demo.conflict]);
    assert_eq!(sequences(&first.conflicts), [demo.conflict]);

    let regions = of(&demo.project, REGIONS);
    assert_eq!(regions.value, Some(value(json!([]))));
    let [back, added] = &regions.edits[..] else {
        panic!()
    };
    assert_eq!(back.entry.sequence, demo.regions_back);
    assert_eq!(
        added.taken_back.as_ref().unwrap().sequence,
        demo.regions_back
    );
    assert_eq!(back.taken_back, None);
    // The same from the merge, and from its entry.
    let whole = of(&demo.project, "r2");
    assert_eq!(
        whole.edits[0].taken_back.as_ref().unwrap().sequence,
        demo.regions_back
    );
    let entry = of(&demo.project, &format!("#{}", demo.second_merge.0));
    assert_eq!(entry, whole);

    let retro = retro(&demo.project.past()).unwrap();
    assert_eq!(sequences(&retro.conflicts), [demo.conflict]);
    assert_eq!(sequences(&retro.refused), [demo.conflict, demo.stopped]);
    let kinds: Vec<_> = retro.refused_by_kind.keys().map(String::as_str).collect();
    assert_eq!(kinds, ["submit: conflict", "submit: stopped"]);
    let taken: Vec<_> = retro.taken_back.iter().map(|t| (t.edit, t.by)).collect();
    assert_eq!(taken, [(demo.second_merge, demo.regions_back)]);
    assert_eq!(retro.taken_back[0].path.untrusted_path.to_string(), REGIONS);
    let thrown: Vec<_> = retro.discarded.iter().map(|d| &*d.workspace.0).collect();
    assert_eq!(thrown, [THROWN, STOPPED]);
    assert!(retro.discarded.iter().all(|d| d.edits == 1));
    assert_eq!(retro.discarded[0].agent.as_ref().unwrap().0, "fire");
    let s = &demo.seqs;
    assert_eq!(sequences(&retro.failed_playtests), [s.lava_fails, s.crash]);
    assert_eq!(retro.edits, 4);
}

#[test]
fn time_spent_waiting() {
    let demo = demo();
    let waiting = retro(&demo.project.past()).unwrap().waiting;
    // 45 seconds for fire's answer, then 85 and 10.
    assert_eq!(waiting.for_answers.count, 3);
    assert_eq!(waiting.for_answers.total, (45 + 85 + 10) * 1000);
    assert_eq!(waiting.for_answers.longest, 85 * 1000);
    // Fire's last word answers lava, and lava's merge links the thread.
    assert!(waiting.unanswered.is_empty());
    // From lava's conflict to its merge.
    assert_eq!(waiting.after_conflicts.count, 1);
    assert_eq!(waiting.after_conflicts.total, (20 + 10 + 30) * 1000);
    assert!(waiting.never_merged.is_empty());
}

#[test]
fn a_change_by_hand_has_no_author() {
    let demo = demo();
    let audit = of(&demo.project, DAMAGE);
    let [by_hand, fire] = &audit.edits[..] else {
        panic!()
    };
    assert_eq!(by_hand.entry.sequence, demo.by_hand);
    assert_eq!(by_hand.entry.by, None);
    assert_eq!(by_hand.goal, None);
    assert!(by_hand.claims.is_empty() && by_hand.steps.is_empty());
    assert_eq!(fire.entry.sequence, demo.first_merge);
    assert_eq!(audit.value, Some(value(json!(45))));
    let latest = of(&demo.project, &format!("r{}", 4));
    assert_eq!(latest.edits[0].entry.sequence, demo.by_hand);
}

#[test]
fn what_isnt_an_edit() {
    let demo = demo();
    let past = demo.project.past();
    let wrong = |target| audit(&past, &target).unwrap_err().code;
    assert_eq!(wrong(Target::Revision(Revision(99))), Code::NotFound);
    assert_eq!(wrong(Target::Entry(Sequence(999))), Code::NotFound);
    assert_eq!(wrong(Target::Time(0)), Code::NotFound);
    // An entry that made no revision is shown as it is.
    let conflict = audit_at(&past, Target::Entry(demo.conflict));
    assert_eq!(conflict.entry.unwrap().sequence, demo.conflict);
    assert!(conflict.edits.is_empty() && conflict.value.is_none());
    // A value that nobody changed.
    let still = of(
        &demo.project,
        "entities/arena_scene.json#/placements/0/instanceId",
    );
    assert_eq!(still.value, Some(value(json!("player-1"))));
    assert!(still.edits.is_empty());
    let none = of(&demo.project, "entities/none.json");
    assert_eq!(none.value, Some(Was::Unknown));
    let gone = of(&demo.project, "entities/arena_scene.json#/nothing");
    assert_eq!(gone.value, Some(Was::Nothing));
}

#[test]
fn agents_text_stays_marked_as_data() {
    let demo = demo();
    let json = serde_json::to_value(of(&demo.project, HEALTH)).unwrap();
    let edit = &json["edits"][0];
    assert!(edit["entry"]["event"]["why"]["untrustedText"].is_string());
    assert!(edit["steps"][0]["why"]["untrustedText"].is_string());
    let message = &edit["threads"][0]["messages"][0]["event"]["message"];
    assert!(message["untrustedText"].is_string());
    assert!(edit["entry"]["event"]["paths"][0]["untrustedPath"].is_string());
    assert_eq!(
        edit["value"]["after"],
        json!({ "type": "value", "value": 80 })
    );
    let retro = serde_json::to_value(retro(&demo.project.past()).unwrap()).unwrap();
    assert!(retro["takenBack"][0]["path"]["untrustedPath"].is_string());
    assert!(retro["waiting"]["forAnswers"]["total"].is_u64());
}

/// Each refused call in the log counts, by its request and why.
#[test]
fn refused_calls_count_by_kind() {
    let log = &mut Log::default();
    let refused = |request: &str, code: Option<&str>, path: Option<&str>| {
        let mut event = json!({ "type": "refused", "request": request });
        if let Some(code) = code {
            event["code"] = json!(code);
        }
        if let Some(path) = path {
            event["path"] = json!({ "untrustedPath": path });
        }
        event
    };
    let added = [
        log.add(
            "fire",
            refused("edit", Some("notAllowed"), Some(".kepler/x.json")),
        ),
        log.add("fire", refused("edit", Some("notAllowed"), Some(HEALTH))),
        log.add("lava", refused("claim", Some("claimed"), None)),
        log.add("lava", refused("edit", Some("claimed"), Some(SCENE))),
        log.add("lava", refused("settle", Some("badRequest"), Some(HEALTH))),
        log.add("lava", refused("release", Some("notFound"), None)),
        log.add("fire", refused("games", Some("unsupported"), None)),
        log.add("fire", refused("submit", None, None)),
        log.add(
            "fire",
            json!({ "type": "turnedDown", "tool": "block", "code": "badRequest" }),
        ),
    ];
    let project = Project::new();
    project.write(log);
    let retro = retro(&project.past()).unwrap();
    assert_eq!(sequences(&retro.refused), added);
    let kinds = retro.refused_by_kind.iter();
    let kinds: Vec<_> = kinds.map(|(kind, n)| (kind.as_str(), *n)).collect();
    assert_eq!(
        kinds,
        [
            ("block: badRequest", 1),
            ("claim: claimed", 1),
            ("edit: claimed", 1),
            ("edit: notAllowed", 2),
            ("games: unsupported", 1),
            ("release: notFound", 1),
            ("settle: badRequest", 1),
            ("submit: invalid", 1),
        ]
    );
}

/// Who wrote last says whether a message waits: a closing word to one who wrote before answers
/// them, and a merge that links the thread settles it. A question nobody answered still waits.
#[test]
fn a_closing_word_waits_for_nothing() {
    let log = &mut Log::default();
    log.found(SCENE, json!({ "regions": [] }));
    let (asked, closed, ignored) = ("a1", "a2", "a3");
    log.said("lava", "fire", asked, "Can I take the regions?", json!([]));
    log.pass(5);
    log.said("fire", "lava", asked, "Yes.", json!([]));
    log.pass(5);
    // Fire answered, so this answers fire and waits for nothing.
    log.said("lava", "fire", asked, "Done, thanks.", json!([]));
    let settled = log.said("lava", "fire", closed, "I set them.", json!([]));
    log.merge(
        "lava",
        &[(REGIONS, json!(["LavaLeft"]))],
        "regions",
        json!([{ "type": "thread", "thread": closed }]),
        None,
    );
    // Nobody wrote in this thread before, and nothing settled it.
    let waits = log.said("lava", "fire", ignored, "And the curve?", json!([]));
    let project = Project::new();
    project.write(log);
    let waiting = retro(&project.past()).unwrap().waiting;
    assert_eq!(waiting.unanswered, [waits]);
    assert!(!waiting.unanswered.contains(&settled));
    // Fire's answer, and lava's closing word to it.
    assert_eq!(waiting.for_answers.count, 2);
}

/// A thread that begins on a value while another is open there is a note in the retro. A change
/// there, or a merge that links the thread, closes it.
#[test]
fn a_second_thread_on_one_value() {
    let log = &mut Log::default();
    log.found(
        SCENE,
        json!({ "placements": [{}, { "attributeOverrides": { "Health": 50 } }], "regions": [] }),
    );
    let (first, second, later) = ("t1", "t2", "t3");
    log.said(
        "lava",
        "fire",
        first,
        "100?",
        json!([value_link(HEALTH, 0)]),
    );
    log.said("fire", "lava", first, "70.", json!([]));
    // The whole scene holds the Health.
    let beside = log.said(
        "fire",
        "lava",
        second,
        "About the scene",
        json!([value_link(SCENE, 0)]),
    );
    log.said(
        "lava",
        "fire",
        first,
        "Again",
        json!([value_link(HEALTH, 0)]),
    );
    log.merge("fire", &[(HEALTH, json!(70))], "70", json!([]), None);
    // Both are closed now.
    log.said(
        "lava",
        "fire",
        later,
        "Why 70?",
        json!([value_link(HEALTH, 1)]),
    );
    let project = Project::new();
    project.write(log);
    let notes = retro(&project.past()).unwrap().second_threads;
    let [note] = &notes[..] else {
        panic!("{notes:?}")
    };
    assert_eq!(note.message, beside);
    assert_eq!((&*note.thread.0, &*note.open.0), (second, first));
    assert_eq!(note.path.untrusted_path.to_string(), SCENE);
}

/// The reply that decided a value may come after its edit and link nothing. It is there, in its
/// thread. The thread of the next change is not, but the newest edit has both.
#[test]
fn a_thread_that_decided_after_the_edit() {
    let log = &mut Log::default();
    log.found(
        SCENE,
        json!({ "placements": [{}, { "attributeOverrides": { "Health": 50 } }], "regions": [] }),
    );
    let (kept, next) = ("k1", "k2");
    log.merge("fire", &[(HEALTH, json!(70))], "70", json!([]), None);
    let asks = log.said(
        "lava",
        "fire",
        kept,
        "Keep 70?",
        json!([value_link(HEALTH, 1)]),
    );
    let decides = log.said("fire", "lava", kept, "Yes, keep it.", json!([]));
    log.merge("lava", &[(HEALTH, json!(80))], "80", json!([]), None);
    log.said(
        "lava",
        "fire",
        next,
        "Now 80",
        json!([value_link(HEALTH, 2)]),
    );
    let project = Project::new();
    project.write(log);
    let audit = of(&project, HEALTH);
    let [newest, first] = &audit.edits[..] else {
        panic!("{:?}", audit.edits)
    };
    let [thread] = &first.threads[..] else {
        panic!("{:?}", first.threads)
    };
    assert_eq!(thread.thread.0, kept);
    assert_eq!(sequences(&thread.messages), [asks, decides]);
    let threads: Vec<_> = newest.threads.iter().map(|t| &*t.thread.0).collect();
    assert_eq!(threads, [kept, next]);
}
