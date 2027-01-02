use std::sync::{Arc, OnceLock};
use wgpu::{CurrentSurfaceTexture, TextureFormat, TextureUsages};

/// Says for a person what went wrong.
#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl Error {
    pub(crate) fn new(why: String) -> Self {
        Self(why)
    }
}

/// A graphics card that is ready for work.
pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    /// Why the driver or the browser gave up, if it did.
    lost: Arc<OnceLock<String>>,
}

/// The formats that the renderer makes textures of, and those of screens.
const FORMATS: [wgpu::TextureFormat; 8] = {
    use wgpu::TextureFormat as F;
    [
        F::Depth32Float,
        F::R32Float,
        F::R8Unorm,
        F::Rgba16Float,
        F::Rgba8Unorm,
        F::Rgba8UnormSrgb,
        F::Bgra8Unorm,
        F::Bgra8UnormSrgb,
    ]
};

/// What the card can do with each format, as the card says, for the counts of samples beyond 1
/// and 4: asked for only where it can do at least what every card can with `features`. Without
/// that it would refuse textures that work, as a card that draws nothing says it can do nothing.
fn specific_formats(adapter: &wgpu::Adapter, features: wgpu::Features) -> wgpu::Features {
    let specific = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
    let at_least = FORMATS.iter().all(|format| {
        let every = format.guaranteed_format_features(features);
        let this = adapter.get_texture_format_features(*format);
        this.allowed_usages.contains(every.allowed_usages) && this.flags.contains(every.flags)
    });
    if adapter.features().contains(specific) && at_least {
        specific
    } else {
        wgpu::Features::empty()
    }
}

impl Gpu {
    /// Without a window.
    ///
    /// # Errors
    /// If there is no graphics card that works.
    pub async fn new() -> Result<Self, Error> {
        Self::open(instance(), None, |limits| limits).await
    }

