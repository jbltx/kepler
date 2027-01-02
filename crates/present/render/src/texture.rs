//! The pictures of [`Figure`](crate::Figure)s on the graphics card, each sent once, the samplers
//! they are read with, and the rest of each figure's material.

use crate::{Alpha, Figure, Filter, Gpu, Sampling, Texture, Wrap};
use bytemuck::{Pod, Zeroable};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use wgpu::TextureFormat;

/// What a picture is for: the colors of the surface and of its own light are sRGB, the others
/// not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Color,
    Normal,
    /// Roughness in green and metalness in blue, as glTF has them.
    Surface,
    /// In red, how much light from all around reaches the surface.
    Occlusion,
    Emissive,
}

impl Kind {
    /// In the order of [`Pictures`].
    const ALL: [Self; 5] = [
        Self::Color,
        Self::Normal,
        Self::Surface,
        Self::Occlusion,
        Self::Emissive,
    ];

    /// The pixel of a figure without this picture: white for the colors, straight out for a
    /// normal, nothing occluded, and the figure's own roughness, metalness and light, which it
    /// multiplies.
    fn plain(self) -> [u8; 4] {
        match self {
            Self::Color | Self::Surface | Self::Occlusion | Self::Emissive => [255; 4],
            Self::Normal => [128, 128, 255, 255],
        }
    }

    fn format(self) -> TextureFormat {
        match self {
            Self::Color | Self::Emissive => TextureFormat::Rgba8UnormSrgb,
            Self::Normal | Self::Surface | Self::Occlusion => TextureFormat::Rgba8Unorm,
        }
    }
}

/// The pictures of a figure, one for each [`Kind`], by the address of their bytes.
pub(crate) type Pictures = [Option<usize>; 5];

/// How a picture is read between and beyond its pixels: the part of a [`Sampling`] that a sampler
/// does.
pub(crate) type Read = ([Wrap; 2], Filter, Filter, Option<Filter>);

pub(crate) fn read(s: &Sampling) -> Read {
    (s.wrap, s.magnify, s.minify, s.mipmaps)
}

/// The pictures of a figure and how each is read: what its group holds.
pub(crate) type Set = (Pictures, [Read; 5]);

/// A picture on the graphics card, and its bytes while somebody holds them.
type Sent = (Weak<[u8]>, wgpu::TextureView);

/// The rest of a figure's material, as the shader reads it. A thing has [`Look::PLAIN`].
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct Look {
    /// For each picture: `[a, b, c, set, d, e, f, strength]`, see [`Sampling`].
    pub maps: [[f32; 8]; 5],
    pub emissive: [f32; 3],
    pub opacity: f32,
    /// Below this alpha there is nothing. Below zero without a mask.
    pub cutoff: f32,
    /// 1 where alpha blends, 0 where the figure is opaque.
    pub blend: f32,
    pub pad: [f32; 2],
}

/// Apart by as much as every graphics card allows for an offset.
pub(crate) const LOOK_STRIDE: u64 = 256;
const _: () = assert!(size_of::<Look>() as u64 <= LOOK_STRIDE);

impl Look {
    pub const PLAIN: Self = Self {
        maps: [[1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0]; 5],
        emissive: [0.0; 3],
        opacity: 1.0,
        cutoff: -1.0,
        blend: 0.0,
        pad: [0.0; 2],
    };

    pub fn of(f: &Figure) -> Self {
        let s = &f.sampling;
        let map = |s: &Sampling| {
            let [a, b, c, d, e, g] = s.transform;
            [a, b, c, f32::from(s.set.min(1)), d, e, g, s.strength]
        };
        let finite = |x: f32| if x.is_finite() { x } else { 0.0 };
        Self {
            maps: [s.base_color, s.normal, s.surface, s.occlusion, s.emissive]
                .map(|s| map(&s).map(finite)),
            emissive: f.emissive.map(|x| finite(x).max(0.0)),
            opacity: finite(f.opacity).clamp(0.0, 1.0),
            cutoff: match f.alpha {
                Alpha::Mask { cutoff } => finite(cutoff),
                Alpha::Opaque | Alpha::Blend => -1.0,
            },
            blend: if f.alpha == Alpha::Blend { 1.0 } else { 0.0 },
            pad: [0.0; 2],
        }
    }
}

