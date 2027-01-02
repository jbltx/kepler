//! The keys of a project (decision 0012): its `InputMapping` documents bind keys to its input
//! actions, which player 0 sends with the first role, or the player and role that a server gives,
//! and the project's camera rig moves by the same actions. Nothing here knows a game.

use crate::{project::Played, rig::Rig, show::Controls};
use kepler_input::{DeviceInput, Documents, Look, Router, Store};
use kepler_math::{Quat, Vec3};
use kepler_project::Project;
use kepler_render::View;
use kepler_runtime::{Actions, Input};
use std::time::Duration;

/// The platform whose mappings a computer with a keyboard and a mouse uses.
const PLATFORM: &str = "PC";

/// Where a project without a camera rig is seen from, behind and above what it follows.
const BEHIND: Vec3 = Vec3::new(0.0, 8.0, -14.0);

/// Each time this many seconds pass, about two thirds of the way to what the camera follows are
/// done.
const LAG: f32 = 0.1;

/// Keys to the actions of a player, and the camera of the project. Player 0 with the first role,
/// until a server gives the person another [`seat`](Controls::seat).
pub struct Drive {
    controls: kepler_input::Controls,
    router: Router,
    /// The project's roles, for a seat that a server gives.
    roles: Vec<kepler_project::Role>,
    /// The project's cameras: a role may name the one it looks through.
    cameras: Vec<kepler_project::Camera>,
    /// Whether the person only watches, so that the keys send nothing and the first camera shows.
    watching: bool,
    /// The player whose actions the keys send.
    player: u32,
    /// The actions that the player's role may send, each once, in the order of its sets.
    actions: Vec<String>,
    /// The camera of the player's role, else the project's first, if it has one.
    rig: Option<Rig>,
    /// Where the camera looks, on its way to what it follows.
    target: Vec3,
    /// How what it follows is turned: the camera's offset and facing turn with it, as the
    /// project's `Camera` says.
    turned: Quat,
}

impl Drive {
    pub fn new(project: &Project) -> Self {
        let documents = Documents::read(&project.game.documents);
        let controls = kepler_input::Controls::new(documents, Some(PLATFORM));
        let mut drive = Self {
            controls,
            router: Router::new(),
            roles: project.roles.clone(),
            cameras: project.cameras.clone(),
            watching: false,
            player: 0,
            actions: vec![],
            rig: None,
            target: Vec3::ZERO,
            turned: Quat::IDENTITY,
        };
        let first = project.roles.first().map_or("", |role| &role.name);
        drive.take(0, Some(first));
        drive
    }

    /// The keys send the actions of `role` for `player` from now on, or none without a role. In a
    /// project without roles, whoever has a seat sends all actions, whatever `role` says. The
    /// router starts again with the role's sets, so no key stays held. The role's camera shows, or
    /// the first without one.
    fn take(&mut self, player: u32, role: Option<&str>) {
        self.player = player;
        self.router = Router::new();
        let may_send_all = role.is_some() && self.roles.is_empty();
        let role = role.and_then(|name| self.roles.iter().find(|r| r.name == name));
        let role = role.cloned();
        self.look_through(role.as_ref().and_then(|role| role.camera.as_deref()));
        let mut actions: Vec<String> = vec![];
        if let Some(role) = &role {
            for set in &role.sets {
                self.router.enable(set);
                let of_set = self.controls.action_set(set).map(|s| s.actions.clone());
                actions.extend(of_set.unwrap_or_default());
            }
            actions.extend(role.actions.iter().cloned());
        } else if may_send_all {
            for set in self.controls.action_sets() {
                self.router.enable(&set.name);
                actions.extend(set.actions.iter().cloned());
            }
        }
        let mut once = vec![];
        actions.retain(|a| {
            let new = !once.contains(a);
            once.push(a.clone());
            new
        });
        self.actions = actions;
    }

    /// Shows the camera named `camera`, or the first without one. One that shows already keeps
    /// where its controls turned it.
    fn look_through(&mut self, camera: Option<&str>) {
        let named = camera.and_then(|name| self.cameras.iter().find(|c| c.name == name));
        let wanted = named.or(self.cameras.first());
        if self.rig.as_ref().map(Rig::name) != wanted.map(|c| c.name.as_str()) {
            self.rig = wanted.cloned().map(Rig::new);
        }
    }

    /// With the keys that the player changed in the menu of keys, kept in `store`.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the keys screen of the window (#325) changes them"
        )
    )]
    pub fn kept_in(project: &Project, store: Store) -> Self {
        let mut drive = Self::new(project);
        drive.controls.load(&store.read().unwrap_or_default());
        drive
    }

    /// The value of an action now: the first number of what its keys give.
    fn value(&self, action: &str) -> f32 {
        self.router.value(action)[0]
    }

    /// What the player holds now. The runtime takes every action of the role at each tick.
    fn actions(&self) -> Actions {
        Actions {
            player: self.player,
            values: self
                .actions
                .iter()
                .map(|a| (a.clone(), f64::from(self.value(a))))
                .collect(),
        }
    }

    /// The inputs of a change of the keys: the actions, if one has another value now.
    fn changed(&mut self) -> Vec<Input> {
        if self.router.update(&self.controls).is_empty() {
            vec![]
        } else {
            vec![self.actions().into()]
        }
    }
}

impl Controls<Played> for Drive {
    fn view(&self) -> View {
        if let Some(rig) = &self.rig {
            return rig.view(self.target, self.turned);
        }
        let eye = self.target + BEHIND;
        View {
            eye,
            target: self.target,
            angle: 0.8,
            to_sun: Vec3::new(-0.5, 1.0, 0.35),
            shadows: 10.0 + BEHIND.length() * 0.5,
            sight: 60.0 + BEHIND.length() * 2.0,
        }
    }