    async fn open(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        limits: impl FnOnce(wgpu::Limits) -> wgpu::Limits,
    ) -> Result<Self, Error> {
        let options = wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        };
        let adapter = instance.request_adapter(&options).await.map_err(no_card)?;
        let name = adapter.get_info().name;
        // For the times of `Stats`, where the card has them, and for indirect draws that cover
        // several batches of instances.
        let features = adapter.features()
            & (wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::INDIRECT_FIRST_INSTANCE);
        let descriptor = wgpu::DeviceDescriptor {
            required_features: features | specific_formats(&adapter, features),
            // Little is enough, but a large screen needs large textures.
            required_limits: limits(
                wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()),
            ),
            ..Default::default()
        };
        let (device, queue) = adapter
            .request_device(&descriptor)
            .await
            .map_err(|e| Error(format!("the graphics card `{name}` can't be used: {e}")))?;
        let lost = Arc::new(OnceLock::new());
        let told = lost.clone();
        device.set_device_lost_callback(move |_, why| {
            let _ = told.set(why);
        });
        // Elsewhere wgpu panics. In a browser it only logs, and the picture would stay empty.
        #[cfg(target_arch = "wasm32")]
        {
            let told = lost.clone();
            device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
                let _ = told.set(e.to_string());
            }));
        }
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            lost,
        })
    }

    /// One that draws nothing, for the tests of a machine without a graphics card, such as CI's.
    /// wgpu still checks each call. Needs the feature `noop`.
    ///
    /// # Panics
    /// Never: wgpu always has this one.
    #[cfg(any(test, feature = "noop"))]
    #[must_use]
    pub fn noop() -> Self {
        Self::noop_with(None, |limits| limits)
    }

    /// As [`Gpu::new`], and as [`Gpu::noop`], with buffers of at most `bytes`, as a small card.
    #[cfg(test)]
    pub fn small(bytes: u64) -> [Result<Self, Error>; 2] {
        let limits = move |limits| wgpu::Limits {
            max_buffer_size: bytes,
            max_storage_buffer_binding_size: bytes,
            ..limits
        };
        [
            pollster::block_on(Self::open(instance(), None, limits)),
            Ok(Self::noop_with(None, limits)),
        ]
    }

    /// As [`Gpu::noop`], as a card without timestamps, such as many phones.
    #[cfg(any(test, feature = "noop"))]
    #[must_use]
    pub fn noop_without_timestamps() -> Self {
        Self::noop_with(Some(wgpu::Features::empty()), |limits| limits)
    }

    #[cfg(any(test, feature = "noop"))]
    fn noop_with(
        features: Option<wgpu::Features>,
        limits: impl FnOnce(wgpu::Limits) -> wgpu::Limits,
    ) -> Self {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::NOOP;
        descriptor.backend_options.noop = wgpu::NoopBackendOptions {
            enable: true,
            features,
            ..Default::default()
        };
        pollster::block_on(Self::open(wgpu::Instance::new(descriptor), None, limits))
            .expect("a noop device")
    }

    /// Whether the card can say how long its passes take, for [`Stats`](crate::Stats).
    #[must_use]
    pub fn has_timestamps(&self) -> bool {
        self.device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
    }

    /// Whether the card draws into each of `formats` with `samples` for each pixel. Every card
    /// can do 1 and 4, and others only with what [`specific_formats`] asks for.
    pub(crate) fn can_sample(&self, formats: &[wgpu::TextureFormat], samples: u32) -> bool {
        let specific = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        match samples {
            1 | 4 => true,
            _ if !self.device.features().contains(specific) => false,
            _ => formats.iter().all(|&format| {
                let flags = self.adapter.get_texture_format_features(format).flags;
                let resolves = flags.contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_RESOLVE);
                // Only colour resolves: the depth stays with its samples.
                flags.sample_count_supported(samples)
                    && (resolves || format.is_depth_stencil_format())
            }),
        }
    }

    /// The name of the graphics card.
    #[must_use]
    pub fn name(&self) -> String {
        self.adapter.get_info().name
    }

    /// Waits until everything is drawn. A browser can't wait.
    ///
    /// # Errors
    /// If the graphics card stopped working.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait(&self) -> Result<(), Error> {
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| Error(format!("the graphics card stopped: {e}")))?;
        self.check()
    }

    /// The most bytes that a buffer may have.
    pub(crate) fn most_bytes(&self) -> u64 {
        self.device.limits().max_buffer_size / 4 * 4
    }

    /// The most bytes that a buffer may have for a shader to read all of it.
    pub(crate) fn most_bound(&self) -> u64 {
        let bound = self.device.limits().max_storage_buffer_binding_size / 4 * 4;
        bound.min(self.most_bytes())
    }

    fn check(&self) -> Result<(), Error> {
        match self.lost.get() {
            Some(why) => Err(Error(format!("the graphics card stopped: {why}"))),
            None => Ok(()),
        }
    }
}

/// A function of its own, so that a test runs it also on a machine that has a graphics card.
fn no_card(why: impl std::fmt::Display) -> Error {
    no_card_in(cfg!(target_arch = "wasm32"), why)
}

/// Takes the target as a value, so that a native test checks the browser's words too (#536).
fn no_card_in(browser: bool, why: impl std::fmt::Display) -> Error {
    let needs = if browser {
        "WebGPU, and this browser doesn't offer it on this machine"
    } else {
        "Metal on a Mac, and Vulkan elsewhere"
    };
    Error(format!(
        "no graphics card found. Kepler needs {needs}.\n{why}"
    ))
}

fn is_srgb(format: &TextureFormat) -> bool {
    format.remove_srgb_suffix() != *format
}

/// One for the whole process. The Vulkan loader loads and unloads the drivers each time it makes
/// one, and two threads that do it at once can crash it, as Mesa's software Vulkan showed (#451).
#[cfg(not(target_arch = "wasm32"))]
fn instance() -> wgpu::Instance {
    static ONE: OnceLock<wgpu::Instance> = OnceLock::new();
    ONE.get_or_init(new_instance).clone()
}

/// A browser runs it on one thread.
#[cfg(target_arch = "wasm32")]
fn instance() -> wgpu::Instance {
    new_instance()
}

fn new_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle())
}

/// What to draw on. Get it from a [`Screen`] or a [`Canvas`].
pub struct Frame {
    pub(crate) view: wgpu::TextureView,
    pub(crate) size: [u32; 2],
    texture: Option<wgpu::SurfaceTexture>,
}

