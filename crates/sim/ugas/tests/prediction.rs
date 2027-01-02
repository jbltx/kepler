//! Client prediction of abilities (UGAS §13.4–§13.8, §8.8.4): a client world and a server world of
//! the same content, and the messages between them.

use kepler_ecs::{Entity, Schedule, World};
use kepler_math::Pcg32;
use kepler_ugas::Noted;
use kepler_ugas::content::{
    AbilityDef, AbilityGrant, AttributeDef, AttributeSet, Calculation, Change, Content,
    ControllerDef, Definitions, Duration, EffectDef, ExecutionPolicy, Magnitude, Modifier,
    Operation, Period, Tag, Task,
};
use kepler_ugas::prediction::{
    self, Declined, GroupOutcome, InvalidUpdate, Limits, NONE, Node, Overlay, Reconciled,
    Reconnect, Refused, Request, Status, Submission, Unserved, Update,
};
use kepler_ugas::{
    AbilityId, AttributeId, ControllerId, CueKind, EffectId, EffectSpec, EventKind, GrantHandle,
    NotActivated, TagId, Time, apply, view,
};
use std::sync::Arc;

const EPOCH: u64 = 3;
const SEED: u64 = 42;

fn add(attribute: &str, magnitude: f64) -> Modifier {
    Modifier {
        attribute: AttributeId::of(attribute),
        operation: Operation::Add,
        magnitude: Magnitude::Value(magnitude),
        channel: None,
    }
}

fn instant(name: &str, magnitude: f64) -> EffectDef {
    EffectDef {
        name: name.into(),
        modifiers: vec![add("Energy", magnitude)],
        ..EffectDef::default()
    }
}

fn cooldown(name: &str, tag: &str) -> EffectDef {
    EffectDef {
        name: name.into(),
        duration: Duration::HasDuration(Magnitude::Value(1.0)),
        granted_tags: vec![Tag::new(tag)],
        ..EffectDef::default()
    }
}

fn ability(name: &str, cost: &str, cooldown: Option<&str>, tasks: Vec<Task>) -> AbilityDef {
    AbilityDef {
        name: name.into(),
        cost: Some(EffectId::of(cost)),
        cooldown: cooldown.map(EffectId::of),
        tasks,
        ..AbilityDef::default()
    }
}

/// Costs 10 energy and holds its tag for 10 s: long enough for a client to cancel it.
fn channel(name: &str, tag: &str, cooldown: Option<&str>) -> AbilityDef {
    AbilityDef {
        owned_tags: vec![Tag::new(tag)],
        ..ability(name, "BoltCost", cooldown, vec![Task::WaitDelay(10.0)])
    }
}

/// Takes 1 to 10 energy, drawn from the stream it is given.
#[derive(Debug)]
struct Drain;

impl Calculation for Drain {
    fn execute(&self, random: &mut Pcg32) -> Vec<Change> {
        let amount = f64::from(random.next_int(1, 11).unwrap());
        vec![Change {
            attribute: AttributeId::of("Energy"),
            operation: Operation::Add,
            magnitude: -amount,
        }]
    }
}

/// Takes 5 energy from what only the authority knows: a client can't predict it (UGAS §9.5 rule 4).
#[derive(Debug)]
struct Omen(f64);

impl Calculation for Omen {
    fn execute(&self, _: &mut Pcg32) -> Vec<Change> {
        vec![Change {
            attribute: AttributeId::of("Energy"),
            operation: Operation::Add,
            magnitude: -self.0,
        }]
    }

    fn predictable(&self) -> bool {
        false
    }
}

fn to_target(effect: &str) -> Task {
    Task::ApplyEffectToTarget {
        effect: EffectId::of(effect),
        max_range: None,
        affiliation: None,
        require: vec![],
        exclude: vec![],
    }
}

fn content() -> Arc<Content> {
    let effects = vec![
        instant("BoltCost", -10.0),
        instant("HeavyCost", -20.0),
        instant("Regen", 5.0),
        instant("Sap", -90.0),
        cooldown("BoltCooldown", "Cooldown.Bolt"),
        cooldown("HeavyCooldown", "Cooldown.Heavy"),
        EffectDef {
            name: "Trickle".into(),
            duration: Duration::Infinite,
            period: Some(Period {
                seconds: 0.1,
                execute_on_application: false,
            }),
            modifiers: vec![add("Energy", 1.0)],
            ..EffectDef::default()
        },
        EffectDef {
            calculations: vec![Arc::new(Drain)],
            ..instant("Drain", 0.0)
        },
        EffectDef {
            name: "Surge".into(),
            duration: Duration::Infinite,
            period: Some(Period {
                seconds: 0.1,
                execute_on_application: false,
            }),
            modifiers: vec![add("Energy", 1e308)],
            ..EffectDef::default()
        },
        EffectDef {
            effect_tags: vec![Tag::new("Gameplay.Effect.AuthoritativeOnly")],
            ..instant("Tribute", -1.0)
        },
        EffectDef {
            expiration_effects: vec![EffectId::of("Regen")],
            ..cooldown("Fading", "State.Fading")
        },
        EffectDef {
            name: "Blessing".into(),
            duration: Duration::Infinite,
            granted_abilities: vec![AbilityGrant::new(AbilityId::of("Heavy"))],
            ..EffectDef::default()
        },
        EffectDef {
            name: "Glow".into(),
            duration: Duration::Infinite,
            cues: vec![Tag::new("Cue.Glow")],
            ..EffectDef::default()
        },
        EffectDef {
            name: "Sign".into(),
            duration: Duration::Infinite,
            granted_tags: vec![Tag::new("State.Sign")],
            ..EffectDef::default()
        },
        // It applies only once the owner has a sign, and then runs what the client can't predict.
        EffectDef {
            calculations: vec![Arc::new(Omen(5.0))],
            required_tags: vec![TagId::of("State.Sign")],
            ..instant("Augury", 0.0)
        },
        // Costs 10, and what the client can't predict: 1000 more.
        EffectDef {
            calculations: vec![Arc::new(Omen(1000.0))],
            ..instant("Toll", -10.0)
        },
        // Grants Heavy for 0.5 s. A second application waits until the first ends.
        EffectDef {
            name: "Pact".into(),
            duration: Duration::HasDuration(Magnitude::Value(0.5)),
            execution_policy: ExecutionPolicy::RunInSequence,
            granted_abilities: vec![AbilityGrant::new(AbilityId::of("Heavy"))],
            ..EffectDef::default()
        },
        // Takes 5 energy every 0.1 s, from what the client can't predict.
        EffectDef {
            name: "Doom".into(),
            duration: Duration::Infinite,
            period: Some(Period {
                seconds: 0.1,
                execute_on_application: false,
            }),
            calculations: vec![Arc::new(Omen(5.0))],
            ..EffectDef::default()
        },
        // Only the authority applies these, so a client never runs what it can't predict in them.
        EffectDef {
            effect_tags: vec![Tag::new("Gameplay.Effect.AuthoritativeOnly")],
            ..instant("Edict", -10.0)
        },
        EffectDef {
            name: "Plague".into(),
            duration: Duration::Infinite,
            period: Some(Period {
                seconds: 0.1,
                execute_on_application: false,
            }),
            calculations: vec![Arc::new(Omen(5.0))],
            effect_tags: vec![Tag::new("Gameplay.Effect.AuthoritativeOnly")],
            ..EffectDef::default()
        },
        // As Doom, but it applies only once the owner has a sign.
        EffectDef {
            name: "Portent".into(),
            duration: Duration::Infinite,
            period: Some(Period {
                seconds: 0.1,
                execute_on_application: false,
            }),
            calculations: vec![Arc::new(Omen(5.0))],
            required_tags: vec![TagId::of("State.Sign")],
            ..EffectDef::default()
        },
    ];
    let wait = |seconds| Task::WaitDelay(seconds);
    let abilities = vec![
        ability("Bolt", "BoltCost", Some("BoltCooldown"), vec![wait(0.5)]),
        ability("Heavy", "HeavyCost", Some("HeavyCooldown"), vec![]),
        ability(
            "Gamble",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Drain"))],
        ),
        ability(
            "Shove",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToTarget {
                effect: EffectId::of("Regen"),
                max_range: None,
                affiliation: None,
                require: vec![],
                exclude: vec![],
            }],
        ),
        ability("Pray", "Tribute", None, vec![]),
        ability(
            "Volley",
            "BoltCost",
            None,
            vec![
                wait(0.2),
                to_target("Regen"),
                to_target("Regen"),
                to_target("Drain"),
                wait(0.2),
                Task::ApplyEffectToOwner(EffectId::of("Drain")),
            ],
        ),
        ability(
            "Lob",
            "BoltCost",
            None,
            vec![
                wait(0.2),
                Task::ApplyEffectToTarget {
                    effect: EffectId::of("Drain"),
                    max_range: None,
                    affiliation: None,
                    require: vec![],
                    exclude: vec![],
                },
            ],
        ),
        ability(
            "Fade",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Fading"))],
        ),
        ability(
            "Hex",
            "BoltCost",
            None,
            vec![
                to_target("Drain"),
                Task::ApplyEffectToOwner(EffectId::of("Drain")),
            ],
        ),
        ability(
            "Tithe",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Tribute"))],
        ),
        ability("Smite", "BoltCost", None, vec![to_target("Tribute")]),
        ability(
            "Bless",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Blessing"))],
        ),
        channel("Channel", "State.Channel", Some("BoltCooldown")),
        channel("Focus", "State.Focus", None),
        ability(
            "Shine",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Glow"))],
        ),
        ability(
            "Divine",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Augury"))],
        ),
        ability("Pay", "Toll", None, vec![]),
        ability(
            "Vow",
            "BoltCost",
            None,
            vec![
                wait(0.2),
                Task::ApplyEffectToOwner(EffectId::of("Blessing")),
            ],
        ),
        ability(
            "Pledge",
            "BoltCost",
            None,
            vec![
                Task::ApplyEffectToOwner(EffectId::of("Pact")),
                Task::ApplyEffectToOwner(EffectId::of("Pact")),
            ],
        ),
        ability(
            "Ponder",
            "BoltCost",
            None,
            vec![wait(0.2), Task::ApplyEffectToOwner(EffectId::of("Toll"))],
        ),
        ability(
            "Muse",
            "BoltCost",
            None,
            vec![wait(0.2), Task::ApplyEffectToOwner(EffectId::of("Drain"))],
        ),
        ability(
            "Curse",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Doom"))],
        ),
        ability(
            "Decree",
            "BoltCost",
            None,
            vec![
                wait(0.2),
                Task::ApplyEffectToOwner(EffectId::of("Edict")),
                Task::ApplyEffectToOwner(EffectId::of("Drain")),
            ],
        ),
        ability(
            "Blight",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Plague"))],
        ),
        ability("Jinx", "BoltCost", None, vec![to_target("Doom")]),
        ability(
            "Pick",
            "BoltCost",
            None,
            vec![
                wait(0.2),
                Task::ApplyEffectToTarget {
                    effect: EffectId::of("Drain"),
                    max_range: None,
                    affiliation: None,
                    require: vec![],
                    exclude: vec![TagId::of("State.Sign")],
                },
            ],
        ),
        AbilityDef {
            owned_tags: vec![Tag::new("State.Snuff")],
            ..ability(
                "Snuff",
                "BoltCost",
                None,
                vec![
                    Task::ApplyEffectToOwner(EffectId::of("Glow")),
                    Task::WaitDelay(10.0),
                    Task::RemoveEffectFromOwner(EffectId::of("Glow")),
                ],
            )
        },
        ability(
            "Foretell",
            "BoltCost",
            None,
            vec![Task::ApplyEffectToOwner(EffectId::of("Portent"))],
        ),
    ];
    let grants = abilities
        .iter()
        .map(|a| AbilityGrant::new(AbilityId::of(&a.name)));
    let walker = ControllerDef {
        name: "Walker".into(),
        attribute_sets: vec![AttributeSet {
            name: "Pool".into(),
            attributes: vec![AttributeDef {
                name: "Energy".into(),
                base: 100.0,
                min: None,
                max: None,
            }],
        }],
        abilities: grants.collect(),
        ..ControllerDef::default()
    };
    let definitions = Definitions {
        effects,
        abilities,
        controllers: vec![walker],
        ..Definitions::default()
    };
    Arc::new(Content::new(definitions).unwrap())
}