    fn follow(&mut self, focus: Vec3, elapsed: Duration) {
        // The same way at any frame rate.
        let left = (-elapsed.as_secs_f32() / LAG).exp();
        self.target = focus.lerp(self.target, left);
    }

    fn turn(&mut self, turned: Quat) {
        self.turned = turned;
    }

    fn frame(&mut self, points: &[Vec3], elapsed: Duration) {
        if let Some(rig) = &mut self.rig {
            rig.frame(points, elapsed);
        }
    }

    fn shape(&mut self, aspect: f32) {
        if let Some(rig) = &mut self.rig {
            rig.shape(aspect);
        }
    }

    fn drive(&mut self, elapsed: Duration) {
        let router = &self.router;
        if let Some(rig) = &mut self.rig {
            rig.drive(|action| router.value(action)[0], elapsed);
        }
    }

    fn reset(&mut self) {
        if let Some(rig) = &mut self.rig {
            rig.reset();
        }
    }

    /// A project zooms with the actions that its rig binds.
    fn zoom(&mut self, _steps: f32) {}

    fn mouse(&mut self, _x: f32, _y: f32) {}

    fn key(&mut self, key: &str, down: bool) -> Vec<Input> {
        let Some(input) = DeviceInput::named(key) else {
            return vec![];
        };
        self.router.input(&input, if down { 1.0 } else { 0.0 });
        self.changed()
    }

    fn uses(&self, key: &str) -> bool {
        let enabled = self.router.enabled();
        self.controls
            .mapper()
            .mappings()
            .iter()
            .filter(|m| m.platform.is_none() || m.platform.as_deref() == Some(PLATFORM))
            .filter(|m| enabled.contains(&m.action_set))
            .flat_map(|m| &m.bindings)
            .any(|b| b.inputs.iter().any(|i| i.input == key))
    }

    fn release(&mut self) -> Vec<Input> {
        self.router.release_all();
        self.changed()
    }

    fn held(&self) -> Vec<Input> {
        let actions = self.actions();
        if actions.values.values().all(|v| *v == 0.0) {
            vec![]
        } else {
            vec![actions.into()]
        }
    }

    /// Each action of the role that a key does, with its keys as its documents bind them.
    fn help(&self) -> String {
        let look = Look::for_platform(Some(PLATFORM));
        let mut lines: Vec<String> = vec![];
        for set in self.router.enabled() {
            for row in self.controls.rows(set) {
                let inputs = row.slots.iter().filter_map(|slot| slot.input.as_ref());
                let keys: Vec<String> = inputs.map(|input| look.prompt(input).label).collect();
                if !keys.is_empty() {
                    let line = format!("{}: {}", row.action.display_name, keys.join(" / "));
                    if !lines.contains(&line) {
                        lines.push(line);
                    }
                }
            }
        }
        lines.join(" · ")
    }

    fn seat(&mut self, player: u32, role: &str) {
        self.watching = false;
        self.take(player, Some(role));
    }

    fn watch(&mut self) {
        if !self.watching {
            self.watching = true;
            self.take(self.player, None);
        }
    }
}

