//! The state of the editor and its UI. It knows no window and no graphics card.

use crate::{
    hub::{Connection, Desk},
    orbit::Orbit,
    scrubber::Scrubber,
    show::Show,
};
use egui::{Align, Key, Layout, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Vec2};
use kepler_ecs::Entity;
use kepler_math::Vec3;
use kepler_render::{Shape, Thing, View};
use std::time::Duration;

/// 60 of these are a nanosecond, and a tick is a sixtieth of a second.
const PER_TICK: u64 = 1_000_000_000;
/// After a frame that took longer, the run goes on slower than real time. Otherwise a machine that
/// can't keep up would owe more ticks after each frame.
const LONGEST: Duration = Duration::from_millis(100);
/// How far a click reaches, in metres. The camera sees no further.
const REACH: f32 = 1000.0;
const SELECTED: egui::Color32 = egui::Color32::from_rgb(255, 160, 0);

pub struct Editor<G: Show> {
    run: Scrubber<G>,
    /// What there is to see at this tick.
    things: Vec<(Entity, Thing)>,
    orbit: Orbit,
    /// It stays while the entity isn't alive, so that one can scrub over its whole life.
    selected: Option<Entity>,
    /// Whether the list has to scroll to the selection.
    reveal: bool,
    playing: bool,
    /// Time that passed since the last tick.
    owed: u64,
    trouble: Option<String>,
    /// The project's hub, if the editor is one of its sessions.
    hub: Option<(Desk, Connection)>,
}

impl<G: Show> Editor<G> {
    pub fn new(run: Scrubber<G>) -> Self {
        Self {
            things: run.game().things(),
            run,
            orbit: Orbit::default(),
            selected: None,
            reveal: false,
            playing: false,
            owed: 0,
            trouble: None,
            hub: None,
        }
    }

    /// Shows the hub's sessions, news and documents, and sends edits to it.
    pub fn with_hub(mut self, connection: Connection) -> Self {
        self.hub = Some((Desk::new(), connection));
        self
    }

