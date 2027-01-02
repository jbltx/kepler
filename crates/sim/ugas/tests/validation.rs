//! Asynchronous validation on the authority (UGAS §8.8), beyond the behavior corpus: the other
//! ways to activate, attempt order across commits, ungrant, teardown, restore and the IDs.

use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, AsyncValidation, AttributeDef, AttributeSet, Calculation, Change,
    Content, ControllerDef, CurveDef, Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude,
    Modifier, Operation, OverflowPolicy, Period, Tag, Task,
};
use kepler_ugas::prediction::{
    self, Declined, Limits, NONE, PredictionKey, Request as Wire, Unserved,
};
use kepler_ugas::validation::{
    self, AttemptId, DEFAULT_MAX_ATTEMPTS, DEFAULT_TIMEOUT_MS, Outcome, Refused, Request, Started,
};
use kepler_ugas::{
    AbilityEvent, AbilityEventKind, AbilityId, AttributeId, ControllerId, CurveId, EffectId,
    EffectSpec, Events, GrantHandle, NotActivated, Rejected, TagId, activate, activate_by_name,
    add_controller, apply, install, save, ungrant, view,
};
use std::num::NonZeroU32;
use std::sync::Arc;

const WALKER: &str = "Walker";
const ENERGY: &str = "Energy";

fn awaits(timeout_ms: Option<f64>, predicted: bool) -> Option<AsyncValidation> {
    Some(AsyncValidation {
        required: true,
        kind: Some("AntiCheat".into()),
        timeout_ms,
        predicted,
    })
}

/// It runs until it is cancelled: the clock of these tests never moves.
fn ability(name: &str, validation: Option<AsyncValidation>) -> AbilityDef {
    AbilityDef {
        name: name.into(),
        ability_tags: vec![Tag::new(&format!("Ability.{name}"))],
        owned_tags: vec![Tag::new(&format!("Owned.{name}"))],
        cost: Some(EffectId::of("Pay")),
        tasks: vec![Task::WaitDelay(10.0)],
        async_validation: validation,
        ..AbilityDef::default()
    }
}

fn abilities() -> Vec<AbilityDef> {
    vec![
        ability("Ward", awaits(Some(100.0), false)),
        ability("Bolt", awaits(None, false)),
        ability("Seen", awaits(None, true)),
        ability("Dash", None),
        AbilityDef {
            name: "Purge".into(),
            cancel_abilities_with: vec![TagId::of("Ability")],
            ..AbilityDef::default()
        },
    ]
}

fn definitions() -> Definitions {
    let names = ["Ward", "Bolt", "Seen", "Dash", "Purge"];
    Definitions {
        effects: vec![EffectDef {
            name: "Pay".into(),
            modifiers: vec![Modifier {
                attribute: AttributeId::of(ENERGY),
                operation: Operation::Add,
                magnitude: Magnitude::Value(-10.0),
                channel: None,
            }],
            ..EffectDef::default()
        }],
        controllers: vec![ControllerDef {
            name: WALKER.into(),
            attribute_sets: vec![AttributeSet {
                name: "Pool".into(),
                attributes: vec![AttributeDef {
                    name: ENERGY.into(),
                    base: 100.0,
                    min: None,
                    max: None,
                }],
            }],
            abilities: names.map(|n| AbilityGrant::new(AbilityId::of(n))).to_vec(),
            ..ControllerDef::default()
        }],
        abilities: abilities(),
        ..Definitions::default()
    }
}

fn world_of(definitions: Definitions) -> (World, Entity) {
    let content = Content::new(definitions).unwrap();
    assert_eq!(content.warnings(), []);
    let mut world = World::new();
    install(&mut world, Arc::new(content));
    let walker = world.spawn();
    add_controller(&mut world, walker, ControllerId::of(WALKER), 7).unwrap();
    (world, walker)
}

fn fresh() -> (World, Entity) {
    world_of(definitions())
}

fn grant(world: &World, owner: Entity, name: &str) -> GrantHandle {
    let gc = view(world, owner).unwrap();
    let ability = AbilityId::of(name);
    gc.grants()
        .iter()
        .find(|g| g.ability == ability)
        .unwrap()
        .handle
}

fn request(world: &World, owner: Entity, id: u64, name: &str) -> Request {
    Request {
        id: AttemptId(id),
        grant: grant(world, owner, name),
        target: None,
        seed: None,
    }
}