/// One world, client or server, with one walker.
struct Side {
    world: World,
    walker: Entity,
    schedule: Schedule,
    /// The client's local monotonic time, in milliseconds.
    local: u64,
}

impl Side {
    fn new(content: &Arc<Content>) -> Self {
        let mut world = World::new();
        kepler_ugas::install(&mut world, content.clone());
        prediction::install(&mut world);
        let walker = world.spawn();
        kepler_ugas::add_controller(&mut world, walker, ControllerId::of("Walker"), 1).unwrap();
        let mut schedule = Schedule::new();
        schedule.add("ugas", kepler_ugas::tick);
        Self {
            world,
            walker,
            schedule,
            local: 0,
        }
    }

    fn client(content: &Arc<Content>, limits: Limits) -> Self {
        let mut side = Self::new(content);
        assert!(prediction::connect(
            &mut side.world,
            side.walker,
            EPOCH,
            limits
        ));
        side
    }

    fn grant(&self, ability: &str) -> GrantHandle {
        let view = view(&self.world, self.walker).unwrap();
        let grant = view
            .grants()
            .iter()
            .find(|g| g.ability == AbilityId::of(ability));
        grant.unwrap().handle
    }

    /// Another entity with a controller, the same on every side that makes it in the same order.
    fn foe(&mut self) -> Entity {
        let foe = self.world.spawn();
        kepler_ugas::add_controller(&mut self.world, foe, ControllerId::of("Walker"), 1).unwrap();
        foe
    }

    fn predict_at(&mut self, ability: &str, target: Entity) -> prediction::Submission {
        let grant = self.grant(ability);
        prediction::predict(
            &mut self.world,
            self.walker,
            grant,
            Some(target),
            Some(SEED),
        )
        .unwrap()
    }

    fn overlays(&self) -> Vec<Overlay> {
        prediction::overlays(&self.world, self.walker).unwrap()
    }

    fn energy_of(&self, entity: Entity) -> f64 {
        view(&self.world, entity)
            .unwrap()
            .current(AttributeId::of("Energy"))
            .unwrap()
    }

    fn predict(&mut self, ability: &str) -> prediction::Submission {
        let grant = self.grant(ability);
        prediction::predict(&mut self.world, self.walker, grant, None, Some(SEED)).unwrap()
    }

    /// Nodes of a group: an ability, and the Sub of its parent.
    fn nodes(&self, nodes: &[(&str, u16)]) -> Vec<Node> {
        let node = |(ability, parent_sub): &(&str, u16)| Node {
            grant: self.grant(ability),
            target: None,
            parent_sub: *parent_sub,
        };
        nodes.iter().map(node).collect()
    }

    fn predict_group(&mut self, nodes: &[(&str, u16)]) -> Result<Vec<Submission>, Refused> {
        let nodes = self.nodes(nodes);
        prediction::predict_group(&mut self.world, self.walker, &nodes, Some(SEED))
    }

    fn serve_group(&mut self, nodes: &[Request]) -> Result<Vec<Result<(), Unserved>>, Unserved> {
        prediction::serve_group(&mut self.world, self.walker, nodes, SEED)
    }

    fn serve(&mut self, request: &Request) -> Result<(), Unserved> {
        prediction::serve(&mut self.world, self.walker, request, SEED)
    }

    fn apply(&mut self, effect: &str) {
        apply(
            &mut self.world,
            self.walker,
            EffectSpec::new(EffectId::of(effect)),
        )
        .unwrap();
    }

    fn ticks(&mut self, count: usize) {
        for _ in 0..count {
            self.schedule.tick(&mut self.world).unwrap();
        }
    }

    /// One step of the client, `millis` of local time after the last one. Whether the window expired.
    fn step(&mut self, millis: u64) -> bool {
        self.local += millis;
        let expired = prediction::step(&mut self.world, self.walker, self.local);
        self.schedule.tick(&mut self.world).unwrap();
        expired
    }

    /// Steps that don't expire the window.
    fn steps(&mut self, count: usize, millis: u64) {
        for n in 0..count {
            assert!(!self.step(millis), "step {n} expired the window");
        }
    }

    /// Only the local clock moves.
    fn elapse(&mut self, millis: u64) -> bool {
        self.local += millis;
        prediction::elapse(&mut self.world, self.walker, self.local)
    }

    fn energy(&self) -> f64 {
        view(&self.world, self.walker)
            .unwrap()
            .current(AttributeId::of("Energy"))
            .unwrap()
    }

    fn tags(&self, tag: &str) -> usize {
        view(&self.world, self.walker)
            .unwrap()
            .tag_count(TagId::of(tag))
    }

    fn status(&self) -> Status {
        prediction::status(&self.world, self.walker).unwrap()
    }

    fn state(&self) -> prediction::State {
        prediction::capture(&self.world, self.walker).unwrap()
    }

    fn update(&mut self, update: &Update) -> Result<Reconciled, InvalidUpdate> {
        prediction::update(&mut self.world, self.walker, update)
    }
}

fn update(revision: u64, through: u32, outcomes: &[(u32, bool)], server: &Side) -> Update {
    Update {
        epoch: EPOCH,
        revision,
        resolved_through: through,
        outcomes: outcomes
            .iter()
            .map(|(base, accepted)| GroupOutcome {
                base: *base,
                accepted: vec![*accepted],
            })
            .collect(),
        included: vec![],
        state: server.state(),
        checkpoint: 0,
        complete_history: true,
    }
}

/// Of roots alone: each dropped Base is its Sub 0.
fn applied(replayed: &[u32], dropped: &[u32]) -> Result<Reconciled, InvalidUpdate> {
    Ok(Reconciled::Applied {
        replayed: replayed.to_vec(),
        dropped: dropped.iter().map(|b| (*b, 0)).collect(),
        steps: vec![],
    })
}

#[test]
fn bases_count_from_one_for_every_request_predicted_or_not() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let first = client.predict("Bolt");
    let grant = client.grant("Heavy");
    let unseeded =
        prediction::predict(&mut client.world, client.walker, grant, None, None).unwrap();
    let third = client.predict("Bolt");

    let keys = [first, unseeded, third].map(|s| s.request.key);
    assert_eq!(keys.map(|k| k.base), [1, 2, 3]);
    assert!(
        keys.iter()
            .all(|k| k.epoch == EPOCH && k.sub == 0 && k.parent_sub == NONE)
    );
    assert_eq!(first.predicted, Ok(()));
    assert_eq!(unseeded.predicted, Err(Declined::NoSeed));
    // A second Bolt while the first runs still goes to the authority, which may know better.
    let active = Declined::Ineligible(NotActivated::Active);
    assert_eq!(third.predicted, Err(active));
    assert_eq!(client.status().pending, [1, 2, 3]);
    assert_eq!(client.status().journal, [1]);
    assert_eq!(
        prediction::request(&client.world, client.walker, 2),
        Some(unseeded.request)
    );
}

#[test]
fn a_prediction_pays_at_once_and_stays_pending() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    client.predict("Bolt");
    assert_eq!(client.energy(), 90.0);
    assert_eq!(client.tags("Cooldown.Bolt"), 1);
    client.ticks(5);
    let status = client.status();
    assert_eq!((status.pending, status.journal), (vec![1], vec![1]));
    assert!(status.ready);
}

#[test]
fn a_confirm_keeps_the_speculation_and_matches_the_server() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let request = client.predict("Bolt").request;
    server.serve(&request).unwrap();
    client.ticks(3);
    server.ticks(3);

    let result = client.update(&update(1, 1, &[(1, true)], &server));
    assert_eq!(result, applied(&[], &[]));
    assert_eq!(gameplay(&client.state()), gameplay(&server.state()));
    let status = client.status();
    assert_eq!((status.revision, status.watermark), (1, 1));
    assert!(status.pending.is_empty() && status.journal.is_empty());
    assert_eq!(prediction::request(&client.world, client.walker, 1), None);
}

#[test]
fn a_reject_leaves_no_trace_beyond_what_the_server_sent() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let rejected = client.predict("Gamble").request;
    assert!(
        client.energy() < 90.0,
        "the drain drew from the stream of the Base"
    );
    client.ticks(2);
    server.ticks(2);
    // The server doesn't run it, and has something of its own.
    server.apply("Regen");

    let result = client.update(&update(1, 1, &[(rejected.key.base, false)], &server));
    assert_eq!(result, applied(&[], &[]));
    assert_eq!(client.state(), server.state());
    assert_eq!(client.energy(), 105.0);
    let hashes = |side: &Side| side.world.part_hashes().unwrap()["ugas.controller"];
    assert_eq!(hashes(&client), hashes(&server));
}

/// The example of UGAS §13.8.6.
#[test]
fn a_reject_replays_the_later_prediction_on_the_servers_state() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let first = client.predict("Bolt").request;
    let second = client.predict("Heavy").request;
    assert_eq!(client.energy(), 70.0);
    client.ticks(2);
    server.ticks(2);
    server.apply("Regen");

    let result = client.update(&update(1, 1, &[(first.key.base, false)], &server));
    assert_eq!(result, applied(&[2], &[]));
    assert_eq!(
        client.energy(),
        85.0,
        "charged once, on top of the server's 105"
    );
    assert_eq!(client.tags("Cooldown.Bolt"), 0);
    assert_eq!(client.tags("Cooldown.Heavy"), 1);
    assert_eq!(client.status().journal, [2]);

    server.serve(&second).unwrap();
    client.ticks(1);
    server.ticks(1);
    let result = client.update(&update(2, 2, &[(2, true)], &server));
    assert_eq!(result, applied(&[], &[]));
    assert_eq!(
        client.energy(),
        85.0,
        "an incorporated Base isn't charged again"
    );
    assert_eq!(gameplay(&client.state()), gameplay(&server.state()));
}

#[test]
fn an_included_base_is_not_charged_again_and_stays_pending() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let request = client.predict("Heavy").request;
    server.serve(&request).unwrap();
    let mut message = update(1, 0, &[], &server);
    message.included = vec![1];

    assert_eq!(client.update(&message), applied(&[], &[]));
    assert_eq!(client.energy(), 80.0);
    let status = client.status();
    assert_eq!((status.pending, status.journal), (vec![1], vec![]));
}

#[test]
fn a_replay_drops_a_prediction_that_fails_its_check() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    client.predict("Heavy");
    client.predict("Bolt");
    server.apply("Sap");

    // Energy 10: Heavy can't pay any more, Bolt still can.
    let result = client.update(&update(1, 0, &[], &server));
    assert_eq!(result, applied(&[2], &[1]));
    assert_eq!(client.energy(), 0.0);
    assert_eq!(client.tags("Cooldown.Heavy"), 0);
    let status = client.status();
    assert_eq!((status.pending, status.journal), (vec![1, 2], vec![2]));
}

#[test]
fn a_replay_runs_the_steps_after_the_checkpoint() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    // The server starts something at 0 that the client learns of later.
    server.apply("Trickle");
    let state = update(1, 0, &[], &server);
    client.ticks(18);

    // 18 ticks are 0.3 s: the executions at 0.1 and 0.2 have run, that at 0.3 is still due.
    assert_eq!(client.update(&state), applied(&[], &[]));
    assert_eq!(client.energy(), 102.0);
    server.ticks(18);
    assert_eq!(client.state(), server.state());
}

#[test]
fn a_client_that_never_steps_replays_what_was_due_before_each_request() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    // Bolt's cooldown, from 0 to 1 s.
    server.apply("BoltCooldown");
    let state = update(1, 0, &[], &server);
    client.ticks(66);
    assert_eq!(client.predict("Bolt").predicted, Ok(()));

    // At 1.1 s, the cooldown of the State has ended before the Bolt is made again.
    assert_eq!(client.update(&state), applied(&[1], &[]));
    assert_eq!(client.tags("Cooldown.Bolt"), 1);
    assert_eq!(client.energy(), 90.0);
}