    pub fn run(&self) -> &Scrubber<G> {
        &self.run
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Why the last way to a tick failed.
    pub fn trouble(&self) -> Option<&str> {
        self.trouble.as_deref()
    }

    pub fn view(&self) -> View {
        self.orbit.view()
    }

    pub fn things(&self) -> Vec<Thing> {
        let mut things = self.run.game().scenery();
        things.extend(self.things.iter().map(|(_, thing)| *thing));
        things
    }

    pub fn select(&mut self, entity: Option<Entity>) {
        self.selected = entity;
        self.reveal = true;
    }

    pub fn go_to(&mut self, tick: u64) {
        self.trouble = self.run.go_to(tick).err().map(|e| e.to_string());
        if self.trouble.is_some() {
            self.playing = false;
        }
        self.things = self.run.game().things();
    }

    /// Pauses, and goes this many ticks forward or back.
    pub fn step(&mut self, by: i64) {
        self.playing = false;
        self.go_to(self.run.tick().saturating_add_signed(by));
    }

    /// At the end, playing starts again.
    pub fn play_or_pause(&mut self) {
        self.playing = !self.playing;
        self.owed = 0;
        if self.playing && self.run.tick() == self.run.last() {
            self.go_to(self.run.first());
        }
    }

    /// Runs the ticks that are due after this much time.
    pub fn advance(&mut self, elapsed: Duration) {
        if !self.playing {
            return;
        }
        let elapsed = u64::try_from(elapsed.min(LONGEST).as_nanos()).expect("a short time");
        self.owed += elapsed * 60;
        let due = self.owed / PER_TICK;
        self.owed %= PER_TICK;
        if due > 0 {
            self.go_to(self.run.tick() + due);
        }
        if self.run.tick() == self.run.last() {
            self.playing = false;
        }
    }

    /// Lays everything out, and reacts to the input. Gives the place of the viewport, where
    /// `picture` is shown.
    pub fn ui(&mut self, ui: &mut egui::Ui, picture: egui::TextureId) -> Rect {
        self.keys(ui);
        // First, so that all else shows the tick it goes to.
        Panel::bottom("run").show(ui, |ui| self.transport(ui));
        Panel::left("things")
            .default_size(170.0)
            .show(ui, |ui| self.list(ui));
        Panel::right("inspector")
            .default_size(300.0)
            .show(ui, |ui| self.inspector(ui));
        self.hub(ui);
        self.viewport(ui, picture)
    }

    /// Opens what a line of the hub's news points at.
    #[cfg(test)]
    pub fn follow(&mut self, target: &crate::hub::news::Target) {
        if let Some((desk, _)) = &mut self.hub {
            desk.go(target);
        }
    }

    fn hub(&mut self, ui: &mut egui::Ui) {
        let Some((desk, connection)) = &mut self.hub else {
            return;
        };
        for heard in connection.heard() {
            desk.hear(heard);
        }
        Panel::right("hub")
            .default_size(340.0)
            .show(ui, |ui| desk.ui(ui));
        for ask in desk.take_asks() {
            connection.ask(ask);
        }
        let jump = desk.take_jump();
        // News comes without any input.
        ui.ctx().request_repaint_after(Duration::from_millis(250));
        if let Some(tick) = jump {
            self.playing = false;
            self.go_to(tick.clamp(self.run.first(), self.run.last()));
        }
    }

    fn keys(&mut self, ui: &egui::Ui) {
        // Somebody types a tick.
        if ui.ctx().text_edit_focused() {
            return;
        }
        let none = egui::Modifiers::NONE;
        // Taken away, or a focused button or slider would react too.
        let (space, forward, back, start, end, camera) = ui.input_mut(|i| {
            // Held down, it would flicker.
            let space = i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key {
                        key: Key::Space,
                        pressed: true,
                        repeat: false,
                        ..
                    }
                )
            });
            i.consume_key(none, Key::Space);
            (
                space,
                i.count_and_consume_key(none, Key::ArrowRight),
                i.count_and_consume_key(none, Key::ArrowLeft),
                i.consume_key(none, Key::Home),
                i.consume_key(none, Key::End),
                i.consume_key(none, Key::C),
            )
        });
        if space {
            self.play_or_pause();
        }
        for (count, by) in [(forward, 1), (back, -1)] {
            for _ in 0..count {
                self.step(by);
            }
        }
        if start {
            self.step(i64::MIN);
        }
        if end {
            self.step(i64::MAX);
        }
        if camera {
            self.orbit = Orbit::default();
        }
    }

    fn transport(&mut self, ui: &mut egui::Ui) {
        let (first, last) = (self.run.first(), self.run.last());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let button = |ui: &mut egui::Ui, text: &str, help: &str| {
                let size = Vec2::new(if text.len() > 2 { 48.0 } else { 24.0 }, 20.0);
                ui.add_sized(size, egui::Button::new(text))
                    .on_hover_text(help)
                    .clicked()
            };
            if button(ui, "|<", "First tick (Home)") {
                self.step(i64::MIN);
            }
            if button(ui, "<", "One tick back (Left)") {
                self.step(-1);
            }
            let play = if self.playing { "Pause" } else { "Play" };
            if button(ui, play, "Space") {
                self.play_or_pause();
            }
            if button(ui, ">", "One tick forward (Right)") {
                self.step(1);
            }
            if button(ui, ">|", "Last tick (End)") {
                self.step(i64::MAX);
            }
            let mut tick = self.run.tick();
            // From the right, so that the slider gets what is left.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.monospace(format!("/ {last}"));
                let typed = egui::DragValue::new(&mut tick).range(first..=last);
                let typed = ui.add(typed).on_hover_text("Drag, or click to type a tick");
                ui.label("tick");
                ui.spacing_mut().slider_width = ui.available_width();
                let slider = egui::Slider::new(&mut tick, first..=last).show_value(false);
                if ui.add(slider).changed() || typed.changed() {
                    self.playing = false;
                    self.go_to(tick);
                }
            });
        });
        ui.horizontal(|ui| {
            ui.monospace(format!("state {:016x}", self.run.hash()));
            let wrong = ui.visuals().error_fg_color;
            match self.run.recorded() {
                Some(hash) if hash == self.run.hash() => ui.weak("as recorded"),
                Some(hash) => ui.colored_label(wrong, format!("recorded as {hash:016x}")),
                None => ui.weak("not recorded"),
            };
            if let Some(trouble) = &self.trouble {
                ui.colored_label(wrong, trouble);
            }
        });
        ui.add_space(2.0);
    }

    fn list(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.weak(format!("{} entities", self.things.len()));
        let height = ui.spacing().interact_size.y;
        let row = height + ui.spacing().item_spacing.y;
        let mut area = ScrollArea::vertical().auto_shrink(false);
        if std::mem::take(&mut self.reveal) {
            let at = |selected| self.things.iter().position(|(e, _)| *e == selected);
            if let Some(at) = self.selected.and_then(at) {
                // In the middle, to show what is around it.
                let middle = (ui.available_height() - row) / 2.0;
                area = area.vertical_scroll_offset((at as f32 * row - middle).max(0.0));
            }
        }
        area.show_rows(ui, height, self.things.len(), |ui, rows| {
            for (entity, thing) in &self.things[rows] {
                let name = self.run.game().name(*entity);
                let name = name.unwrap_or_else(|| shape(&thing.shape).into());
                let text = format!("{:<7}{name}", entity.to_string());
                let label = egui::Button::selectable(self.selected == Some(*entity), text);
                let size = Vec2::new(ui.available_width(), height);
                // An empty text on the right keeps the label on the left.
                let label = label.min_size(size).right_text("");
                if ui.add(label).clicked() {
                    self.selected = Some(*entity);
                }
            }
        });
    }

    fn inspector(&self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let Some(entity) = self.selected else {
            ui.weak("Click a body to see its values");
            // Or the panel would shrink around the text.
            ui.allocate_space(ui.available_size());
            return;
        };
        let name = self.run.game().name(entity);
        ui.strong(name.unwrap_or_else(|| format!("entity {entity}")));
        let sections = self.run.game().inspect(entity);
        if sections.is_empty() {
            ui.weak(format!("not alive at tick {}", self.run.tick()));
        }
        ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            for section in &sections {
                ui.add_space(6.0);
                ui.label(RichText::new(section.name).strong());
                egui::Grid::new(section.name)
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        for (path, value) in &section.rows {
                            ui.weak(path);
                            ui.monospace(value);
                            ui.end_row();
                        }
                    });
            }
        });
    }

    fn viewport(&mut self, ui: &mut egui::Ui, picture: egui::TextureId) -> Rect {
        let rect = whole_pixels(ui.available_rect_before_wrap(), ui.pixels_per_point());
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        let way = response.drag_delta();
        self.orbit.turn(way.x, way.y);
        if response.hovered() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            self.orbit.zoom(scroll / 40.0 + pinch.ln() * 10.0);
        }
        let aspect = rect.width() / rect.height().max(1.0);
        let view = self.view();
        if let (true, Some(at)) = (response.clicked(), response.interact_pointer_pos()) {
            let at = (at - rect.center()) / (rect.size() * 0.5);
            let way = view.ray(aspect, at.x, -at.y) * REACH;
            self.select(self.run.game().pick(view.eye, way));
            // The other panels show it in the next frame.
            ui.ctx().request_repaint();
        }

        let painter = ui.painter_at(rect);
        let all = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        painter.image(picture, rect, all, egui::Color32::WHITE);
        let selected = |(entity, _): &&(Entity, Thing)| self.selected == Some(*entity);
        if let Some((_, thing)) = self.things.iter().find(selected) {
            let matrix = view.matrix(aspect);
            let corners = corners(thing).map(|corner| project(&matrix, rect, corner));
            for (a, b) in EDGES {
                // An edge that ends behind the eye has no place in the picture.
                if let (Some(a), Some(b)) = (corners[a], corners[b]) {
                    painter.line_segment([a, b], Stroke::new(1.5, SELECTED));
                }
            }
        }
        rect
    }
}

