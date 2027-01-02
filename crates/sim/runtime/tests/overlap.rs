//! A walker crosses regions that apply the same effect (UGAS §17.4): a tag stays on the way from one
//! region to the next, leaving takes back only what a region gave, and overlapping regions share an
//! effect as its execution or overflow policy says. Each project is made in memory, with the
//! effect's policy in it.

use std::collections::BTreeMap;
use std::path::Path;

use kepler_project::Project;
use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_ugas::{EffectId, EffectSpec, TagId};

/// The walker crosses along X at 5 m/s, from 0.
const PROJECT: &str = "name = \"overlap\"
documents = [\"entities\"]

[[bodies]]
placement = \"walker\"
shape = \"sphere\"
radius = 0.5
motion = \"dynamic\"
velocity = [5, 0, 0]
";

/// The documents, with `{regions}` and the burn's `{policy}` to fill in.
const DOCUMENTS: &str = "kind: TagRegistry
tags:
  - tag: Zone.First
  - tag: Zone.Second
  - tag: State.Burning
  - tag: Zone.Hot
---
kind: AttributeSet
name: Vitals
attributes:
  - name: Health
    defaultBaseValue: 100.0
  - name: Power
    defaultBaseValue: 0.0
---
kind: Controller
name: Walker
attributeSets:
  - name: Vitals
---
kind: GameplayEffect
name: Burn
durationPolicy: Infinite
{policy}
period:
  period: 1.0
  executeOnApplication: true
modifiers:
  - attribute: {attribute}
    operation: Add
    magnitude:
      type: ScalableFloat
      value: {value}
grantedTags: [State.Burning]
---
kind: Scene
name: Field
placements:
  - controller: Walker
    instanceId: walker
    position: [0, 0, 0]
regions:
{regions}";

/// Two boxes side by side, each with its own tag and both with `Zone.Hot`. `Second` starts where
/// `First` ends, and only `First` burns.
const TWO: &str = "  - {name: First, shape: Box, origin: [3, 0, 0], halfExtents: [1, 100, 100], appliedEffects: [Burn], grantedTags: [Zone.First, Zone.Hot]}
  - {name: Second, shape: Box, origin: [5, 0, 0], halfExtents: [1, 100, 100], grantedTags: [Zone.Second, Zone.Hot]}
";

/// Both burn. `Second` starts at `second`.
fn both(second: &str) -> String {
    format!(
        "  - {{name: First, shape: Box, origin: [2.5, 0, 0], halfExtents: [1, 100, 100], appliedEffects: [Burn], grantedTags: [Zone.First]}}
  - {{name: Second, shape: Box, origin: [{second}, 0, 0], halfExtents: [1, 100, 100], appliedEffects: [Burn], grantedTags: [Zone.Second]}}
"
    )
}

/// The project with these regions, and the burn with this policy, on this attribute by this value.
fn project(regions: &str, policy: &str, (attribute, value): (&str, &str)) -> Project {
    let documents = DOCUMENTS
        .replace("{regions}", regions)
        .replace("{policy}", policy)
        .replace("{attribute}", attribute)
        .replace("{value}", value);
    written("overlap.yaml", &documents)
}

/// The project with these documents, in a file of this name, in memory: the simulation reads no
/// files.
fn written(file: &str, documents: &str) -> Project {
    let files = BTreeMap::from([
        ("project.toml".to_owned(), PROJECT.as_bytes().to_vec()),
        (format!("entities/{file}"), documents.as_bytes().to_vec()),
    ]);
    let memory = kepler_content::Memory::new(files).unwrap();
    kepler_project::load_in(&memory, Path::new(""))
        .unwrap_or_else(|problems| panic!("{problems:#?}"))
}

const BURNS: (&str, &str) = ("Health", "-5.0");

fn start(project: &Project) -> Runtime {
    Runtime::new(project, BTreeMap::new(), 3).unwrap()
}

fn ticks(runtime: &mut Runtime, ticks: u32) {
    (0..ticks).for_each(|_| runtime.tick().unwrap());
}

/// How often the walker has the tag.
fn count(runtime: &Runtime, tag: &str) -> usize {
    let walker = runtime.entity("walker").unwrap();
    let view = kepler_ugas::view(runtime.world(), walker).unwrap();
    view.tag_count(TagId::of(tag))
}

/// The regions that the walker is in, by their tags.
fn regions(runtime: &Runtime) -> String {
    let within = [("First", "Zone.First"), ("Second", "Zone.Second")];
    let names: Vec<&str> = (within.iter())
        .filter(|(_, tag)| count(runtime, tag) > 0)
        .map(|(name, _)| *name)
        .collect();
    names.join(" ")
}

/// Applies the burn to the walker from elsewhere than a region.
fn burn(runtime: &mut Runtime) -> kepler_ugas::Handle {
    let walker = runtime.entity("walker").unwrap();
    let spec = EffectSpec::new(EffectId::of("Burn"));
    kepler_ugas::apply(runtime.world_mut(), walker, spec)
        .unwrap()
        .handle
}

#[test]
fn a_tag_stays_on_the_way_from_one_region_to_the_next() {
    let project = project(TWO, "", BURNS);
    let mut runtime = start(&project);
    let mut seen = vec![];
    for _ in 0..90 {
        ticks(&mut runtime, 1);
        let now = (regions(&runtime), count(&runtime, "Zone.Hot"));
        if seen.last() != Some(&now) {
            seen.push(now);
        }
    }
    let row = |regions: &str, hot| (regions.to_owned(), hot);
    // Never twice, and never lost at the seam.
    assert_eq!(
        seen,
        [row("", 0), row("First", 1), row("Second", 1), row("", 0)]
    );
}

#[test]
fn leaving_takes_back_only_what_the_region_gave() {
    let project = project(TWO, "", BURNS);
    let mut runtime = start(&project);
    let applied = |runtime: &Runtime| runtime.world().part_hashes().unwrap()["runtime.applied"];
    let nothing = applied(&runtime);
    burn(&mut runtime);
    ticks(&mut runtime, 30);
    assert_eq!(regions(&runtime), "First");
    assert_eq!(count(&runtime, "State.Burning"), 2);
    ticks(&mut runtime, 60);
    assert_eq!(regions(&runtime), "");
    assert_eq!(count(&runtime, "State.Burning"), 1);
    assert_eq!(applied(&runtime), nothing);
}

/// What the burn does with a second application, and how often the walker burns in `First`, in
/// both regions, and in `Second` alone. Then how often after `First` alone, if a burn from
/// elsewhere was there before.
const POLICIES: [(&str, [usize; 3], usize); 6] = [
    ("executionPolicy: RunInParallel", [1, 2, 1], 1),
    // One runs, and the other waits.
    ("executionPolicy: RunInSequence", [1, 1, 1], 1),
    // UGAS §17.4 rule 1: who shares an effect loses it when the first region is left. Its scenario
    // E31 is the same walk.
    ("executionPolicy: RunInMerge", [1, 1, 0], 0),
    // UGAS §9.6: a refresh refers to the oldest one, as a merge does.
    (
        "maxInstances: 1\noverflowPolicy: RefreshDuration",
        [1, 1, 0],
        0,
    ),
    (
        "maxInstances: 1\noverflowPolicy: ReplaceOldest",
        [1, 1, 1],
        0,
    ),
    // `Second` applied nothing, and doesn't try again.
    ("maxInstances: 1\noverflowPolicy: Reject", [1, 1, 0], 1),
];

#[test]
fn overlapping_regions_share_an_effect_as_its_policy_says() {
    for (policy, [first, both_of_them, second], _) in POLICIES {
        let project = project(&both("3.5"), policy, BURNS);
        let mut runtime = start(&project);
        let mut seen = vec![];
        for _ in 0..90 {
            // Each tick runs in another runtime, which has only the snapshot.
            let snapshot = runtime.world().save().unwrap();
            runtime = start(&project);
            runtime.world_mut().load(&snapshot).unwrap();
            ticks(&mut runtime, 1);
            let now = (regions(&runtime), count(&runtime, "State.Burning"));
            if seen.last() != Some(&now) {
                seen.push(now);
            }
        }
        let row = |regions: &str, burns| (regions.to_owned(), burns);
        let expected = [
            row("", 0),
            row("First", first),
            row("First Second", both_of_them),
            row("Second", second),
            row("", 0),
        ];
        assert_eq!(seen, expected, "{policy}");
    }
}

#[test]
fn an_effect_from_elsewhere_stays_unless_the_region_shares_it() {
    for (policy, _, left) in POLICIES {
        let project = project(&both("100"), policy, BURNS);
        let mut runtime = start(&project);
        burn(&mut runtime);
        ticks(&mut runtime, 30);
        assert_eq!(regions(&runtime), "First", "{policy}");
        ticks(&mut runtime, 30);
        assert_eq!(regions(&runtime), "", "{policy}");
        assert_eq!(count(&runtime, "State.Burning"), left, "{policy}");
    }
}

/// The burn takes so much that a second one beyond the first is no number any more. It waits for
/// the first to end, so the first can't end either: it ends once the second is gone.
#[test]
fn an_effect_that_cannot_end_now_ends_later() {
    let much = format!("-1{}.0", "0".repeat(308));
    let policy = "executionPolicy: RunInSequence";
    let project = project(TWO, policy, ("Power", &much));
    let mut runtime = start(&project);
    ticks(&mut runtime, 30);
    assert_eq!(regions(&runtime), "First");
    let waiting = burn(&mut runtime);
    ticks(&mut runtime, 24);
    assert_eq!(regions(&runtime), "Second");
    assert_eq!(count(&runtime, "State.Burning"), 1);
    let walker = runtime.entity("walker").unwrap();
    assert!(kepler_ugas::remove(runtime.world_mut(), walker, waiting).unwrap());
    ticks(&mut runtime, 1);
    assert_eq!(count(&runtime, "State.Burning"), 0);
}

/// The content hash of a replay is that of the values: comments, the order of keys, how a number
/// is written and the name of the file don't count. Each other value does, and so does the order
/// of a list.
#[test]
fn the_content_hash_is_that_of_the_values() {
    let base = DOCUMENTS
        .replace("{regions}", TWO)
        .replace("{policy}", "")
        .replace("{attribute}", "Health")
        .replace("{value}", "-5.0");
    let content = |file: &str, text: &str| start(&written(file, text)).header().content;
    let hash = content("overlap.yaml", &base);
    assert_eq!(content("another.yaml", &base), hash);
    let swap = |from: &str, to: &str| {
        assert!(base.contains(from), "{from}");
        content("overlap.yaml", &base.replacen(from, to, 1))
    };
    let modifier = "  - attribute: Health\n    operation: Add\n    magnitude:\n      type: ScalableFloat\n      value: -5.0\n";
    let same = [
        "  - operation: Add\n    magnitude:\n      value: -5\n      type: ScalableFloat\n    attribute: Health\n",
        "  # Ouch!\n  - { attribute: Health, operation: Add, magnitude: { type: ScalableFloat, value: -5.00 } }\n",
    ];
    for same in same {
        assert_eq!(swap(modifier, same), hash, "{same}");
    }
    let mut hashes = vec![hash];
    for (from, to) in [
        ("value: -5.0\n", "value: -5.5\n"),
        ("executeOnApplication: true", "executeOnApplication: false"),
        ("defaultBaseValue: 100.0", "defaultBaseValue: 90.0"),
        ("name: Second", "name: Other"),
        // The same tags in another order. Only that of keys means nothing.
        (
            "grantedTags: [Zone.First, Zone.Hot]",
            "grantedTags: [Zone.Hot, Zone.First]",
        ),
    ] {
        let changed = swap(from, to);
        assert!(!hashes.contains(&changed), "{to}");
        hashes.push(changed);
    }
}