/// What is due at the very time of a request comes after it, as in the tick that made it.
#[test]
fn a_replay_makes_a_prediction_before_what_is_due_at_its_time() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    // Bolt's cooldown, from 0 to 1 s.
    server.apply("BoltCooldown");
    let state = update(1, 0, &[], &server);
    client.ticks(60);
    let request = client.predict("Bolt").request;

    // At 1 s, the cooldown of the State hasn't ended yet when the Bolt is made again.
    assert_eq!(client.update(&state), applied(&[], &[1]));
    assert_eq!(client.energy(), 100.0);
    // Only the cooldown of the State, which ends in the next tick.
    assert_eq!(client.tags("Cooldown.Bolt"), 1);
    client.ticks(1);
    assert_eq!(client.tags("Cooldown.Bolt"), 0);

    // The server refuses it at the same time.
    server.ticks(60);
    assert!(server.serve(&request).is_err());
}

#[test]
fn a_replay_makes_a_prediction_at_its_own_time_and_emits_nothing() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let server = Side::new(&content);
    let state = update(1, 0, &[], &server);
    client.ticks(6);
    let request = client.predict("Bolt").request;
    client.ticks(6);
    let events = |side: &Side| {
        let events = side.world.resource::<kepler_ugas::Events>();
        (events.as_slice().len(), events.abilities().len())
    };
    let before = events(&client);

    assert_eq!(client.update(&state), applied(&[1], &[]));
    assert_eq!(events(&client), before);
    // Bolt waits 0.5 s from 0.1 s: it runs at 0.2 s, and has ended by 0.7 s.
    let bolt = client.grant("Bolt");
    assert!(view(&client.world, client.walker).unwrap().is_active(bolt));
    client.ticks(30);
    assert!(!view(&client.world, client.walker).unwrap().is_active(bolt));

    // The server made it at the same time: the client agrees with it.
    let mut server = Side::new(&content);
    server.ticks(6);
    server.serve(&request).unwrap();
    server.ticks(36);
    assert_eq!(gameplay(&client.state()), gameplay(&server.state()));
}

/// A State without its ranks. The client ranks what it installs and replays after everything its own
/// world has ranked, so the numbers differ from the server's; only their order counts.
fn gameplay(state: &prediction::State) -> serde_json::Value {
    fn strip(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                map.remove("rank");
                map.values_mut().for_each(strip);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(state).unwrap();
    strip(&mut value);
    value
}

#[test]
fn the_activation_stream_is_that_of_the_seed_and_sub() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let request = client.predict("Gamble").request;
    server.serve(&request).unwrap();
    assert_eq!(client.state(), server.state());
    // A plain activation draws from the controller stream instead, so it draws other numbers.
    let mut plain = Side::new(&content);
    let gamble = plain.grant("Gamble");
    kepler_ugas::activate(&mut plain.world, plain.walker, gamble, None).unwrap();
    assert_ne!(plain.state(), server.state());
}

#[test]
fn an_update_from_another_epoch_or_an_old_revision_is_ignored() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    client.predict("Bolt");
    server.apply("Sap");
    let mut foreign = update(1, 1, &[(1, false)], &server);
    foreign.epoch = EPOCH + 1;
    assert_eq!(client.update(&foreign), Ok(Reconciled::Ignored));
    assert_eq!(
        client.update(&update(1, 0, &[], &server)),
        applied(&[1], &[])
    );
    // Even an invalid one: it isn't looked at.
    let old = update(1, 9, &[], &server);
    assert_eq!(client.update(&old), Ok(Reconciled::Ignored));
    assert!(client.status().ready);
    assert_eq!(client.energy(), 0.0);
}

/// Makes a valid update invalid.
type Spoil = fn(&mut Update);

#[test]
fn an_invalid_update_discards_the_speculation_until_a_valid_one_comes() {
    let content = content();
    let server = Side::new(&content);
    let cases: [(Spoil, InvalidUpdate); 9] = [
        (
            |u| u.resolved_through = 3,
            InvalidUpdate::WatermarkExceedsAllocated,
        ),
        (
            |u| {
                u.outcomes = vec![GroupOutcome {
                    base: 7,
                    accepted: vec![true],
                }]
            },
            InvalidUpdate::UnknownOrDuplicateGroup,
        ),
        (
            |u| {
                let group = GroupOutcome {
                    base: 1,
                    accepted: vec![true],
                };
                u.outcomes = vec![group.clone(), group];
            },
            InvalidUpdate::UnknownOrDuplicateGroup,
        ),
        (
            |u| {
                u.outcomes = vec![GroupOutcome {
                    base: 0,
                    accepted: vec![true],
                }]
            },
            InvalidUpdate::UnknownOrDuplicateGroup,
        ),
        (
            |u| {
                u.outcomes = vec![GroupOutcome {
                    base: 1,
                    accepted: vec![true, false],
                }]
            },
            InvalidUpdate::PartialGroup,
        ),
        (
            |u| u.resolved_through = 2,
            InvalidUpdate::WatermarkCrossedPending,
        ),
        (|u| u.included = vec![5], InvalidUpdate::UnknownRequest),
        (|u| u.state = ahead(), InvalidUpdate::CheckpointAhead),
        // The client hasn't made frame 1.
        (
            |u| u.checkpoint = 1,
            InvalidUpdate::CheckpointBeyondClientFrame,
        ),
    ];
    for (n, (spoil, error)) in cases.into_iter().enumerate() {
        let mut client = Side::client(&content, Limits::default());
        client.predict("Bolt");
        client.predict("Heavy");
        let mut message = update(1, 0, &[], &server);
        spoil(&mut message);
        assert_eq!(client.update(&message), Err(error), "case {n}");
        assert_eq!(client.energy(), 100.0, "case {n}: back to the baseline");
        let status = client.status();
        assert!(!status.ready && status.journal.is_empty(), "case {n}");
        assert_eq!(
            (status.revision, status.pending),
            (0, vec![1, 2]),
            "case {n}"
        );
        assert_eq!(client.predict("Bolt").predicted, Err(Declined::NotReady));
        assert_eq!(client.energy(), 100.0);

        assert_eq!(
            client.update(&update(1, 0, &[], &server)),
            applied(&[], &[])
        );
        assert!(client.status().ready);
        assert_eq!(client.predict("Bolt").predicted, Ok(()));
    }
}

/// A State from a second later than the client.
fn ahead() -> prediction::State {
    let mut side = Side::new(&content());
    side.ticks(60);
    side.state()
}

#[test]
fn a_terminal_outcome_cant_change_and_the_watermark_cant_go_back() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let server = Side::new(&content);
    client.predict("Bolt");
    client.predict("Heavy");
    assert_eq!(
        client.update(&update(1, 0, &[(2, true)], &server)),
        applied(&[1], &[])
    );
    // The same outcome again is no change.
    assert_eq!(
        client.update(&update(2, 0, &[(2, true)], &server)),
        applied(&[1], &[])
    );
    let changed = update(3, 0, &[(2, false)], &server);
    assert_eq!(
        client.update(&changed),
        Err(InvalidUpdate::TerminalOutcomeChanged)
    );

    assert_eq!(
        client.update(&update(4, 2, &[(1, true)], &server)),
        applied(&[], &[])
    );
    // An outcome below the watermark need not come again, and changes nothing if it does.
    assert_eq!(
        client.update(&update(5, 2, &[(1, false)], &server)),
        applied(&[], &[])
    );
    let back = update(6, 1, &[], &server);
    assert_eq!(
        client.update(&back),
        Err(InvalidUpdate::DecreasingWatermark)
    );
}

#[test]
fn requests_wait_for_the_watermark_once_the_budget_is_spent() {
    let content = content();
    let limits = Limits {
        max_requests: 2,
        ..Limits::default()
    };
    let mut client = Side::client(&content, limits);
    let server = Side::new(&content);
    client.predict("Bolt");
    client.predict("Heavy");
    let grant = client.grant("Bolt");
    let refused = prediction::predict(&mut client.world, client.walker, grant, None, Some(SEED));
    assert_eq!(refused, Err(Refused::Backpressure));
    // A terminal outcome above the watermark still holds its identity.
    client.update(&update(1, 0, &[(2, true)], &server)).unwrap();
    let refused = prediction::predict(&mut client.world, client.walker, grant, None, Some(SEED));
    assert_eq!(refused, Err(Refused::Backpressure));
    client
        .update(&update(2, 2, &[(1, false)], &server))
        .unwrap();
    assert_eq!(client.predict("Bolt").request.key.base, 3);
}

#[test]
fn what_this_runtime_cant_predict_goes_to_the_authority() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    // An overlay is made when the node applies: a task after a wait would need one later.
    for ability in ["Lob", "Volley", "Pick"] {
        let submission = client.predict(ability);
        assert_eq!(
            submission.predicted,
            Err(Declined::Unsupported),
            "{ability}"
        );
    }
    assert_eq!(client.energy(), 100.0);
    assert_eq!(client.status().pending, [1, 2, 3]);
    assert!(client.status().journal.is_empty());
}

fn overlay(base: u32, target: Entity, effect: &str) -> Overlay {
    Overlay {
        base,
        sub: 0,
        target,
        effect: EffectId::of(effect),
        level: std::num::NonZeroU32::MIN,
    }
}

#[test]
fn an_application_to_another_entity_is_an_overlay_and_changes_it_not() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let foe = client.foe();
    assert_eq!(client.predict_at("Shove", foe).predicted, Ok(()));
    assert_eq!(client.energy(), 90.0);
    assert_eq!(client.energy_of(foe), 100.0);
    assert_eq!(client.overlays(), [overlay(1, foe, "Regen")]);
    assert_eq!(client.status().journal, [1]);
    // The server applies it for real.
    let mut server = Side::new(&content);
    assert_eq!(server.foe(), foe);
    server
        .serve(&prediction::request(&client.world, client.walker, 1).unwrap())
        .unwrap();
    assert_eq!(server.energy_of(foe), 105.0);
}

#[test]
fn an_overlay_lives_as_long_as_its_speculation() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let foe = client.foe();
    server.foe();
    client.predict_at("Shove", foe);
    client.predict_at("Hex", foe);
    let both = [overlay(1, foe, "Regen"), overlay(2, foe, "Drain")];
    assert_eq!(client.overlays(), both);
    // A replay makes them again.
    assert_eq!(
        client.update(&update(1, 0, &[], &server)),
        applied(&[1, 2], &[])
    );
    assert_eq!(client.overlays(), both);
    assert_eq!(client.energy_of(foe), 100.0);
    // A local cancel takes those of its Base away, and a replay doesn't make them again.
    assert!(prediction::cancel(&mut client.world, client.walker, 2));
    assert_eq!(client.overlays(), [overlay(1, foe, "Regen")]);
    assert_eq!(
        client.update(&update(2, 0, &[], &server)),
        applied(&[1, 2], &[])
    );
    assert_eq!(client.overlays(), [overlay(1, foe, "Regen")]);
    // A confirm: the State holds it now.
    let request = prediction::request(&client.world, client.walker, 1).unwrap();
    server.serve(&request).unwrap();
    assert_eq!(
        client.update(&update(3, 0, &[(1, true)], &server)),
        applied(&[2], &[])
    );
    assert!(client.overlays().is_empty());

    // A reject, and the end of the window.
    let mut client = Side::client(&content, Limits::default());
    let server = Side::new(&content);
    let foe = client.foe();
    client.predict_at("Shove", foe);
    assert_eq!(
        client.update(&update(1, 1, &[(1, false)], &server)),
        applied(&[], &[])
    );
    assert!(client.overlays().is_empty());
    client.predict_at("Shove", foe);
    assert_eq!(client.overlays(), [overlay(2, foe, "Regen")]);
    while !client.step(20) {}
    assert!(client.overlays().is_empty());
}

