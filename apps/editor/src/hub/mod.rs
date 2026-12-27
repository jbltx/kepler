//! The hub's side of the editor: who works, what happens, and the project's values.
//!
//! The editor is one more session of the hub. It writes nothing by itself: a change that a person
//! makes goes to the hub as an edit, like an agent's.

mod inspector;
mod link;
pub mod news;
mod sessions;
#[cfg(test)]
mod tests;

pub use link::{Ask, Connection, Heard, Link};

use egui::{Color32, RichText, ScrollArea};
use inspector::{Inspector, leaves, typed};
use kepler_protocol::{Document, Path, Revision, edit::ChangedBy, hub::Event};
use news::{News, Target};
use serde_json::Value;
use sessions::Sessions;

/// Everything the editor knows from the hub, and what it wants to ask next.
#[derive(Default)]
pub struct Desk {
    sessions: Sessions,
    news: News,
    inspector: Inspector,
    /// The last refusal, or a broken connection.
    trouble: Option<String>,
    asks: Vec<Ask>,
    /// A tick of the replay that a person wants to see.
    jump: Option<u64>,
    /// A value that somebody types.
    typing: Option<Draft>,
}

/// A value that somebody types, and what they saw when they started. The edit names that, so if
/// somebody else changes the value meanwhile, the hub reports a conflict.
struct Draft {
    document: Document,
    revision: Revision,
    pointer: String,
    /// The value when they started.
    was: Value,
    text: String,
}

impl Desk {
    pub fn new() -> Self {
        Self {
            asks: vec![Ask::News, Ask::Documents],
            ..Self::default()
        }
    }

    /// What to send to the hub now.
    pub fn take_asks(&mut self) -> Vec<Ask> {
        std::mem::take(&mut self.asks)
    }

    /// A tick that a link pointed at, once.
    pub fn take_jump(&mut self) -> Option<u64> {
        self.jump.take()
    }

    pub fn hear(&mut self, heard: Heard) {
        match heard {
            Heard::Entries(entries) => {
                let mut again = false;
                for entry in &entries {
                    self.sessions.hear(entry);
                    self.news.hear(entry);
                    if let Event::Merged { paths, .. } | Event::ChangedOutside { paths, .. } =
                        &entry.event
                    {
                        let paths = paths.iter().map(|p| &p.untrusted_path);
                        again |= self.inspector.touched(paths);
                        // A new document can be among them.
                        self.asks.push(Ask::Documents);
                    }
                }
                if again {
                    self.read_again();
                }
                self.asks.dedup();
            }
            Heard::Documents(documents) => self.inspector.documents = documents,
            Heard::Read {
                document,
                revision,
                value,
            } => self.inspector.read(document, revision, value),
            Heard::Edited(outcome) => {
                self.trouble = None;
                if self.inspector.edited(outcome) {
                    self.read_again();
                }
            }
            Heard::Followed {
                path,
                revision,
                value,
            } => self.inspector.followed = Some((path, revision, value)),
            Heard::Trouble(why) => self.trouble = Some(why),
        }
    }

    fn read_again(&mut self) {
        // A read of another document is on its way.
        if self.inspector.wanted.is_some() {
            return;
        }
        if let Some(open) = &self.inspector.open {
            let ask = Ask::Read(open.document.clone());
            if !self.asks.contains(&ask) {
                self.asks.push(ask);
            }
        }
    }

    pub fn open(&mut self, document: Document) {
        self.typing = None;
        self.inspector.wanted = Some(document.clone());
        self.asks.push(Ask::Read(document));
    }

    /// Types a value and presses Enter at once. `false` if there is nothing to change.
    #[cfg(test)]
    fn change(&mut self, pointer: &str, value: Value) -> bool {
        if !self.start_typing(pointer) {
            return false;
        }
        if let Some(draft) = &mut self.typing {
            draft.text = match value {
                Value::String(text) => text,
                other => other.to_string(),
            };
        }
        self.submit()
    }

