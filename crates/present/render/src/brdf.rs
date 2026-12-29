//! How a surface gives back light: the GGX model of `brdf.wgsl`, the same in Rust.
//!
//! The shader is what draws. This copy is what the tests measure: that the shine keeps energy (a
//! white furnace), that light and eye can trade places (reciprocity), and that the shader computes
//! the same numbers. It also makes tables of the model on the processor, such as the split-sum
//! table that filtering an environment needs, see [`directional_albedo`].
//!
//! The model is glTF's metallic-roughness one: GGX microfacets with the height-correlated Smith
//! term and Schlick's Fresnel for the shine, Lambert for the light that enters the surface and
//! comes out again. glTF takes `F(v·h)` from that diffuse light, which makes up to a fifth more light
//! than comes in, at a flat angle on a smooth surface. Here the diffuse light is what the shine
//! leaves on the way in and on the way out instead, as Kelemen and Szirmay-Kalos have it (2001):
//! `(1 - E(n·v)) (1 - E(n·l)) / (1 - E_avg)`, where `E` is the shine of the surface in a white
//! furnace. That keeps energy and reciprocity.

use kepler_math::Vec3;
use std::f32::consts::PI;

/// What a surface that isn't metal reflects straight back: that of an index of 1.5.
pub const DIELECTRIC: f32 = 0.04;
/// The least roughness the model uses. Smoother has a shine too small for a pixel.
pub const SMOOTHEST: f32 = 0.045;

/// A point of a surface, as the shader sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// Of length one.
    pub normal: Vec3,
    /// Linear light, not sRGB.
    pub color: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
}

/// The `alpha` of GGX: the square of the roughness, which glTF calls perceptual.
#[must_use]
pub fn alpha(roughness: f32) -> f32 {
    let r = roughness.clamp(SMOOTHEST, 1.0);
    r * r
}

/// The density of microfacets that face along a direction with this cosine to the normal. Over
/// the hemisphere, times that cosine, it sums to 1.
#[must_use]
pub fn distribution(alpha: f32, nh: f32) -> f32 {
    let a2 = alpha * alpha;
    let d = nh * nh * (a2 - 1.0) + 1.0;
    a2 / (PI * d * d)
}

/// Smith's Λ: how much of the surface hides itself, seen at this cosine to the normal. The
/// shadowing terms are made of it.
#[must_use]
pub fn lambda(alpha: f32, cos: f32) -> f32 {
    let c2 = cos * cos;
    0.5 * ((1.0 + alpha * alpha * (1.0 - c2) / c2).sqrt() - 1.0)
}

/// The height-correlated Smith term `1 / (1 + Λ(v) + Λ(l))`, over `4 n·v n·l`.
#[must_use]
pub fn visibility(alpha: f32, nv: f32, nl: f32) -> f32 {
    let a2 = alpha * alpha;
    let v = nl * (nv * nv * (1.0 - a2) + a2).sqrt();
    let l = nv * (nl * nl * (1.0 - a2) + a2).sqrt();
    0.5 / (v + l).max(1e-7)
}

/// Schlick's: what a surface reflects at an angle, from `f0`, what it reflects straight back.
#[must_use]
pub fn fresnel(f0: f32, vh: f32) -> f32 {
    let m = 1.0 - vh.clamp(0.0, 1.0);
    let m2 = m * m;
    f0 + (1.0 - f0) * (m2 * m2 * m)
}

/// What a surface reflects straight back, for each colour.
#[must_use]
pub fn reflectance(s: &Surface) -> [f32; 3] {
    s.color.map(|c| DIELECTRIC + (c - DIELECTRIC) * s.metalness)
}

/// The BRDF times n·l: the light that leaves towards `to_eye` for each unit of light that comes
/// from `to_light` straight on. Both of length one.
#[must_use]
pub fn reflected(s: &Surface, to_eye: Vec3, to_light: Vec3) -> [f32; 3] {
    let nl = s.normal.dot(to_light);
    if nl <= 0.0 {
        return [0.0; 3];
    }
    let nv = s.normal.dot(to_eye).max(1e-4);
    let h = (to_eye + to_light).normalized().unwrap_or(s.normal);
    let nh = s.normal.dot(h).max(0.0);
    let vh = to_eye.dot(h).max(0.0);
    let a = alpha(s.roughness);
    let lobe = distribution(a, nh) * visibility(a, nv, nl);
    let entered = diffuse(s.roughness, nv, nl) * (1.0 - s.metalness);
    let f0 = reflectance(s);
    std::array::from_fn(|i| (fresnel(f0[i], vh) * lobe + entered * s.color[i] / PI) * nl)
}

/// How much of the light that comes from `nl` enters a surface that isn't metal and comes out
/// towards `nv`: what its shine leaves, on the way in and out. Times the colour over π, it is the
/// diffuse BRDF.
#[must_use]
pub fn diffuse(roughness: f32, nv: f32, nl: f32) -> f32 {
    let shine = |cos: f32| {
        let [scale, bias] = split_sum(roughness, cos);
        DIELECTRIC * scale + bias
    };
    (1.0 - shine(nv)) * (1.0 - shine(nl)) / (1.0 - shine_on_average(roughness))
}

