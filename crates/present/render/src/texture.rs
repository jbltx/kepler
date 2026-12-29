//! The pictures of [`Figure`](crate::Figure)s on the graphics card, each sent once.

use crate::{Gpu, Texture};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use wgpu::TextureFormat;

/// What a picture is for: its colors are sRGB, those of the others are not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Color,
    Normal,
    /// Roughness in green and metalness in blue, as glTF has them.
    Surface,
}

impl Kind {
    /// In the order of the bindings of the shader.
    const ALL: [Self; 3] = [Self::Color, Self::Normal, Self::Surface];

    /// The pixel of a figure without this picture: white for the color, straight out for a
    /// normal, and the figure's own roughness and metalness, which it multiplies.
    fn plain(self) -> [u8; 4] {
        match self {
            Self::Color | Self::Surface => [255; 4],
            Self::Normal => [128, 128, 255, 255],
        }
    }

    fn format(self) -> TextureFormat {
        match self {
            Self::Color => TextureFormat::Rgba8UnormSrgb,
            Self::Normal | Self::Surface => TextureFormat::Rgba8Unorm,
        }
    }
}

/// The pictures of a figure, one for each [`Kind`], by the address of their bytes.
pub(crate) type Pictures = [Option<usize>; 3];

/// A picture on the graphics card, and its bytes while somebody holds them.
type Sent = (Weak<[u8]>, wgpu::TextureView);

/// Sends each picture once and keeps it while somebody holds its bytes.
pub(crate) struct Textures {
    pub layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Holding a `Weak` keeps the address from being used for other bytes.
    sent: BTreeMap<(usize, Kind), Sent>,
    groups: BTreeMap<Pictures, wgpu::BindGroup>,
    /// One pixel of [`Kind::plain`] for each kind.
    plain: [wgpu::TextureView; 3],
}

impl Textures {
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let picture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("textures"),
            entries: &[
                entry(0, picture),
                entry(1, picture),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(3, picture),
            ],
        });
        // glTF repeats by default, and each picture here has smaller copies.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("textures"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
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
            sampler,
            sent: BTreeMap::new(),
            groups: BTreeMap::new(),
            plain: Kind::ALL.map(one),
        }
    }

    /// Sends these pictures, one of each [`Kind`], if they are new, and makes their group. Each
    /// that is missing is plain. [`Textures::group`] gives the group.
    pub fn prepare(&mut self, gpu: &Gpu, pictures: [Option<&Texture>; 3]) -> Pictures {
        let mut view = |texture: Option<&Texture>, kind| -> Option<usize> {
            let texture = texture?;
            let key = (address(&texture.rgba), kind);
            self.sent
                .entry(key)
                .or_insert_with(|| (Arc::downgrade(&texture.rgba), upload(gpu, texture, kind)));
            Some(key.0)
        };
        let [color, normal, surface] = pictures;
        let set = [
            view(color, Kind::Color),
            view(normal, Kind::Normal),
            view(surface, Kind::Surface),
        ];
        if !self.groups.contains_key(&set) {
            let of = |i: usize| match set[i] {
                Some(at) => &self.sent[&(at, Kind::ALL[i])].1,
                None => &self.plain[i],
            };
            let picture = |binding, i| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(of(i)),
            };
            let entries = [
                picture(0, 0),
                picture(1, 1),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                picture(3, 2),
            ];
            let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("textures"),
                layout: &self.layout,
                entries: &entries,
            });
            self.groups.insert(set, group);
        }
        set
    }

    /// # Panics
    /// If [`Textures::prepare`] didn't make it, or [`Textures::forget_unused`] dropped it since.
    pub fn group(&self, set: Pictures) -> &wgpu::BindGroup {
        &self.groups[&set]
    }

    /// Lets go of the pictures that nobody holds any more.
    pub fn forget_unused(&mut self) {
        self.sent.retain(|_, (bytes, _)| bytes.strong_count() > 0);
        let sent = &self.sent;
        let kept = |at: Option<usize>, kind| at.is_none_or(|at| sent.contains_key(&(at, kind)));
        self.groups
            .retain(|set, _| set.iter().zip(Kind::ALL).all(|(&at, kind)| kept(at, kind)));
    }

    #[cfg(test)]
    pub fn count(&self) -> (usize, usize) {
        (self.sent.len(), self.groups.len())
    }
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
