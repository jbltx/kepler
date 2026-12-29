//! Stages of post effects as data: a `stage.toml` and its WGSL, registered by name. A game picks
//! stages, their order and their parameters in its own `post.toml`. The built-in stages are such
//! files too, so a block can add a stage without changing the engine.

use super::{Edges, INPUTS, Kernel, Pass, Passes, Reduce, Size, Target, Which};
use crate::Error;
use serde::Deserialize;
use std::collections::BTreeMap;

/// A number in a stage file: written out, or the name of one of its parameters.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum Number {
    Value(f32),
    Parameter(String),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageFile {
    /// Milliseconds that a frame of 1920 × 1080 may spend in the stage, on the web.
    budget: Option<f32>,
    /// What the game can change, with their defaults.
    #[serde(default)]
    parameters: BTreeMap<String, f32>,
    /// The stage gathers frames, so the camera moves inside a pixel each frame.
    #[serde(default)]
    jitter: bool,
    #[serde(default)]
    targets: Vec<TargetFile>,
    steps: Vec<Step>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetFile {
    name: String,
    /// The frame's size divided by this.
    divide: Option<u32>,
    /// Or a size in pixels.
    pixels: Option<[u32; 2]>,
    #[serde(default)]
    precise: bool,
    #[serde(default = "one")]
    levels: u32,
    #[serde(default)]
    history: bool,
}

fn one() -> u32 {
    1
}

fn number_one() -> Number {
    Number::Value(1.0)
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum KernelName {
    #[default]
    Gaussian,
    Box,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EdgesName {
    Luma,
    Value,
    Relative,
    Direction,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ReduceName {
    #[default]
    Average,
    Least,
    Most,
    First,
}

impl From<ReduceName> for Reduce {
    fn from(name: ReduceName) -> Self {
        match name {
            ReduceName::Average => Self::Average,
            ReduceName::Least => Self::Least,
            ReduceName::Most => Self::Most,
            ReduceName::First => Self::First,
        }
    }
}

/// One step of a stage: a pass of its own WGSL, or one of the primitives of [`Passes`].
#[derive(Debug, Deserialize)]
#[serde(tag = "use", rename_all = "snake_case")]
enum Step {
    Pass {
        label: Option<String>,
        /// A file of the stage. The targets it reads are declared before it by their names, so
        /// the entry points of one file must read the same names.
        shader: String,
        entry: String,
        #[serde(default)]
        compute: bool,
        /// The name in the shader, and the target: `name`, `name@before` for its history, or
        /// `name@2` for its level 2.
        #[serde(default)]
        reads: BTreeMap<String, String>,
        writes: String,
        #[serde(default)]
        level: u32,
        #[serde(default)]
        values: Vec<Number>,
    },
    Copy {
        from: String,
        to: String,
        #[serde(default = "number_one")]
        factor: Number,
    },
    Blur {
        from: String,
        to: String,
        radius: u32,
        #[serde(default = "number_one")]
        sigma: Number,
        #[serde(default)]
        kernel: KernelName,
    },
    Convolve {
        from: String,
        to: String,
        side: u32,
        weights: Vec<Number>,
    },
    Downsample {
        from: String,
        to: String,
    },
    Upsample {
        small: String,
        large: String,
        to: String,
        #[serde(default = "number_one")]
        radius: Number,
        #[serde(default = "number_one")]
        weight: Number,
    },
    Pyramid {
        from: String,
        name: String,
        levels: u32,
    },
    DualBlur {
        from: String,
        to: String,
        levels: u32,
    },
    Kawase {
        from: String,
        to: String,
        offsets: Vec<Number>,
    },
    Edges {
        from: String,
        to: String,
        of: EdgesName,
    },
    Luminance {
        from: String,
        to: String,
    },
    AverageLuminance {
        from: String,
        to: String,
    },
    Reduce {
        from: String,
        to: String,
        #[serde(default)]
        how: ReduceName,
    },
    LinearDepth {
        to: String,
    },
    DepthPyramid {
        to: String,
        levels: u32,
        #[serde(default)]
        how: ReduceName,
    },
    Motion {
        to: String,
    },
    Bilateral {
        from: String,
        depth: String,
        to: String,
        radius: u32,
        sigma: Number,
        sharpness: Number,
    },
    BilateralUpsample {
        small: String,
        small_depth: String,
        depth: String,
        to: String,
        sharpness: Number,
    },
    Accumulate {
        current: String,
        motion: String,
        to: String,
        blend: Number,
        #[serde(default)]
        clamp: bool,
    },
}

macro_rules! stage_files {
    ($($path:literal),* $(,)?) => {
        [$(($path, include_str!(concat!("stages/", $path)))),*]
    };
}

/// The stages that come with the engine. They are files like any others.
const BUILT_IN: [(&str, &str); 10] = stage_files![
    "bloom/stage.toml",
    "bloom/bright.wgsl",
    "bloom/add.wgsl",
    "tone_map/stage.toml",
    "tone_map/aces.wgsl",
    "fxaa/stage.toml",
    "fxaa/fxaa.wgsl",
    "gtao/stage.toml",
    "gtao/gtao.wgsl",
    "gtao/apply.wgsl",
];

/// One stage that a `post.toml` lists, with the parameters it gives.
pub type Listed = (String, BTreeMap<String, f32>);

/// Stages by name, each a `stage.toml` and the files it names.
#[derive(Clone, Debug, Default)]
pub struct Stages {
    /// By the name of the stage, then of the file.
    files: BTreeMap<String, BTreeMap<String, String>>,
}

impl Stages {
    /// Bloom, tone mapping, FXAA and GTAO.
    #[must_use]
    pub fn built_in() -> Self {
        Self::default().with_files(BUILT_IN)
    }

    /// Milliseconds that a frame of 1920 × 1080 may spend in a stage, on the web, as its
    /// `stage.toml` says.
    ///
    /// # Errors
    /// For a stage that doesn't exist, is wrong, or says no budget.
    pub fn budget(&self, name: &str) -> Result<f32, Error> {
        self.file(name)?.0.budget.ok_or_else(|| {
            Error::new(format!(
                "post stage `{name}`: its stage.toml says no `budget`"
            ))
        })
    }

    fn file(&self, name: &str) -> Result<(StageFile, &BTreeMap<String, String>), Error> {
        let fail = |why: String| Error::new(format!("post stage `{name}`: {why}"));
        let files = self.files.get(name).ok_or_else(|| {
            let known: Vec<_> = self.names().collect();
            Error::new(format!(
                "there is no post stage `{name}`. There are: {}",
                known.join(", ")
            ))
        })?;
        let text = files
            .get("stage.toml")
            .ok_or_else(|| fail("it has no stage.toml".into()))?;
        let file = toml::from_str(text).map_err(|e| fail(format!("stage.toml: {e}")))?;
        Ok((file, files))
    }

    /// Adds files such as `stages/vignette/stage.toml` and `stages/vignette/vignette.wgsl`, or
    /// the same without `stages/`. A stage of the same name as one before replaces it.
    #[must_use]
    pub fn with_files<'a>(mut self, files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Self {
        for (path, text) in files {
            let path = path.strip_prefix("stages/").unwrap_or(path);
            if let Some((stage, file)) = path.split_once('/') {
                self.files
                    .entry(stage.into())
                    .or_default()
                    .insert(file.into(), text.into());
            }
        }
        self
    }

    /// The names of the stages there are.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// The passes of the stages that `config`, a game's `post.toml`, lists, in its order:
    ///
    /// ```toml
    /// [[stage]]
    /// use = "bloom"
    /// strength = 0.05
    /// ```
    ///
    /// Each stage's own targets get its name in front, so that two stages don't share one by
    /// chance. The scene's [`INPUTS`] keep theirs. Give the passes to a
    /// [`Chain`](super::Chain), which checks them.
    ///
    /// # Errors
    /// For a stage that doesn't exist, a parameter it doesn't have, or a stage file that is wrong.
    pub fn pipeline(&self, config: &str) -> Result<Passes, Error> {
        let mut passes = Passes::default();
        for (name, given) in Self::list(config)? {
            self.add(&mut passes, &name, &given)?;
        }
        Ok(passes)
    }

    /// The stages that `config` lists, in order, with their parameters. See
    /// [`Stages::pipeline`].
    ///
    /// # Errors
    /// If `config` isn't such a list.
    pub fn list(config: &str) -> Result<Vec<Listed>, Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Config {
            #[serde(default)]
            stage: Vec<BTreeMap<String, toml::Value>>,
        }
        let config: Config =
            toml::from_str(config).map_err(|e| Error::new(format!("post.toml: {e}")))?;
        let mut list = vec![];
        for (i, entry) in config.stage.into_iter().enumerate() {
            let mut entry = entry;
            let name = match entry.remove("use") {
                Some(toml::Value::String(name)) => name,
                _ => {
                    return Err(Error::new(format!(
                        "post.toml: stage {} says no `use = \"<stage>\"`",
                        i + 1
                    )));
                }
            };
            let mut given = BTreeMap::new();
            for (key, value) in entry {
                #[allow(clippy::cast_possible_truncation)] // A parameter is an f32.
                let number = match value {
                    toml::Value::Float(f) => f as f32,
                    #[allow(clippy::cast_precision_loss)]
                    toml::Value::Integer(n) => n as f32,
                    _ => {
                        return Err(Error::new(format!(
                            "post.toml: `{key}` of `{name}` isn't a number"
                        )));
                    }
                };
                given.insert(key, number);
            }
            list.push((name, given));
        }
        Ok(list)
    }

    /// Adds the passes of one stage, with parameters that replace its defaults.
    ///
    /// # Errors
    /// As [`Stages::pipeline`].
    pub fn add(
        &self,
        passes: &mut Passes,
        name: &str,
        given: &BTreeMap<String, f32>,
    ) -> Result<(), Error> {
        let fail = |why: String| Error::new(format!("post stage `{name}`: {why}"));
        let (file, files) = self.file(name)?;
        let mut parameters = file.parameters.clone();
        for (key, value) in given {
            match parameters.get_mut(key) {
                Some(slot) => *slot = *value,
                None => return Err(fail(format!("it has no parameter `{key}`"))),
            }
        }
        let local = |target: &str| {
            if INPUTS.contains(&target) {
                target.to_owned()
            } else {
                format!("{name}_{target}")
            }
        };
        let number = |n: &Number| match n {
            Number::Value(v) => Ok(*v),
            Number::Parameter(p) => parameters
                .get(p)
                .copied()
                .ok_or_else(|| fail(format!("it has no parameter `{p}`"))),
        };
        let numbers = |list: &[Number]| list.iter().map(number).collect::<Result<Vec<_>, _>>();
        passes.jitter |= file.jitter;
        for t in &file.targets {
            let size = match (t.divide, t.pixels) {
                (_, Some(pixels)) => Size::Fixed(pixels),
                (divide, None) => Size::Frame(divide.unwrap_or(1)),
            };
            let format = if t.precise {
                super::Format::Precise
            } else {
                super::Format::Color
            };
            let mut target = Target::new(&local(&t.name), size, format);
            target.levels = t.levels;
            target.history = t.history;
            passes.target(target);
        }
        let start = passes.passes.len();
        for step in &file.steps {
            match step {
                Step::Pass {
                    label,
                    shader,
                    entry,
                    compute,
                    reads,
                    writes,
                    level,
                    values,
                } => {
                    let source = files
                        .get(shader)
                        .ok_or_else(|| fail(format!("it has no file `{shader}`")))?;
                    let label = label.clone().unwrap_or_else(|| entry.clone());
                    let mut pass = Pass::new(&label, source.as_str(), entry, &local(writes))
                        .level(*level)
                        .values(&numbers(values)?);
                    if *compute {
                        pass = pass.compute();
                    }
                    for (as_name, read) in reads {
                        let (target, which) = match read.split_once('@') {
                            None => (read.as_str(), Which::Now),
                            Some((target, "before")) => (target, Which::Before),
                            Some((target, level)) => {
                                let level = level.parse().map_err(|_| {
                                    fail(format!("`{read}`: after @ comes `before` or a level"))
                                })?;
                                (target, Which::Level(level))
                            }
                        };
                        pass = pass.read_from(as_name, &local(target), which);
                    }
                    passes.pass(pass);
                }
                Step::Copy { from, to, factor } => {
                    passes.copy(&local(from), &local(to), number(factor)?);
                }
                Step::Blur {
                    from,
                    to,
                    radius,
                    sigma,
                    kernel,
                } => {
                    let kernel = match kernel {
                        KernelName::Gaussian => Kernel::gaussian(*radius, number(sigma)?),
                        KernelName::Box => Kernel::boxed(*radius),
                    };
                    passes.blur(&local(from), &local(to), &kernel);
                }
                Step::Convolve {
                    from,
                    to,
                    side,
                    weights,
                } => {
                    let weights = numbers(weights)?;
                    if weights.len() != (side * side) as usize || side % 2 == 0 {
                        return Err(fail(format!(
                            "convolve needs an odd side and side × side weights, not {side} and {}",
                            weights.len()
                        )));
                    }
                    passes.convolve(&local(from), &local(to), *side, &weights);
                }
                Step::Downsample { from, to } => {
                    passes.downsample(&local(from), &local(to));
                }
                Step::Upsample {
                    small,
                    large,
                    to,
                    radius,
                    weight,
                } => {
                    passes.upsample(
                        &local(small),
                        &local(large),
                        &local(to),
                        number(radius)?,
                        number(weight)?,
                    );
                }
                Step::Pyramid { from, name, levels } => {
                    passes.pyramid(&local(from), &local(name), *levels);
                }
                Step::DualBlur { from, to, levels } => {
                    passes.dual_blur(&local(from), &local(to), *levels);
                }
                Step::Kawase { from, to, offsets } => {
                    passes.kawase(&local(from), &local(to), &numbers(offsets)?);
                }
                Step::Edges { from, to, of } => {
                    let of = match of {
                        EdgesName::Luma => Edges::Luma,
                        EdgesName::Value => Edges::Value,
                        EdgesName::Relative => Edges::Relative,
                        EdgesName::Direction => Edges::Direction,
                    };
                    passes.edges(&local(from), &local(to), of);
                }
                Step::Luminance { from, to } => {
                    passes.luminance(&local(from), &local(to));
                }
                Step::AverageLuminance { from, to } => {
                    passes.average_luminance(&local(from), &local(to));
                }
                Step::Reduce { from, to, how } => {
                    passes.reduce(&local(from), &local(to), (*how).into());
                }
                Step::LinearDepth { to } => {
                    passes.linear_depth(&local(to));
                }
                Step::DepthPyramid { to, levels, how } => {
                    passes.depth_pyramid(&local(to), *levels, (*how).into());
                }
                Step::Motion { to } => {
                    passes.motion(&local(to));
                }
                Step::Bilateral {
                    from,
                    depth,
                    to,
                    radius,
                    sigma,
                    sharpness,
                } => {
                    passes.bilateral(
                        &local(from),
                        &local(depth),
                        &local(to),
                        (*radius, number(sigma)?),
                        number(sharpness)?,
                    );
                }
                Step::BilateralUpsample {
                    small,
                    small_depth,
                    depth,
                    to,
                    sharpness,
                } => {
                    passes.bilateral_upsample(
                        &local(small),
                        &local(small_depth),
                        &local(depth),
                        &local(to),
                        number(sharpness)?,
                    );
                }
                Step::Accumulate {
                    current,
                    motion,
                    to,
                    blend,
                    clamp,
                } => {
                    passes.accumulate(
                        &local(current),
                        &local(motion),
                        &local(to),
                        number(blend)?,
                        *clamp,
                    );
                }
            }
        }
        // Errors and timings name the stage.
        for pass in &mut passes.passes[start..] {
            pass.label = format!("{name}: {}", pass.label);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::post::{COLOR, check};

    const STAGE: &str = r#"
[parameters]
strength = 0.4
radius = 2

[[targets]]
name = "half"
divide = 2

[[targets]]
name = "kept"
divide = 2
history = true

[[steps]]
use = "downsample"
from = "color"
to = "half"

[[steps]]
use = "blur"
from = "half"
to = "soft"
radius = 3
sigma = "radius"

[[steps]]
use = "pass"
label = "keep"
shader = "glow.wgsl"
entry = "keep"
reads = { now = "soft", then = "kept@before" }
writes = "kept"

[[steps]]
use = "pass"
shader = "add.wgsl"
entry = "add"
reads = { source = "color", glow = "kept" }
writes = "color"
values = ["strength", 0.5]
"#;

    const KEEP: &str = "
@fragment
fn keep(in: Varying) -> @location(0) vec4f {
    return mix(bilinear(then, in.uv), bilinear(now, in.uv), 0.5);
}
";

    const ADD: &str = "
@fragment
fn add(in: Varying) -> @location(0) vec4f {
    return nearest(source, in.uv, vec2i(0)) + values[0] * bilinear(glow, in.uv);
}
";

    fn stages() -> Stages {
        Stages::default().with_files([
            ("stages/glow/stage.toml", STAGE),
            ("glow/glow.wgsl", KEEP),
            ("glow/add.wgsl", ADD),
        ])
    }

    #[test]
    fn a_stage_becomes_passes_with_its_own_target_names_and_parameters() {
        let passes = stages()
            .pipeline("[[stage]]\nuse = \"glow\"\nstrength = 2\n")
            .unwrap();
        let names: Vec<_> = passes.targets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            ["glow_half", "glow_kept", "glow_soft", "glow_soft_across"]
        );
        let labels: Vec<_> = passes.passes.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "glow: downsample",
                "glow: blur across",
                "glow: blur down",
                "glow: keep",
                "glow: add"
            ]
        );
        let add = &passes.passes[4];
        assert_eq!(add.values, [2.0, 0.5]);
        assert_eq!(add.writes, COLOR);
        let keep = &passes.passes[3];
        assert!(
            keep.reads
                .iter()
                .any(|r| r.target == "glow_kept" && r.which == Which::Before)
        );
        // The sigma of the blur comes from a parameter.
        assert_eq!(passes.passes[1].values[0], 3.0);
        assert!(
            check::plan(&passes).is_ok(),
            "{:?}",
            check::plan(&passes).err()
        );
        // Twice is fine: each keeps its passes, and the targets are shared by name.
        let twice = stages()
            .pipeline("[[stage]]\nuse = \"glow\"\n[[stage]]\nuse = \"glow\"\n")
            .unwrap();
        assert_eq!(twice.passes.len(), 10);
    }

    fn error(config: &str) -> String {
        stages().pipeline(config).unwrap_err().to_string()
    }

    #[test]
    fn a_wrong_config_or_stage_says_what_is_wrong() {
        assert!(
            error("[[stage]]\nuse = \"bloom\"\n")
                .contains("no post stage `bloom`. There are: glow")
        );
        assert!(error("[[stage]]\nuse = \"glow\"\nsize = 3\n").contains("has no parameter `size`"));
        assert!(error("[[stage]]\nuse = \"glow\"\nstrength = \"a\"\n").contains("isn't a number"));
        assert!(error("[[stage]]\nstrength = 1\n").contains("says no `use"));
        assert!(error("[[stages]]\n").starts_with("post.toml:"));
        let broken = |stage: &str| {
            Stages::default()
                .with_files([("x/stage.toml", stage)])
                .pipeline("[[stage]]\nuse = \"x\"\n")
                .unwrap_err()
                .to_string()
        };
        assert!(broken("steps = []\ncolour = 1\n").contains("stage.toml"));
        assert!(broken("[[steps]]\nuse = \"pass\"\nshader = \"a.wgsl\"\nentry = \"a\"\nwrites = \"color\"\n").contains("no file `a.wgsl`"));
        assert!(
            broken("[[steps]]\nuse = \"copy\"\nfrom = \"color\"\nto = \"a\"\nfactor = \"nope\"\n")
                .contains("no parameter `nope`")
        );
        assert!(broken("[[steps]]\nuse = \"convolve\"\nfrom = \"color\"\nto = \"a\"\nside = 2\nweights = [1, 1, 1, 1]\n").contains("odd side"));
        assert!(broken("[[steps]]\nuse = \"pass\"\nshader = \"stage.toml\"\nentry = \"a\"\nwrites = \"color\"\nreads = { a = \"color@x\" }\n").contains("after @"));
        assert!(
            Stages::default()
                .with_files([("x/a.wgsl", "")])
                .pipeline("[[stage]]\nuse = \"x\"\n")
                .unwrap_err()
                .to_string()
                .contains("no stage.toml")
        );
    }

    #[test]
    fn no_stages_is_no_passes() {
        let passes = stages().pipeline("").unwrap();
        assert!(passes.passes.is_empty() && !passes.jitter);
    }
}