/// The shine of a surface that isn't metal in a white furnace, on average over the light that
/// comes from all around: `2 ∫ E(μ) μ dμ`, with `E` as [`split_sum`] reads it, between its places
/// too.
#[must_use]
pub fn shine_on_average(roughness: f32) -> f32 {
    #[allow(clippy::cast_precision_loss)] // A small number.
    let last = (SPLIT_SUM_SIDE - 1) as f32;
    let at = roughness.clamp(0.0, 1.0) * last;
    let low = at.floor().min(last - 1.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Inside the table.
    let row = low as usize;
    SHINE_AVERAGES[row] + (SHINE_AVERAGES[row + 1] - SHINE_AVERAGES[row]) * (at - low)
}

/// [`shine_on_average`] at each row of [`SPLIT_SUM`].
const SHINE_AVERAGES: [f32; SPLIT_SUM_SIDE] = row_averages();

/// Between two places of a row `E` is a line, so the integral is exact.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)] // Small numbers.
const fn row_averages() -> [f32; SPLIT_SUM_SIDE] {
    let step = 1.0 / (SPLIT_SUM_SIDE - 1) as f64;
    let mut averages = [0.0; SPLIT_SUM_SIDE];
    let mut row = 0;
    while row < SPLIT_SUM_SIDE {
        let mut sum = 0.0;
        let mut i = 0;
        while i + 1 < SPLIT_SUM_SIDE {
            let start = dielectric_cell(SPLIT_SUM[row][i]);
            let slope = dielectric_cell(SPLIT_SUM[row][i + 1]) - start;
            let from = i as f64 * step;
            // ∫ from 0 to 1 of (start + slope t) (from + step t) step dt.
            sum += step * (start * from + (start * step + slope * from) / 2.0 + slope * step / 3.0);
            i += 1;
        }
        averages[row] = (2.0 * sum) as f32;
        row += 1;
    }
    averages
}

/// The shine of a surface that isn't metal at one place of [`SPLIT_SUM`].
const fn dielectric_cell([scale, bias]: [f32; 2]) -> f64 {
    (DIELECTRIC * scale + bias) as f64
}

/// How many rows and columns [`SPLIT_SUM`] has.
pub const SPLIT_SUM_SIDE: usize = 16;

/// [`directional_albedo`] at roughness `row / 15` and n·v `column / 15`, made once. The shader
/// has the same, see [`wgsl`]. A test checks it against the integral.
#[rustfmt::skip]
#[allow(clippy::approx_constant)] // Integrals, which can be near a famous number.
pub const SPLIT_SUM: [[[f32; 2]; SPLIT_SUM_SIDE]; SPLIT_SUM_SIDE] = [
    [[0.03394, 0.93947], [0.29230, 0.70696], [0.51120, 0.48868], [0.67235, 0.32760], [0.78791, 0.21206], [0.86829, 0.13169], [0.92222, 0.07777], [0.95683, 0.04316], [0.97785, 0.02214], [0.98975, 0.01025], [0.99588, 0.00412], [0.99865, 0.00135], [0.99968, 0.00032], [0.99996, 0.00004], [1.00000, 0.00000], [1.00000, 0.00000]],
    [[0.07124, 0.90736], [0.29423, 0.70273], [0.51172, 0.48745], [0.67243, 0.32714], [0.78784, 0.21193], [0.86822, 0.13170], [0.92214, 0.07780], [0.95677, 0.04320], [0.97781, 0.02217], [0.98972, 0.01026], [0.99586, 0.00413], [0.99864, 0.00136], [0.99967, 0.00032], [0.99995, 0.00004], [1.00000, 0.00000], [1.00000, 0.00000]],
    [[0.22026, 0.76174], [0.31742, 0.64081], [0.51872, 0.46955], [0.67419, 0.32052], [0.78747, 0.20950], [0.86700, 0.13102], [0.92073, 0.07787], [0.95544, 0.04350], [0.97670, 0.02249], [0.98889, 0.01052], [0.99521, 0.00428], [0.99812, 0.00144], [0.99929, 0.00036], [0.99986, 0.00006], [0.99997, 0.00000], [1.00000, 0.00000]],
    [[0.37127, 0.61132], [0.38187, 0.51533], [0.53643, 0.41315], [0.67738, 0.29696], [0.78511, 0.19996], [0.86261, 0.12772], [0.91594, 0.07729], [0.95100, 0.04397], [0.97290, 0.02320], [0.98575, 0.01113], [0.99269, 0.00471], [0.99614, 0.00168], [0.99764, 0.00047], [0.99821, 0.00009], [0.99823, 0.00001], [0.99802, 0.00000]],
    [[0.50410, 0.47871], [0.48345, 0.40095], [0.57262, 0.33062], [0.68291, 0.25209], [0.77834, 0.17840], [0.85149, 0.11857], [0.90396, 0.07428], [0.93975, 0.04370], [0.96292, 0.02392], [0.97711, 0.01199], [0.98514, 0.00538], [0.98908, 0.00209], [0.99171, 0.00067], [0.99315, 0.00017], [0.99393, 0.00003], [0.99388, 0.00000]],
    [[0.61310, 0.36980], [0.58828, 0.30866], [0.62757, 0.25328], [0.69762, 0.19892], [0.77036, 0.14724], [0.83293, 0.10257], [0.88155, 0.06728], [0.91671, 0.04146], [0.94115, 0.02384], [0.95823, 0.01266], [0.96913, 0.00610], [0.97572, 0.00260], [0.97963, 0.00095], [0.98233, 0.00029], [0.98407, 0.00007], [0.98539, 0.00001]],
    [[0.69872, 0.28422], [0.67525, 0.23524], [0.68567, 0.19132], [0.72062, 0.15131], [0.76559, 0.11488], [0.81021, 0.08306], [0.85052, 0.05693], [0.88404, 0.03683], [0.90936, 0.02235], [0.92765, 0.01261], [0.94110, 0.00653], [0.95026, 0.00304], [0.95682, 0.00124], [0.96148, 0.00043], [0.96497, 0.00011], [0.96770, 0.00001]],
    [[0.76411, 0.21886], [0.73936, 0.17863], [0.73260, 0.14390], [0.74216, 0.11357], [0.76285, 0.08708], [0.79142, 0.06437], [0.81971, 0.04557], [0.84514, 0.03071], [0.86739, 0.01957], [0.88542, 0.01168], [0.89978, 0.00646], [0.91108, 0.00326], [0.91992, 0.00146], [0.92688, 0.00055], [0.93250, 0.00016], [0.93715, 0.00002]],
    [[0.81312, 0.16985], [0.78262, 0.13607], [0.76304, 0.10839], [0.75577, 0.08504], [0.76217, 0.06530], [0.77382, 0.04878], [0.78875, 0.03523], [0.80459, 0.02444], [0.82012, 0.01617], [0.83446, 0.01011], [0.84723, 0.00591], [0.85835, 0.00318], [0.86797, 0.00153], [0.87629, 0.00063], [0.88355, 0.00020], [0.88992, 0.00003]],
    [[0.84947, 0.13350], [0.80902, 0.10453], [0.77793, 0.08214], [0.76179, 0.06389], [0.75490, 0.04891], [0.75401, 0.03665], [0.75715, 0.02674], [0.76295, 0.01889], [0.77028, 0.01282], [0.77840, 0.00830], [0.78674, 0.00507], [0.79498, 0.00287], [0.80294, 0.00147], [0.81052, 0.00065], [0.81770, 0.00023], [0.82449, 0.00004]],
    [[0.87627, 0.10667], [0.82239, 0.08128], [0.78060, 0.06285], [0.75684, 0.04835], [0.74004, 0.03677], [0.72912, 0.02751], [0.72251, 0.02015], [0.71920, 0.01437], [0.71831, 0.00992], [0.71923, 0.00657], [0.72147, 0.00414], [0.72469, 0.00244], [0.72862, 0.00132], [0.73306, 0.00062], [0.73786, 0.00023], [0.74291, 0.00005]],
    [[0.89602, 0.08690], [0.82590, 0.06412], [0.77569, 0.04866], [0.74213, 0.03694], [0.71722, 0.02784], [0.69811, 0.02072], [0.68347, 0.01516], [0.67232, 0.01086], [0.66394, 0.00756], [0.65781, 0.00509], [0.65354, 0.00327], [0.65079, 0.00199], [0.64933, 0.00111], [0.64893, 0.00055], [0.64944, 0.00022], [0.65071, 0.00005]],
    [[0.91060, 0.07230], [0.82204, 0.05136], [0.76270, 0.03816], [0.72039, 0.02853], [0.68769, 0.02125], [0.66141, 0.01570], [0.63991, 0.01144], [0.62210, 0.00819], [0.60727, 0.00573], [0.59489, 0.00389], [0.58458, 0.00254], [0.57602, 0.00157], [0.56898, 0.00090], [0.56326, 0.00046], [0.55868, 0.00019], [0.55512, 0.00005]],
    [[0.92141, 0.06145], [0.81282, 0.04180], [0.74352, 0.03033], [0.69294, 0.02228], [0.65296, 0.01638], [0.62023, 0.01198], [0.59276, 0.00867], [0.56934, 0.00619], [0.54914, 0.00433], [0.53158, 0.00295], [0.51623, 0.00194], [0.50274, 0.00122], [0.49087, 0.00072], [0.48040, 0.00038], [0.47117, 0.00017], [0.46302, 0.00004]],
    [[0.92947, 0.05335], [0.79998, 0.03454], [0.72063, 0.02441], [0.66155, 0.01759], [0.61474, 0.01274], [0.57615, 0.00921], [0.54353, 0.00661], [0.51545, 0.00469], [0.49096, 0.00328], [0.46937, 0.00223], [0.45018, 0.00148], [0.43300, 0.00094], [0.41755, 0.00056], [0.40359, 0.00030], [0.39091, 0.00014], [0.37938, 0.00004]],
    [[0.93553, 0.04724], [0.78571, 0.02895], [0.69476, 0.01988], [0.62762, 0.01403], [0.57449, 0.01000], [0.53077, 0.00714], [0.49382, 0.00508], [0.46203, 0.00358], [0.43429, 0.00249], [0.40981, 0.00169], [0.38802, 0.00112], [0.36847, 0.00071], [0.35083, 0.00043], [0.33481, 0.00024], [0.32020, 0.00011], [0.30682, 0.00003]],
];

/// [`SPLIT_SUM`] between its places, as the shader reads it: what reflectance scales and what it
/// adds to the shine of light from all around.
#[must_use]
pub fn split_sum(roughness: f32, nv: f32) -> [f32; 2] {
    #[allow(clippy::cast_precision_loss)] // A small number.
    let last = (SPLIT_SUM_SIDE - 1) as f32;
    let place = |x: f32| {
        let at = x.clamp(0.0, 1.0) * last;
        let low = at.floor().min(last - 1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Inside the table.
        (low as usize, at - low)
    };
    let ((row, down), (column, across)) = (place(roughness), place(nv));
    let at = |r: usize, c: usize, i: usize| SPLIT_SUM[r][c][i];
    std::array::from_fn(|i| {
        let top = at(row, column, i) + (at(row, column + 1, i) - at(row, column, i)) * across;
        let bottom =
            at(row + 1, column, i) + (at(row + 1, column + 1, i) - at(row + 1, column, i)) * across;
        top + (bottom - top) * down
    })
}

/// The tables for a shader, which `brdf.wgsl` needs before it: a read-only storage buffer
/// `brdf_tables` at `@group(group) @binding(binding)`, with [`SPLIT_SUM`] as `cells`,
/// `SPLIT_SUM_SIDE` × `SPLIT_SUM_SIDE` `vec2f` row after row, [`shine_on_average`] at each row
/// as `averages`, and [`LTC`](crate::area::LTC) for area lights as `ltc`, `vec4f` row after row.
/// [`tables`] makes the buffer, and [`TABLES`] is its type in a layout.
///
/// Not an array in the shader's code: as `var<private>`, each pixel fills its own copy, which
/// made the scene pass twenty times slower on Apple's GPUs. As a `const`, naga copies it at each
/// index.
#[must_use]
pub fn wgsl(group: u32, binding: u32) -> String {
    let n = SPLIT_SUM_SIDE;
    let ltc = crate::area::LTC_SIDE;
    format!(
        "const SPLIT_SUM_SIDE: u32 = {n}u;\n\
         struct BrdfTables {{\n    cells: array<vec2f, {}>,\n    averages: array<f32, {n}>,\n    \
         ltc: array<vec4f, {}>,\n}}\n\
         @group({group}) @binding({binding}) var<storage, read> brdf_tables: BrdfTables;\n",
        n * n,
        ltc * ltc
    )
}

/// What the buffer of [`wgsl`] holds: [`SPLIT_SUM`], the averages of its rows, then
/// [`LTC`](crate::area::LTC).
#[must_use]
pub fn table_bytes() -> Vec<u8> {
    let mut bytes = bytemuck::cast_slice::<_, u8>(&SPLIT_SUM).to_vec();
    bytes.extend_from_slice(bytemuck::cast_slice(&SHINE_AVERAGES));
    bytes.extend_from_slice(&crate::area::table_bytes());
    bytes
}

/// The buffer of [`wgsl`], filled.
#[must_use]
pub fn tables(device: &wgpu::Device) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("brdf tables"),
        contents: &table_bytes(),
        usage: wgpu::BufferUsages::STORAGE,
    })
}