#[test]
fn an_overlay_draws_its_seed_as_the_application_would() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let foe = client.foe();
    server.foe();
    client.predict_at("Hex", foe);
    server
        .serve(&prediction::request(&client.world, client.walker, 1).unwrap())
        .unwrap();
    // The owner's Drain draws after the foe's on both sides.
    assert_eq!(client.energy(), server.energy());
    assert_ne!(server.energy_of(foe), 100.0);
}

#[test]
fn the_client_refuses_an_authoritative_only_effect_and_predicts_the_rest() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    // Its cost is refused, and the Commit goes on: the ability runs and is in the journal.
    assert_eq!(client.predict("Pray").predicted, Ok(()));
    assert_eq!(client.energy(), 100.0);
    assert_eq!(client.predict("Tithe").predicted, Ok(()));
    assert_eq!(client.energy(), 90.0);
    let foe = client.foe();
    assert_eq!(client.predict_at("Smite", foe).predicted, Ok(()));
    assert_eq!(client.energy(), 80.0);
    assert!(client.overlays().is_empty());
    assert_eq!(client.status().journal, [1, 2, 3]);
    // The authority applies them.
    let mut server = Side::new(&content);
    server
        .serve(&prediction::request(&client.world, client.walker, 1).unwrap())
        .unwrap();
    assert_eq!(server.energy(), 99.0);
}

#[test]
fn a_predicted_effect_grants_no_ability() {
    let content = content();
    let grants = |side: &Side| view(&side.world, side.walker).unwrap().grants().len();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let before = grants(&client);
    assert_eq!(client.predict("Bless").predicted, Ok(()));
    assert_eq!(grants(&client), before);
    // Nor at a replay.
    assert_eq!(
        client.update(&update(1, 0, &[], &server)),
        applied(&[1], &[])
    );
    assert_eq!(grants(&client), before);
    server
        .serve(&prediction::request(&client.world, client.walker, 1).unwrap())
        .unwrap();
    assert_eq!(grants(&server), before + 1);
    // The State brings it.
    client.update(&update(2, 1, &[(1, true)], &server)).unwrap();
    assert_eq!(grants(&client), before + 1);
}

#[test]
fn a_predicted_effect_that_starts_after_a_wait_grants_no_ability() {
    let content = content();
    let grants = |side: &Side| view(&side.world, side.walker).unwrap().grants().len();
    let mut client = Side::client(&content, Limits::default());
    let before = grants(&client);
    assert_eq!(client.predict("Vow").predicted, Ok(()));
    // Past the wait, and no update came: Blessing is on, its grant isn't.
    client.steps(15, 16);
    assert_eq!(client.status().pending, [1]);
    assert!(
        view(&client.world, client.walker)
            .unwrap()
            .effects()
            .any(|e| e.effect == EffectId::of("Blessing"))
    );
    assert_eq!(grants(&client), before);
}

#[test]
fn a_predicted_effect_that_waited_in_a_queue_grants_no_ability() {
    let content = content();
    let grants = |side: &Side| view(&side.world, side.walker).unwrap().grants().len();
    let mut client = Side::client(&content, Limits::default());
    let before = grants(&client);
    assert_eq!(client.predict("Pledge").predicted, Ok(()));
    // The first Pact ends at 0.5 s, and the second one starts.
    client.ticks(40);
    let view = view(&client.world, client.walker).unwrap();
    assert!(view.effects().any(|e| e.effect == EffectId::of("Pact")));
    drop(view);
    assert_eq!(grants(&client), before);
}

#[test]
fn a_client_applies_no_expiration_effect() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    assert_eq!(client.predict("Fade").predicted, Ok(()));
    server
        .serve(&prediction::request(&client.world, client.walker, 1).unwrap())
        .unwrap();
    // Fading lasts 1 s, then Regen would add 5.
    client.update(&update(1, 1, &[(1, true)], &server)).unwrap();
    client.ticks(70);
    server.ticks(70);
    assert_eq!(client.tags("State.Fading"), 0);
    assert_eq!(client.energy(), 90.0);
    assert_eq!(server.energy(), 95.0);
}

#[test]
fn only_a_connected_controller_predicts() {
    let content = content();
    let mut side = Side::new(&content);
    let grant = side.grant("Bolt");
    let refused = prediction::predict(&mut side.world, side.walker, grant, None, Some(SEED));
    assert_eq!(refused, Err(Refused::NotConnected));
    assert_eq!(prediction::status(&side.world, side.walker), None);
    let message = update(1, 0, &[], &side);
    assert_eq!(side.update(&message), Ok(Reconciled::Ignored));
    let nobody = side.world.spawn();
    assert!(!prediction::connect(
        &mut side.world,
        nobody,
        EPOCH,
        Limits::default()
    ));
    assert_eq!(prediction::capture(&side.world, nobody), None);
}

#[test]
fn the_server_refuses_a_key_that_names_no_root() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let request = client.predict("Bolt").request;
    let spoils: [fn(&mut Request); 3] = [
        |r| r.key.sub = NONE,
        |r| r.key.parent_sub = 0,
        |r| r.key.base = 0,
    ];
    for spoil in spoils {
        let mut bad = request;
        spoil(&mut bad);
        assert_eq!(server.serve(&bad), Err(Unserved::InvalidKey));
    }
    server.serve(&request).unwrap();
    let again = server.serve(&request);
    assert_eq!(again, Err(Unserved::NotActivated(NotActivated::Active)));
    assert_eq!(server.energy(), 90.0);
}

#[test]
fn a_predicted_ability_ends_on_the_client_as_it_would_on_the_server() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let bolt = client.grant("Bolt");
    client.predict("Bolt");
    assert!(view(&client.world, client.walker).unwrap().is_active(bolt));
    // The wait ends at 0.5 s, the end of the 30th tick, so the 31st runs it.
    client.ticks(30);
    assert_eq!(client.state().at(), Time::from_seconds(0.5).unwrap());
    assert!(view(&client.world, client.walker).unwrap().is_active(bolt));
    client.ticks(1);
    assert!(!view(&client.world, client.walker).unwrap().is_active(bolt));
}

#[test]
fn a_replay_changes_no_other_entity() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let dummies = [&mut client, &mut server].map(|side| {
        let dummy = side.world.spawn();
        kepler_ugas::add_controller(&mut side.world, dummy, ControllerId::of("Walker"), 2).unwrap();
        dummy
    });
    assert_eq!(dummies[0], dummies[1]);
    let dummy = dummies[0];
    // The server's walker lobs at the dummy. The client learns of it from the State, while it waits.
    let lob = server.grant("Lob");
    kepler_ugas::activate(&mut server.world, server.walker, lob, Some(dummy)).unwrap();
    let state = update(1, 0, &[], &server);
    client.ticks(18);

    assert_eq!(client.update(&state), applied(&[], &[]));
    let dummy_energy = |side: &Side| {
        let view = view(&side.world, dummy).unwrap();
        view.current(AttributeId::of("Energy")).unwrap()
    };
    assert_eq!(
        dummy_energy(&client),
        100.0,
        "the dummy's own State brings the hit"
    );
    assert!(!view(&client.world, client.walker).unwrap().is_active(lob));
    server.ticks(18);
    assert!(dummy_energy(&server) < 100.0);
    assert_eq!(
        client.state(),
        server.state(),
        "the replay drew the seed all the same"
    );
}

#[test]
fn a_replay_that_overflows_leaves_the_state_and_no_speculation() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    client.predict("Heavy");
    server.apply("Surge");
    let state = update(1, 0, &[], &server);
    client.ticks(18);

    let result = client.update(&state);
    let Err(InvalidUpdate::Overflow(overflow)) = result else {
        panic!("{result:?}");
    };
    assert_eq!(overflow.attribute, AttributeId::of("Energy"));
    let status = client.status();
    assert!(!status.ready && status.journal.is_empty());
    assert_eq!(status.pending, [1]);
    // The cost and the cooldown of the replayed Heavy are gone with the speculation.
    assert_eq!(client.tags("Cooldown.Heavy"), 0);
    assert_eq!(client.energy(), 100.0);
}

#[test]
fn errors_say_what_the_model_of_ugas_says() {
    let said = [
        Refused::Backpressure.to_string(),
        Refused::BaseExhausted.to_string(),
        Refused::NotConnected.to_string(),
        InvalidUpdate::DecreasingWatermark.to_string(),
        InvalidUpdate::WatermarkExceedsAllocated.to_string(),
        InvalidUpdate::UnknownOrDuplicateGroup.to_string(),
        InvalidUpdate::PartialGroup.to_string(),
        InvalidUpdate::TerminalOutcomeChanged.to_string(),
        InvalidUpdate::WatermarkCrossedPending.to_string(),
        InvalidUpdate::UnknownRequest.to_string(),
        InvalidUpdate::CheckpointBeyondClientFrame.to_string(),
        InvalidUpdate::CheckpointAhead.to_string(),
        Unserved::InvalidKey.to_string(),
        Unserved::NotActivated(NotActivated::Active).to_string(),
    ];
    assert_eq!(
        said,
        [
            "request budget exhausted",
            "invalid or exhausted Base",
            "the entity doesn't predict",
            "decreasing resolution watermark",
            "resolution watermark exceeds allocated inputs",
            "unknown or duplicate outcome group",
            "partial group outcome",
            "terminal outcome changed",
            "watermark crossed pending input",
            "unknown request",
            "checkpoint frame beyond client frame",
            "the checkpoint is later than the client",
            "invalid prediction key",
            "the ability runs already",
        ]
    );
}

/// A skipped hit on another entity draws a seed only if its effect has calculations, as the real
/// one would: the owner's later draws stay those of the server.
#[test]
fn a_replay_draws_the_seeds_of_the_hits_it_skips() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let dummy = [&mut client, &mut server].map(|side| {
        let dummy = side.world.spawn();
        kepler_ugas::add_controller(&mut side.world, dummy, ControllerId::of("Walker"), 2).unwrap();
        dummy
    })[0];
    let volley = server.grant("Volley");
    kepler_ugas::activate(&mut server.world, server.walker, volley, Some(dummy)).unwrap();
    let state = update(1, 0, &[], &server);
    client.ticks(18);
    client.update(&state).unwrap();
    server.ticks(18);
    assert_eq!(gameplay(&client.state()), gameplay(&server.state()));
    client.ticks(12);
    server.ticks(12);
    assert!(
        !view(&server.world, server.walker)
            .unwrap()
            .is_active(volley)
    );
    assert_eq!(client.energy(), server.energy());
    assert_eq!(gameplay(&client.state()), gameplay(&server.state()));
}

/// The server ranks with its own count, so a rank in its State can be one the client gave another
/// entity. Then two events had one key in the queue of a tick, and one of them ran a tick late. So
/// must not one the client ranks after the update.
#[test]
fn an_installed_state_shares_no_rank_with_another_entity() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let dummy = [&mut client, &mut server].map(|side| {
        let dummy = side.world.spawn();
        kepler_ugas::add_controller(&mut side.world, dummy, ControllerId::of("Walker"), 2).unwrap();
        dummy
    })[0];
    let trickle = |side: &mut Side| {
        apply(
            &mut side.world,
            dummy,
            EffectSpec::new(EffectId::of("Trickle")),
        )
        .unwrap();
    };
    // Rank 3 on both sides: the dummy's Trickle on the client, the walker's on the server.
    trickle(&mut client);
    server.apply("Trickle");
    trickle(&mut server);
    let state = update(1, 0, &[], &server);
    client.ticks(18);
    server.ticks(18);
    client.update(&state).unwrap();
    // Made at 0.3 s, after the update: it executes at 0.4 s, as the walker's does.
    trickle(&mut client);
    trickle(&mut server);
    let energy = |side: &Side| {
        [side.walker, dummy].map(|entity| {
            let view = view(&side.world, entity).unwrap();
            view.current(AttributeId::of("Energy")).unwrap()
        })
    };
    for tick in 19..=31 {
        client.ticks(1);
        server.ticks(1);
        assert_eq!(energy(&client), energy(&server), "tick {tick}");
    }
    assert_eq!(energy(&client), [105.0, 107.0]);
}