fn start(world: &mut World, owner: Entity, id: u64, name: &str) -> Result<Started, Refused> {
    let request = request(world, owner, id, name);
    validation::start(world, owner, &request, 0)
}

fn energy(world: &World, owner: Entity) -> f64 {
    view(world, owner)
        .unwrap()
        .current(AttributeId::of(ENERGY))
        .unwrap()
}

fn events(world: &World) -> Vec<(String, AbilityEventKind)> {
    let events = world.resource_mut::<Events>().take_abilities();
    let name = |e: &AbilityEvent| {
        let names = ["Ward", "Bolt", "Seen", "Dash", "Purge"];
        let name = names.into_iter().find(|n| AbilityId::of(n) == e.ability);
        name.unwrap_or("?").to_owned()
    };
    events.iter().map(|e| (name(e), e.kind)).collect()
}

fn of(events: &[(&str, AbilityEventKind)]) -> Vec<(String, AbilityEventKind)> {
    events.iter().map(|(n, k)| ((*n).to_owned(), *k)).collect()
}

#[test]
fn a_pending_attempt_pays_nothing_until_it_commits() {
    let (mut world, walker) = fresh();
    assert_eq!(start(&mut world, walker, 1, "Ward"), Ok(Started::Pending));
    let ward = grant(&world, walker, "Ward");
    let gc = view(&world, walker).unwrap();
    assert_eq!(gc.tag_count(TagId::of("Owned.Ward")), 0);
    assert!(!gc.is_active(ward));
    drop(gc);
    assert_eq!(energy(&world, walker), 100.0);
    assert_eq!(validation::pending(&world, walker), [AttemptId(1)]);
    // It blocks another attempt of its grant.
    let again = start(&mut world, walker, 2, "Ward");
    assert_eq!(again, Ok(Started::Rejected(NotActivated::Active)));
    assert_eq!(
        validation::outcome(&world, walker, AttemptId(2)),
        Some(Outcome::Rejected)
    );
    let outcome = validation::resolve(&mut world, walker, AttemptId(1), true, 99);
    assert_eq!(outcome, Some(Outcome::Accepted));
    assert_eq!(energy(&world, walker), 90.0);
    let gc = view(&world, walker).unwrap();
    assert_eq!(gc.tag_count(TagId::of("Owned.Ward")), 1);
    let one = AttemptId(1);
    assert_eq!(
        events(&world),
        of(&[
            ("Ward", AbilityEventKind::Pending(one)),
            ("Ward", AbilityEventKind::Activated),
            ("Ward", AbilityEventKind::Resolved(one, Outcome::Accepted)),
        ])
    );
}

#[test]
fn timeouts_of_all_controllers_expire_in_one_order() {
    let (mut world, walker) = fresh();
    let foe = world.spawn();
    add_controller(&mut world, foe, ControllerId::of(WALKER), 8).unwrap();
    // The walker comes first by every measure but entry: made first, and holding attempts first.
    assert!(validation::connect(
        &mut world,
        walker,
        DEFAULT_MAX_ATTEMPTS
    ));
    assert!(validation::connect(&mut world, foe, DEFAULT_MAX_ATTEMPTS));
    // The GC made last enters first: at equal deadlines its attempt expires first, whoever owns it.
    let r = request(&world, foe, 1, "Ward");
    validation::start(&mut world, foe, &r, 0).unwrap();
    let r = request(&world, walker, 1, "Ward");
    validation::start(&mut world, walker, &r, 0).unwrap();
    // A later deadline comes after both, though its attempt entered before the walker's.
    let r = request(&world, foe, 2, "Bolt");
    validation::start(&mut world, foe, &r, 0).unwrap();
    let r = request(&world, walker, 2, "Bolt");
    validation::start(&mut world, walker, &r, 0).unwrap();
    let r = request(&world, foe, 3, "Seen");
    validation::start(&mut world, foe, &r, 1).unwrap();
    let _ = events(&world);
    let late = DEFAULT_TIMEOUT_MS as u64 + 1;
    assert_eq!(
        validation::expire(&mut world, late),
        [
            (foe, AttemptId(1)),
            (walker, AttemptId(1)),
            (foe, AttemptId(2)),
            (walker, AttemptId(2)),
            (foe, AttemptId(3)),
        ]
    );
    let rejected = |id| AbilityEventKind::Resolved(AttemptId(id), Outcome::Rejected);
    assert_eq!(
        events(&world),
        of(&[
            ("Ward", rejected(1)),
            ("Ward", rejected(1)),
            ("Bolt", rejected(2)),
            ("Bolt", rejected(2)),
            ("Seen", rejected(3)),
        ])
    );
    assert_eq!(validation::pending(&world, walker), []);
    assert_eq!(validation::pending(&world, foe), []);
}