/// The inside of a window. `W` is a handle of it that can be cloned, such as an `Arc`.
pub struct Screen<W> {
    window: W,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// How we see the surface.
    format: TextureFormat,
}

impl<W: Into<wgpu::SurfaceTarget<'static>> + Clone> Screen<W> {
    /// Also finds the graphics card that the window is on. `size` is in pixels.
    ///
    /// # Errors
    /// If there is no graphics card that can draw in this window.
    pub async fn new(window: W, size: [u32; 2]) -> Result<(Gpu, Self), Error> {
        let instance = instance();
        let surface = surface(&instance, &window)?;
        let gpu = Gpu::open(instance, Some(&surface), |limits| limits).await?;
        let [width, height] = size.map(|s| s.max(1));
        let mut config = surface
            .get_default_config(&gpu.adapter, width, height)
            .ok_or_else(|| Error(format!("`{}` can't draw in a window", gpu.name())))?;
        // The shader gives linear light, and an sRGB format converts it. Every desktop has one. A
        // browser doesn't, but it lets us write to its own format as if it were one.
        let formats = surface.get_capabilities(&gpu.adapter).formats;
        if let Some(format) = formats.into_iter().find(is_srgb) {
            config.format = format;
        }
        let format = config.format.add_srgb_suffix();
        if format != config.format {
            config.view_formats.push(format);
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);
        let screen = Self {
            window,
            surface,
            config,
            format,
        };
        Ok((gpu, screen))
    }

    /// What a [`Renderer`](crate::Renderer) for this screen has to produce.
    #[must_use]
    pub fn format(&self) -> TextureFormat {
        self.format
    }

    /// Call it once before the first [`Frame::plain_view`].
    ///
    /// # Errors
    /// If the graphics card can't do it. Only a few old Vulkan drivers can't.
    pub fn allow_plain_view(&mut self, gpu: &Gpu) -> Result<(), Error> {
        let plain = self.config.format.remove_srgb_suffix();
        if plain == self.config.format {
            return Ok(());
        }
        let can = gpu.adapter.get_downlevel_capabilities().flags;
        if !can.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS) {
            return Err(Error(format!(
                "`{}` can't mix colors in a window as the UI needs it. A newer driver may help",
                gpu.name()
            )));
        }
        self.config.view_formats.push(plain);
        self.surface.configure(&gpu.device, &self.config);
        Ok(())
    }

    /// Call it when the window has a new size, in pixels. A minimized window has none, and keeps
    /// what it had.
    pub fn resize(&mut self, gpu: &Gpu, [width, height]: [u32; 2]) {
        if width > 0 && height > 0 {
            (self.config.width, self.config.height) = (width, height);
            self.surface.configure(&gpu.device, &self.config);
        }
    }

    /// `None` if nobody can see the window now. Try again later, not at once.
    ///
    /// # Errors
    /// If the graphics card stopped working.
    pub fn frame(&mut self, gpu: &Gpu) -> Result<Option<Frame>, Error> {
        gpu.check()?;
        // The second try is for a window that changed, for example because it moved to another
        // screen. If it changes all the time, the next frame may have more luck.
        for _ in 0..2 {
            match self.surface.get_current_texture() {
                CurrentSurfaceTexture::Success(texture) => {
                    return Ok(Some(Frame {
                        view: texture.texture.create_view(&wgpu::TextureViewDescriptor {
                            format: Some(self.format),
                            ..Default::default()
                        }),
                        size: [self.config.width, self.config.height],
                        texture: Some(texture),
                    }));
                }
                CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => {
                    return Ok(None);
                }
                // The old texture must go before a `configure`.
                CurrentSurfaceTexture::Suboptimal(texture) => drop(texture),
                CurrentSurfaceTexture::Outdated => {}
                CurrentSurfaceTexture::Lost => {
                    gpu.check()?;
                    self.surface = surface(&gpu.instance, &self.window)?;
                }
                CurrentSurfaceTexture::Validation => {
                    return Err(Error("the window can't be drawn to".into()));
                }
            }
            self.surface.configure(&gpu.device, &self.config);
        }
        Ok(None)
    }

    /// Shows a frame from [`frame`](Self::frame).
    pub fn show(&self, gpu: &Gpu, frame: Frame) {
        if let Some(texture) = frame.texture {
            gpu.queue.present(texture);
        }
    }
}