/// Back to the baseline, with no speculation, and nothing predicted until an update comes.
fn assert_expired(client: &mut Side, pending: &[u32]) {
    assert_eq!(client.energy(), 100.0);
    assert_eq!(client.tags("Cooldown.Bolt"), 0);
    let status = client.status();
    assert!(!status.ready);
    assert!(status.journal.is_empty());
    assert_eq!(status.records, 0);
    assert_eq!(status.pending, pending);
    assert_eq!(client.predict("Heavy").predicted, Err(Declined::NotReady));
}

#[test]
fn the_window_closes_at_the_sixteenth_step_since_it_opened() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    client.predict("Bolt");
    client.steps(15, 1);
    let status = client.status();
    assert_eq!((status.journal, status.records), (vec![1], 16));
    assert_eq!(status.frame, 15);
    assert!(status.ready);
    assert_eq!(client.energy(), 90.0);

    assert!(client.step(1));
    assert_eq!(client.status().frame, 16);
    assert_expired(&mut client, &[1]);
    // Nothing is recorded until an update comes, and the window doesn't expire again.
    assert!(!client.step(1));
    assert_eq!(client.status().records, 0);
}

#[test]
fn the_window_closes_at_250_ms_of_local_time() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    client.predict("Bolt");
    client.steps(1, 249);
    assert!(client.status().ready);
    assert!(client.step(1));
    assert_expired(&mut client, &[1]);

    let mut client = Side::client(&content, Limits::default());
    client.predict("Bolt");
    assert!(!client.elapse(249));
    assert!(client.elapse(1));
    assert_expired(&mut client, &[1]);
}

#[test]
fn an_idle_step_opens_the_window_where_it_began() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    // The step from 0 to 100 ms is the oldest record, and the window counts from its start.
    client.steps(1, 100);
    let status = client.status();
    assert_eq!((status.records, status.journal), (1, vec![]));
    client.predict("Bolt");
    assert_eq!(client.status().records, 1);
    assert!(!client.elapse(149));
    assert!(client.elapse(1));
    assert_expired(&mut client, &[1]);

    let mut client = Side::client(&content, Limits::default());
    client.steps(1, 0);
    client.predict("Bolt");
    // Frame 1 began at boundary 0: frame 16 is the sixteenth step since.
    client.steps(14, 0);
    assert!(client.step(0));
}

#[test]
fn a_first_idle_step_that_reaches_a_limit_closes_the_window() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    assert!(!client.step(249));
    assert!(client.status().ready);

    let mut client = Side::client(&content, Limits::default());
    // The step would run 250 ms after it began.
    assert!(client.step(250));
    assert_expired(&mut client, &[]);

    let limits = Limits {
        max_frames: 1,
        ..Limits::default()
    };
    let mut client = Side::client(&content, limits);
    assert!(client.step(0));
    assert_expired(&mut client, &[]);
}

#[test]
fn the_clock_alone_checks_the_window_at_the_frame_the_client_is_at() {
    let content = content();
    let limits = Limits {
        max_frames: 2,
        ..Limits::default()
    };
    let mut client = Side::client(&content, limits);
    client.predict("Bolt");
    client.steps(1, 0);
    assert!(!client.elapse(10));
    assert!(client.status().ready);
    assert!(client.step(0));
}

#[test]
fn a_local_time_before_the_latest_counts_as_the_latest() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    assert!(!client.elapse(200));
    client.predict("Bolt");
    // 100 ms is 200 ms: the window began at 200 ms.
    client.local = 100;
    assert!(!client.step(0));
    assert!(!client.elapse(149));
    assert!(client.elapse(201));
}

#[test]
fn an_update_slides_the_window_to_the_oldest_record_left() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let bolt = client.predict("Bolt").request;
    server.serve(&bolt).unwrap();
    client.steps(10, 1);
    server.ticks(10);
    client.predict("Heavy");
    assert_eq!(client.status().records, 11);

    let mut message = update(1, 1, &[(1, true)], &server);
    message.checkpoint = 10;
    // The step of frame 10 is in the State: its record stays for Heavy alone.
    assert_eq!(client.update(&message), applied(&[2], &[]));
    let status = client.status();
    assert_eq!((status.journal, status.records), (vec![2], 1));
    assert_eq!(client.energy(), 70.0);

    // The window began at frame 10 and at 10 ms, with Heavy.
    client.steps(15, 1);
    assert!(client.status().ready);
    assert!(client.step(1));
    assert_eq!(client.energy(), 90.0, "the baseline is the State");
    assert_eq!(client.tags("Cooldown.Heavy"), 0);
    assert_eq!(client.status().pending, [2]);
}

#[test]
fn an_update_replays_the_steps_after_its_checkpoint_and_the_requests_it_lacks() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    client.predict("Bolt");
    client.steps(2, 1);
    client.predict("Heavy");
    client.steps(3, 1);
    server.ticks(3);

    let mut message = update(1, 0, &[], &server);
    message.checkpoint = 3;
    let result = client.update(&message);
    // Bolt, from before the checkpoint, is made again at its start.
    let replayed = Reconciled::Applied {
        replayed: vec![1, 2],
        dropped: vec![],
        steps: vec![4, 5],
    };
    assert_eq!(result, Ok(replayed));
    let status = client.status();
    assert_eq!((status.journal, status.records), (vec![1, 2], 4));
    assert_eq!(client.energy(), 70.0);

    // A request incorporated by its outcome leaves its record, and an empty one goes.
    let mut message = update(2, 0, &[(1, true)], &server);
    message.checkpoint = 5;
    let result = client.update(&message);
    let replayed = Reconciled::Applied {
        replayed: vec![2],
        dropped: vec![],
        steps: vec![],
    };
    assert_eq!(result, Ok(replayed));
    assert_eq!(client.status().records, 1);

    // A dropped request leaves its record too.
    let mut server = Side::new(&content);
    server.apply("Sap");
    let mut message = update(3, 0, &[], &server);
    message.checkpoint = 5;
    assert_eq!(client.update(&message), applied(&[], &[2]));
    let status = client.status();
    assert_eq!((status.journal, status.records), (vec![], 0));
}

#[test]
fn a_frame_predicts_at_most_max_actions_nodes() {
    let content = content();
    let limits = Limits {
        max_actions: 1,
        ..Limits::default()
    };
    let mut client = Side::client(&content, limits);
    assert_eq!(client.predict("Bolt").predicted, Ok(()));
    assert_eq!(
        client.predict("Heavy").predicted,
        Err(Declined::ActionBound)
    );
    // The clock alone starts no frame.
    client.elapse(1);
    assert_eq!(
        client.predict("Heavy").predicted,
        Err(Declined::ActionBound)
    );
    client.steps(1, 1);
    assert_eq!(client.predict("Heavy").predicted, Ok(()));
    let status = client.status();
    assert_eq!(status.pending, [1, 2, 3, 4]);
    assert_eq!(status.journal, [1, 4]);
    // A request that isn't predicted takes no action.
    client.steps(1, 1);
    let grant = client.grant("Gamble");
    let unseeded =
        prediction::predict(&mut client.world, client.walker, grant, None, None).unwrap();
    assert_eq!(unseeded.predicted, Err(Declined::NoSeed));
    assert_eq!(client.predict("Gamble").predicted, Ok(()));
    assert_eq!(client.status().journal, [1, 4, 6]);
}

#[test]
fn an_update_without_its_history_shows_its_state_until_the_next() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    client.predict("Bolt");
    client.predict("Heavy");
    client.steps(2, 1);
    server.ticks(2);
    server.apply("Regen");

    let mut message = update(1, 1, &[(1, false)], &server);
    message.checkpoint = 2;
    message.complete_history = false;
    assert_eq!(client.update(&message), Ok(Reconciled::Resynchronized));
    assert_eq!(client.state(), server.state());
    let status = client.status();
    assert!(!status.ready);
    assert_eq!((status.journal, status.records), (vec![], 0));
    assert_eq!((status.pending, status.revision), (vec![2], 1));
    assert_eq!(client.predict("Bolt").predicted, Err(Declined::NotReady));

    let next = update(2, 1, &[], &server);
    assert_eq!(client.update(&next), applied(&[], &[]));
    assert!(client.status().ready);
}

#[test]
fn an_update_without_its_history_runs_nothing_of_the_interval() {
    let content = content();
    let mut client = Side::client(&content, long());
    let mut server = Side::new(&content);
    client.predict("Heavy");
    // Applied at 0: it executes at 0.1 s, 0.2 s, and so on.
    server.apply("Trickle");
    let mut message = update(1, 0, &[], &server);
    message.complete_history = false;
    client.steps(18, 1);

    // 0.3 s later, the State is shown as it was, and it waits there for the next update: the client
    // simulates nothing ahead of it (UGAS §13.8.2).
    assert_eq!(client.update(&message), Ok(Reconciled::Resynchronized));
    assert_eq!(client.energy(), 100.0);
    assert_eq!(client.tags("Cooldown.Heavy"), 0);
    client.ticks(12);
    assert_eq!(client.energy(), 100.0);

    // So nothing that was due in the interval can overflow either.
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    server.apply("Surge");
    let mut message = update(1, 0, &[], &server);
    message.complete_history = false;
    client.ticks(18);
    assert_eq!(client.update(&message), Ok(Reconciled::Resynchronized));
    assert_eq!(client.energy(), 100.0);
    assert!(!client.status().ready);
}

/// The Trickle of the walker.
fn trickle(side: &Side) -> kepler_ugas::ActiveEffect {
    let view = view(&side.world, side.walker).unwrap();
    let mut effects = view.effects();
    effects
        .find(|e| e.effect == EffectId::of("Trickle"))
        .unwrap()
}

#[test]
fn an_owner_that_awaits_an_update_runs_nothing() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    client.apply("Trickle");
    client.predict("Heavy");
    client.steps(15, 1);
    assert_eq!(client.energy(), 82.0);
    assert_eq!(trickle(&client).executions, 2);

    // The baseline is shown as it was when the window opened, and its period waits with it.
    assert!(client.step(1));
    assert_eq!(client.energy(), 100.0);
    let held = trickle(&client);
    assert_eq!((held.executions, held.start), (0, Time::from_ticks(16)));
    client.ticks(30);
    assert_eq!(client.energy(), 100.0);
    let held = trickle(&client);
    assert_eq!((held.executions, held.start), (0, Time::from_ticks(46)));
    assert_eq!(held.age, Time::ZERO);

    // Not even what is due now: an execution that the server's State left at its own time.
    let mut client = Side::client(&content, long());
    let mut server = Side::new(&content);
    server.apply("Trickle");
    server.ticks(6);
    let mut message = update(1, 0, &[], &server);
    message.checkpoint = 6;
    message.complete_history = false;
    client.steps(18, 1);
    assert_eq!(client.update(&message), Ok(Reconciled::Resynchronized));
    kepler_ugas::settle(&mut client.world).unwrap();
    assert_eq!(client.energy(), 100.0);
    assert_eq!(trickle(&client).executions, 0);

    // The next update it accepts lets it run. This one shows the State now, at frame 18.
    let mut next = update(2, 0, &[], &server);
    next.checkpoint = 18;
    assert_eq!(client.update(&next), applied(&[], &[]));
    kepler_ugas::settle(&mut client.world).unwrap();
    assert_eq!(client.energy(), 101.0);
    assert_eq!(trickle(&client).executions, 1);
}

/// A client whose walker holds a Trickle and has just closed its window at frame 16, with a dummy
/// beside it that doesn't predict.
fn held_with_dummy(content: &Arc<Content>) -> (Side, Entity) {
    let mut client = Side::client(content, Limits::default());
    client.apply("Trickle");
    client.predict("Heavy");
    client.steps(15, 1);
    assert!(client.step(1));
    let dummy = client.world.spawn();
    kepler_ugas::add_controller(&mut client.world, dummy, ControllerId::of("Walker"), 2).unwrap();
    (client, dummy)
}