#[test]
fn the_deadline_is_the_start_plus_the_timeout() {
    let (mut world, walker) = fresh();
    let ward = request(&world, walker, 1, "Ward");
    validation::start(&mut world, walker, &ward, 1000).unwrap();
    let bolt = request(&world, walker, 2, "Bolt");
    validation::start(&mut world, walker, &bolt, 1000).unwrap();
    assert_eq!(validation::expire(&mut world, 1099), []);
    assert_eq!(
        validation::expire(&mut world, 1100),
        [(walker, AttemptId(1))]
    );
    let default = 1000 + DEFAULT_TIMEOUT_MS as u64;
    assert_eq!(validation::expire(&mut world, default - 1), []);
    assert_eq!(
        validation::resolve(&mut world, walker, AttemptId(2), true, default),
        Some(Outcome::Rejected)
    );
    assert_eq!(energy(&world, walker), 100.0);
}

#[test]
fn the_synchronous_paths_refuse_an_ability_that_awaits_validation() {
    let (mut world, walker) = fresh();
    let ward = grant(&world, walker, "Ward");
    assert_eq!(
        activate(&mut world, walker, ward, None),
        Err(NotActivated::AwaitsValidation)
    );
    let by_name = activate_by_name(&mut world, walker, AbilityId::of("Ward"), None);
    assert_eq!(by_name, Err(NotActivated::AwaitsValidation));
    assert!(
        NotActivated::AwaitsValidation
            .to_string()
            .contains("validation")
    );
    let key = PredictionKey {
        epoch: 1,
        base: 1,
        sub: 0,
        parent_sub: NONE,
        seed: Some(5),
    };
    let wire = Wire {
        key,
        grant: ward,
        target: None,
    };
    let served = prediction::serve(&mut world, walker, &wire, 5);
    let refused = Unserved::NotActivated(NotActivated::AwaitsValidation);
    assert_eq!(served, Err(refused));
    // A synchronous ability goes on as before.
    let dash = grant(&world, walker, "Dash");
    assert_eq!(activate(&mut world, walker, dash, None), Ok(()));
    assert_eq!(energy(&world, walker), 90.0);
}

#[test]
fn a_client_predicts_it_only_if_it_is_marked_predicted() {
    let (mut world, walker) = fresh();
    prediction::install(&mut world);
    assert!(prediction::connect(
        &mut world,
        walker,
        1,
        Limits::default()
    ));
    let ward = grant(&world, walker, "Ward");
    let sent = prediction::predict(&mut world, walker, ward, None, Some(1)).unwrap();
    assert_eq!(sent.predicted, Err(Declined::Unsupported));
    let seen = grant(&world, walker, "Seen");
    let sent = prediction::predict(&mut world, walker, seen, None, Some(1)).unwrap();
    assert_eq!(sent.predicted, Ok(()));
    assert_eq!(energy(&world, walker), 90.0);
}

#[test]
fn a_synchronous_ability_commits_at_start() {
    let (mut world, walker) = fresh();
    assert_eq!(start(&mut world, walker, 1, "Dash"), Ok(Started::Accepted));
    assert_eq!(
        validation::outcome(&world, walker, AttemptId(1)),
        Some(Outcome::Accepted)
    );
    assert_eq!(
        start(&mut world, walker, 1, "Dash"),
        Ok(Started::Repeated(Some(Outcome::Accepted)))
    );
    assert_eq!(energy(&world, walker), 90.0);
    // Its commit can fail at start, and then it is rejected.
    let (mut world, walker) = fresh();
    let dash = grant(&world, walker, "Dash");
    activate(&mut world, walker, dash, None).unwrap();
    let again = start(&mut world, walker, 1, "Dash");
    assert_eq!(again, Ok(Started::Rejected(NotActivated::Active)));
    assert_eq!(
        start(&mut world, walker, 1, "Ward"),
        Err(Refused::IdentityReused)
    );
}