/// Sends each picture once and keeps it while somebody holds its bytes.
pub(crate) struct Textures {
    pub layout: wgpu::BindGroupLayout,
    samplers: BTreeMap<Read, wgpu::Sampler>,
    /// Holding a `Weak` keeps the address from being used for other bytes.
    sent: BTreeMap<(usize, Kind), Sent>,
    groups: BTreeMap<Set, wgpu::BindGroup>,
    /// One pixel of [`Kind::plain`] for each kind.
    plain: [wgpu::TextureView; 5],
    /// A [`Look`] for each thing and figure, [`LOOK_STRIDE`] apart.
    looks: wgpu::Buffer,
}

impl Textures {
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let picture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let look = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: true,
            min_binding_size: wgpu::BufferSize::new(size_of::<Look>() as u64),
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("textures"),
            entries: &[
                entry(0, picture),
                entry(1, picture),
                entry(2, sampler),
                entry(3, picture),
                entry(4, picture),
                entry(5, picture),
                entry(6, look),
                entry(7, sampler),
                entry(8, sampler),
                entry(9, sampler),
                entry(10, sampler),
            ],
        });
        let one = |kind: Kind| {
            let texture = Texture {
                size: [1, 1],
                rgba: kind.plain().into(),
            };
            upload(gpu, &texture, kind)
        };
        Self {
            layout,
            samplers: BTreeMap::new(),
            sent: BTreeMap::new(),
            groups: BTreeMap::new(),
            plain: Kind::ALL.map(one),
            looks: looks(device, 16),
        }
    }

    /// Sends the looks of a frame: [`Look::PLAIN`] first, for things, then one for each figure.
    /// [`Textures::offset`] gives where each is.
    pub fn write_looks<'f>(&mut self, gpu: &Gpu, figures: impl IntoIterator<Item = &'f Figure>) {
        let mut all = vec![Look::PLAIN];
        all.extend(figures.into_iter().map(Look::of));
        let count = all.len() as u64;
        if count * LOOK_STRIDE > self.looks.size() {
            let most = gpu.most_bytes() / LOOK_STRIDE;
            let count = (all.len().next_power_of_two() as u64).min(most);
            self.looks = looks(&gpu.device, count);
            // They name the buffer that went.
            self.groups.clear();
        }
        let mut bytes = vec![0; all.len() * LOOK_STRIDE as usize];
        for (look, at) in all.iter().zip(bytes.chunks_mut(LOOK_STRIDE as usize)) {
            at[..size_of::<Look>()].copy_from_slice(bytemuck::bytes_of(look));
        }
        gpu.queue.write_buffer(&self.looks, 0, &bytes);
    }

    /// Where the look of figure `i` of the frame is, or that of things with `None`.
    pub fn offset(i: Option<usize>) -> u32 {
        let slot = i.map_or(0, |i| i + 1) as u64;
        u32::try_from(slot * LOOK_STRIDE).expect("fewer figures than 2^24")
    }

    /// Sends these pictures, one of each [`Kind`], if they are new, and makes their group with the
    /// samplers of `sampling`. Each that is missing is plain. [`Textures::group`] gives the group.
    pub fn prepare(
        &mut self,
        gpu: &Gpu,
        pictures: [Option<&Texture>; 5],
        sampling: [&Sampling; 5],
    ) -> Set {
        let mut set: Pictures = [None; 5];
        for ((texture, kind), at) in pictures.into_iter().zip(Kind::ALL).zip(&mut set) {
            let Some(texture) = texture else { continue };
            let key = (address(&texture.rgba), kind);
            self.sent
                .entry(key)
                .or_insert_with(|| (Arc::downgrade(&texture.rgba), upload(gpu, texture, kind)));
            *at = Some(key.0);
        }
        let reads = sampling.map(read);
        for r in reads {
            self.samplers
                .entry(r)
                .or_insert_with(|| make_sampler(&gpu.device, r));
        }
        let key = (set, reads);
        if !self.groups.contains_key(&key) {
            let of = |i: usize| match set[i] {
                Some(at) => &self.sent[&(at, Kind::ALL[i])].1,
                None => &self.plain[i],
            };
            let picture = |binding, i| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(of(i)),
            };
            let sampler = |binding, i: usize| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::Sampler(&self.samplers[&reads[i]]),
            };
            let entries = [
                picture(0, 0),
                picture(1, 1),
                sampler(2, 0),
                picture(3, 2),
                picture(4, 3),
                picture(5, 4),
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.looks,
                        offset: 0,
                        size: wgpu::BufferSize::new(size_of::<Look>() as u64),
                    }),
                },
                sampler(7, 1),
                sampler(8, 2),
                sampler(9, 3),
                sampler(10, 4),
            ];
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("textures"),
                layout: &self.layout,
                entries: &entries,
            });
            self.groups.insert(key, group);
        }
        key
    }

    /// # Panics
    /// If [`Textures::prepare`] didn't make it, or [`Textures::forget_unused`] or
    /// [`Textures::write_looks`] dropped it since.
    pub fn group(&self, set: &Set) -> &wgpu::BindGroup {
        &self.groups[set]
    }

    /// Lets go of the pictures that nobody holds any more.
    pub fn forget_unused(&mut self) {
        self.sent.retain(|_, (bytes, _)| bytes.strong_count() > 0);
        let sent = &self.sent;
        let kept = |at: Option<usize>, kind| at.is_none_or(|at| sent.contains_key(&(at, kind)));
        self.groups
            .retain(|(set, _), _| set.iter().zip(Kind::ALL).all(|(&at, kind)| kept(at, kind)));
    }

    #[cfg(test)]
    pub fn count(&self) -> (usize, usize) {
        (self.sent.len(), self.groups.len())
    }

    #[cfg(test)]
    pub fn samplers(&self) -> usize {
        self.samplers.len()
    }
}