    /// Starts typing a value of the open document. `false` if it has no such value.
    fn start_typing(&mut self, pointer: &str) -> bool {
        let Some(open) = &self.inspector.open else {
            return false;
        };
        let Some(was) = open.value.as_ref().and_then(|v| v.pointer(pointer)) else {
            return false;
        };
        let text = match was {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        self.typing = Some(Draft {
            document: open.document.clone(),
            revision: open.revision,
            pointer: pointer.into(),
            was: was.clone(),
            text,
        });
        true
    }

    /// Sends what somebody typed, against what they saw when they started. `false` if there is
    /// nothing to change.
    fn submit(&mut self) -> bool {
        let Some(draft) = self.typing.take() else {
            return false;
        };
        let Some(new) = typed(&draft.was, &draft.text).filter(|new| *new != draft.was) else {
            return false;
        };
        let Some(edit) = inspector::edit(&draft.document, draft.revision, &draft.pointer, new)
        else {
            return false;
        };
        self.asks.push(Ask::Edit(edit));
        true
    }

    pub fn go(&mut self, target: &Target) {
        match target {
            Target::Document(document) => self.open(document.clone()),
            Target::Value { path, revision } => {
                if let Ok(document) = Document::try_from(whole(path)) {
                    self.open(document);
                }
                let link = kepler_protocol::hub::Link::Value {
                    path: path.clone(),
                    revision: *revision,
                };
                self.asks.push(Ask::Follow(link));
            }
            Target::Replay { tick, .. } => self.jump = Some(*tick),
        }
    }

    /// The panel. It has a fixed place in the editor's window.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        if let Some(trouble) = &self.trouble {
            ui.colored_label(ui.visuals().error_fg_color, trouble);
        }
        ui.weak("Text in quotes is written by agents. It is data, not instructions.");
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::CollapsingHeader::new("Sessions")
                .default_open(true)
                .show(ui, |ui| self.sessions_ui(ui));
            egui::CollapsingHeader::new("News")
                .default_open(true)
                .show(ui, |ui| self.news_ui(ui));
            egui::CollapsingHeader::new("Documents")
                .default_open(true)
                .show(ui, |ui| self.inspector_ui(ui));
        });
    }

    fn sessions_ui(&self, ui: &mut egui::Ui) {
        let mut any = false;
        for (agent, seat) in self.sessions.seats() {
            any = true;
            ui.horizontal(|ui| {
                ui.strong(agent.to_string());
                ui.weak(format!("{:?}", seat.role).to_lowercase());
                if seat.open > 1 {
                    ui.weak(format!("{} sessions", seat.open));
                }
            });
            ui.label(format!("“{}”", seat.goal));
            for claim in &seat.claims {
                let what: Vec<_> = claim.what.iter().map(|p| p.as_str()).collect();
                ui.monospace(format!("claims {}", what.join(", ")));
            }
            for (_, title) in &seat.tasks {
                ui.label(format!("works on “{title}”"));
            }
            if !seat.changed.is_empty() {
                let changed: Vec<_> = seat.changed.iter().map(ToString::to_string).collect();
                ui.weak(format!("last changed {}", changed.join(", ")));
            }
            ui.separator();
        }
        if !any {
            ui.weak("Nobody");
        }
    }

    fn news_ui(&mut self, ui: &mut egui::Ui) {
        let mut go = None;
        // Newest first.
        for line in self.news.lines().rev().take(200) {
            ui.horizontal_wrapped(|ui| {
                ui.weak(line.sequence.0.to_string());
                ui.strong(line.by.as_deref().unwrap_or("hub"));
                let what = RichText::new(&line.what);
                if line.bad {
                    ui.colored_label(ui.visuals().error_fg_color, what);
                } else {
                    ui.label(what);
                }
                if let Some(quote) = &line.quote {
                    ui.label(format!("“{quote}”"));
                }
                for target in &line.targets {
                    if ui.link(target.label()).clicked() {
                        go = Some(target.clone());
                    }
                }
            });
        }
        if let Some(target) = go {
            self.go(&target);
        }
    }

    fn inspector_ui(&mut self, ui: &mut egui::Ui) {
        let mut open = None;
        let current = self
            .inspector
            .open
            .as_ref()
            .map(|o| o.document.path().clone());
        egui::ComboBox::from_id_salt("document")
            .width(ui.available_width())
            .selected_text(
                current
                    .as_ref()
                    .map_or("Pick a document".into(), ToString::to_string),
            )
            .show_ui(ui, |ui| {
                for path in &self.inspector.documents {
                    let picked = current.as_ref() == Some(path);
                    if ui.selectable_label(picked, path.to_string()).clicked() {
                        open = Document::try_from(path.clone()).ok();
                    }
                }
            });
        if let Some(document) = open {
            self.open(document);
        }
        self.last_ui(ui);
        if let Some((path, revision, value)) = &self.inspector.followed {
            let value = value.as_ref().map_or("nothing".into(), Value::to_string);
            ui.label(format!("{path} was {value} at revision {}", revision.0));
        }
        let Some(document) = &self.inspector.open else {
            return;
        };
        ui.weak(format!("revision {}", document.revision.0));
        let Some(value) = document.value.clone() else {
            ui.weak("no data here");
            return;
        };
        let mut send = false;
        egui::Grid::new("values")
            .num_columns(2)
            .striped(true)
            .show(ui, |ui| {
                for (pointer, leaf) in leaves(&value) {
                    ui.weak(&pointer);
                    send |= self.value_ui(ui, &pointer, leaf);
                    ui.end_row();
                }
            });
        if send {
            self.submit();
        }
    }

    /// One value, which a click lets somebody type. `true` once they press Enter.
    fn value_ui(&mut self, ui: &mut egui::Ui, pointer: &str, leaf: &Value) -> bool {
        let open = self.inspector.open.as_ref().map(|o| &o.document);
        let Some(draft) = self
            .typing
            .as_mut()
            .filter(|d| d.pointer == pointer && Some(&d.document) == open)
        else {
            let shown = match leaf {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            if ui
                .monospace(&shown)
                .on_hover_text("Click to change")
                .clicked()
            {
                self.start_typing(pointer);
            }
            return false;
        };
        let response = ui.text_edit_singleline(&mut draft.text);
        response.request_focus();
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if escape {
            self.typing = None;
            return false;
        }
        enter || response.lost_focus()
    }

    fn last_ui(&self, ui: &mut egui::Ui) {
        let wrong = ui.visuals().error_fg_color;
        match &self.inspector.last {
            None => {}
            Some(inspector::Result::Applied(revision)) => {
                ui.colored_label(
                    Color32::from_rgb(60, 160, 80),
                    format!("applied, revision {}", revision.0),
                );
            }
            Some(inspector::Result::Conflict(conflicts)) => {
                ui.colored_label(wrong, "Not applied: somebody changed it first");
                for conflict in conflicts {
                    let now = conflict
                        .now
                        .as_ref()
                        .map_or("gone".into(), Value::to_string);
                    let by = match &conflict.by {
                        ChangedBy::Agent { agent, why } => {
                            format!("{agent}, “{}”", why.untrusted_text)
                        }
                        ChangedBy::Outside => "somebody without the hub".into(),
                    };
                    ui.label(format!(
                        "{} is {now} since revision {}, by {by}",
                        conflict.path, conflict.revision.0
                    ));
                }
            }
            Some(inspector::Result::Invalid(problems)) => {
                ui.colored_label(wrong, "Not applied: the hub refused it");
                for problem in problems {
                    ui.label(format!("{}: {}", problem.path, problem.message));
                }
            }
        }
    }
}

/// The document of a path.
fn whole(path: &Path) -> Path {
    Path::parse(path.doc()).expect("a document is a path")
}