/// The activation of an attempt keeps the place its attempt took when it started (UGAS §8.6), also
/// for activations that began before any attempt: so a cancel by tag ends them in that order.
#[test]
fn a_late_commit_keeps_its_place_in_attempt_order() {
    let (mut world, walker) = fresh();
    let dash = grant(&world, walker, "Dash");
    activate(&mut world, walker, dash, None).unwrap();
    start(&mut world, walker, 1, "Ward").unwrap();
    start(&mut world, walker, 2, "Bolt").unwrap();
    validation::resolve(&mut world, walker, AttemptId(2), true, 0);
    validation::resolve(&mut world, walker, AttemptId(1), true, 0);
    events(&world);
    let purge = grant(&world, walker, "Purge");
    activate(&mut world, walker, purge, None).unwrap();
    let cancelled: Vec<String> = events(&world)
        .into_iter()
        .filter(|(_, kind)| *kind == AbilityEventKind::Cancelled)
        .map(|(name, _)| name)
        .collect();
    assert_eq!(cancelled, ["Dash", "Ward", "Bolt"]);
}

/// An activation without an attempt, once the owner has attempts, comes after them in attempt
/// order: so a cancel by tag ends it last.
#[test]
fn an_activation_without_an_attempt_comes_after_the_attempts() {
    let (mut world, walker) = fresh();
    start(&mut world, walker, 1, "Ward").unwrap();
    validation::resolve(&mut world, walker, AttemptId(1), true, 0);
    let dash = grant(&world, walker, "Dash");
    activate(&mut world, walker, dash, None).unwrap();
    events(&world);
    let purge = grant(&world, walker, "Purge");
    activate(&mut world, walker, purge, None).unwrap();
    let cancelled: Vec<String> = events(&world)
        .into_iter()
        .filter(|(_, kind)| *kind == AbilityEventKind::Cancelled)
        .map(|(name, _)| name)
        .collect();
    assert_eq!(cancelled, ["Ward", "Dash"]);
}

#[test]
fn an_ungrant_retires_a_pending_attempt() {
    let (mut world, walker) = fresh();
    start(&mut world, walker, 1, "Ward").unwrap();
    events(&world);
    let ward = grant(&world, walker, "Ward");
    assert!(ungrant(&mut world, walker, ward));
    let cancelled = AbilityEventKind::Resolved(AttemptId(1), Outcome::Cancelled);
    assert_eq!(events(&world), of(&[("Ward", cancelled)]));
    assert_eq!(
        validation::outcome(&world, walker, AttemptId(1)),
        Some(Outcome::Cancelled)
    );
    assert_eq!(
        validation::resolve(&mut world, walker, AttemptId(1), true, 0),
        None
    );
    assert!(!validation::cancel(&mut world, walker, AttemptId(1)));
    assert_eq!(energy(&world, walker), 100.0);
}

#[test]
fn a_teardown_ends_every_attempt_in_attempt_order() {
    let (mut world, walker) = fresh();
    start(&mut world, walker, 1, "Ward").unwrap();
    start(&mut world, walker, 2, "Bolt").unwrap();
    validation::resolve(&mut world, walker, AttemptId(2), true, 0);
    events(&world);
    validation::teardown(&mut world, walker);
    let ward = AbilityEventKind::Resolved(AttemptId(1), Outcome::Cancelled);
    let bolt = AbilityEventKind::Cancelled;
    assert_eq!(events(&world), of(&[("Ward", ward), ("Bolt", bolt)]));
    assert_eq!(validation::pending(&world, walker), []);
    // Without attempts, it cancels what runs.
    let (mut world, walker) = fresh();
    let dash = grant(&world, walker, "Dash");
    activate(&mut world, walker, dash, None).unwrap();
    events(&world);
    validation::teardown(&mut world, walker);
    assert_eq!(events(&world), of(&[("Dash", AbilityEventKind::Cancelled)]));
}

#[test]
fn a_restore_drops_pending_attempts_and_keeps_their_ids() {
    let (mut world, walker) = fresh();
    let document = save::capture(&mut world, walker, WALKER).unwrap();
    start(&mut world, walker, 1, "Ward").unwrap();
    events(&world);
    save::restore(&mut world, walker, WALKER, &document).unwrap();
    assert_eq!(validation::pending(&world, walker), []);
    assert_eq!(validation::outcome(&world, walker, AttemptId(1)), None);
    assert_eq!(
        start(&mut world, walker, 1, "Ward"),
        Ok(Started::Repeated(None))
    );
    assert_eq!(
        validation::resolve(&mut world, walker, AttemptId(1), true, 0),
        None
    );
    assert_eq!(validation::expire(&mut world, u64::MAX), []);
    assert_eq!(events(&world), []);
    // Its grant is free again.
    assert_eq!(start(&mut world, walker, 2, "Ward"), Ok(Started::Pending));
}