fn looks(device: &wgpu::Device, count: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("looks"),
        size: count * LOOK_STRIDE,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn make_sampler(device: &wgpu::Device, (wrap, magnify, minify, mipmaps): Read) -> wgpu::Sampler {
    let address = |w: Wrap| match w {
        Wrap::Repeat => wgpu::AddressMode::Repeat,
        Wrap::Mirror => wgpu::AddressMode::MirrorRepeat,
        Wrap::Clamp => wgpu::AddressMode::ClampToEdge,
    };
    let filter = |f: Filter| match f {
        Filter::Nearest => wgpu::FilterMode::Nearest,
        Filter::Linear => wgpu::FilterMode::Linear,
    };
    let mipmap = match mipmaps {
        Some(Filter::Linear) => wgpu::MipmapFilterMode::Linear,
        Some(Filter::Nearest) | None => wgpu::MipmapFilterMode::Nearest,
    };
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("textures"),
        address_mode_u: address(wrap[0]),
        address_mode_v: address(wrap[1]),
        mag_filter: filter(magnify),
        min_filter: filter(minify),
        mipmap_filter: mipmap,
        // Only the picture itself, not its smaller copies.
        lod_max_clamp: if mipmaps.is_none() { 0.0 } else { 32.0 },
        ..Default::default()
    })
}

fn address(bytes: &Arc<[u8]>) -> usize {
    Arc::as_ptr(bytes).cast::<u8>() as usize
}

/// With all its smaller copies.
fn upload(gpu: &Gpu, texture: &Texture, kind: Kind) -> wgpu::TextureView {
    let format = kind.format();
    let largest = gpu.device.limits().max_texture_dimension_2d;
    let srgb = format == TextureFormat::Rgba8UnormSrgb;
    let mut levels = mips(texture.size, &texture.rgba, srgb);
    // Too large for this graphics card: start with a smaller copy.
    while levels.len() > 1 && levels[0].0[0].max(levels[0].0[1]) > largest {
        levels.remove(0);
    }
    let [width, height] = levels[0].0;
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let count = u32::try_from(levels.len()).expect("fewer than 32 levels");
    let made = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("figure"),
        size,
        mip_level_count: count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    for (level, ([width, height], pixels)) in (0..).zip(&levels) {
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &made,
                mip_level: level,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(*height),
            },
            wgpu::Extent3d {
                width: *width,
                height: *height,
                depth_or_array_layers: 1,
            },
        );
    }
    made.create_view(&Default::default())
}