/// The pixels with their middle inside of `rect`, which are those that a graphics card fills.
/// Between pixels the picture would get blurred, and more would hide the line of a panel.
fn whole_pixels(rect: Rect, scale: f32) -> Rect {
    let edge = |at: Pos2| (at * scale - Vec2::splat(0.5)).ceil() / scale;
    Rect::from_min_max(edge(rect.min), edge(rect.max))
}

fn shape(shape: &Shape) -> &'static str {
    match shape {
        Shape::Box { .. } => "box",
        Shape::Sphere { .. } => "sphere",
        Shape::Capsule { .. } => "capsule",
    }
}

/// Of the box around a thing. The bits of the index say on which side a corner is.
fn corners(thing: &Thing) -> [Vec3; 8] {
    let half = match thing.shape {
        Shape::Box { half } => half,
        Shape::Sphere { radius } => Vec3::new(radius, radius, radius),
        Shape::Capsule { half, radius } => Vec3::new(radius, half + radius, radius),
    };
    std::array::from_fn(|i| {
        let side = |bit: usize, half: f32| if i & bit == 0 { -half } else { half };
        let corner = Vec3::new(side(1, half.x), side(2, half.y), side(4, half.z));
        thing.at.position + thing.at.rotation.rotate(corner)
    })
}

