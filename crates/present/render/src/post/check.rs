//! Checks a [`Passes`] once, without a graphics card, and plans which texture each pass reads and
//! writes.

use super::{
    DEPTH, Format, INPUTS, Kind, LIBRARY, NORMALS, PRELUDE, Pass, Passes, SURFACE, Size, Which,
};
use crate::Error;
use std::sync::Arc;

/// Which of a target's textures. Most have one, a target that a pass reads and writes at once has
/// two, and one with history swaps its two each frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Fixed(usize),
    /// `false` for the one of this frame, `true` for that of the previous one.
    Parity(bool),
}

/// A target, with the scene's first.
#[derive(Clone, Debug)]
pub(crate) struct Planned {
    pub name: String,
    pub size: Size,
    pub format: Format,
    pub levels: u32,
    pub history: bool,
    pub slots: usize,
    pub contents: Option<Arc<[[f32; 4]]>>,
}

#[derive(Clone, Debug)]
pub(crate) struct Bound {
    pub target: usize,
    pub slot: Slot,
    /// One level, or all of them.
    pub level: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Step {
    pub label: String,
    pub kind: Kind,
    pub source: String,
    pub entry: String,
    pub reads: Vec<Bound>,
    pub write: Bound,
    /// Of a compute shader.
    pub workgroup: [u32; 3],
    pub values: Vec<f32>,
}

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub targets: Vec<Planned>,
    pub steps: Vec<Step>,
}

fn fail(pass: Option<&Pass>, why: impl std::fmt::Display) -> Error {
    match pass {
        Some(pass) => Error::new(format!("post pass `{}`: {why}", pass.label)),
        None => Error::new(format!("post passes: {why}")),
    }
}

fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.starts_with("__")
}

/// The WGSL of a pass: the prelude, the targets it reads, the library and its own code.
pub(crate) fn source(pass: &Pass, targets: &[Planned], reads: &[usize], writes: usize) -> String {
    use std::fmt::Write;
    let mut wgsl = String::from(PRELUDE);
    for (binding, (read, &target)) in pass.reads.iter().zip(reads).enumerate() {
        let dimension = match targets[target].size {
            Size::Volume(_) => "3d",
            _ => "2d",
        };
        let _ = writeln!(
            wgsl,
            "@group(1) @binding({binding}) var {}: texture_{dimension}<f32>;",
            read.name
        );
    }
    if pass.kind == Kind::Compute {
        let target = &targets[writes];
        let dimension = match target.size {
            Size::Volume(_) => "3d",
            _ => "2d",
        };
        let _ = writeln!(
            wgsl,
            "@group(1) @binding({}) var output: texture_storage_{dimension}<{}, write>;",
            pass.reads.len(),
            target.format.storage()
        );
    }
    wgsl.push_str(LIBRARY);
    wgsl.push('\n');
    wgsl.push_str(&pass.shader);
    wgsl
}

/// The module of a pass, checked as a browser would, and the workgroup size of its entry point.
fn compile(pass: &Pass, wgsl: &str) -> Result<[u32; 3], Error> {
    let module =
        naga::front::wgsl::parse_str(wgsl).map_err(|e| fail(Some(pass), e.emit_to_string(wgsl)))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|e| fail(Some(pass), e.emit_to_string(wgsl)))?;
    let stage = match pass.kind {
        Kind::Fragment => naga::ShaderStage::Fragment,
        Kind::Compute => naga::ShaderStage::Compute,
    };
    let entry = module
        .entry_points
        .iter()
        .find(|e| e.name == pass.entry && e.stage == stage)
        .ok_or_else(|| {
            fail(
                Some(pass),
                format!("its shader has no {stage:?} entry point `{}`", pass.entry),
            )
        })?;
    Ok(entry.workgroup_size)
}