/// The picture, then each half as large down to one pixel, every pixel the average of the part of
/// the one before that it covers. A side of one pixel stays one. An odd side shares its middle
/// pixels between two, so that every pixel counts. `srgb` colours are averaged as light, which is
/// how the graphics card reads them, and alpha never is.
fn mips([width, height]: [u32; 2], rgba: &[u8], srgb: bool) -> Vec<([u32; 2], Vec<u8>)> {
    assert_eq!(
        rgba.len(),
        4 * width as usize * height as usize,
        "four bytes for each pixel"
    );
    let decode: [f32; 256] = std::array::from_fn(|c| {
        #[allow(clippy::cast_possible_truncation)] // Below 256.
        let byte = c as u8;
        if srgb {
            to_light(byte)
        } else {
            f32::from(byte) / 255.0
        }
    });
    let mut levels = vec![([width, height], rgba.to_vec())];
    loop {
        let ([w, h], pixels) = levels.last().expect("one at least");
        if *w == 1 && *h == 1 {
            return levels;
        }
        let (w, h) = (*w as usize, *h as usize);
        // As the graphics card counts them.
        let (half_w, half_h) = ((w / 2).max(1), (h / 2).max(1));
        let (columns, rows) = (covered(w, half_w), covered(h, half_h));
        #[allow(clippy::cast_precision_loss)] // Sides of a texture.
        let area = (w * h) as f32;
        let mut smaller = Vec::with_capacity(4 * half_w * half_h);
        for row in &rows {
            for column in &columns {
                let mut sum = [0.0f32; 4];
                for &(y, wy) in row {
                    for &(x, wx) in column {
                        let at = 4 * (y * w + x);
                        #[allow(clippy::cast_precision_loss)] // Small whole numbers.
                        let weight = (wx * wy) as f32;
                        for (channel, total) in sum.iter_mut().enumerate() {
                            let byte = pixels[at + channel];
                            let value = if channel == 3 {
                                f32::from(byte) / 255.0
                            } else {
                                decode[usize::from(byte)]
                            };
                            *total += weight * value;
                        }
                    }
                }
                for (channel, total) in sum.into_iter().enumerate() {
                    let value = total / area;
                    smaller.push(if srgb && channel != 3 {
                        from_light(value)
                    } else {
                        byte(value)
                    });
                }
            }
        }
        let size = [half_w, half_h].map(|n| u32::try_from(n).expect("smaller than before"));
        levels.push((size, smaller));
    }
}

/// For each of the `half` pixels of a side, the pixels of the `side` before that it covers, and by
/// how much: pixel `i` spans `i * half` to `(i + 1) * half`, and the new pixel `x` spans
/// `x * side` to `(x + 1) * side`, so the weights of each sum to `side`.
///
/// These coordinates reach `side * half`, past `u32::MAX` for a long, narrow texture, so they are
/// counted in `u64`: a `usize` overflows on wasm32. Each index and weight fits a side again.
fn covered(side: usize, half: usize) -> Vec<Vec<(usize, usize)>> {
    let wide = |n: usize| u64::try_from(n).expect("a side fits u64");
    let narrow = |n: u64| usize::try_from(n).expect("at most a side");
    let (side, half) = (wide(side), wide(half));
    (0..half)
        .map(|x| {
            let (from, to) = (x * side, (x + 1) * side);
            (from / half..to.div_ceil(half))
                .map(|i| {
                    (
                        narrow(i),
                        narrow(to.min((i + 1) * half) - from.max(i * half)),
                    )
                })
                .collect()
        })
        .collect()
}