/// Pairs of [`corners`] that differ in one direction.
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// Where a point is on the screen. `None` if it's behind the eye.
fn project(matrix: &[[f32; 4]; 4], rect: Rect, p: Vec3) -> Option<Pos2> {
    let row = |r: usize| {
        let [x, y, z, one] = matrix.map(|column| column[r]);
        x * p.x + y * p.y + z * p.z + one
    };
    let depth = row(3);
    let at = Vec2::new(row(0), -row(1)) / depth;
    (depth > 0.01).then(|| rect.center() + at * rect.size() * 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{draw::style, scene::Pile, scene::record};
    use egui::{Event, Modifiers, PointerButton};
    use kepler_replay::Game;

    const TICKS: u64 = 120;
    const FRAME: Duration = Duration::from_micros(16_667);

    /// An editor in a window that isn't there.
    struct Desk {
        editor: Editor<Pile>,
        context: egui::Context,
        viewport: Rect,
        text: String,
    }

    impl Desk {
        fn new(bodies: u16) -> Self {
            let context = egui::Context::default();
            style(&context, None);
            let run = record(bodies, TICKS, usize::MAX).unwrap();
            let mut desk = Self {
                editor: Editor::new(run),
                context,
                viewport: Rect::NOTHING,
                text: String::new(),
            };
            // egui needs a frame to find its layout.
            desk.frame(vec![]);
            desk.frame(vec![]);
            desk
        }

        fn frame(&mut self, events: Vec<Event>) {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0))),
                events,
                ..Default::default()
            };
            let mut output = self.context.run_ui(input, |ui| {
                self.viewport = self.editor.ui(ui, egui::TextureId::User(0));
            });
            // Nobody draws them.
            output.textures_delta.clear();
            self.text.clear();
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape {
                    self.text += text.galley.text();
                    self.text.push('\n');
                }
            }
        }

        fn key(&mut self, key: Key, repeat: bool) {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat,
                modifiers: Modifiers::NONE,
            }]);
        }

        /// Presses at one place and lets go at another.
        fn drag(&mut self, from: Pos2, to: Pos2) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(from)]);
            self.frame(vec![button(from, true)]);
            self.frame(vec![Event::PointerMoved(to)]);
            self.frame(vec![button(to, false)]);
            self.frame(vec![]);
        }

        fn tick(&self) -> u64 {
            self.editor.run().tick()
        }

        /// Where a body is on the screen.
        fn place(&self, i: usize) -> Pos2 {
            let aspect = self.viewport.width() / self.viewport.height();
            let matrix = self.editor.view().matrix(aspect);
            let at = self.editor.things[i].1.at.position;
            project(&matrix, self.viewport, at).unwrap()
        }
    }

    #[test]
    fn a_viewport_has_whole_pixels() {
        let rect = |a, b, c, d| Rect::from_min_max(Pos2::new(a, b), Pos2::new(c, d));
        // In pixels: 256.5 to 1470 and 0 to 1120.5.
        let points = whole_pixels(rect(171.0, 0.0, 980.0, 747.0), 1.5);
        assert_eq!(points * 1.5, rect(256.0, 0.0, 1470.0, 1120.0));
        let whole = rect(170.0, 0.0, 700.0, 647.0);
        assert_eq!(whole_pixels(whole, 2.0), whole);
    }

    #[test]
    fn keys_move_through_the_run() {
        let mut desk = Desk::new(3);
        desk.key(Key::ArrowLeft, false);
        assert_eq!(desk.tick(), 0);
        for _ in 0..3 {
            desk.key(Key::ArrowRight, true);
        }
        desk.key(Key::ArrowLeft, false);
        assert_eq!(desk.tick(), 2);
        assert!(desk.text.contains("as recorded"), "{}", desk.text);
        desk.key(Key::End, false);
        assert_eq!(desk.tick(), TICKS);
        desk.key(Key::Home, false);
        assert_eq!(desk.tick(), 0);

        desk.key(Key::Space, false);
        assert!(desk.editor.is_playing());
        desk.key(Key::Space, true);
        assert!(desk.editor.is_playing(), "it's only held down");
        desk.key(Key::ArrowRight, false);
        assert!(!desk.editor.is_playing(), "a step pauses");
    }

    #[test]
    fn the_run_plays_in_real_time_and_stops_at_its_end() {
        let mut desk = Desk::new(3);
        desk.editor.advance(FRAME);
        assert_eq!(desk.tick(), 0, "paused");
        desk.editor.play_or_pause();
        for _ in 0..60 {
            desk.editor.advance(FRAME / 2);
        }
        assert_eq!(desk.tick(), 30);
        desk.editor.advance(Duration::from_secs(3600));
        assert_eq!(desk.tick(), 36, "a break is not caught up");
        for _ in 0..TICKS {
            desk.editor.advance(FRAME);
        }
        assert_eq!(desk.tick(), TICKS);
        assert!(!desk.editor.is_playing());
        desk.editor.play_or_pause();
        assert_eq!(desk.tick(), 0, "again from the start");
    }

    #[test]
    fn the_slider_goes_to_a_tick() {
        let mut desk = Desk::new(3);
        let y = desk.viewport.bottom() + 17.0;
        desk.drag(Pos2::new(300.0, y), Pos2::new(640.0, y));
        let middle = desk.tick();
        assert!((20..100).contains(&middle), "{middle}");
        desk.drag(Pos2::new(640.0, y), Pos2::new(300.0, y));
        assert!(desk.tick() < middle, "and back");
        assert!(desk.text.contains("as recorded"), "{}", desk.text);
    }

    #[test]
    fn a_click_selects_what_is_there() {
        let mut desk = Desk::new(1);
        assert!(desk.text.contains("Click a body"));
        let body = desk.editor.things[1].0;
        let place = desk.place(1);
        desk.drag(place, place);
        assert_eq!(desk.editor.selected, Some(body));
        assert!(desk.text.contains(&format!("entity {body}")));
        assert!(desk.text.contains("at.position.y"), "{}", desk.text);
        // It turns the camera, and selects nothing else.
        let view = desk.editor.view();
        desk.drag(place, place + Vec2::new(90.0, 30.0));
        assert_ne!(desk.editor.view(), view);
        assert_eq!(desk.editor.selected, Some(body));
        // The sky.
        let sky = desk.viewport.left_top() + Vec2::new(20.0, 20.0);
        desk.editor.orbit.turn(0.0, -1e6);
        desk.drag(sky, sky);
        assert_eq!(desk.editor.selected, None);
    }

    #[test]
    fn a_selection_outlives_its_entity() {
        let mut desk = Desk::new(0);
        desk.key(Key::End, false);
        let ball = desk.editor.things[1].0;
        desk.editor.select(Some(ball));
        desk.frame(vec![]);
        assert!(desk.text.contains("ticks_left"), "{}", desk.text);
        desk.key(Key::Home, false);
        assert!(desk.text.contains("not alive at tick 0"), "{}", desk.text);
        desk.key(Key::End, false);
        assert!(desk.text.contains("ticks_left"), "{}", desk.text);
    }

    #[test]
    fn looking_does_not_change_the_state() {
        let mut desk = Desk::new(30);
        for tick in [50, 10, 100] {
            desk.editor.go_to(tick);
            let place = desk.place(5);
            desk.drag(place, place);
            desk.drag(place, place + Vec2::new(40.0, 40.0));
            let run = desk.editor.run();
            assert_eq!(run.tick(), tick);
            assert_eq!(run.game().world().hash().ok(), run.recorded());
        }
    }

    #[test]
    fn a_list_shows_the_selection() {
        let mut desk = Desk::new(300);
        let last = desk.editor.things[300].0;
        let row = format!("{:<7}", last.to_string());
        assert!(!desk.text.contains(&row));
        desk.editor.select(Some(last));
        desk.frame(vec![]);
        desk.frame(vec![]);
        assert!(desk.text.contains(&row), "{}", desk.text);
    }
}