/// The type of the buffer of [`wgsl`] in a bind group layout.
pub const TABLES: wgpu::BindingType = wgpu::BindingType::Buffer {
    ty: wgpu::BufferBindingType::Storage { read_only: true },
    has_dynamic_offset: false,
    min_binding_size: None,
};

/// The split-sum table at one place, integrated: the shine of a surface of `roughness`, seen at
/// `nv`, lit by white light from all around, is `f0 * scale + bias`. Gives `[scale, bias]`.
///
/// It takes a few hundred thousand steps, so make a table once rather than call it for each
/// pixel.
#[must_use]
pub fn directional_albedo(roughness: f32, nv: f32) -> [f32; 2] {
    integrate(roughness, nv, 512, 128)
}

/// Facets as GGX spreads them, `up` × `around`, in even steps of how likely each is: the steps are
/// dense where the lobe is and none is wasted, however sharp it is.
fn integrate(roughness: f32, nv: f32, up: u32, around: u32) -> [f32; 2] {
    let nv = nv.clamp(1e-4, 1.0);
    let a = alpha(roughness);
    let v = Vec3::new((1.0 - nv * nv).sqrt(), 0.0, nv);
    let (mut scale, mut bias) = (0.0_f64, 0.0_f64);
    for i in 0..up {
        let u = (f64::from(i) + 0.5) / f64::from(up);
        // The inverse of the distribution of θ under GGX.
        let cos2 = (1.0 - u) / (1.0 + (f64::from(a * a) - 1.0) * u);
        #[allow(clippy::cast_possible_truncation)] // Precise enough for a cosine.
        let nh = cos2.sqrt() as f32;
        let sin = (1.0 - nh * nh).max(0.0).sqrt();
        for j in 0..around {
            #[allow(clippy::cast_precision_loss)] // Small numbers.
            let phi = (j as f32 + 0.5) / around as f32 * 2.0 * PI;
            let h = Vec3::new(sin * phi.cos(), sin * phi.sin(), nh);
            let vh = v.dot(h);
            let l = h * (2.0 * vh) - v;
            if l.z <= 0.0 || vh <= 0.0 {
                continue;
            }
            // The BRDF times n·l over how likely this light is: D cancels.
            let weight = f64::from(visibility(a, nv, l.z) * 4.0 * l.z * vh / nh);
            let edge = f64::from(fresnel(0.0, vh));
            scale += (1.0 - edge) * weight;
            bias += edge * weight;
        }
    }
    let count = f64::from(up * around);
    #[allow(clippy::cast_possible_truncation)] // Between 0 and 1.
    [(scale / count) as f32, (bias / count) as f32]
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUGHNESS: [f32; 6] = [SMOOTHEST, 0.1, 0.25, 0.5, 0.75, 1.0];
    const VIEWS: [f32; 5] = [1.0, 0.8, 0.5, 0.25, 0.1];

    /// A direction at `cos` to Z, turned by `phi` around it.
    fn at(cos: f32, phi: f32) -> Vec3 {
        let sin = (1.0 - cos * cos).max(0.0).sqrt();
        Vec3::new(sin * phi.cos(), sin * phi.sin(), cos)
    }

    /// The sum of `f(direction)` over the hemisphere around Z, by plain steps that know nothing of
    /// GGX. θ goes as the cube of the step, so that steps are fine near the normal where a sharp
    /// lobe is.
    fn hemisphere(up: u32, around: u32, f: impl Fn(Vec3) -> f64) -> f64 {
        let quarter = f64::from(PI) / 2.0;
        let mut sum = 0.0;
        for i in 0..up {
            let t = (f64::from(i) + 0.5) / f64::from(up);
            let theta = quarter * t * t * t;
            let d_theta = quarter * 3.0 * t * t / f64::from(up);
            #[allow(clippy::cast_possible_truncation)]
            let cos = theta.cos() as f32;
            let ring = theta.sin() * d_theta * f64::from(2.0 * PI) / f64::from(around);
            for j in 0..around {
                #[allow(clippy::cast_precision_loss)]
                let phi = (j as f32 + 0.5) / around as f32 * 2.0 * PI;
                sum += f(at(cos, phi)) * ring;
            }
        }
        sum
    }

    #[test]
    fn the_facets_cover_the_surface_once() {
        // ∫ D(h) n·h dh = 1: the facets, seen from above, are as large as the surface.
        for roughness in ROUGHNESS {
            let a = alpha(roughness);
            let area = hemisphere(20_000, 1, |h| f64::from(distribution(a, h.z) * h.z));
            // Sums in f32 near n·h = 1 lose a few parts in a thousand for the smoothest.
            assert!((area - 1.0).abs() < 4e-3, "roughness {roughness}: {area}");
        }
    }

    /// The weak white furnace of Heitz, "Understanding the Masking-Shadowing Function" (2014):
    /// the facets that one sees, by how much one sees of each, add up to what one sees of the
    /// surface. Holds only if Λ belongs to this D, so it checks the shadowing too.
    #[test]
    fn what_one_sees_of_the_facets_is_the_surface_a_weak_white_furnace() {
        for roughness in ROUGHNESS {
            let a = alpha(roughness);
            for nv in VIEWS {
                let v = at(nv, 0.3);
                let masking = 1.0 / (1.0 + lambda(a, nv));
                let seen = hemisphere(4000, 256, |h| {
                    f64::from(masking * distribution(a, h.z) * v.dot(h).max(0.0) / nv)
                });
                assert!(
                    (seen - 1.0).abs() < 4e-3,
                    "roughness {roughness}, n·v {nv}: {seen}"
                );
            }
        }
    }

    /// The light a white mirror of microfacets gives back, of all that comes from all around.
    fn white_furnace(roughness: f32, nv: f32) -> f64 {
        let s = Surface {
            normal: Vec3::Z,
            color: [1.0; 3],
            roughness,
            metalness: 1.0,
        };
        furnace(&s, nv)
    }

    /// The red light that `s` gives back, seen at `nv`, of white light from all around.
    fn furnace(s: &Surface, nv: f32) -> f64 {
        let v = at(nv, 0.0);
        // Over the half vectors, where the lobe is sharp, and to the light from there: the light
        // takes 4 v·h as much of the sphere as the half vector.
        hemisphere(2000, 128, |h| {
            let vh = v.dot(h);
            let l = h * (2.0 * vh) - v;
            if vh <= 0.0 || l.z <= 0.0 {
                return 0.0;
            }
            f64::from(reflected(s, v, l)[0] * 4.0 * vh)
        })
    }

    /// The specular lobe alone in a white furnace: it never makes light, and a smooth one loses
    /// next to none. A rough one loses some, the light that would bounce between the facets: that
    /// is what the model leaves out. It loses most when roughest and seen straight on, see
    /// [`the_roughest_shine_seen_straight_on_keeps_one_minus_ln_2`].
    #[test]
    fn the_shine_of_a_white_metal_keeps_its_energy_in_a_white_furnace() {
        let least = 1.0 - 2.0_f64.ln() - 2e-3;
        for nv in VIEWS {
            let mut before = f64::INFINITY;
            for roughness in ROUGHNESS {
                let kept = white_furnace(roughness, nv);
                let at = format!("roughness {roughness}, n·v {nv}: {kept}");
                assert!(kept <= 1.0 + 4e-3, "{at}");
                assert!(kept >= least, "{at}");
                assert!(roughness > 0.1 || kept >= 0.99, "{at}");
                // Rougher loses more, but for sums in f32 near the smoothest.
                assert!(kept <= before + 4e-3, "{at}");
                before = kept;
            }
        }
    }

    /// With α = 1, D is 1/π everywhere and, seen straight on, the shine keeps ∫ μ / (1 + μ) dμ
    /// = 1 - ln 2 of the light, see Kulla and Conty, "Revisiting Physically Based Shading at
    /// Imageworks" (2017).
    #[test]
    fn the_roughest_shine_seen_straight_on_keeps_one_minus_ln_2() {
        let kept = white_furnace(1.0, 1.0);
        assert!((kept - (1.0 - 2.0_f64.ln())).abs() < 1e-3, "{kept}");
    }

    /// The whole model, shine and diffuse, on a white surface that isn't metal: all the light
    /// comes back, none is made. With glTF's `1 - F(v·h)` this gives up to 1.21.
    #[test]
    fn a_white_dielectric_gives_back_no_more_than_it_gets() {
        for roughness in ROUGHNESS {
            let s = Surface {
                normal: Vec3::Z,
                color: [1.0; 3],
                roughness,
                metalness: 0.0,
            };
            for nv in VIEWS {
                let given = furnace(&s, nv);
                assert!(
                    (given - 1.0).abs() < 1e-2,
                    "roughness {roughness}, n·v {nv}: {given}"
                );
            }
        }
    }

    #[test]
    fn light_and_eye_can_trade_places() {
        let mut most = 0.0_f32;
        for roughness in ROUGHNESS {
            for metalness in [0.0, 0.5, 1.0] {
                let s = Surface {
                    normal: Vec3::Z,
                    color: [0.9, 0.5, 0.2],
                    roughness,
                    metalness,
                };
                for (i, a) in VIEWS.iter().enumerate() {
                    for (j, b) in VIEWS.iter().enumerate() {
                        #[allow(clippy::cast_precision_loss)]
                        let (v, l) = (at(*a, i as f32), at(*b, 2.0 + j as f32 * 0.7));
                        // The BRDF itself: without the n·l of the light.
                        let there = reflected(&s, v, l).map(|x| x / l.z);
                        let back = reflected(&s, l, v).map(|x| x / v.z);
                        for c in 0..3 {
                            let error = (there[c] - back[c]).abs() / there[c].max(1e-6);
                            most = most.max(error);
                        }
                    }
                }
            }
        }
        assert!(most < 1e-5, "{most}");
    }

    #[test]
    fn nothing_comes_from_below_the_surface() {
        let s = Surface {
            normal: Vec3::Z,
            color: [1.0; 3],
            roughness: 0.5,
            metalness: 0.0,
        };
        assert_eq!(reflected(&s, Vec3::Z, at(-0.1, 0.0)), [0.0; 3]);
        assert_eq!(reflected(&s, Vec3::Z, at(0.0, 0.0)), [0.0; 3]);
    }

    #[test]
    fn a_metal_has_its_colour_and_no_diffuse_light() {
        let metal = Surface {
            normal: Vec3::Z,
            color: [1.0, 0.5, 0.0],
            roughness: 1.0,
            metalness: 1.0,
        };
        assert_eq!(reflectance(&metal), [1.0, 0.5, 0.0]);
        // Blue has no reflectance, and the light that enters a metal never comes out.
        let l = at(0.7, 1.0);
        assert!(reflected(&metal, at(0.9, 0.0), l)[2] < 1e-2);
        let plastic = Surface {
            metalness: 0.0,
            ..metal
        };
        assert_eq!(reflectance(&plastic), [DIELECTRIC; 3]);
        assert!(reflected(&plastic, at(0.9, 0.0), l)[2] > 0.0);
    }

    #[test]
    fn fresnel_goes_from_what_it_reflects_straight_back_to_everything_at_the_edge() {
        assert_eq!(fresnel(DIELECTRIC, 1.0), DIELECTRIC);
        assert_eq!(fresnel(DIELECTRIC, 0.0), 1.0);
        assert!(fresnel(DIELECTRIC, 0.5) < fresnel(DIELECTRIC, 0.2));
        // A mirror is as smooth as it may be, no smoother.
        assert_eq!(alpha(0.0), SMOOTHEST * SMOOTHEST);
        assert_eq!(alpha(2.0), 1.0);
    }

    /// Two ways to the same number: by steps that follow GGX, and by plain steps.
    #[test]
    fn the_split_sum_table_matches_the_furnace() {
        for roughness in [0.1, 0.5, 1.0] {
            for nv in [1.0, 0.5, 0.2] {
                let [scale, bias] = directional_albedo(roughness, nv);
                let white = f64::from(scale + bias);
                let plain = white_furnace(roughness, nv);
                assert!(
                    (white - plain).abs() < 5e-3,
                    "roughness {roughness}, n·v {nv}: {white} {plain}"
                );
            }
        }
    }

    /// The table that the shader gets is the integral, so that light from all around neither
    /// glows nor goes dark.
    #[test]
    fn the_split_sum_table_is_the_integral() {
        let mut worst = 0.0_f32;
        for (i, row) in (0u8..).zip(&SPLIT_SUM) {
            for (j, cell) in (0u8..).zip(row) {
                let (roughness, nv) = (f32::from(i) / 15.0, f32::from(j) / 15.0);
                let made = directional_albedo(roughness, nv);
                for k in 0..2 {
                    worst = worst.max((made[k] - cell[k]).abs());
                }
                // Between the places too, as the shader reads it.
                let read = split_sum(roughness, nv);
                assert!((read[0] - cell[0]).abs() + (read[1] - cell[1]).abs() < 1e-6);
            }
        }
        assert!(worst < 2e-3, "{worst}");
        let mut worst = 0.0_f32;
        for roughness in ROUGHNESS {
            for nv in VIEWS {
                let exact = directional_albedo(roughness, nv);
                let read = split_sum(roughness, nv);
                for f0 in [DIELECTRIC, 1.0] {
                    let error = (f0 * read[0] + read[1]) - (f0 * exact[0] + exact[1]);
                    worst = worst.max(error.abs());
                }
            }
        }
        assert!(worst < 0.03, "{worst}");
    }

    /// The averages that the diffuse light divides by, made when the crate is compiled, are those
    /// of the table, here summed by small steps instead of exactly.
    #[test]
    fn the_averages_of_the_shine_are_those_of_the_table() {
        assert_eq!(row_averages(), SHINE_AVERAGES);
        for (i, average) in (0u8..).zip(SHINE_AVERAGES) {
            let roughness = f32::from(i) / 15.0;
            let steps = 3000;
            let sum: f64 = (0..steps)
                .map(|j| {
                    let mu = (f64::from(j) + 0.5) / f64::from(steps);
                    #[allow(clippy::cast_possible_truncation)]
                    let [scale, bias] = split_sum(roughness, mu as f32);
                    2.0 * f64::from(DIELECTRIC * scale + bias) * mu / f64::from(steps)
                })
                .sum();
            assert!(
                (sum - f64::from(average)).abs() < 1e-4,
                "{i}: {sum} {average}"
            );
            assert_eq!(shine_on_average(roughness), average);
        }
        // Between the rows, a line.
        let half = shine_on_average(0.5 / 15.0);
        assert!((half - (SHINE_AVERAGES[0] + SHINE_AVERAGES[1]) / 2.0).abs() < 1e-6);
    }

    #[test]
    fn the_shader_gets_the_same_table() {
        let module = naga::front::wgsl::parse_str(&(wgsl(2, 5) + include_str!("brdf.wgsl")))
            .unwrap_or_else(|e| panic!("{e}"));
        let (_, tables) = module
            .global_variables
            .iter()
            .find(|(_, v)| v.name.as_deref() == Some("brdf_tables"))
            .unwrap();
        assert_eq!(
            tables.binding,
            Some(naga::ResourceBinding {
                group: 2,
                binding: 5
            })
        );
        assert_eq!(
            tables.space,
            naga::AddressSpace::Storage {
                access: naga::StorageAccess::LOAD
            }
        );
        // The buffer has the cells, then the averages, where the shader looks for them.
        let bytes = table_bytes();
        let naga::TypeInner::Struct { members, span } = &module.types[tables.ty].inner else {
            panic!("not a struct");
        };
        assert_eq!(*span as usize, bytes.len());
        let cells = size_of_val(&SPLIT_SUM);
        let ltc = cells + size_of_val(&SHINE_AVERAGES);
        assert_eq!(
            members.iter().map(|m| m.offset).collect::<Vec<_>>(),
            [0, cells as u32, ltc as u32]
        );
        let numbers: &[f32] = bytemuck::cast_slice(&bytes);
        let expected: Vec<f32> = SPLIT_SUM.iter().flatten().flatten().copied().collect();
        assert_eq!(numbers[..cells / 4], expected);
        assert_eq!(numbers[cells / 4..ltc / 4], SHINE_AVERAGES);
        let expected: Vec<f32> = crate::area::LTC
            .iter()
            .flatten()
            .flatten()
            .copied()
            .collect();
        assert_eq!(numbers[ltc / 4..], expected);
    }

    /// One case for the shader: a surface, the way to the eye and to the light.
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct Case {
        normal: [f32; 3],
        roughness: f32,
        color: [f32; 3],
        metalness: f32,
        to_eye: [f32; 3],
        nv: f32,
        to_light: [f32; 3],
        nl: f32,
    }

    const CASES: &str = "
struct Case {
    normal: vec3f,
    roughness: f32,
    color: vec3f,
    metalness: f32,
    to_eye: vec3f,
    nv: f32,
    to_light: vec3f,
    nl: f32,
}
@group(0) @binding(0) var<storage, read> cases: array<Case>;
@group(0) @binding(1) var<storage, read_write> results: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x;
    if i >= arrayLength(&cases) {
        return;
    }
    let c = cases[i];
    let s = Surface(c.normal, c.color, c.roughness, c.metalness);
    let d = diffuse(c.roughness, c.nv, c.nl);
    results[2u * i] = vec4f(reflected(s, c.to_eye, c.to_light), d);
    results[2u * i + 1u] = vec4f(shine_around(vec3f(0.5), c.roughness, c.nv), shine_on_average(c.roughness));
}
";

    /// The shader computes what these tests measure: the same four numbers twice for each case,
    /// on the graphics card and here. A machine without one checks only the calls.
    #[test]
    fn the_shader_gives_the_same_numbers() {
        use wgpu::util::DeviceExt;
        let (gpu, draws) = match pollster::block_on(crate::Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the numbers of the shader: {e}");
                (crate::Gpu::noop(), false)
            }
        };
        let mut cases = vec![];
        let mut expected = vec![];
        for (i, roughness) in (0u8..).zip([0.0, 0.045, 0.2, 0.5, 0.8, 1.0]) {
            for metalness in [0.0, 0.3, 1.0] {
                for (j, nv) in (0u8..).zip(VIEWS) {
                    for (k, nl) in (0u8..).zip([1.0, 0.6, 0.2, -0.3]) {
                        let turn = f32::from(i + j * 3 + k * 7);
                        // A normal that isn't along an axis, and the eye and light around it.
                        let normal = Vec3::new(0.3, 1.0, -0.2).normalized().unwrap();
                        let (right, ahead) = frame(normal);
                        let way = |cos: f32, phi: f32| {
                            let d = at(cos, phi);
                            right * d.x + ahead * d.y + normal * d.z
                        };
                        let (v, l) = (way(nv, turn), way(nl, turn * 1.7 + 1.0));
                        let s = Surface {
                            normal,
                            color: [0.9, 0.6, 0.1],
                            roughness,
                            metalness,
                        };
                        let r = reflected(&s, v, l);
                        let [scale, bias] = split_sum(roughness, nv);
                        let nl = nl.max(0.0);
                        expected.push([r[0], r[1], r[2], diffuse(roughness, nv, nl)]);
                        let around = 0.5 * scale + bias;
                        expected.push([around, around, around, shine_on_average(roughness)]);
                        cases.push(Case {
                            normal: [normal.x, normal.y, normal.z],
                            roughness,
                            color: s.color,
                            metalness,
                            to_eye: [v.x, v.y, v.z],
                            nv,
                            to_light: [l.x, l.y, l.z],
                            nl,
                        });
                    }
                }
            }
        }
        let source = wgsl(0, 2) + include_str!("brdf.wgsl") + CASES;
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("brdf cases"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("brdf cases"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("cases"),
            contents: bytemuck::cast_slice(&cases),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let size = (expected.len() * 16) as u64;
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("results"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("read"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let tables = tables(device);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: tables.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            let count = u32::try_from(cases.len()).unwrap();
            pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
        gpu.queue.submit([encoder.finish()]);
        read.map_async(wgpu::MapMode::Read, .., |_| ());
        gpu.wait().unwrap();
        let bytes = read.get_mapped_range(..).unwrap();
        let got: &[[f32; 4]] = bytemuck::cast_slice(&bytes);
        if !draws {
            return;
        }
        assert_eq!(got.len(), expected.len());
        for (i, (got, expected)) in got.iter().zip(&expected).enumerate() {
            for c in 0..4 {
                let error = (got[c] - expected[c]).abs() / expected[c].abs().max(1.0);
                // The peak of a mirror's shine, hundreds high, is too sharp for f32: n·h is one
                // part in ten million from 1, which moves it by a few parts in a thousand.
                let allowed = if expected[c] > 10.0 { 1e-2 } else { 1e-3 };
                assert!(error < allowed, "case {i}, {c}: {got:?} {expected:?}");
            }
        }
    }

    /// Two directions across `normal`, of length one.
    fn frame(normal: Vec3) -> (Vec3, Vec3) {
        let right = normal.cross(Vec3::Z).normalized().unwrap();
        (right, normal.cross(right))
    }
}