/// The exact sRGB curve, as `Rgba8UnormSrgb` decodes it.
fn to_light(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn from_light(l: f32) -> u8 {
    let c = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    byte(c)
}

fn byte(v: f32) -> u8 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped to a byte.
    let b = (v * 255.0).round().clamp(0.0, 255.0) as u8;
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first mip of a 100 000 × 1 texture spans coordinates up to 5 000 000 000, past
    /// `u32::MAX`: in a 32-bit `usize`, as on wasm32, they overflowed.
    #[test]
    fn coverage_of_a_long_narrow_texture_spans_past_u32() {
        let (side, half): (usize, usize) = (100_000, 50_000);
        // Widened before the product: in `usize` it would overflow on the targets this guards.
        let span = u64::try_from(side).unwrap() * u64::try_from(half).unwrap();
        assert!(span > u64::from(u32::MAX));
        let columns = covered(side, half);
        assert_eq!(columns.len(), half);
        for (x, column) in columns.iter().enumerate() {
            assert_eq!(column, &[(2 * x, half), (2 * x + 1, half)]);
        }
        // Where the sides don't divide, a pixel is shared, and each weight still sums to a side.
        let columns = covered(99_999, 49_999);
        assert!(
            columns
                .iter()
                .all(|c| c.iter().map(|w| w.1).sum::<usize>() == 99_999)
        );
        assert_eq!(columns.last().map(|c| c.last().unwrap().0), Some(99_998));
    }

    #[test]
    fn each_level_is_half_the_one_before_down_to_one_pixel() {
        let pixels: Vec<u8> = (0..4 * 4 * 2).map(|i| (i * 8) as u8).collect();
        let levels = mips([4, 2], &pixels, false);
        let sizes: Vec<_> = levels.iter().map(|l| l.0).collect();
        assert_eq!(sizes, [[4, 2], [2, 1], [1, 1]]);
        assert!(
            levels
                .iter()
                .all(|([w, h], p)| p.len() == 4 * (w * h) as usize)
        );
        // The first pixel of the second level averages pixels 0, 1, 4 and 5 of the first.
        let first = |i: usize| u32::from(pixels[4 * i]);
        let average = (first(0) + first(1) + first(4) + first(5) + 2) / 4;
        assert_eq!(u32::from(levels[1].1[0]), average);
    }

    #[test]
    fn odd_sides_shrink_too() {
        let sizes: Vec<_> = mips([5, 3], &[200; 4 * 15], false)
            .into_iter()
            .map(|l| l.0)
            .collect();
        assert_eq!(sizes, [[5, 3], [2, 1], [1, 1]]);
        let one: Vec<_> = mips([1, 4], &[9; 16], false)
            .into_iter()
            .map(|l| l.0)
            .collect();
        assert_eq!(one, [[1, 4], [1, 2], [1, 1]]);
    }

    #[test]
    fn colours_are_averaged_as_light() {
        // Black and white side by side: half the light is a byte of 188, not 128.
        let pixels = [0, 0, 0, 255, 255, 255, 255, 255];
        let colour = mips([2, 1], &pixels, true);
        assert_eq!(colour[1].1, [188, 188, 188, 255]);
        // Alpha, and pictures that aren't colours, average their bytes.
        let other = mips([2, 1], &pixels, false);
        assert_eq!(other[1].1, [128, 128, 128, 255]);
    }

    #[test]
    fn the_last_column_and_row_of_an_odd_side_count() {
        // A white last column and row of a 3 by 3 picture, black elsewhere: 5 of 9 pixels.
        let mut pixels = vec![0u8; 4 * 9];
        for i in [2, 5, 6, 7, 8] {
            pixels[4 * i..4 * i + 4].copy_from_slice(&[255; 4]);
        }
        let levels = mips([3, 3], &pixels, false);
        assert_eq!(levels[1].0, [1, 1]);
        assert_eq!(levels[1].1, [142; 4]);
        // One white last column of three: a third, shared between the halves of a 3 by 1 row.
        let row = [0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255];
        assert_eq!(mips([3, 1], &row, false)[1].1, [85; 4]);
        // Of five, the middle pixel goes half to each side.
        let five: Vec<u8> = [0, 0, 255, 0, 0].iter().flat_map(|&v| [v; 4]).collect();
        let level = &mips([5, 1], &five, false)[1].1;
        assert_eq!(level, &[51, 51, 51, 51, 51, 51, 51, 51]);
    }
}