#[test]
fn a_held_owner_waits_only_as_long_as_the_clock_moved() {
    let content = content();
    let (mut client, dummy) = held_with_dummy(&content);
    // The Surge of the dummy overflows at its second execution, at frame 28.
    let surge = apply(
        &mut client.world,
        dummy,
        EffectSpec::new(EffectId::of("Surge")),
    )
    .unwrap();
    let to = Time::from_ticks(40);
    assert!(kepler_ugas::advance(&mut client.world, to).is_err());
    assert!(kepler_ugas::advance(&mut client.world, to).is_err());
    assert!(kepler_ugas::remove(&mut client.world, dummy, surge.handle).unwrap());
    kepler_ugas::advance(&mut client.world, to).unwrap();

    let held = trickle(&client);
    assert_eq!((held.executions, held.start), (0, to));
    assert_eq!(client.energy(), 100.0);
}

#[test]
fn another_entity_changes_no_held_owner() {
    let content = content();
    let (mut client, dummy) = held_with_dummy(&content);
    // The dummy waits 0.2 s, then drains the walker.
    let lob = view(&client.world, dummy)
        .unwrap()
        .grants()
        .iter()
        .find(|g| g.ability == AbilityId::of("Lob"))
        .unwrap()
        .handle;
    kepler_ugas::activate(&mut client.world, dummy, lob, Some(client.walker)).unwrap();
    client.ticks(18);

    assert!(!view(&client.world, dummy).unwrap().is_active(lob));
    assert_eq!(client.energy(), 100.0);
    assert_eq!(trickle(&client).executions, 0);
}

/// A window that 18 steps don't close.
fn long() -> Limits {
    Limits {
        max_frames: 64,
        ..Limits::default()
    }
}

#[test]
fn the_state_is_installed_at_the_time_of_its_checkpoint_frame() {
    let content = content();
    let mut server = Side::new(&content);
    // Applied at 0: it executes at 0.1 s, 0.2 s, and so on.
    server.apply("Trickle");
    // The client steps once a tick, to 0.3 s. Its frame 6 ends at 0.1 s.
    let energy = |checkpoint: u64| {
        let mut client = Side::client(&content, long());
        client.steps(18, 1);
        let mut message = update(1, 0, &[], &server);
        message.checkpoint = checkpoint;
        let result = client.update(&message);
        let steps = (checkpoint + 1..=18).collect::<Vec<_>>();
        let replayed = Reconciled::Applied {
            replayed: vec![],
            dropped: vec![],
            steps: if checkpoint == 18 { vec![] } else { steps },
        };
        assert_eq!(result, Ok(replayed), "checkpoint {checkpoint}");
        client.energy()
    };
    // Each step after the checkpoint runs again, and only those.
    assert_eq!(energy(0), 102.0);
    assert_eq!(energy(6), 101.0);
    assert_eq!(energy(18), 100.0);

    // A State later than its checkpoint frame is ahead of the client.
    let mut client = Side::client(&content, long());
    client.predict("Bolt");
    client.steps(18, 1);
    server.ticks(12);
    let mut message = update(1, 0, &[], &server);
    message.checkpoint = 6;
    assert_eq!(client.update(&message), Err(InvalidUpdate::CheckpointAhead));
    assert_eq!(client.energy(), 100.0);
}

#[test]
fn only_a_predicting_entity_has_a_window() {
    let content = content();
    let mut side = Side::new(&content);
    assert!(!prediction::step(&mut side.world, side.walker, 1000));
    assert!(!prediction::elapse(&mut side.world, side.walker, 1000));
}

/// A Heavy, then a Gamble that depends on it, then a Gamble that depends on that one.
const CHAIN: [(&str, u16); 3] = [("Heavy", NONE), ("Gamble", 0), ("Gamble", 1)];

fn requests(submissions: &[Submission]) -> Vec<Request> {
    submissions.iter().map(|s| s.request).collect()
}

fn group_outcome(base: u32, accepted: &[bool]) -> GroupOutcome {
    GroupOutcome {
        base,
        accepted: accepted.to_vec(),
    }
}

#[test]
fn a_group_shares_its_base_and_seed_and_each_node_draws_from_its_sub() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let group = client.predict_group(&CHAIN).unwrap();
    let keys: Vec<_> = group.iter().map(|s| s.request.key).collect();
    let shape: Vec<_> = keys.iter().map(|k| (k.base, k.sub, k.parent_sub)).collect();
    assert_eq!(shape, [(1, 0, NONE), (1, 1, 0), (1, 2, 1)]);
    assert!(
        keys.iter()
            .all(|k| k.seed == Some(SEED) && k.epoch == EPOCH)
    );
    assert!(group.iter().all(|s| s.predicted == Ok(())));
    assert_eq!(client.status().journal, [1]);
    assert_eq!(
        prediction::group(&client.world, client.walker, 1),
        Some(requests(&group))
    );

    // The server draws each node from the stream of its own Sub: so must the client.
    let served = server.serve_group(&requests(&group)).unwrap();
    assert_eq!(served, [Ok(()); 3]);
    assert_eq!(client.state(), server.state());
    // Had both Gambles drawn from one stream, they would have drained the same.
    let mut one = Side::client(&content, Limits::default());
    one.predict_group(&CHAIN[..2]).unwrap();
    let first = 80.0 - 10.0 - one.energy();
    let second = one.energy() - 10.0 - client.energy();
    assert_ne!(first, second, "Subs 1 and 2 drew the same");

    client.ticks(2);
    server.ticks(2);
    let mut message = update(1, 1, &[], &server);
    message.outcomes = vec![group_outcome(1, &[true; 3])];
    assert_eq!(client.update(&message), applied(&[], &[]));
    assert_eq!(gameplay(&client.state()), gameplay(&server.state()));
    assert!(client.status().pending.is_empty());
}

#[test]
fn a_node_that_fails_takes_its_descendants_and_leaves_its_siblings() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    client.predict("Bolt");
    // The second Bolt can't start while the first runs.
    let nodes = [("Heavy", NONE), ("Bolt", 0), ("Gamble", 1), ("Gamble", 0)];
    let group = client.predict_group(&nodes).unwrap();
    let predicted: Vec<_> = group.iter().map(|s| s.predicted).collect();
    let active = Declined::Ineligible(NotActivated::Active);
    let parent = Declined::ParentIneligible;
    assert_eq!(predicted, [Ok(()), Err(active), Err(parent), Ok(())]);
    assert_eq!(client.tags("Cooldown.Heavy"), 1);
    assert!(client.energy() < 60.0, "Bolt, Heavy and one Gamble paid");
    assert!(client.energy() >= 50.0, "the second Gamble paid nothing");
    assert_eq!(client.status().journal, [1, 2]);
    // The request keeps every node.
    let sent = prediction::group(&client.world, client.walker, 2).unwrap();
    assert_eq!(sent, requests(&group));
    assert_eq!(
        prediction::request(&client.world, client.walker, 2),
        Some(sent[0])
    );

    // A group none of whose nodes applies leaves no speculation.
    let mut fresh = Side::client(&content, Limits::default());
    fresh.predict("Bolt");
    let group = fresh
        .predict_group(&[("Bolt", NONE), ("Heavy", 0)])
        .unwrap();
    assert_eq!(group[1].predicted, Err(parent));
    assert_eq!(fresh.status().journal, [1]);
    assert_eq!(fresh.energy(), 90.0);
}

#[test]
fn a_malformed_group_is_refused_and_uses_no_base() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let cases: [(&[(&str, u16)], Refused); 4] = [
        (&[], Refused::InvalidSubAllocation),
        (&[("Heavy", 0)], Refused::InvalidParent),
        (&[("Heavy", NONE), ("Gamble", NONE)], Refused::InvalidParent),
        (&[("Heavy", NONE), ("Gamble", 1)], Refused::InvalidParent),
    ];
    for (nodes, why) in cases {
        assert_eq!(client.predict_group(nodes), Err(why), "{nodes:?}");
    }
    let node = client.nodes(&[("Gamble", 0)])[0];
    let mut huge = vec![node; usize::from(NONE) + 1];
    huge[0].parent_sub = NONE;
    let refused = prediction::predict_group(&mut client.world, client.walker, &huge, Some(SEED));
    assert_eq!(refused, Err(Refused::InvalidSubAllocation));
    // Subs 0 to 65534: the most a group may have. The frame can't predict it all.
    huge.pop();
    let whole = prediction::predict_group(&mut client.world, client.walker, &huge, Some(SEED));
    let whole = whole.unwrap();
    assert!(
        whole
            .iter()
            .all(|s| s.predicted == Err(Declined::ActionBound))
    );
    assert_eq!(whole.last().unwrap().request.key.sub, NONE - 1);
    assert_eq!(
        Refused::InvalidSubAllocation.to_string(),
        "invalid Sub allocation"
    );
    assert_eq!(Refused::InvalidParent.to_string(), "invalid parent");
    assert_eq!(client.energy(), 100.0);
    assert_eq!(client.status().pending, [1]);
    assert_eq!(client.predict("Bolt").request.key.base, 2);
}

#[test]
fn a_group_that_doesnt_fit_the_frame_goes_to_the_authority_whole() {
    let content = content();
    let limits = Limits {
        max_actions: 3,
        ..Limits::default()
    };
    let mut client = Side::client(&content, limits);
    let pair = [("Gamble", NONE), ("Gamble", 0)];
    assert!(
        client
            .predict_group(&pair)
            .unwrap()
            .iter()
            .all(|s| s.predicted.is_ok())
    );
    let energy = client.energy();
    let whole = client.predict_group(&pair).unwrap();
    assert!(
        whole
            .iter()
            .all(|s| s.predicted == Err(Declined::ActionBound))
    );
    assert_eq!(client.energy(), energy);
    // One node still fits.
    assert_eq!(client.predict("Heavy").predicted, Ok(()));
    assert_eq!(client.status().journal, [1, 3]);
    // A node that isn't predicted takes no room.
    client.step(1);
    let group = client
        .predict_group(&[("Bolt", NONE), ("Bolt", 0)])
        .unwrap();
    assert_eq!(
        group[1].predicted,
        Err(Declined::Ineligible(NotActivated::Active))
    );
    assert_eq!(client.predict_group(&pair).unwrap()[1].predicted, Ok(()));
}

#[test]
fn a_group_goes_to_the_authority_whole_if_one_node_cant_be_predicted() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let group = client
        .predict_group(&[("Heavy", NONE), ("Lob", 0)])
        .unwrap();
    assert!(
        group
            .iter()
            .all(|s| s.predicted == Err(Declined::Unsupported))
    );
    assert_eq!(client.energy(), 100.0);
    let nodes = client.nodes(&CHAIN);
    let unseeded = prediction::predict_group(&mut client.world, client.walker, &nodes, None);
    let unseeded = unseeded.unwrap();
    assert!(
        unseeded
            .iter()
            .all(|s| s.predicted == Err(Declined::NoSeed))
    );
    assert_eq!(client.status().pending, [1, 2]);
}

#[test]
fn a_replay_drops_a_node_with_its_descendants_for_good() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let nodes = [("Heavy", NONE), ("Bolt", 0), ("Gamble", 1), ("Gamble", 0)];
    client.predict_group(&nodes).unwrap();
    // A Bolt on cooldown on the server: the replay can't start the client's.
    server.apply("BoltCooldown");
    let result = client.update(&update(1, 0, &[], &server));
    assert_eq!(
        result,
        Ok(Reconciled::Applied {
            replayed: vec![1],
            dropped: vec![(1, 1), (1, 2)],
            steps: vec![],
        })
    );
    assert_eq!(client.tags("Cooldown.Heavy"), 1);
    let kept = client.energy();
    assert!((60.0..70.0).contains(&kept), "Heavy and one Gamble: {kept}");
    assert_eq!(client.status().journal, [1]);

    // Without the cooldown, the dropped branch stays dropped.
    let fresh = Side::new(&content);
    let result = client.update(&update(2, 0, &[], &fresh));
    assert_eq!(result, applied(&[1], &[]));
    assert_eq!(client.tags("Cooldown.Bolt"), 0);
    assert_eq!(client.energy(), kept);
}