#[test]
fn a_cancel_names_one_attempt() {
    let (mut world, walker) = fresh();
    start(&mut world, walker, 1, "Ward").unwrap();
    validation::resolve(&mut world, walker, AttemptId(1), true, 0);
    assert!(validation::cancel(&mut world, walker, AttemptId(1)));
    assert!(!validation::cancel(&mut world, walker, AttemptId(1)));
    start(&mut world, walker, 2, "Ward").unwrap();
    validation::resolve(&mut world, walker, AttemptId(2), true, 0);
    // The grant runs a later attempt: the old ID can't end it.
    assert!(!validation::cancel(&mut world, walker, AttemptId(1)));
    assert!(
        view(&world, walker)
            .unwrap()
            .is_active(grant(&world, walker, "Ward"))
    );
    assert!(!validation::cancel(&mut world, walker, AttemptId(9)));
    assert!(validation::cancel(&mut world, walker, AttemptId(2)));
    assert_eq!(energy(&world, walker), 80.0);
}

#[test]
fn a_forgotten_id_frees_the_budget() {
    let (mut world, walker) = fresh();
    assert!(validation::connect(&mut world, walker, 1));
    start(&mut world, walker, 1, "Ward").unwrap();
    assert_eq!(
        start(&mut world, walker, 2, "Bolt"),
        Err(Refused::BudgetExhausted)
    );
    assert!(!validation::forget(&mut world, walker, AttemptId(1)));
    validation::resolve(&mut world, walker, AttemptId(1), false, 0);
    assert!(validation::forget(&mut world, walker, AttemptId(1)));
    assert!(!validation::forget(&mut world, walker, AttemptId(1)));
    assert_eq!(start(&mut world, walker, 2, "Bolt"), Ok(Started::Pending));
    let errors = [
        Refused::NoController,
        Refused::IdentityReused,
        Refused::BudgetExhausted,
    ];
    let errors = errors.map(|e| e.to_string());
    assert_eq!(errors[1], "request identity reused with different payload");
    assert_eq!(errors[2], "request budget exhausted");
    assert!(!errors[0].is_empty());
}

#[test]
fn an_entity_without_a_controller_has_no_attempts() {
    let (mut world, walker) = fresh();
    let nobody = world.spawn();
    assert!(!validation::connect(&mut world, nobody, 1));
    let request = request(&world, walker, 1, "Ward");
    let started = validation::start(&mut world, nobody, &request, 0);
    assert_eq!(started, Err(Refused::NoController));
    assert_eq!(validation::expire(&mut world, 0), []);
    assert!(!validation::cancel(&mut world, nobody, AttemptId(1)));
    assert!(!validation::forget(&mut world, nobody, AttemptId(1)));
    assert_eq!(validation::outcome(&world, nobody, AttemptId(1)), None);
    assert_eq!(
        validation::resolve(&mut world, nobody, AttemptId(1), true, 0),
        None
    );
}

#[test]
fn a_world_keeps_attempts_only_for_content_that_awaits_validation() {
    let mut definitions = definitions();
    for ability in &mut definitions.abilities {
        ability.async_validation = None;
    }
    let (mut world, walker) = world_of(definitions);
    assert_eq!(validation::pending(&world, walker), []);
    assert_eq!(validation::outcome(&world, walker, AttemptId(1)), None);
    let before = world.hash().unwrap();
    validation::install(&mut world);
    assert_ne!(world.hash().unwrap(), before);
    validation::install(&mut world);
    assert_eq!(start(&mut world, walker, 1, "Ward"), Ok(Started::Accepted));
}

#[test]
fn content_refuses_a_validation_that_cannot_work() {
    let wrong = [
        awaits(Some(0.0), false),
        awaits(Some(-1.0), false),
        awaits(Some(f64::INFINITY), false),
        awaits(Some(f64::NAN), false),
        Some(AsyncValidation {
            predicted: true,
            ..AsyncValidation::default()
        }),
    ];
    for validation in wrong {
        let mut definitions = definitions();
        definitions.abilities[0].async_validation = validation;
        let content = Content::new(definitions).unwrap();
        let ward = AbilityId::of("Ward");
        assert!(content.ability(ward).is_none());
        assert!(content.warnings().iter().any(|w| w.name == "Ward"));
    }
    let mut definitions = definitions();
    for ability in &mut definitions.abilities {
        ability.async_validation = Some(AsyncValidation::default());
    }
    let content = Content::new(definitions).unwrap();
    assert!(!content.awaits_validation());
    assert!(
        !content
            .ability(AbilityId::of("Ward"))
            .unwrap()
            .awaits_validation()
    );
}

