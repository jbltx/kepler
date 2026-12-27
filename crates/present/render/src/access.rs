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
    /// What to draw on. The one of a [`Canvas`](crate::Canvas) can also be a texture for something
    /// else.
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