#[test]
fn a_group_outcome_has_one_entry_per_node_and_no_accepted_child_of_a_rejected_parent() {
    let content = content();
    let server = Side::new(&content);
    let cases: [(&[bool], Option<InvalidUpdate>); 5] = [
        (&[true, true], Some(InvalidUpdate::PartialGroup)),
        (&[true, true, true, true], Some(InvalidUpdate::PartialGroup)),
        (
            &[true, false, true],
            Some(InvalidUpdate::AcceptedDescendantOfRejectedParent),
        ),
        (
            &[false, true, false],
            Some(InvalidUpdate::AcceptedDescendantOfRejectedParent),
        ),
        (&[true, true, false], None),
    ];
    for (accepted, error) in cases {
        let mut client = Side::client(&content, Limits::default());
        client.predict_group(&CHAIN).unwrap();
        let mut message = update(1, 1, &[], &server);
        message.outcomes = vec![group_outcome(1, accepted)];
        let result = client.update(&message);
        match error {
            Some(error) => {
                assert_eq!(result, Err(error), "{accepted:?}");
                assert!(!client.status().ready);
                assert_eq!(client.status().pending, [1]);
            }
            None => assert_eq!(result, applied(&[], &[]), "{accepted:?}"),
        }
    }
    assert_eq!(
        InvalidUpdate::AcceptedDescendantOfRejectedParent.to_string(),
        "accepted descendant of rejected parent"
    );
}

#[test]
fn the_authority_rejects_the_descendants_of_a_rejected_node() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let nodes = [("Heavy", NONE), ("Bolt", 0), ("Gamble", 1), ("Gamble", 0)];
    let group = requests(&client.predict_group(&nodes).unwrap());
    let bolt = server.grant("Bolt");
    kepler_ugas::activate(&mut server.world, server.walker, bolt, None).unwrap();
    let served = server.serve_group(&group).unwrap();
    let active = Unserved::NotActivated(NotActivated::Active);
    assert_eq!(
        served,
        [Ok(()), Err(active), Err(Unserved::ParentRejected), Ok(())]
    );
    assert_eq!(
        Unserved::ParentRejected.to_string(),
        "the parent was rejected"
    );
    assert_eq!(server.tags("Cooldown.Heavy"), 1);
}

#[test]
fn the_authority_serves_only_a_whole_group_in_sub_order() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let group = requests(&client.predict_group(&CHAIN).unwrap());
    let other = client.predict("Heavy").request;
    let swapped = vec![group[0], group[2], group[1]];
    let mixed = vec![group[0], other];
    let mut orphan = group.clone();
    orphan[2].key.parent_sub = 2;
    let mut rootless = group.clone();
    rootless[0].key.parent_sub = 0;
    let mut zero = group.clone();
    for node in &mut zero {
        node.key.base = 0;
    }
    // Bases restart in each epoch: the same Base of another epoch is another request.
    let mut epochs = group.clone();
    epochs[1].key.epoch += 1;
    // Its last node would have Sub 65535, which is `NONE`.
    let oversized: Vec<Request> = (0..=usize::from(NONE))
        .map(|sub| {
            let mut node = group[usize::from(sub != 0)];
            node.key.sub = u16::try_from(sub).unwrap_or(NONE);
            node.key.parent_sub = if sub == 0 { NONE } else { 0 };
            node
        })
        .collect();
    let largest = oversized[..usize::from(NONE)].to_vec();
    let cases = [
        vec![],
        swapped,
        mixed,
        orphan,
        rootless,
        zero,
        epochs,
        oversized,
    ];
    for (n, nodes) in cases.iter().enumerate() {
        assert_eq!(
            server.serve_group(nodes),
            Err(Unserved::InvalidKey),
            "case {n}"
        );
    }
    assert_eq!(server.energy(), 100.0);
    // `serve` takes a root alone.
    assert_eq!(server.serve(&group[1]), Err(Unserved::InvalidKey));
    assert_eq!(server.serve_group(&largest).map(|r| r.len()), Ok(65535));
}

fn cancel(client: &mut Side, base: u32) -> bool {
    prediction::cancel(&mut client.world, client.walker, base)
}

#[test]
fn a_cancel_ends_the_activation_and_keeps_its_cost_and_cooldown() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    client.predict("Channel");
    assert_eq!(client.tags("State.Channel"), 1);
    assert!(!cancel(&mut client, 0));
    assert!(!cancel(&mut client, 2), "no request has Base 2");
    assert_eq!(client.tags("State.Channel"), 1);

    assert!(cancel(&mut client, 1));
    assert_eq!(client.tags("State.Channel"), 0);
    assert_eq!((client.energy(), client.tags("Cooldown.Bolt")), (90.0, 1));
    let status = client.status();
    // The authority still decides.
    assert_eq!((status.pending, status.journal), (vec![1], vec![1]));

    // A second cancel records nothing more.
    let mut once = Side::client(&content, Limits::default());
    once.predict("Channel");
    assert!(cancel(&mut once, 1));
    assert!(cancel(&mut client, 1));
    let hashes = |side: &Side| side.world.part_hashes().unwrap()["ugas.prediction"];
    assert_eq!(hashes(&client), hashes(&once));
}

#[test]
fn a_cancel_is_unknown_once_the_watermark_passes_its_base() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let server = Side::new(&content);
    client.predict("Channel");
    client
        .update(&update(1, 1, &[(1, false)], &server))
        .unwrap();
    assert!(!cancel(&mut client, 1));
}

#[test]
fn a_replay_ends_a_cancelled_node_again() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    client.predict("Channel");
    assert!(cancel(&mut client, 1));
    client.predict("Focus");
    server.apply("Regen");

    // Nothing resolved: both are replayed on the server's state.
    let result = client.update(&update(1, 0, &[], &server));
    assert_eq!(result, applied(&[1, 2], &[]));
    assert_eq!((client.energy(), client.tags("Cooldown.Bolt")), (85.0, 1));
    assert_eq!(client.tags("State.Channel"), 0);
    assert_eq!(client.tags("State.Focus"), 1, "only Base 1 was cancelled");
    // And again: the record outlives each rollback.
    client.update(&update(2, 0, &[], &server)).unwrap();
    assert_eq!(client.tags("State.Channel"), 0);
}

#[test]
fn a_cancel_ends_only_the_activation_of_its_own_node() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    client.predict("Focus");
    assert!(cancel(&mut client, 1));
    // Base 2 reuses the grant before Base 1 resolves.
    client.predict("Focus");
    assert!(cancel(&mut client, 1));
    assert_eq!(client.tags("State.Focus"), 1, "Base 2 runs the grant");
    server.apply("Regen");
    assert_eq!(
        client.update(&update(1, 0, &[], &server)),
        applied(&[1, 2], &[])
    );
    assert_eq!(client.tags("State.Focus"), 1);

    // A first cancel after the grant was reused.
    let mut client = Side::client(&content, Limits::default());
    client.predict("Focus");
    let grant = client.grant("Focus");
    assert!(kepler_ugas::cancel(&mut client.world, client.walker, grant));
    client.predict("Focus");
    assert!(cancel(&mut client, 1));
    assert_eq!(client.tags("State.Focus"), 1);
    assert!(cancel(&mut client, 2));
    assert_eq!(client.tags("State.Focus"), 0);
}

#[test]
fn a_state_shows_a_later_activation_of_a_cancelled_nodes_grant() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let first = client.predict("Focus").request;
    assert!(cancel(&mut client, 1));
    server.serve(&first).unwrap();
    client.update(&update(1, 1, &[(1, true)], &server)).unwrap();
    assert_eq!(client.tags("State.Focus"), 0, "the State runs Base 1");

    // Between two updates, the authority ends Base 1 and starts Base 2 of the same grant.
    let grant = server.grant("Focus");
    assert!(kepler_ugas::cancel(&mut server.world, server.walker, grant));
    let second = client.predict("Focus").request;
    server.serve(&second).unwrap();
    client.update(&update(2, 2, &[(2, true)], &server)).unwrap();
    assert_eq!(client.tags("State.Focus"), 1);
    client.update(&update(3, 2, &[], &server)).unwrap();
    assert_eq!(client.tags("State.Focus"), 1);
}

#[test]
fn a_later_node_that_the_state_lacks_leaves_the_grant_to_the_cancelled_one() {
    let content = content();
    // Base 2 is pending, and the update doesn't include it.
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let first = client.predict("Focus").request;
    assert!(cancel(&mut client, 1));
    client.predict("Focus");
    server.serve(&first).unwrap();
    let result = client.update(&update(1, 1, &[(1, true)], &server));
    assert_eq!(result, applied(&[2], &[]), "Base 1 ended, so Base 2 runs");

    // The authority rejected Base 2: its State runs Base 1.
    let mut client = Side::client(&content, Limits::default());
    let first = client.predict("Focus").request;
    assert!(cancel(&mut client, 1));
    let second = client.predict("Focus").request;
    server = Side::new(&content);
    server.serve(&first).unwrap();
    assert!(server.serve(&second).is_err());
    client
        .update(&update(1, 2, &[(1, true), (2, false)], &server))
        .unwrap();
    assert_eq!(client.tags("State.Focus"), 0);
}

#[test]
fn a_state_that_holds_a_cancelled_node_has_it_ended_until_it_no_longer_does() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let request = client.predict("Channel").request;
    assert!(cancel(&mut client, 1));
    server.serve(&request).unwrap();
    assert_eq!(server.tags("State.Channel"), 1);

    client.update(&update(1, 1, &[(1, true)], &server)).unwrap();
    assert_eq!(client.tags("State.Channel"), 0);
    assert_eq!((client.energy(), client.tags("Cooldown.Bolt")), (90.0, 1));
    // The watermark passed it, but the State still holds it.
    client.update(&update(2, 1, &[], &server)).unwrap();
    assert_eq!(client.tags("State.Channel"), 0);
    // A State without it retires the record.
    let grant = server.grant("Channel");
    assert!(kepler_ugas::cancel(&mut server.world, server.walker, grant));
    client.update(&update(3, 1, &[], &server)).unwrap();
    // So the authority's next activation shows.
    server.ticks(120);
    client.ticks(120);
    kepler_ugas::activate(&mut server.world, server.walker, grant, None).unwrap();
    client.update(&update(4, 1, &[], &server)).unwrap();
    assert_eq!(client.tags("State.Channel"), 1);
}

#[test]
fn a_resynchronization_ends_a_cancelled_node_that_its_state_holds() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let request = client.predict("Channel").request;
    assert!(cancel(&mut client, 1));
    server.serve(&request).unwrap();
    let mut update = update(1, 0, &[], &server);
    update.included = vec![1];
    update.complete_history = false;
    assert_eq!(client.update(&update), Ok(Reconciled::Resynchronized));
    assert_eq!(server.tags("State.Channel"), 1);
    assert_eq!(client.tags("State.Channel"), 0);
}

/// A State holds the cancelled node, and is the baseline of a later prediction.
fn holding_baseline(content: &Arc<Content>, limits: Limits) -> Side {
    let mut client = Side::client(content, limits);
    let mut server = Side::new(content);
    let request = client.predict("Channel").request;
    assert!(cancel(&mut client, 1));
    server.serve(&request).unwrap();
    client.update(&update(1, 1, &[(1, true)], &server)).unwrap();
    client.predict("Heavy");
    assert_eq!((client.energy(), client.tags("State.Channel")), (70.0, 0));
    client
}

#[test]
fn an_expired_window_ends_a_cancelled_node_that_the_baseline_holds() {
    let content = content();
    let limits = Limits {
        max_frames: 1,
        ..Limits::default()
    };
    let mut client = holding_baseline(&content, limits);
    assert!(client.step(1));
    assert_eq!(client.energy(), 90.0, "back to the baseline");
    assert_eq!(client.tags("State.Channel"), 0);
}

