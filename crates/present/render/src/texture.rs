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
            self.looks = looks(&gpu.device, all.len().next_power_of_two());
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

fn looks(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("looks"),
        size: count as u64 * LOOK_STRIDE,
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
    let mut levels = mips(texture.size, &texture.rgba);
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

/// The picture, then each half as large down to one pixel, every one the average of four of the
/// one before. A side of one pixel stays one.
fn mips([width, height]: [u32; 2], rgba: &[u8]) -> Vec<([u32; 2], Vec<u8>)> {
    assert_eq!(
        rgba.len(),
        4 * width as usize * height as usize,
        "four bytes for each pixel"
    );
    let mut levels = vec![([width, height], rgba.to_vec())];
    loop {
        let ([w, h], pixels) = levels.last().expect("one at least");
        if *w == 1 && *h == 1 {
            return levels;
        }
        let (w, h) = (*w as usize, *h as usize);
        // As the graphics card counts them.
        let (half_w, half_h) = ((w / 2).max(1), (h / 2).max(1));
        let mut smaller = Vec::with_capacity(4 * half_w * half_h);
        for y in 0..half_h {
            let rows = [(2 * y).min(h - 1), (2 * y + 1).min(h - 1)];
            for x in 0..half_w {
                let columns = [(2 * x).min(w - 1), (2 * x + 1).min(w - 1)];
                for channel in 0..4 {
                    let mut sum = 2u32;
                    for row in rows {
                        for column in columns {
                            sum += u32::from(pixels[4 * (row * w + column) + channel]);
                        }
                    }
                    #[allow(clippy::cast_possible_truncation)] // An average of bytes.
                    smaller.push((sum / 4) as u8);
                }
            }
        }
        let size = [half_w, half_h].map(|n| u32::try_from(n).expect("smaller than before"));
        levels.push((size, smaller));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_is_half_the_one_before_down_to_one_pixel() {
        let pixels: Vec<u8> = (0..4 * 4 * 2).map(|i| (i * 8) as u8).collect();
        let levels = mips([4, 2], &pixels);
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
        let sizes: Vec<_> = mips([5, 3], &[200; 4 * 15])
            .into_iter()
            .map(|l| l.0)
            .collect();
        assert_eq!(sizes, [[5, 3], [2, 1], [1, 1]]);
        let one: Vec<_> = mips([1, 4], &[9; 16]).into_iter().map(|l| l.0).collect();
        assert_eq!(one, [[1, 4], [1, 2], [1, 1]]);
    }
}
