//! Draws the editor: first the scene into a picture, then the UI around it.

use crate::{editor::Editor, painter::Painter, show::Show};
use egui::{Color32, FontData, FontDefinitions, FontFamily, TextStyle, Theme};
use kepler_render::{Canvas, Frame, Gpu, Renderer};
use std::{sync::Arc, time::Duration};

const VIEWPORT: egui::TextureId = egui::TextureId::User(0);

pub struct Drawing {
    context: egui::Context,
    painter: Painter,
    renderer: Renderer,
    canvas: Canvas,
}

/// What egui wants from the window after a frame.
pub struct After {
    pub platform: egui::PlatformOutput,
    /// When the UI changes without any input, for example to blink.
    pub again: Duration,
}

impl Drawing {
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        context: egui::Context,
        theme: Option<Theme>,
    ) -> Self {
        style(&context, theme);
        Self {
            context,
            painter: Painter::new(gpu, format),
            renderer: Renderer::new(gpu, Canvas::FORMAT),
            canvas: Canvas::new(gpu, [1, 1]),
        }
    }

    pub fn draw<G: Show>(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        input: egui::RawInput,
        editor: &mut Editor<G>,
    ) -> After {
        let mut viewport = egui::Rect::ZERO;
        let output = self
            .context
            .run_ui(input, |ui| viewport = editor.ui(ui, VIEWPORT));

        // After the UI, because that says how large the picture is and where its camera stands.
        let scale = output.pixels_per_point;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Inside the frame.
        let side = |points: f32, most: u32| ((points * scale).round() as u32).clamp(1, most);
        let [width, height] = frame.size();
        let size = [
            side(viewport.width(), width),
            side(viewport.height(), height),
        ];
        if self.canvas.frame().size() != size {
            self.canvas = Canvas::new(gpu, size);
        }
        let picture = self.canvas.frame();
        self.renderer
            .draw(gpu, &picture, &editor.view(), &editor.things());
        self.painter.show(gpu, VIEWPORT, &picture);

        let parts = self.context.tessellate(output.shapes, scale);
        self.painter
            .draw(gpu, frame, scale, output.textures_delta, &parts);
        let root = output.viewport_output.get(&egui::ViewportId::ROOT);
        After {
            platform: output.platform_output,
            again: root.map_or(Duration::MAX, |root| root.repaint_delay),
        }
    }
}

/// Small text and little room between things. Without a theme it follows the system.
pub fn style(context: &egui::Context, theme: Option<Theme>) {
    // One font for all: digits stay in columns, and it is under the MIT and Bitstream Vera licenses.
    let mut fonts = FontDefinitions::empty();
    let hack = FontData::from_static(epaint_default_fonts::HACK_REGULAR);
    fonts.font_data.insert("hack".into(), Arc::new(hack));
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        fonts.families.insert(family, vec!["hack".into()]);
    }
    context.set_fonts(fonts);
    if let Some(theme) = theme {
        context.set_theme(theme);
    }
    context.all_styles_mut(|style| {
        for (kind, font) in &mut style.text_styles {
            font.size = if *kind == TextStyle::Heading {
                14.0
            } else {
                12.0
            };
        }
        style.spacing.item_spacing = egui::vec2(6.0, 2.0);
        style.spacing.interact_size.y = 18.0;
        // A value is there at once, and a scrubbed tick has nothing to fade in.
        style.animation_time = 0.0;
        style.spacing.scroll.fade.strength = 0.0;
    });
    // More contrast than egui has, because all of this is there to be read.
    for (theme, text, weak) in [(Theme::Dark, 210, 150), (Theme::Light, 40, 95)] {
        context.style_mut_of(theme, |style| {
            let visuals = &mut style.visuals;
            visuals.widgets.noninteractive.fg_stroke.color = Color32::from_gray(text);
            visuals.weak_text_color = Some(Color32::from_gray(weak));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::record;

    /// The colors at these places, in points.
    fn colors(gpu: &Gpu, theme: Theme, places: [[usize; 2]; 2]) -> [[u8; 3]; 2] {
        let canvas = Canvas::new(gpu, [1000, 700]);
        let mut drawing = Drawing::new(gpu, Canvas::FORMAT, egui::Context::default(), Some(theme));
        let mut editor = Editor::new(record(3, 1, usize::MAX).unwrap());
        for _ in 0..2 {
            let input = crate::picture::input([1000, 700], 1.0);
            drawing.draw(gpu, &canvas.frame(), input, &mut editor);
        }
        let pixels = canvas.read(gpu).unwrap();
        places.map(|[x, y]| {
            let at = (y * 1000 + x) * 4;
            [pixels[at], pixels[at + 1], pixels[at + 2]]
        })
    }

    #[test]
    fn the_picture_has_the_scene_and_the_panels_of_the_theme() {
        let Some(gpu) = crate::painter::tests::gpu() else {
            return;
        };
        // The sky at the top of the viewport, and the empty end of the inspector.
        let places = [[400, 10], [900, 600]];
        for (theme, visuals) in [
            (Theme::Dark, egui::Visuals::dark()),
            (Theme::Light, egui::Visuals::light()),
        ] {
            let [sky, panel] = colors(&gpu, theme, places);
            assert!(sky[2] > sky[0] + 20, "a blue sky: {sky:?}");
            let want = visuals.panel_fill;
            assert_eq!(panel, [want.r(), want.g(), want.b()], "{theme:?}");
        }
    }

    /// The scene has one pixel for each pixel of the window, so nothing blurs it.
    #[test]
    fn the_scene_arrives_as_it_was_drawn() {
        let Some(gpu) = crate::painter::tests::gpu() else {
            return;
        };
        let size = [1000, 700];
        // The viewport is at the top, on the right of the list.
        for (scale, left) in [(1.0, 170), (1.25, 212), (1.5, 256), (2.0, 340)] {
            let canvas = Canvas::new(&gpu, size);
            let mut drawing = Drawing::new(&gpu, Canvas::FORMAT, egui::Context::default(), None);
            let mut editor = Editor::new(record(3, 1, usize::MAX).unwrap());
            for _ in 0..2 {
                let input = crate::picture::input(size, scale);
                drawing.draw(&gpu, &canvas.frame(), input, &mut editor);
            }
            let window = canvas.read(&gpu).unwrap();
            let scene = drawing.canvas.read(&gpu).unwrap();
            let [width, height] = drawing.canvas.frame().size().map(|side| side as usize);
            // Without the lines of the panels around it.
            for y in 2..height - 2 {
                let row = |pixels: &[u8], start: usize| {
                    pixels[(start + 2) * 4..(start + width - 2) * 4].to_vec()
                };
                let same = row(&window, y * 1000 + left) == row(&scene, y * width);
                assert!(same, "row {y} at scale {scale}");
            }
        }
    }
}