/// An application that fails takes back all it did, also the attempts that the removal of an
/// effect ended on the way.
#[test]
fn a_failed_application_takes_back_the_attempts_it_ended() {
    let mut definitions = definitions();
    definitions.curves.push(CurveDef {
        name: "Power".into(),
        points: vec![(1.0, 0.0), (2.0, 1.0)],
    });
    definitions.controllers[0].abilities.clear();
    let lasting = |name: &str| EffectDef {
        name: name.into(),
        duration: Duration::HasDuration(Magnitude::Value(9.0)),
        ..EffectDef::default()
    };
    definitions.effects.extend([
        EffectDef {
            execution_policy: ExecutionPolicy::RunInSequence,
            max_instances: Some(2),
            overflow_policy: OverflowPolicy::ReplaceOldest,
            period: Some(Period {
                seconds: 5.0,
                execute_on_application: true,
            }),
            modifiers: vec![Modifier {
                attribute: AttributeId::of(ENERGY),
                operation: Operation::Add,
                magnitude: Magnitude::Curve {
                    curve: CurveId::of("Power"),
                    factor: f64::MAX,
                },
                channel: None,
            }],
            granted_abilities: vec![AbilityGrant::new(AbilityId::of("Ward"))],
            ..lasting("Surge")
        },
        // One more write of this size isn't finite.
        EffectDef {
            name: "Fill".into(),
            modifiers: vec![Modifier {
                attribute: AttributeId::of(ENERGY),
                operation: Operation::Override,
                magnitude: Magnitude::Value(f64::MAX),
                channel: None,
            }],
            ..EffectDef::default()
        },
    ]);
    let (mut world, walker) = world_of(definitions);
    let spec = |name: &str| EffectSpec::new(EffectId::of(name));
    let strong = EffectSpec {
        level: NonZeroU32::new(2).unwrap(),
        ..spec("Surge")
    };
    apply(&mut world, walker, spec("Fill")).unwrap();
    apply(&mut world, walker, spec("Surge")).unwrap();
    apply(&mut world, walker, strong).unwrap();
    start(&mut world, walker, 1, "Ward").unwrap();
    let before = world.hash().unwrap();
    // The oldest Surge, and its grant with the pending attempt, would go first.
    assert!(matches!(
        apply(&mut world, walker, spec("Surge")),
        Err(Rejected::Overflow(_))
    ));
    assert_eq!(world.hash().unwrap(), before);
    assert_eq!(validation::pending(&world, walker), [AttemptId(1)]);
}

/// Takes 1 to 1000 energy, drawn from the stream it is given.
#[derive(Debug)]
struct Drain;

impl Calculation for Drain {
    fn execute(&self, random: &mut Pcg32) -> Vec<Change> {
        let amount = f64::from(random.next_int(1, 1001).unwrap());
        vec![Change {
            attribute: AttributeId::of(ENERGY),
            operation: Operation::Add,
            magnitude: -amount,
        }]
    }
}

/// `Roll` awaits validation and may be predicted, `Toss` doesn't await it. Both drain energy at
/// random.
fn with_drain() -> Definitions {
    let mut definitions = definitions();
    definitions.effects.push(EffectDef {
        name: "Drain".into(),
        calculations: vec![Arc::new(Drain)],
        ..EffectDef::default()
    });
    for (name, validation) in [("Roll", awaits(None, true)), ("Toss", None)] {
        definitions.abilities.push(AbilityDef {
            name: name.into(),
            tasks: vec![Task::ApplyEffectToOwner(EffectId::of("Drain"))],
            async_validation: validation,
            ..AbilityDef::default()
        });
        let grant = AbilityGrant::new(AbilityId::of(name));
        definitions.controllers[0].abilities.push(grant);
    }
    definitions.controllers[0].attribute_sets[0].attributes[0].base = 10_000.0;
    definitions
}

