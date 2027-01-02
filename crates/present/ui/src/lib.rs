//! The screens of a game, such as its HUD, from documents.
//!
//! A [`Screen`] is a JSON document of the game, such as `ui/hud.json`, so an agent changes it
//! through the hub like any other. It holds boxes, texts and bars. A text can show a value, such as
//! `"Health {health}"`, and a node can show only while a flag holds, such as `"when": "won"`.
//!
//! The game says which values and flags there are with [`Names`], and [`Screen::read`] refuses a
//! document that names another. Each frame the game fills [`Values`] from a snapshot, and
//! [`Screen::show`] gives what to draw. [`Painter`] places it with taffy, lays out its texts with
//! glyph_brush in Ubuntu Light, and gives quads for [`kepler_render::Overlay`]. Nothing here writes
//! state.
//!
//! A [`Tag`] shows the same kind of content in the world, at a point that a camera sees, such as a
//! name or a speech bubble above a character. See [`Painter::paint_tags`].
//!
//! ```
//! use kepler_ui::{Names, Screen, Values};
//!
//! let names = Names { numbers: &["health"], flags: &["won"], texts: &[] };
//! let text = r#"{ "kind": "Screen", "name": "Hud", "root": { "text": "Health {health}" } }"#;
//! let screen = Screen::read("ui/hud.json", text, &names).unwrap();
//! let mut values = Values::default();
//! values.set_number("health", 72.4);
//! let shown = screen.show(&values).unwrap();
//! assert_eq!(shown.content, kepler_ui::Shown::text("Health 72", 18.0, kepler_ui::WHITE).content);
//! ```

mod document;
mod paint;
mod show;
mod tags;
mod template;

pub use document::{
    Align, Amount, Color, Content, Direction, MAX_DEPTH, MAX_NODES, MAX_TEXT, Node, Problem,
    Screen, WHITE,
};
pub use paint::{AtlasChange, Painter, not_in_font};
pub use show::{Shown, ShownContent, Values};
pub use tags::{Edges, Occlusion, Placed, Tag};
pub use template::{Part, Template};

/// The values and flags that a game gives its screens. A document may name only these.
#[derive(Clone, Copy, Debug)]
pub struct Names<'a> {
    pub numbers: &'a [&'a str],
    pub flags: &'a [&'a str],
    /// Values that are words, such as a name. Only a text shows them, as they are.
    pub texts: &'a [&'a str],
}