/// Checks everything that can be checked without a graphics card.
///
/// # Errors
/// Names what is wrong, and in which pass.
pub(crate) fn plan(passes: &Passes) -> Result<Plan, Error> {
    let mut targets: Vec<Planned> = INPUTS
        .iter()
        .map(|&name| {
            let (size, format) = passes.shape(name);
            Planned {
                name: name.into(),
                size,
                format,
                levels: 1,
                history: false,
                slots: 1,
                contents: None,
            }
        })
        .collect();
    for target in &passes.targets {
        let name = &target.name;
        if !is_name(name) || name == "output" {
            return Err(fail(None, format!("`{name}` isn't a name WGSL allows")));
        }
        if targets.iter().any(|t| t.name == *name) {
            return Err(fail(None, format!("two targets are named `{name}`")));
        }
        let volume = matches!(target.size, Size::Volume(_));
        if !(1..=16).contains(&target.levels) || (volume && target.levels > 1) {
            return Err(fail(
                None,
                format!("`{name}` can't have {} levels", target.levels),
            ));
        }
        if target.history && (volume || target.levels > 1 || target.contents.is_some()) {
            return Err(fail(None, format!("`{name}` can't keep a history")));
        }
        if let Some(contents) = &target.contents {
            let [w, h, d] = target.size.pixels([0, 0]);
            let fits =
                !matches!(target.size, Size::Frame(_)) && contents.len() == (w * h * d) as usize;
            if !fits {
                return Err(fail(
                    None,
                    format!("`{name}` holds a picture of another size"),
                ));
            }
        }
        targets.push(Planned {
            name: name.clone(),
            size: target.size,
            format: target.format,
            levels: target.levels,
            history: target.history,
            slots: if target.history { 2 } else { 1 },
            contents: target.contents.clone(),
        });
    }
    let names: Vec<String> = targets.iter().map(|t| t.name.clone()).collect();
    let index = |name: &str| names.iter().position(|n| n == name);

    // Which slot holds each target now, and which levels were written in this frame.
    let mut now: Vec<usize> = vec![0; targets.len()];
    let mut written: Vec<Vec<bool>> = targets
        .iter()
        .enumerate()
        .map(|(i, t)| vec![i < INPUTS.len() || t.contents.is_some(); t.levels as usize])
        .collect();
    let mut steps = vec![];
    for pass in &passes.passes {
        let err = |why: String| fail(Some(pass), why);
        let writes = index(&pass.writes)
            .ok_or_else(|| err(format!("writes `{}`, which isn't a target", pass.writes)))?;
        let out = &targets[writes];
        let scene = [DEPTH, NORMALS, SURFACE].contains(&pass.writes.as_str());
        if scene || out.contents.is_some() {
            return Err(err(format!("can't write `{}`", pass.writes)));
        }
        if pass.level >= out.levels {
            return Err(err(format!(
                "`{}` has no level {}",
                pass.writes, pass.level
            )));
        }
        if pass.kind == Kind::Fragment && matches!(out.size, Size::Volume(_)) {
            return Err(err(format!(
                "only a compute pass can write `{}`",
                pass.writes
            )));
        }
        if out.history && written[writes][0] {
            return Err(err(format!("writes `{}` twice in a frame", pass.writes)));
        }
        let mut reads = vec![];
        let mut indices = vec![];
        let mut ping_pong = false;
        for (i, read) in pass.reads.iter().enumerate() {
            if !is_name(&read.name) || read.name == "output" {
                return Err(err(format!("`{}` isn't a name WGSL allows", read.name)));
            }
            if pass.reads[..i].iter().any(|r| r.name == read.name) {
                return Err(err(format!("reads two targets as `{}`", read.name)));
            }
            let target = index(&read.target)
                .ok_or_else(|| err(format!("reads `{}`, which isn't a target", read.target)))?;
            let planned = &targets[target];
            let slot = |slot| {
                if planned.history {
                    Slot::Parity(false)
                } else {
                    Slot::Fixed(slot)
                }
            };
            let bound = match read.which {
                Which::Before if !planned.history => {
                    return Err(err(format!("`{}` keeps no history", read.target)));
                }
                Which::Before => Bound {
                    target,
                    slot: Slot::Parity(true),
                    level: None,
                },
                Which::Now => {
                    if !written[target].iter().all(|w| *w) {
                        return Err(err(format!(
                            "reads `{}` before passes wrote it",
                            read.target
                        )));
                    }
                    if target == writes {
                        if planned.levels > 1 || planned.history {
                            return Err(err(format!(
                                "reads and writes `{}`: read another level",
                                read.target
                            )));
                        }
                        ping_pong = true;
                    }
                    Bound {
                        target,
                        slot: slot(now[target]),
                        level: None,
                    }
                }
                Which::Level(level) => {
                    if level >= planned.levels || !written[target][level as usize] {
                        return Err(err(format!(
                            "reads level {level} of `{}` before passes wrote it",
                            read.target
                        )));
                    }
                    if target == writes && level == pass.level {
                        return Err(err(format!(
                            "reads and writes level {level} of `{}`",
                            read.target
                        )));
                    }
                    Bound {
                        target,
                        slot: slot(now[target]),
                        level: Some(level),
                    }
                }
            };
            reads.push(bound);
            indices.push(target);
        }
        if ping_pong {
            targets[writes].slots = 2;
            now[writes] = 1 - now[writes];
        }
        written[writes][pass.level as usize] = true;
        let wgsl = source(pass, &targets, &indices, writes);
        let workgroup = compile(pass, &wgsl)?;
        let out = &targets[writes];
        steps.push(Step {
            label: pass.label.clone(),
            kind: pass.kind,
            source: wgsl,
            entry: pass.entry.clone(),
            reads,
            write: Bound {
                target: writes,
                slot: if out.history {
                    Slot::Parity(false)
                } else {
                    Slot::Fixed(now[writes])
                },
                level: Some(pass.level),
            },
            workgroup,
            values: pass.values.clone(),
        });
    }
    Ok(Plan { targets, steps })
}

/// The slots a plan's steps use when only those that `runs` says run.
pub(crate) struct Slots {
    /// For each step, the slots of its reads.
    pub reads: Vec<Vec<Slot>>,
    /// For each step, the slot it writes.
    pub writes: Vec<Slot>,
    /// Where each target ends up after all passes, for whoever reads them afterwards.
    pub last: Vec<Slot>,
}

/// A step left out that reads and writes the same target doesn't swap its two textures, so the
/// steps after it, and whoever reads the target afterwards, find it in the other one.
pub(crate) fn slots(plan: &Plan, runs: &[bool]) -> Slots {
    let mut swapped = vec![false; plan.targets.len()];
    let at = |bound: &Bound, swapped: &[bool]| match bound.slot {
        Slot::Fixed(s) if swapped[bound.target] => Slot::Fixed(1 - s),
        s => s,
    };
    let mut last: Vec<Slot> = plan
        .targets
        .iter()
        .map(|t| {
            if t.history {
                Slot::Parity(false)
            } else {
                Slot::Fixed(0)
            }
        })
        .collect();
    let mut reads = vec![];
    let mut writes = vec![];
    for (step, runs) in plan.steps.iter().zip(runs) {
        reads.push(step.reads.iter().map(|b| at(b, &swapped)).collect());
        let target = step.write.target;
        let ping_pong = step
            .reads
            .iter()
            .any(|r| r.target == target && r.level.is_none() && matches!(r.slot, Slot::Fixed(_)));
        if !runs && ping_pong {
            swapped[target] = !swapped[target];
        }
        let write = at(&step.write, &swapped);
        writes.push(write);
        last[target] = write;
    }
    Slots {
        reads,
        writes,
        last,
    }
}
