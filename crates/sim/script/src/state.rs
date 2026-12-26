//! Finds all state of a module, so that a snapshot can hold it.
//!
//! wasmtime only shows what a module exports. So this exports the mutable globals too, and refuses
//! modules that keep state in a place that a snapshot misses.

use wasm_encoder::{ExportKind, ExportSection, Module, RawSection};
use wasmparser::{Encoding, ExternalKind, Operator, Parser, Payload, ValType};

/// The export name of a mutable global. A module that takes it already is invalid.
pub fn global(index: u32) -> String {
    format!("kepler:global:{index}")
}

/// Returns the module with its mutable globals exported, and the names of those exports.
pub fn expose(bytes: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut module = Module::new();
    let mut exports = ExportSection::new();
    let mut globals = vec![];
    let mut memories = 0;
    let mut memory_is_exported = false;
    let mut has_exports = false;
    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(|e| e.to_string())?;
        match &payload {
            Payload::Version { encoding, .. } if *encoding != Encoding::Module => {
                return Err("it's a component, not a module".into());
            }
            // It would run before the first call and could change the game.
            Payload::StartSection { .. } => return Err("a script has no start function".into()),
            Payload::MemorySection(section) => memories = section.count(),
            Payload::GlobalSection(section) => {
                // Imported globals would come first, but the host offers none.
                for (index, entry) in (0..).zip(section.clone()) {
                    let ty = entry.map_err(|e| e.to_string())?.ty;
                    if !ty.mutable {
                        continue;
                    }
                    if !matches!(
                        ty.content_type,
                        ValType::I32 | ValType::I64 | ValType::F32 | ValType::F64
                    ) {
                        return Err(format!("global {index} can change and isn't a number"));
                    }
                    let name = global(index);
                    exports.export(&name, ExportKind::Global, index);
                    globals.push(name);
                }
            }
            Payload::ExportSection(section) => {
                for entry in section.clone() {
                    let entry = entry.map_err(|e| e.to_string())?;
                    // These want to run once before all others. Nothing here calls them.
                    if matches!(entry.name, "_start" | "_initialize") {
                        return Err("a script has no start function".into());
                    }
                    memory_is_exported |=
                        entry.name == "memory" && entry.kind == ExternalKind::Memory;
                    exports.export(entry.name, entry.kind.into(), entry.index);
                }
                module.section(&exports);
                has_exports = true;
                continue;
            }
            Payload::CodeSectionEntry(body) => {
                let mut code = body.get_operators_reader().map_err(|e| e.to_string())?;
                while !code.eof() {
                    let operator = code.read().map_err(|e| e.to_string())?;
                    if changes_hidden_state(&operator) {
                        return Err(format!("a snapshot would miss what {operator:?} changes"));
                    }
                }
            }
            _ => {}
        }
        if let Some((id, range)) = payload.as_section() {
            // The parser doesn't check the length of the code section. It can be up to 4 GiB, so the
            // end may not fit in the addresses of a 32-bit machine.
            let start = usize::try_from(range.start).ok();
            let range = start.zip(usize::try_from(range.end).ok());
            let data = range.and_then(|(start, end)| bytes.get(start..end));
            let data = data.ok_or("a section is cut off")?;
            module.section(&RawSection { id, data });
        }
    }
    if !has_exports {
        return Err("it exports nothing".into());
    }
    if memories > 1 || (memories == 1 && !memory_is_exported) {
        return Err("a script has one memory, exported as `memory`".into());
    }
    Ok((module.finish(), globals))
}

/// Tables and dropped segments can't be read back.
fn changes_hidden_state(operator: &Operator) -> bool {
    matches!(
        operator,
        Operator::TableSet { .. }
            | Operator::TableGrow { .. }
            | Operator::TableFill { .. }
            | Operator::TableCopy { .. }
            | Operator::TableInit { .. }
            | Operator::ElemDrop { .. }
            | Operator::DataDrop { .. }
    )
}