#[test]
fn a_reconnect_starts_the_epoch_over() {
    let content = content();
    let mut client = holding_baseline(&content, Limits::default());
    client.steps(2, 16);
    let reconnect =
        |client: &mut Side, epoch| prediction::reconnect(&mut client.world, client.walker, epoch);
    assert_eq!(
        reconnect(&mut client, EPOCH),
        Err(Reconnect::EpochUnchanged)
    );
    assert_eq!(
        reconnect(&mut client, EPOCH - 1),
        Err(Reconnect::EpochRetired)
    );
    assert_eq!(client.status().journal, [2]);

    assert_eq!(reconnect(&mut client, EPOCH + 1), Ok(()));
    let status = client.status();
    assert_eq!((status.epoch, status.ready), (EPOCH + 1, false));
    assert_eq!((status.revision, status.watermark), (0, 0));
    assert!(status.pending.is_empty() && status.journal.is_empty());
    assert_eq!((status.records, status.frame), (0, 2));
    // The speculation is gone, and the baseline keeps the cancel.
    assert_eq!((client.energy(), client.tags("State.Channel")), (90.0, 0));
    assert_eq!(reconnect(&mut client, EPOCH), Err(Reconnect::EpochRetired));

    // Bases restart at 1, and nothing is predicted before an update of the new epoch.
    let unready = client.predict("Heavy");
    assert_eq!(unready.request.key.base, 1);
    assert_eq!(unready.request.key.epoch, EPOCH + 1);
    assert_eq!(unready.predicted, Err(Declined::NotReady));
    let server = Side::new(&content);
    let old = update(5, 0, &[], &server);
    assert_eq!(client.update(&old), Ok(Reconciled::Ignored));
    let fresh = Update {
        epoch: EPOCH + 1,
        revision: 1,
        ..old
    };
    assert_eq!(client.update(&fresh), applied(&[], &[]));
    assert!(client.status().ready);
    // The cancel records went with the old epoch: a State that holds Channel shows it.
    let mut server = server;
    let grant = server.grant("Channel");
    kepler_ugas::activate(&mut server.world, server.walker, grant, None).unwrap();
    let mut holds = update(2, 0, &[], &server);
    holds.epoch = EPOCH + 1;
    client.update(&holds).unwrap();
    assert_eq!(client.tags("State.Channel"), 1);
}

#[test]
fn only_a_predicting_entity_reconnects() {
    let content = content();
    let mut side = Side::new(&content);
    let outcome = prediction::reconnect(&mut side.world, side.walker, 2);
    assert_eq!(outcome, Err(Reconnect::NotConnected));
    assert!(!cancel(&mut side, 1));
    assert_eq!(Reconnect::EpochRetired.to_string(), "epoch already retired");
    assert_eq!(Reconnect::EpochUnchanged.to_string(), "epoch must change");
    assert_eq!(
        Reconnect::NotConnected.to_string(),
        "the entity doesn't predict"
    );
}

/// The looping cues of the events since the last call: `+` for `Add`, `-` for `Remove`.
fn cues(side: &mut Side) -> Vec<String> {
    let events = side.world.resource_mut::<kepler_ugas::Events>().take();
    let cues = events.iter().filter_map(|e| match e.kind {
        EventKind::Cue { kind, tag } if tag == TagId::of("Cue.Glow") => match kind {
            CueKind::Add => Some(format!("+{:?}", e.effect == EffectId::of("Glow"))),
            CueKind::Remove => Some(format!("-{:?}", e.effect == EffectId::of("Glow"))),
            CueKind::Execute => Some("execute".into()),
        },
        _ => None,
    });
    cues.collect()
}

#[test]
fn a_reject_removes_the_cue_that_the_prediction_added() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let server = Side::new(&content);
    client.predict("Shine");
    assert_eq!(cues(&mut client), ["+true"]);

    assert_eq!(
        client.update(&update(1, 1, &[(1, false)], &server)),
        applied(&[], &[])
    );
    assert_eq!(cues(&mut client), ["-true"]);
}

#[test]
fn a_rollback_sends_only_the_net_change_of_a_cue() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let request = client.predict("Shine").request;
    cues(&mut client);
    server.serve(&request).unwrap();

    // The replay of a pending Shine, then the confirm: the cue never stopped.
    assert_eq!(
        client.update(&update(1, 0, &[], &Side::new(&content))),
        applied(&[1], &[])
    );
    assert_eq!(
        client.update(&update(2, 1, &[(1, true)], &server)),
        applied(&[], &[])
    );
    assert_eq!(cues(&mut client), [""; 0]);

    // A State that shows the cue twice, which the client didn't predict: one `Add`.
    server.apply("Glow");
    let mut client = Side::client(&content, Limits::default());
    assert_eq!(
        client.update(&update(1, 0, &[], &server)),
        applied(&[], &[])
    );
    assert_eq!(cues(&mut client), ["+true"]);
}

#[test]
fn the_end_of_the_window_removes_the_cue_of_the_speculation() {
    let content = content();
    let limits = Limits {
        max_frames: 2,
        ..Limits::default()
    };
    let mut client = Side::client(&content, limits);
    client.predict("Shine");
    assert_eq!(cues(&mut client), ["+true"]);
    client.step(1);
    assert!(client.step(1), "the window expired");
    assert_eq!(cues(&mut client), ["-true"]);
}

#[test]
fn a_prediction_that_runs_what_it_cant_predict_is_unwound() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    client.apply("Sign");
    client.world.resource_mut::<kepler_ugas::Events>().take();
    kepler_ugas::trace(&mut client.world);
    let group = client.predict_group(&[("Bolt", NONE), ("Divine", 0), ("Heavy", 1)]);
    let predicted: Vec<_> = group.unwrap().iter().map(|s| s.predicted).collect();
    assert_eq!(
        predicted,
        [
            Ok(()),
            Err(Declined::Unpredictable),
            Err(Declined::ParentIneligible)
        ]
    );
    // Bolt paid, and nothing of Divine stays: no cost, no draw, no event.
    assert_eq!(client.energy(), 90.0);
    assert!(
        !view(&client.world, client.walker)
            .unwrap()
            .is_active(client.grant("Divine"))
    );
    let events = client.world.resource::<kepler_ugas::Events>();
    let divine = AbilityId::of("Divine");
    assert!(events.abilities().iter().all(|e| e.ability != divine));
    assert!(
        events
            .as_slice()
            .iter()
            .all(|e| e.effect != EffectId::of("Augury"))
    );
    drop(events);
    // Neither is a note: Bolt's cast is the only one.
    let notes = kepler_ugas::take_notes(&mut client.world);
    let casts = notes
        .iter()
        .filter(|n| matches!(n.what, Noted::Cast { .. }));
    assert_eq!(casts.count(), 1);
    assert_eq!(client.status().journal, [1]);
    assert_eq!(client.status().pending, [1]);
}

#[test]
fn a_replay_that_runs_what_it_cant_predict_unwinds_it_for_good() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    assert_eq!(client.predict("Divine").predicted, Ok(()));
    client.predict("Bolt");
    assert_eq!(client.energy(), 80.0);

    // The server's State has the sign: on it, Divine runs what the client can't predict.
    server.apply("Sign");
    let result = client.update(&update(1, 0, &[], &server));
    assert_eq!(result, applied(&[2], &[1]));
    assert_eq!(client.energy(), 90.0);
    assert_eq!(client.status().journal, [2]);
    assert_eq!(client.status().pending, [1, 2]);

    // It is never replayed again.
    assert_eq!(
        client.update(&update(2, 0, &[], &server)),
        applied(&[2], &[])
    );
    assert_eq!(client.energy(), 90.0);
}

#[test]
fn a_prediction_that_would_run_what_it_cant_predict_after_a_wait_is_unwound() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let ponder = client.predict("Ponder");
    assert_eq!(ponder.predicted, Err(Declined::Unpredictable));
    assert_eq!(client.energy(), 100.0);
    assert!(client.status().journal.is_empty());
    // Nothing runs it later either.
    client.ticks(30);
    assert_eq!(client.energy(), 100.0);
    server.serve(&ponder.request).unwrap();
    server.ticks(30);
    assert_eq!(server.energy(), -920.0);
    // A calculation that the client can predict may run after the wait.
    assert_eq!(client.predict("Muse").predicted, Ok(()));
}

#[test]
fn a_prediction_that_starts_a_periodic_effect_it_cant_predict_is_unwound() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let curse = client.predict("Curse");
    assert_eq!(curse.predicted, Err(Declined::Unpredictable));
    client.ticks(30);
    assert_eq!(client.energy(), 100.0);
    assert!(
        view(&client.world, client.walker)
            .unwrap()
            .effects()
            .next()
            .is_none()
    );
}

#[test]
fn a_prediction_whose_periodic_effect_is_rejected_stays() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    // Without a sign Portent doesn't apply, so none of its executions ever runs.
    assert_eq!(client.predict("Foretell").predicted, Ok(()));
    assert_eq!(client.energy(), 90.0);
    assert_eq!(client.status().journal, [1]);
    client.ticks(30);
    assert_eq!(client.energy(), 90.0);
}

#[test]
fn a_prediction_still_stays_when_only_the_authority_would_run_what_it_cant_predict() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    // After a wait: the client refuses Edict, and Drain it can predict.
    assert_eq!(client.predict("Decree").predicted, Ok(()));
    assert_eq!(client.energy(), 90.0);
    // A periodic effect: the client refuses Plague, so none of its executions run here.
    assert_eq!(client.predict("Blight").predicted, Ok(()));
    assert_eq!(client.energy(), 80.0);
    assert_eq!(client.status().journal, [1, 2]);
}

#[test]
fn a_prediction_that_shows_a_periodic_effect_on_another_entity_stays() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let foe = client.foe();
    // Doom on the foe is only an overlay: the client never runs its executions.
    assert_eq!(client.predict_at("Jinx", foe).predicted, Ok(()));
    assert_eq!(client.energy(), 90.0);
    assert_eq!(client.overlays(), [overlay(1, foe, "Doom")]);
    client.ticks(30);
    assert_eq!(client.energy_of(foe), 100.0);
}

#[test]
fn a_replay_unwinds_a_prediction_that_would_run_what_it_cant_predict_later() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let server = Side::new(&content);
    client.predict("Ponder");
    client.predict("Bolt");
    // Only Bolt is replayed: Ponder was never in the journal.
    assert_eq!(
        client.update(&update(1, 0, &[], &server)),
        applied(&[2], &[])
    );
    client.ticks(30);
    assert_eq!(client.energy(), 90.0);
}

#[test]
fn a_predicting_client_skips_what_it_cant_predict_in_the_cost_check() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    // The check passes on the client, and the cost then runs the calculation: it is unwound.
    let pay = client.predict("Pay");
    assert_eq!(pay.predicted, Err(Declined::Unpredictable));
    assert_eq!(client.energy(), 100.0);
    // The authority runs every calculation in its check.
    let cant_pay = Unserved::NotActivated(NotActivated::CantPay);
    assert_eq!(server.serve(&pay.request), Err(cant_pay));
}

#[test]
fn a_state_that_ends_a_cancelled_node_again_sends_no_cue() {
    let content = content();
    let mut client = Side::client(&content, Limits::default());
    let mut server = Side::new(&content);
    let request = client.predict("Snuff").request;
    server.serve(&request).unwrap();
    assert!(prediction::cancel(&mut client.world, client.walker, 1));
    assert_eq!(cues(&mut client), ["+true", "-true"]);

    // The State runs Snuff with its Glow: the install ends it again, and the owner shows no cue
    // before or after.
    let resync = Update {
        included: vec![1],
        complete_history: false,
        ..update(1, 0, &[], &server)
    };
    assert_eq!(client.update(&resync), Ok(Reconciled::Resynchronized));
    assert_eq!(client.tags("State.Snuff"), 0);
    assert_eq!(cues(&mut client), [""; 0]);
}