fn surface<W: Into<wgpu::SurfaceTarget<'static>> + Clone>(
    instance: &wgpu::Instance,
    window: &W,
) -> Result<wgpu::Surface<'static>, Error> {
    instance
        .create_surface(window.clone())
        .map_err(|e| Error(format!("can't draw in this window: {e}")))
}

/// A picture in memory, for a machine without a screen.
pub struct Canvas {
    texture: wgpu::Texture,
}

impl Canvas {
    pub const FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;

    /// # Panics
    /// If a side is zero, or more than the graphics card can do. All can do 2048.
    #[must_use]
    pub fn new(gpu: &Gpu, [width, height]: [u32; 2]) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("canvas"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: Self::FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::COPY_SRC
                | TextureUsages::TEXTURE_BINDING,
            view_formats: &[Self::FORMAT.remove_srgb_suffix()],
            texture_binding_view_dimension: None,
        });
        Self { texture }
    }

    #[must_use]
    pub fn frame(&self) -> Frame {
        Frame {
            view: self.texture.create_view(&Default::default()),
            size: [self.texture.width(), self.texture.height()],
            texture: None,
        }
    }

    /// Red, green, blue and alpha of each pixel, row by row from the top. A browser can't wait for it.
    ///
    /// # Errors
    /// If the graphics card stopped working.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read(&self, gpu: &Gpu) -> Result<Vec<u8>, Error> {
        let row = self.texture.width() * 4;
        let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("canvas copy"),
            size: u64::from(padded) * u64::from(self.texture.height()),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            self.texture.size(),
        );
        gpu.queue.submit([encoder.finish()]);
        // A failure shows in `get_mapped_range`.
        buffer.map_async(wgpu::MapMode::Read, .., |_| ());
        gpu.wait()?;
        let bytes = buffer
            .get_mapped_range(..)
            .map_err(|e| Error(format!("can't read the picture back: {e}")))?;
        let rows = bytes.chunks(padded as usize);
        Ok(rows.flat_map(|r| &r[..row as usize]).copied().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    /// Threads that made one each at once crashed the whole process in the Vulkan loader, with
    /// software Vulkan (#451). Opening devices to show it would fail on a driver that runs out of
    /// them (#490), so this checks that the threads share one.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn threads_that_ask_at_once_share_one_instance() {
        const THREADS: usize = 16;
        let start = Barrier::new(THREADS);
        let got: Vec<wgpu::Instance> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..THREADS)
                .map(|_| {
                    s.spawn(|| {
                        start.wait();
                        instance()
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(got.iter().all(|i| *i == got[0]));
        assert!(instance() == got[0]);
    }

    #[test]
    fn without_a_graphics_card_the_error_says_what_kepler_needs() {
        let e = no_card_in(false, "the driver said no").to_string();
        assert!(
            e.starts_with("no graphics card found. Kepler needs Metal"),
            "{e}"
        );
        assert!(e.ends_with("\nthe driver said no"), "{e}");
    }

    #[test]
    fn without_webgpu_the_error_names_the_browser() {
        let e = no_card_in(true, "no adapter").to_string();
        assert!(
            e.starts_with("no graphics card found. Kepler needs WebGPU"),
            "{e}"
        );
        assert!(e.ends_with("\nno adapter"), "{e}");
    }

    /// The same test binary runs on wasm32, where the browser's words are the right ones (#536).
    #[test]
    fn the_error_fits_the_target() {
        let browser = cfg!(target_arch = "wasm32");
        assert_eq!(
            no_card("why").to_string(),
            no_card_in(browser, "why").to_string()
        );
    }

    #[test]
    fn a_program_gets_the_wgpu_objects() {
        let gpu = Gpu::noop();
        let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4,
            usage: wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue().write_buffer(&buffer, 0, &[1, 2, 3, 4]);
        gpu.queue().submit([]);
        gpu.wait().unwrap();
    }
}