/// The runtime's neutral test project, whose K pushes, with its native code and its keys: for the
/// tests of code that plays any project.
#[cfg(test)]
pub fn neutral() -> (crate::project::ProjectShow, Drive) {
    let project = tests::project(false);
    (tests::show(project.clone()), Drive::new(&project))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::join::Server;
    use crate::player::{Owner, Player};
    use crate::project::{ProjectShow, Scripts};
    use crate::show::Show;
    use kepler_content::Format;
    use kepler_project::{Axis, Camera, Control};
    use kepler_replay::Game;
    use kepler_script::Script;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::rc::Rc;

    /// K pushes in the runtime's neutral test project, whose block adds what player 0 pushes to an
    /// offset at each tick, besides one.
    const KEYS: &str = "kind: InputMapping
actionSet: Moving
platform: PC
bindings:
  - action: Push
    inputs:
      - device: Keyboard
        input: Key.K
";

    pub(crate) fn project(camera: bool) -> Project {
        let folder =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/sim/runtime/tests/project");
        let mut project =
            kepler_project::load(&folder).unwrap_or_else(|problems| panic!("{problems:#?}"));
        let report = kepler_content::check("keys.yaml", KEYS, Format::Yaml);
        assert!(report.is_valid(), "{:?}", report.problems);
        project.game.documents.extend(report.documents);
        if camera {
            project.cameras.push(Camera {
                name: "watch".into(),
                follow: Some("thing-1".into()),
                frame: None,
                position: [0.0, 6.0, -10.0],
                rotation: [0.0, -25.0, 0.0],
                turns: kepler_project::Turns::All,
                zoom: 1.0,
                controls: vec![Control {
                    axis: Axis::Yaw,
                    action: "Push".into(),
                    rate: 90.0,
                    min: None,
                    max: None,
                    smoothing: 0.0,
                }],
            });
        }
        project
    }

    pub(crate) fn show(project: Project) -> ProjectShow {
        let scripts: Scripts = Box::new(|| {
            let script =
                Script::native(kepler_runtime_test_drift::SCRIPT).map_err(|e| e.to_string())?;
            Ok(BTreeMap::from([("drift".to_owned(), (script, 1))]))
        });
        ProjectShow::new(project, scripts, 3).unwrap()
    }

    /// The actions of an input that the keys gave.
    pub(crate) fn sent(input: &Input) -> &Actions {
        match input {
            Input::Actions(actions) => actions,
            Input::Seat(seat) => panic!("only a host gives {seat:?}"),
        }
    }

    fn offset(played: &Played) -> f64 {
        played.runtime().values("drift.offset").unwrap()[0]
    }

    /// A key of an `InputMapping` sends its action for player 0, and the action stays on while the
    /// key is down, though the runtime forgets the actions after each tick.
    #[test]
    fn a_held_key_sends_its_action_at_each_tick() {
        let project = project(false);
        let mut drive = Drive::new(&project);
        let mut show = show(project);
        let mut played = show.start();
        assert!(drive.uses("Key.K"));
        assert!(!drive.uses("Key.Z"), "nothing binds Z");
        let pressed = drive.key("Key.K", true);
        assert_eq!(pressed.len(), 1);
        assert_eq!(sent(&pressed[0]).player, 0);
        assert_eq!(
            sent(&pressed[0]).values,
            BTreeMap::from([("Push".into(), 1.0)])
        );
        assert!(drive.key("Key.Z", true).is_empty(), "Z changes no action");
        assert_eq!(drive.held(), pressed);
        for input in &pressed {
            played.input(input).unwrap();
        }
        for _ in 0..5 {
            played.tick().unwrap();
        }
        // One by itself and one pushed, at each of the 5 ticks.
        assert_eq!(offset(&played), 10.0);
        let released = drive.key("Key.K", false);
        assert_eq!(sent(&released[0]).values["Push"], 0.0);
        assert!(drive.held().is_empty());
        for input in &released {
            played.input(input).unwrap();
        }
        played.tick().unwrap();
        assert_eq!(offset(&played), 11.0);
        drive.key("Key.K", true);
        let all = drive.release();
        assert_eq!(sent(&all[0]).values["Push"], 0.0);
    }

    /// A seat that a server gives sends the actions of its role for its player: the pilot's set
    /// binds K, and the helper, with one action and no set, binds no key.
    #[test]
    fn a_seat_sends_the_actions_of_its_role_for_its_player() {
        let project = project(false);
        let mut drive = Drive::new(&project);
        drive.seat(1, "pilot");
        let pressed = drive.key("Key.K", true);
        assert_eq!(pressed.len(), 1);
        assert_eq!(sent(&pressed[0]).player, 1);
        assert_eq!(
            sent(&pressed[0]).values,
            BTreeMap::from([("Push".into(), 1.0)])
        );
        assert_eq!(drive.help(), "Push: K");
        drive.seat(2, "helper");
        assert_eq!(drive.help(), "", "no key does anything for the helper");
        assert!(drive.held().is_empty(), "the new seat holds no key");
        assert!(!drive.uses("Key.K"), "the helper has no set that binds K");
        assert!(drive.key("Key.K", true).is_empty());
        assert_eq!(drive.actions().player, 2);
        assert_eq!(
            drive.actions().values,
            BTreeMap::from([("Pull".into(), 0.0)])
        );
        drive.seat(3, "nobody");
        assert!(
            drive.actions().values.is_empty(),
            "a role the project lacks sends nothing"
        );
    }

    /// A live host, played by the test.
    struct Host(Rc<RefCell<Vec<crate::live::Heard>>>);

    impl crate::live::Link<Input> for Host {
        fn send(&mut self, _: Vec<Input>) {}

        fn heard(&mut self) -> Vec<crate::live::Heard> {
            self.0.take()
        }

        fn ended(&mut self, _: u64, _: u64, _: &str) {}
    }

    /// A person who plays alone has the first role's seat, so a key runs the ability of the entity
    /// that the role controls, also after the game starts again.
    #[test]
    fn a_person_alone_has_the_first_seat() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kepler/tests/projects/seated");
        let project = kepler_project::load(&folder).unwrap();
        let scripts: Scripts = Box::new(|| Ok(BTreeMap::new()));
        let mut player = Player::new(ProjectShow::new(project, scripts, 3).unwrap());
        for run in ["first", "second"] {
            player.input(vec![Input::Actions(Actions {
                player: 0,
                values: BTreeMap::from([("Hum".to_owned(), 1.0)]),
            })]);
            for _ in 0..3 {
                player.step().unwrap();
            }
            let hums = player.values().number("own/Hums").unwrap();
            assert!(hums > 0.0, "the {run} run: {hums}");
            player.restart();
            assert_eq!(player.values().number("own/Hums"), Some(0.0));
        }
    }

    /// The steps of a live host give seats as well as actions. The player applies both, so a role's
    /// action runs the ability of the entity that the role controls here too.
    #[test]
    fn a_player_of_a_live_run_applies_the_seats_of_its_steps() {
        use crate::live::Heard;
        use kepler_replay::live::{Start, Step};
        use kepler_runtime::Seat;
        const FRAME: Duration = Duration::from_micros(16_667);
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kepler/tests/projects/seated");
        let project = kepler_project::load(&folder).unwrap();
        let show = || {
            let scripts: Scripts = Box::new(|| Ok(BTreeMap::new()));
            ProjectShow::new(project.clone(), scripts, 3).unwrap()
        };
        let hum = |value: f64| {
            Input::Actions(Actions {
                player: 0,
                values: BTreeMap::from([("Hum".to_owned(), value)]),
            })
        };
        let seat = |role: Option<&str>| {
            let role = role.map(str::to_owned);
            Input::Seat(Seat { seat: 0, role })
        };
        let (mut host, mut unseated) = (show().start(), show().start());
        let start = Start {
            start: 0,
            hash: host.world().hash().unwrap(),
        };
        let pipe = Rc::new(RefCell::new(vec![
            Heard::Text(serde_json::to_string(&start).unwrap()),
            Heard::Bytes(host.world().save().unwrap()),
        ]));
        let mut player = Player::live(show(), Box::new(Host(pipe.clone())));
        for (tick, inputs) in [
            vec![seat(Some("pilot")), hum(1.0)],
            vec![hum(1.0)],
            vec![hum(0.0)],
            vec![seat(None)],
        ]
        .into_iter()
        .enumerate()
        {
            for input in &inputs {
                host.input(input).unwrap();
            }
            unseated.input(&hum(1.0)).unwrap();
            host.tick().unwrap();
            unseated.tick().unwrap();
            let hash = host.world().hash().unwrap();
            assert_ne!(hash, unseated.world().hash().unwrap(), "the seat counts");
            let tick = u64::try_from(tick).unwrap();
            let step = serde_json::to_string(&Step { tick, inputs, hash }).unwrap();
            pipe.borrow_mut().push(Heard::Text(step));
            player.advance(FRAME * 2).unwrap();
            assert_eq!((player.ticks(), player.hash().unwrap()), (tick + 1, hash));
        }
        // The page shows what is for its own seat, and nobody's while it has none.
        assert_eq!(player.show().viewer(), None);
        pipe.borrow_mut().push(Heard::Text("seat 1 pilot".into()));
        // One frame to hear it, and one to show it.
        player.advance(FRAME).unwrap();
        player.advance(FRAME).unwrap();
        assert_eq!(player.show().viewer(), Some(1));
    }

    /// A server of a project, played by the test: it gives the person the seat that the test
    /// sets, and keeps what it gets by tick.
    #[derive(Clone)]
    struct Seating {
        sent: Rc<RefCell<BTreeMap<u64, Vec<Input>>>>,
        ahead: Rc<RefCell<u64>>,
        state: Rc<RefCell<Option<Vec<u8>>>>,
        seat: Rc<RefCell<Option<(u32, String)>>>,
    }

    impl Server<Input> for Seating {
        fn send(&mut self, inputs: Vec<Input>, tick: Option<u64>) -> Option<u64> {
            let tick = tick.unwrap_or(0).max(*self.ahead.borrow());
            self.sent
                .borrow_mut()
                .entry(tick)
                .or_default()
                .extend(inputs);
            Some(tick)
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            self.state.borrow_mut().take()
        }

        fn over(&self) -> Option<String> {
            None
        }

        fn ahead(&mut self) -> Option<u64> {
            Some(*self.ahead.borrow())
        }

        fn seat(&self) -> Option<(u32, String)> {
            self.seat.borrow().clone()
        }
    }

    /// The server of a project holds each player's last actions until the next, so a key held on
    /// a joined project goes to the server once when it goes down and once when it goes up, however
    /// unevenly frames come, such as one of three ticks after one of one.
    #[test]
    fn a_key_goes_to_the_server_once_for_each_change() {
        const TICK: Duration = Duration::from_micros(16_667);
        let project = project(false);
        let mut drive = Drive::new(&project);
        let mut show = show(project);
        let state = show.start().world().save().unwrap();
        let server = Seating {
            sent: Rc::default(),
            ahead: Rc::new(RefCell::new(3)),
            state: Rc::new(RefCell::new(Some(state))),
            seat: Rc::new(RefCell::new(Some((1, "pilot".into())))),
        };
        let mut player = Player::owned(show, Some(Owner::Server(Box::new(server.clone()))));
        player.advance(TICK).unwrap();
        assert_eq!(
            player.show().viewer(),
            Some(1),
            "the screens show player 1's own"
        );
        drive.seat(1, "pilot");
        player.input(drive.key("Key.K", true));
        for ticks in [1, 0, 1, 3, 1, 6, 2, 1] {
            player.hold(drive.held());
            *server.ahead.borrow_mut() += u64::from(ticks);
            player.advance(TICK * ticks).unwrap();
        }
        player.input(drive.key("Key.K", false));
        player.hold(drive.held());
        *server.ahead.borrow_mut() += 5;
        player.advance(TICK * 5).unwrap();
        let sent = server.sent.borrow();
        let sent: Vec<&Actions> = sent.values().flatten().map(self::sent).collect();
        let pushes: Vec<f64> = sent.iter().map(|actions| actions.values["Push"]).collect();
        assert_eq!(pushes, [1.0, 0.0], "{sent:?}");
        assert!(sent.iter().all(|actions| actions.player == 1), "{sent:?}");
    }

    /// A release that reaches the server too late for its tick goes in when it comes. Until then the
    /// server's key is down and the player's is up. After it, the player predicts what the server has
    /// again.
    #[test]
    fn the_prediction_follows_a_release_that_came_late() {
        use crate::join::{Remote, tests::Sim};
        use kepler_netsim::{Impairments, Network, Side};
        use kepler_server::{Config, Host};
        const TICK: u64 = 16_667;
        let project = project(false);
        let mut drive = Drive::new(&project);
        let mut theirs = show(project.clone());
        let config = Config {
            holds: true,
            ..Config::DEFAULT
        };
        let game = theirs.start();
        let header = game.runtime().header();
        let mut host = Host::new(game, header, config).unwrap();
        let network = Rc::new(RefCell::new(Network::symmetric(7, Impairments::NONE)));
        let mut link = Sim(network.clone(), Side::A);
        let id = host.connect();
        let now = Rc::new(std::cell::Cell::new(0));
        let clock = now.clone();
        let remote = Remote::join(Sim(network.clone(), Side::B)).unwrap();
        let remote = remote.with_clock(move || clock.get());
        let mut player = Player::owned(show(project), Some(Owner::Server(Box::new(remote))));
        let (press, release) = (30, 60);
        let stall = release..release + config.late + 15;
        for tick in 0..150 {
            now.set(now.get() + TICK);
            network.borrow_mut().advance_to(now.get());
            if !stall.contains(&tick) {
                host.receive(id, &mut link, now.get()).unwrap();
            }
            host.tick(now.get()).unwrap();
            if host.players().next().is_some() {
                host.send(id, &mut link).unwrap();
            }
            if tick == press || tick == release {
                player.input(drive.key("Key.K", tick == press));
            }
            player.advance(Duration::from_micros(TICK)).unwrap();
            if tick == stall.end - 1 {
                let pushed = offset(host.game()) - host.next() as f64;
                assert!(pushed > (stall.end - press - 10) as f64, "{pushed}: held");
            }
        }
        let pushed = |played: &Played| offset(played) - played.world().tick() as f64;
        assert!(
            pushed(host.game()) < (stall.end - press + 5) as f64,
            "let go"
        );
        assert!(player.ticks() >= host.next(), "it predicts");
        assert_eq!(pushed(player.game()), pushed(host.game()));
    }

    /// A key held while the server's answer comes was captured for player 0. The seat comes in the
    /// frame's draw, after the window took the held keys, so they don't go to the server then: they
    /// are another player's.
    #[test]
    fn keys_held_before_the_seat_do_not_go_to_the_server() {
        const TICK: Duration = Duration::from_micros(16_667);
        let project = project(false);
        let mut drive = Drive::new(&project);
        let mut show = show(project);
        let state = show.start().world().save().unwrap();
        let server = Seating {
            sent: Rc::default(),
            ahead: Rc::new(RefCell::new(3)),
            state: Rc::new(RefCell::new(Some(state))),
            seat: Rc::default(),
        };
        let mut player = Player::owned(show, Some(Owner::Server(Box::new(server.clone()))));
        let mut seated = None;
        // Before the welcome the server drops the press itself, so only the held keys remain.
        drive.key("Key.K", true);
        assert_eq!(sent(&drive.held()[0]).player, 0);
        // The window takes the held keys, then the seat comes while it draws.
        player.hold(drive.held());
        *server.seat.borrow_mut() = Some((1, "pilot".into()));
        player.advance(TICK).unwrap();
        crate::window::seat(&player, &mut drive, &mut seated);
        for _ in 0..3 {
            player.hold(drive.held());
            *server.ahead.borrow_mut() += 1;
            player.advance(TICK).unwrap();
        }
        let sent = server.sent.borrow();
        assert!(
            sent.values()
                .flatten()
                .all(|input| self::sent(input).player == 1),
            "{sent:?}"
        );
    }

    #[test]
    fn who_has_no_seat_sees_no_keys() {
        use crate::window::{keys_of, seat};
        let alone = Player::new(show(project(false)));
        let mut drive = Drive::new(&project(false));
        assert_ne!(keys_of(&alone, &drive), "");

        let show = show(project(false));
        let server = Seating {
            sent: Rc::default(),
            ahead: Rc::new(RefCell::new(3)),
            state: Rc::default(),
            seat: Rc::default(),
        };
        let player = Player::owned(show, Some(Owner::Server(Box::new(server.clone()))));
        let mut seated = None;
        assert_eq!(keys_of(&player, &drive), "");
        *server.seat.borrow_mut() = Some((1, "pilot".into()));
        seat(&player, &mut drive, &mut seated);
        assert_ne!(keys_of(&player, &drive), "");
        // And once the seat is gone.
        *server.seat.borrow_mut() = None;
        seat(&player, &mut drive, &mut seated);
        assert_eq!(keys_of(&player, &drive), "");
    }

    /// A server whose run is at a state, for one who drives or one who only watches.
    struct Ended {
        state: Option<Vec<u8>>,
        watches: bool,
        over: Option<String>,
    }

    impl crate::join::Server<Input> for Ended {
        fn send(&mut self, _: Vec<Input>, _: Option<u64>) -> Option<u64> {
            None
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            self.state.take()
        }

        fn over(&self) -> Option<String> {
            self.over.clone()
        }

        fn watches(&self) -> bool {
            self.watches
        }
    }

    /// The project's own screens can't know who may start a server's run again, so the player says
    /// it, over what the camera follows and in the title.
    #[test]
    fn the_end_of_a_servers_run_says_what_comes_next() {
        use crate::player::{NEW_ROUND, WAITING};
        let joined = |ticks: u64, watches: bool, over: Option<&str>| {
            let mut show = crate::project::tests::show(true);
            let mut game = show.start();
            for _ in 0..ticks {
                game.tick().unwrap();
            }
            let state = game.world().save().unwrap();
            let server = Ended {
                state: Some(state),
                watches,
                over: over.map(str::to_owned),
            };
            let mut player = Player::joined(show, Box::new(server));
            if over.is_none() {
                assert_eq!(player.status(), "waiting for the server");
            }
            player.advance(Duration::from_micros(16_667)).unwrap();
            player
        };
        let said = |player: &Player<_>| player.picture().tags.len();

        let going_on = joined(5, false, None);
        assert_eq!(going_on.round_end(), None);
        assert_eq!(going_on.status(), "drift-field");

        let drives = joined(20, false, None);
        assert_eq!(drives.round_end(), Some(format!("reached · {NEW_ROUND}")));
        assert!(drives.status().ends_with(NEW_ROUND), "{}", drives.status());
        let watches = joined(20, true, None);
        assert_eq!(watches.round_end(), Some(format!("reached · {WAITING}")));
        assert_eq!(said(&watches), said(&going_on) + 1);

        // Nothing starts again once the server is gone.
        let gone = joined(20, false, Some("the server went away"));
        assert_eq!(gone.round_end(), None);
    }

    /// A server of a project that gave a seat, or none yet.
    struct Seated(Option<(u32, String)>);

    impl crate::join::Server<Input> for Seated {
        fn send(&mut self, _: Vec<Input>, _: Option<u64>) -> Option<u64> {
            None
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            None
        }

        fn over(&self) -> Option<String> {
            None
        }

        fn seat(&self) -> Option<(u32, String)> {
            self.0.clone()
        }
    }

    /// The window hands the keys the seat that the server gave, and none before it came.
    #[test]
    fn the_keys_take_the_seat_of_the_server() {
        let project = project(false);
        let mut drive = Drive::new(&project);
        let mut seated = None;
        let waiting = Player::joined(show(project.clone()), Box::new(Seated(None)));
        crate::window::seat(&waiting, &mut drive, &mut seated);
        assert_eq!((drive.actions().player, seated.clone()), (0, None));
        let player = Player::joined(show(project), Box::new(Seated(Some((1, "pilot".into())))));
        crate::window::seat(&player, &mut drive, &mut seated);
        assert_eq!(seated, Some((1, "pilot".into())));
        assert_eq!(sent(&drive.key("Key.K", true)[0]).player, 1);
        // The same seat again changes nothing: K stays down.
        crate::window::seat(&player, &mut drive, &mut seated);
        assert_eq!(sent(&drive.held()[0]).player, 1);
        let mut server = Seated(None);
        assert_eq!(server.send(vec![], None), None);
        assert!(server.newest().is_none() && server.over().is_none());
    }

    /// The project's camera turns by the action that its control names, with the key bound to it,
    /// and follows what it follows.
    #[test]
    fn the_camera_rig_turns_with_the_bound_key() {
        let mut drive = Drive::new(&project(true));
        let focus = Vec3::new(2.0, 0.0, 3.0);
        drive.follow(focus, Duration::from_secs(10));
        let before = drive.view();
        assert!((before.eye - (focus + Vec3::new(0.0, 6.0, -10.0))).length() < 0.01);
        drive.key("Key.K", true);
        drive.follow(focus, Duration::from_secs(1));
        drive.drive(Duration::from_secs(1));
        let rig = drive.rig.as_ref().unwrap();
        assert!((rig.value(Axis::Yaw) - 90.0).abs() < 0.01);
        let turned = drive.view();
        assert!((turned.eye - before.eye).length() > 1.0, "{turned:?}");
        // Still as far from what it follows.
        let far = |v: &View| (v.eye - focus).length();
        assert!((far(&turned) - far(&before)).abs() < 0.01);
        drive.reset();
        assert_eq!(drive.rig.as_ref().unwrap().value(Axis::Yaw), 0.0);
    }

    /// A key held through a restart doesn't turn the camera by the endless time that puts it in
    /// place at once: only the frames turn it.
    #[test]
    fn putting_the_camera_in_place_does_not_drive_it() {
        let mut drive = Drive::new(&project(true));
        drive.key("Key.K", true);
        drive.follow(Vec3::ZERO, Duration::MAX);
        let rig = drive.rig.as_ref().unwrap();
        assert_eq!(rig.value(Axis::Yaw), 0.0);
        drive.drive(Duration::from_millis(500));
        let rig = drive.rig.as_ref().unwrap();
        assert!((rig.value(Axis::Yaw) - 45.0).abs() < 0.01);
    }

    /// A camera that turns fits what it frames from where it looks now, not a frame late: seen from
    /// the end of a row it is near, and from the side it must be far back.
    #[test]
    fn a_camera_that_turns_fits_what_it_frames_in_the_same_frame() {
        let mut project = project(true);
        let camera = &mut project.cameras[0];
        camera.follow = None;
        camera.position = [0.0, 0.0, -1.0];
        camera.frame = Some(kepler_project::Frame {
            names: vec![],
            distance: [1.0, 500.0],
            margin: 1.0,
        });
        let mut drive = Drive::new(&project);
        let picture = crate::player::Picture {
            framed: vec![Vec3::new(0.0, 0.0, -20.0), Vec3::new(0.0, 0.0, 20.0)],
            ..Default::default()
        };
        let far = |v: &View| (v.eye - v.target).length();
        drive.key("Key.K", true);
        // A quarter turn in one frame.
        picture.film(&mut drive, Duration::from_secs(1));
        let filmed = drive.view();
        picture.aim(&mut drive, Duration::MAX);
        let settled = drive.view();
        assert!(
            (far(&filmed) - far(&settled)).abs() < 1e-3,
            "{filmed:?} {settled:?}"
        );
    }

    /// A camera with nothing to follow still moves by its controls.
    #[test]
    fn the_rig_moves_without_a_focus() {
        let mut project = project(true);
        project.cameras[0].follow = None;
        let mut drive = Drive::new(&project);
        let before = drive.view();
        drive.key("Key.K", true);
        drive.drive(Duration::from_secs(1));
        let rig = drive.rig.as_ref().unwrap();
        assert!((rig.value(Axis::Yaw) - 90.0).abs() < 0.01);
        let turned = drive.view();
        assert!((turned.target - before.target).length() > 1.0, "{turned:?}");
    }

    /// Without a camera rig, the camera looks at what it follows from behind and above.
    #[test]
    fn without_a_rig_the_camera_looks_at_the_focus() {
        let mut drive = Drive::new(&project(false));
        let focus = Vec3::new(1.0, 0.0, 1.0);
        drive.follow(focus, Duration::from_secs(10));
        let view = drive.view();
        assert!((view.target - focus).length() < 0.01);
        assert!(view.eye.y > focus.y);
    }

    /// The camera turns with what it follows: turned by a quarter about the up axis, the offset
    /// and where the camera looks turn by as much.
    #[test]
    fn the_camera_turns_with_what_it_follows() {
        let mut drive = Drive::new(&project(true));
        let focus = Vec3::new(2.0, 0.0, 3.0);
        drive.follow(focus, Duration::from_secs(10));
        let quarter = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
        drive.turn(quarter);
        let view = drive.view();
        let offset = quarter.rotate(Vec3::new(0.0, 6.0, -10.0));
        assert!((view.eye - (focus + offset)).length() < 0.01, "{view:?}");
        // It looks along the turned +Z, tilted down by its pitch, toward what it follows.
        let looks = view.target - view.eye;
        let along = quarter.rotate(Vec3::Z);
        assert!(looks.dot(along) > 0.0, "{view:?}");
        assert!(looks.y < 0.0, "{view:?}");
        assert!(looks.cross(along).y.abs() < 0.01, "{view:?}");
    }

    /// The camera turns with the whole rotation of what it follows, not only its heading: pitched
    /// by 45°, the offset and where the camera looks pitch by as much.
    #[test]
    fn the_camera_pitches_with_what_it_follows() {
        let mut drive = Drive::new(&project(true));
        let focus = Vec3::new(2.0, 0.0, 3.0);
        drive.follow(focus, Duration::from_secs(10));
        let level = drive.view();
        let pitched = Quat::from_axis_angle(Vec3::X, std::f32::consts::FRAC_PI_4);
        drive.turn(pitched);
        let view = drive.view();
        let offset = pitched.rotate(Vec3::new(0.0, 6.0, -10.0));
        assert!((view.eye - (focus + offset)).length() < 0.01, "{view:?}");
        let facing = |v: &View| (v.target - v.eye).normalized().unwrap();
        let turned = pitched.rotate(facing(&level));
        assert!((facing(&view) - turned).length() < 0.01, "{view:?}");
    }

    /// The seated project with a second `thing`, a role `pilot` of any number of seats that
    /// controls both and looks through `mine`, which follows the seat's entity, a role `helper`
    /// that looks through `aside`, and one that watches. The first camera follows `thing`.
    fn two_seats() -> Project {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kepler/tests/projects/seated");
        let mut project = kepler_project::load(&folder).unwrap();
        let placements = &mut project.game.scenes[0].placements;
        let mut second = placements[0].clone();
        second.instance = Some("thing-2".into());
        second.position = Some([3.0, 0.0, 0.0]);
        placements.push(second);
        let pilot = &mut project.roles[0];
        (pilot.seats, pilot.controls) = (None, vec!["Thing".into()]);
        pilot.camera = Some("mine".into());
        let mut helper = pilot.clone();
        (helper.name, helper.camera) = ("helper".into(), Some("aside".into()));
        let mut watcher = helper.clone();
        (watcher.name, watcher.camera, watcher.controls) = ("watcher".into(), None, vec![]);
        project.roles.extend([helper, watcher]);
        let camera = |name: &str, follow: &str| Camera {
            name: name.into(),
            follow: Some(follow.into()),
            frame: None,
            position: [0.0, 6.0, -10.0],
            rotation: [0.0, -25.0, 0.0],
            turns: kepler_project::Turns::All,
            zoom: 1.0,
            controls: vec![],
        };
        project.cameras = vec![
            camera("first", "thing"),
            camera("mine", kepler_project::OWN),
            camera("aside", "thing-2"),
        ];
        project
    }

    fn seated_show(project: &Project) -> ProjectShow {
        let scripts: Scripts = Box::new(|| Ok(BTreeMap::new()));
        ProjectShow::new(project.clone(), scripts, 3).unwrap()
    }

    fn seat_of(player: u32, role: &str) -> Input {
        Input::Seat(kepler_runtime::Seat {
            seat: player,
            role: Some(role.into()),
        })
    }

    /// Two seats of one role each see their own entity and its values, and the camera of the role
    /// follows it. Who watches sees no entity of their own, through the first camera.
    #[test]
    fn two_seats_of_a_role_see_their_own_entity_and_values() {
        let mut show = seated_show(&two_seats());
        let mut game = show.start();
        game.input(&seat_of(0, "pilot")).unwrap();
        game.input(&seat_of(1, "pilot")).unwrap();
        game.tick().unwrap();
        let runtime = game.runtime();
        let (thing, thing_2) = (runtime.entity("thing"), runtime.entity("thing-2"));
        let hummed = kepler_ugas::EffectSpec::new(kepler_ugas::EffectId::of("Hummed"));
        kepler_ugas::apply(game.world_mut(), thing_2.unwrap(), hummed).unwrap();
        let seen = |show: &mut ProjectShow| {
            let focus = show.see(&game).into_iter().find(|s| s.is_focus);
            let values = show.values(&game);
            let own = values.text("own/instance").map(str::to_owned);
            (focus.map(|s| s.key.0), own, values.number("own/Hums"))
        };
        show.seat(Some(0), Some("pilot"));
        assert_eq!(seen(&mut show), (thing, Some("thing".into()), Some(0.0)));
        show.seat(Some(1), Some("pilot"));
        assert_eq!(
            seen(&mut show),
            (thing_2, Some("thing-2".into()), Some(1.0))
        );
        // The helper's camera follows thing-2, whatever its seat's entity is.
        show.seat(Some(0), Some("helper"));
        assert_eq!(seen(&mut show).0, thing_2);
        show.seat(None, None);
        assert_eq!(seen(&mut show), (thing, None, None), "the first camera");
    }

    /// A server of a project whose seat the test changes: it gives one, or says that the person
    /// watches.
    #[derive(Clone, Default)]
    struct Given(Rc<RefCell<GivenSeat>>);

    /// The seat that a server gave, and whether it says that the person watches.
    type GivenSeat = (Option<(u32, String)>, bool);

    impl crate::join::Server<Input> for Given {
        fn send(&mut self, _: Vec<Input>, _: Option<u64>) -> Option<u64> {
            None
        }

        fn newest(&mut self) -> Option<Vec<u8>> {
            None
        }

        fn over(&self) -> Option<String> {
            None
        }

        fn watches(&self) -> bool {
            self.0.borrow().1
        }

        fn seat(&self) -> Option<(u32, String)> {
            self.0.borrow().0.clone()
        }
    }

    /// A seat that a server gives takes its role's camera, and another seat another camera. Who
    /// watches gets the first, and the keys send nothing for them.
    #[test]
    fn a_seat_of_a_server_takes_the_camera_of_its_role() {
        let project = two_seats();
        let given = Given::default();
        let player = Player::joined(seated_show(&project), Box::new(given.clone()));
        let mut drive = Drive::new(&project);
        let mut seated = None;
        let rig = |drive: &Drive| drive.rig.as_ref().map(|rig| rig.name().to_owned());
        assert_eq!(rig(&drive).as_deref(), Some("mine"), "the first role's");
        *given.0.borrow_mut() = (Some((1, "helper".into())), false);
        crate::window::seat(&player, &mut drive, &mut seated);
        assert_eq!(rig(&drive).as_deref(), Some("aside"));
        *given.0.borrow_mut() = (Some((2, "pilot".into())), false);
        crate::window::seat(&player, &mut drive, &mut seated);
        assert_eq!(rig(&drive).as_deref(), Some("mine"));
        assert_eq!(drive.actions().player, 2);
        *given.0.borrow_mut() = (None, true);
        crate::window::seat(&player, &mut drive, &mut seated);
        assert_eq!(rig(&drive).as_deref(), Some("first"));
        assert!(
            drive.actions().values.is_empty(),
            "who watches sends nothing"
        );
        // Again, at the next frame: nothing changes.
        crate::window::seat(&player, &mut drive, &mut seated);
        assert_eq!(rig(&drive).as_deref(), Some("first"));
        *given.0.borrow_mut() = (Some((1, "pilot".into())), false);
        crate::window::seat(&player, &mut drive, &mut seated);
        assert_eq!(rig(&drive).as_deref(), Some("mine"));
        let mut server = given;
        assert!(server.send(vec![], None).is_none() && server.newest().is_none());
        assert!(server.over().is_none());
    }

    /// The page that joins a host, as the web page does: each seat that the host gives shows its
    /// own entity through its role's camera, and the first camera while the page watches.
    #[test]
    fn a_page_of_a_host_shows_its_own_seat() {
        use crate::live::Heard;
        use kepler_replay::live::{Start, Step};
        const FRAME: Duration = Duration::from_micros(16_667);
        let project = two_seats();
        let mut host = seated_show(&project).start();
        let start = Start {
            start: 0,
            hash: host.world().hash().unwrap(),
        };
        let pipe = Rc::new(RefCell::new(vec![
            Heard::Text(serde_json::to_string(&start).unwrap()),
            Heard::Bytes(host.world().save().unwrap()),
        ]));
        let mut player = Player::live(seated_show(&project), Box::new(Host(pipe.clone())));
        let inputs = vec![seat_of(0, "pilot"), seat_of(1, "pilot")];
        for input in &inputs {
            host.input(input).unwrap();
        }
        host.tick().unwrap();
        let hash = host.world().hash().unwrap();
        let step = serde_json::to_string(&Step {
            tick: 0,
            inputs,
            hash,
        })
        .unwrap();
        pipe.borrow_mut().push(Heard::Text(step));
        player.advance(FRAME * 2).unwrap();
        assert_eq!(player.ticks(), 1);
        let (mut drive, mut seated) = (Drive::new(&project), None);
        let mut hear = |player: &mut Player<ProjectShow>, said: &str| {
            pipe.borrow_mut().push(Heard::Text(said.into()));
            // One frame to hear it, and one to show it.
            player.advance(FRAME).unwrap();
            player.advance(FRAME).unwrap();
            crate::window::seat(player, &mut drive, &mut seated);
            let own = player.values().text("own/instance").map(str::to_owned);
            let rig = drive.rig.as_ref().map(|rig| rig.name().to_owned());
            let actions: Vec<String> = drive.actions().values.into_keys().collect();
            (own, rig, actions)
        };
        let shown = |own: &str, camera: &str| {
            let actions = vec!["Hum".to_owned()];
            (Some(own.to_owned()), Some(camera.to_owned()), actions)
        };
        assert_eq!(hear(&mut player, "seat 1 pilot"), shown("thing-2", "mine"));
        assert_eq!(hear(&mut player, "seat 0 pilot"), shown("thing", "mine"));
        let watching = hear(&mut player, "watch");
        assert_eq!(watching, (None, Some("first".into()), vec![]));
        assert!(player.watches());
        // Given a seat again, the page drives with its keys and its role's camera.
        assert_eq!(hear(&mut player, "seat 0 pilot"), shown("thing", "mine"));
        assert!(!player.watches());
    }

    /// The server says that the person watches, and then that they drive, and keeps their seat
    /// all along: once they drive, the keys send their role's actions again, through its camera.
    #[test]
    fn a_seat_kept_over_watching_drives_again() {
        let project = two_seats();
        let given = Given::default();
        let player = Player::joined(seated_show(&project), Box::new(given.clone()));
        let mut drive = Drive::new(&project);
        let mut seated = None;
        let mut say = |watches: bool| {
            *given.0.borrow_mut() = (Some((1, "helper".into())), watches);
            crate::window::seat(&player, &mut drive, &mut seated);
            let rig = drive.rig.as_ref().map(|rig| rig.name().to_owned());
            let actions: Vec<String> = drive.actions().values.into_keys().collect();
            (
                rig,
                drive.actions().player,
                actions,
                crate::window::keys_of(&player, &drive),
            )
        };
        let drives = (
            Some("aside".to_owned()),
            1,
            vec!["Hum".to_owned()],
            String::new(),
        );
        assert_eq!(say(false), drives);
        let watching = (Some("first".to_owned()), 1, vec![], String::new());
        assert_eq!(say(true), watching, "watch");
        assert_eq!(say(true), watching, "the next frame");
        assert_eq!(say(false), drives, "drive");
    }
}