/// The energy the client predicts, and the authority commits, for one request of `name` with `seed`.
fn drained(name: &str, seed: u64, pending: bool) -> (f64, f64) {
    let (mut client, walker) = world_of(with_drain());
    prediction::install(&mut client);
    assert!(prediction::connect(
        &mut client,
        walker,
        1,
        Limits::default()
    ));
    let handle = grant(&client, walker, name);
    let sent = prediction::predict(&mut client, walker, handle, None, Some(seed)).unwrap();
    assert_eq!(sent.predicted, Ok(()));
    let (mut server, walker) = world_of(with_drain());
    let request = Request {
        seed: Some(seed),
        ..request(&server, walker, 1, name)
    };
    if pending {
        let started = validation::start(&mut server, walker, &request, 0);
        assert_eq!(started, Ok(Started::Pending));
        let resolved = validation::resolve(&mut server, walker, AttemptId(1), true, 1);
        assert_eq!(resolved, Some(Outcome::Accepted));
    } else {
        let started = validation::start(&mut server, walker, &request, 0);
        assert_eq!(started, Ok(Started::Accepted));
    }
    (energy(&client, walker), energy(&server, walker))
}

#[test]
fn the_commit_draws_what_the_client_predicted() {
    for seed in [3, 11, 977] {
        let (client, server) = drained("Roll", seed, true);
        assert!(client < 10_000.0);
        assert_eq!(client, server, "seed {seed}");
        let (client, server) = drained("Toss", seed, false);
        assert_eq!(client, server, "seed {seed}");
    }
}

#[test]
fn retired_grants_leave_no_trace_in_the_attempts() {
    let (mut world, walker) = world_of(with_drain());
    validation::install(&mut world);
    let mut sizes = vec![];
    for id in 1..=20 {
        let dash = kepler_ugas::grant(&mut world, walker, AbilityGrant::new(AbilityId::of("Dash")));
        let request = Request {
            id: AttemptId(id),
            grant: dash.unwrap(),
            target: None,
            seed: None,
        };
        let started = validation::start(&mut world, walker, &request, 0);
        assert_eq!(started, Ok(Started::Accepted));
        assert!(ungrant(&mut world, walker, request.grant));
        assert!(validation::forget(&mut world, walker, AttemptId(id)));
        world.resource_mut::<Events>().take_abilities();
        world.resource_mut::<Events>().take();
        sizes.push(world.save().unwrap().len());
    }
    assert_eq!(sizes[2], sizes[19], "{sizes:?}");
}

/// UGAS §8.8.1: an attempt without a seed takes one from its GC's controller stream when it commits,
/// not when it enters `PendingConfirmation`. One that never commits takes none.
#[test]
fn derived_seeds_go_in_commit_order_and_an_ended_attempt_draws_none() {
    let roll = || {
        let (mut world, walker) = world_of(with_drain());
        validation::install(&mut world);
        let second =
            kepler_ugas::grant(&mut world, walker, AbilityGrant::new(AbilityId::of("Roll")));
        let first = request(&world, walker, 1, "Roll");
        let second = Request {
            id: AttemptId(2),
            grant: second.unwrap(),
            ..first
        };
        for request in [first, second] {
            let started = validation::start(&mut world, walker, &request, 0);
            assert_eq!(started, Ok(Started::Pending));
        }
        (world, walker)
    };
    let drawn = |world: &World, walker, before: f64| before - energy(world, walker);
    // The first commit draws the first derived seed, whichever attempt entered first.
    let mut firsts = vec![];
    for (commits, ends) in [(1, None), (2, None), (2, Some(1))] {
        let (mut world, walker) = roll();
        if let Some(id) = ends {
            assert!(validation::cancel(&mut world, walker, AttemptId(id)));
        }
        let resolved = validation::resolve(&mut world, walker, AttemptId(commits), true, 1);
        assert_eq!(resolved, Some(Outcome::Accepted));
        firsts.push(drawn(&world, walker, 10_000.0));
    }
    assert!(firsts[0] > 0.0);
    assert_eq!(firsts[0], firsts[1]);
    assert_eq!(firsts[0], firsts[2]);
    // The second commit draws the next one.
    let (mut world, walker) = roll();
    validation::resolve(&mut world, walker, AttemptId(2), true, 1).unwrap();
    let before = energy(&world, walker);
    validation::resolve(&mut world, walker, AttemptId(1), true, 1).unwrap();
    assert_ne!(drawn(&world, walker, before), firsts[0]);
}
