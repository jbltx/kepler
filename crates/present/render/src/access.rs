//! The wgpu objects behind our types, for a program that draws more than [`Thing`](crate::Thing)s,
//! such as the UI of the editor.

use crate::{Frame, Gpu};

impl Gpu {
    #[must_use]
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    #[must_use]
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }
}

impl Frame {
    /// The same pixels without the conversion between sRGB and linear light, for something that
    /// mixes its colors in sRGB. The one of a [`Canvas`](crate::Canvas) can also be a texture. A
    /// [`Screen`](crate::Screen) needs [`allow_plain_view`](crate::Screen::allow_plain_view) first.
    #[must_use]
    pub fn plain_view(&self) -> wgpu::TextureView {
        let texture = self.view.texture();
        texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(texture.format().remove_srgb_suffix()),
            ..Default::default()
        })
    }

    /// The view to draw into, with the conversion to sRGB if the format has it, for a program that
    /// draws over the picture, such as particles.
    #[must_use]
    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Width and height in pixels.
    #[must_use]
    pub fn size(&self) -> [u32; 2] {
        self.size
    }
}
