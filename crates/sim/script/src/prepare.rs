//! Makes a script's wasm do the same in every engine, before wasmtime or a browser compiles it.
//!
//! Both get the same bytes from here. So what the standard leaves open, or what only one of them
//! can do, is settled in the wasm itself:
//!
//! - Only WebAssembly 2.0 is allowed. A browser may know more than wasmtime, or less.
//! - Instructions and nested calls are counted, with the same end everywhere: see [`crate::count`].
//! - `memory.grow` gives -1 at the same page. If the machine has no memory left, the script stops.
//! - A calculation always gives the same NaN.
//! - All state is exported, so that a snapshot can hold it. Modules that keep state in a place that
//!   a snapshot misses are refused.
//!
//! The engine does this when it loads a script, and not cook when it builds one. So no script can
//! leave it out, and new limits need no new build.

use std::collections::BTreeMap;

use wasm_encoder::{
    BlockType, CodeSection, ConstExpr, ExportKind, ExportSection, FunctionSection, GlobalSection,
    GlobalType, Module, RawSection, SectionId, TypeSection, ValType,
    reencode::{Reencode, RoundtripReencoder},
};
use wasmparser::{
    ExternalKind, FuncType, FuncValidatorAllocations, Parser, Payload, TypeRef, ValidPayload,
    Validator, WasmFeatures,
};

use crate::count::{self, Counters};

/// The most memory a script can have, in pages of 64 KiB: 16 MiB. A snapshot copies all of it. Like
/// the fuel, this decides what a script does, so it's the same on every platform.
pub const MAX_PAGES: usize = 256;

/// The exports that the engine reads and sets. No script can have an export that starts like this.
const PREFIX: &str = "kepler:";
/// How many more instructions a call can run. Below 0, it was stopped.
pub const FUEL: &str = "kepler:fuel";
/// How many more bytes of calls can nest. Below 0, it was stopped.
pub const DEPTH: &str = "kepler:depth";
/// Not 0 if the machine had no memory left.
pub const NO_MEMORY: &str = "kepler:no-memory";

/// The most entries in a table. They hold the functions that a script calls through pointers.
const MAX_TABLE: u64 = 1 << 16;

/// The export name of a global of the script that can change.
pub fn global(index: u32) -> String {
    format!("{PREFIX}global:{index}")
}

/// A module that is ready to compile.
pub struct Prepared {
    pub bytes: Vec<u8>,
    /// The export name and type of each global that can change.
    pub globals: Vec<(String, wasmparser::ValType)>,
    pub has_memory: bool,
    /// The functions that it needs, as module, name and type.
    pub imports: Vec<(String, String, FuncType)>,
    /// The functions that it offers.
    pub exports: BTreeMap<String, FuncType>,
}

/// What the new module is made of. The engine's own types, functions and globals come after the
/// script's. So no index in the script changes, and none can mean something of the engine: the
/// module was checked without it.
struct Sections<'a> {
    /// Those that stay as they are.
    raw: BTreeMap<u8, &'a [u8]>,
    types: TypeSection,
    /// For the type of a function with several results, the type of a block that gives the same.
    blocks: BTreeMap<u32, u32>,
    functions: FunctionSection,
    globals: GlobalSection,
    exports: ExportSection,
    code: CodeSection,
}

/// # Errors
/// If the module isn't valid, or has something that a script can't have.
pub fn prepare(bytes: &[u8]) -> Result<Prepared, String> {
    let mut validator = Validator::new_with_features(WasmFeatures::WASM2);
    let mut allocations = FuncValidatorAllocations::default();
    let mut encoder = RoundtripReencoder;
    let mut sections = Sections {
        raw: BTreeMap::new(),
        types: TypeSection::new(),
        blocks: BTreeMap::new(),
        functions: FunctionSection::new(),
        globals: GlobalSection::new(),
        exports: ExportSection::new(),
        code: CodeSection::new(),
    };
    let mut types: Vec<FuncType> = vec![];
    // The type of each function. The imported ones come first.
    let mut functions: Vec<u32> = vec![];
    let mut imports = vec![];
    let mut exports = BTreeMap::new();
    let mut globals = vec![];
    let mut global_count = 0;
    let mut pages = 0..=MAX_PAGES as u64;
    let mut has_memory = false;
    let mut memory_is_exported = false;
    let mut has_exports = false;

    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(text)?;
        if let Payload::CodeSectionStart {
            unchecked_range, ..
        } = &payload
        {
            // The parser doesn't check this length.
            if unchecked_range.end > bytes.len() as u64 {
                return Err("a section is cut off".into());
            }
        }
        let function = match validator.payload(&payload).map_err(text)? {
            ValidPayload::Func(function, body) => Some((function, body)),
            _ => None,
        };
        match &payload {
            Payload::TypeSection(section) => {
                for ty in section.clone().into_iter_err_on_gc_types() {
                    types.push(ty.map_err(text)?);
                }
                encoder
                    .parse_type_section(&mut sections.types, section.clone())
                    .map_err(text)?;
            }
            Payload::ImportSection(section) => {
                for import in section.clone().into_imports() {
                    let import = import.map_err(text)?;
                    let TypeRef::Func(index) = import.ty else {
                        let name = import.name;
                        return Err(format!("it needs `{name}`, which isn't a function"));
                    };
                    functions.push(index);
                    let ty = types[index as usize].clone();
                    imports.push((import.module.into(), import.name.into(), ty));
                }
            }
            Payload::FunctionSection(section) => {
                for index in section.clone() {
                    functions.push(index.map_err(text)?);
                }
                encoder
                    .parse_function_section(&mut sections.functions, section.clone())
                    .map_err(text)?;
            }
            Payload::TableSection(section) => {
                for table in section.clone() {
                    if table.map_err(text)?.ty.initial > MAX_TABLE {
                        return Err(format!("a table can have {MAX_TABLE} entries"));
                    }
                }
            }
            Payload::MemorySection(section) => {
                for memory in section.clone() {
                    let memory = memory.map_err(text)?;
                    has_memory = true;
                    if memory.initial > *pages.end() {
                        return Err(format!("a script can have {MAX_PAGES} pages of memory"));
                    }
                    let most = memory.maximum.unwrap_or(u64::MAX);
                    pages = memory.initial..=most.min(*pages.end());
                }
            }
            Payload::GlobalSection(section) => {
                for (index, entry) in (0..).zip(section.clone()) {
                    global_count += 1;
                    let ty = entry.map_err(text)?.ty;
                    if !ty.mutable {
                        continue;
                    }
                    if !is_number(ty.content_type) {
                        return Err(format!("global {index} can change and isn't a number"));
                    }
                    let name = global(index);
                    sections.exports.export(&name, ExportKind::Global, index);
                    globals.push((name, ty.content_type));
                }
                encoder
                    .parse_global_section(&mut sections.globals, section.clone())
                    .map_err(text)?;
            }
            Payload::ExportSection(section) => {
                has_exports = true;
                for entry in section.clone() {
                    let entry = entry.map_err(text)?;
                    // These want to run once before all others. Nothing here calls them.
                    if matches!(entry.name, "_start" | "_initialize") {
                        return Err("a script has no start function".into());
                    }
                    if entry.name.starts_with(PREFIX) {
                        return Err(format!("only the engine exports `{}`", entry.name));
                    }
                    memory_is_exported |=
                        entry.name == "memory" && entry.kind == ExternalKind::Memory;
                    if entry.kind == ExternalKind::Func {
                        let ty = functions[entry.index as usize];
                        exports.insert(entry.name.to_owned(), types[ty as usize].clone());
                    }
                }
                encoder
                    .parse_export_section(&mut sections.exports, section.clone())
                    .map_err(text)?;
            }
            // It would run before the first call and could change the game.
            Payload::StartSection { .. } => return Err("a script has no start function".into()),
            Payload::CodeSectionEntry(_) => {
                let (function, body) = function.ok_or("a function without a type")?;
                let ty = functions[function.index as usize];
                let mut check = function.into_validator(allocations);
                let counters = Counters::after(functions.len(), global_count)?;
                let result = sections.block(ty, types[ty as usize].results())?;
                let code = count::function(bytes, &body, result, &mut check, &counters)?;
                sections.code.function(&code);
                allocations = check.into_allocations();
            }
            _ => {}
        }
        if let Some((id, range)) = payload.as_section() {
            // The parser went through these bytes, so the range is inside them.
            let range = usize::try_from(range.start)
                .ok()
                .zip(usize::try_from(range.end).ok());
            let data = range.and_then(|(start, end)| bytes.get(start..end));
            sections.raw.insert(id, data.ok_or("a section is cut off")?);
        }
    }
    if !has_exports {
        return Err("it exports nothing".into());
    }
    if has_memory != memory_is_exported {
        return Err("a script has one memory, exported as `memory`".into());
    }
    let counters = Counters::after(functions.len(), global_count)?;
    let most = has_memory.then_some(*pages.end());
    Ok(Prepared {
        bytes: sections.finish(&counters, most),
        globals,
        has_memory,
        imports,
        exports,
    })
}

impl Sections<'_> {
    /// The type of a block that gives `results`, which are those of the function type `ty`. Only a
    /// block with several needs an entry among the types. The function's own doesn't fit: a block
    /// of that type would also take the function's parameters from the stack.
    fn block(&mut self, ty: u32, results: &[wasmparser::ValType]) -> Result<BlockType, String> {
        let results = results.iter().map(|&ty| RoundtripReencoder.val_type(ty));
        let results: Vec<ValType> = results.collect::<Result<_, _>>().map_err(text)?;
        Ok(match results[..] {
            [] => BlockType::Empty,
            [result] => BlockType::Result(result),
            _ => {
                let types = &mut self.types;
                BlockType::FunctionType(*self.blocks.entry(ty).or_insert_with(|| {
                    let index = types.len();
                    types.ty().function([], results);
                    index
                }))
            }
        })
    }

    /// Adds the engine's own functions and globals, and writes it all.
    fn finish(mut self, counters: &Counters, pages: Option<u64>) -> Vec<u8> {
        let ty = self.types.len();
        self.types.ty().function([ValType::I32], [ValType::I32]);
        for code in counters.functions(pages) {
            self.functions.function(ty);
            self.code.function(&code);
        }
        for (name, index) in [
            (FUEL, counters.fuel),
            (DEPTH, counters.depth),
            (NO_MEMORY, counters.no_memory),
        ] {
            let ty = GlobalType {
                val_type: ValType::I32,
                mutable: true,
                shared: false,
            };
            self.globals.global(ty, &ConstExpr::i32_const(0));
            self.exports.export(name, ExportKind::Global, index);
        }

        let mut module = Module::new();
        // In the order that the format asks for. The rest is debug information.
        for id in [
            SectionId::Type,
            SectionId::Import,
            SectionId::Function,
            SectionId::Table,
            SectionId::Memory,
            SectionId::Global,
            SectionId::Export,
            SectionId::Element,
            SectionId::DataCount,
            SectionId::Code,
            SectionId::Data,
        ] {
            match id {
                SectionId::Type => module.section(&self.types),
                SectionId::Function => module.section(&self.functions),
                SectionId::Global => module.section(&self.globals),
                SectionId::Export => module.section(&self.exports),
                SectionId::Code => module.section(&self.code),
                _ => match self.raw.get(&id.into()) {
                    Some(data) => module.section(&RawSection {
                        id: id.into(),
                        data,
                    }),
                    None => &mut module,
                },
            };
        }
        module.finish()
    }
}

fn is_number(ty: wasmparser::ValType) -> bool {
    use wasmparser::ValType::{F32, F64, I32, I64};
    matches!(ty, I32 | I64 | F32 | F64)
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use wasm_encoder::{Function, Instruction};

    use super::*;

    /// A module with one exported function for each of `types`, given as results, and `body` as
    /// the code of each.
    fn module(types: &[&[ValType]], body: &[Instruction]) -> Vec<u8> {
        let (mut section, mut functions) = (TypeSection::new(), FunctionSection::new());
        let (mut exports, mut code) = (ExportSection::new(), CodeSection::new());
        for (index, results) in (0..).zip(types) {
            section.ty().function([], results.iter().copied());
            functions.function(index);
            exports.export(&format!("f{index}"), ExportKind::Func, index);
            let mut function = Function::new([]);
            for instruction in body {
                function.instruction(instruction);
            }
            for &result in *results {
                function.instruction(&match result {
                    ValType::I64 => Instruction::I64Const(0),
                    _ => Instruction::I32Const(0),
                });
            }
            code.function(function.instruction(&Instruction::End));
        }
        let mut module = Module::new();
        module
            .section(&section)
            .section(&functions)
            .section(&exports)
            .section(&code);
        module.finish()
    }

    /// The operators of each function in the prepared module, the engine's own included.
    fn code(bytes: &[u8]) -> Vec<Vec<String>> {
        let prepared = prepare(bytes).unwrap();
        let mut functions = vec![];
        for payload in Parser::new(0).parse_all(&prepared.bytes) {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                let reader = body.get_operators_reader().unwrap();
                let operators = reader.into_iter().map(|o| format!("{:?}", o.unwrap()));
                functions.push(operators.collect());
            }
        }
        functions
    }

    fn type_count(bytes: &[u8]) -> u32 {
        let prepared = prepare(bytes).unwrap();
        let types = Parser::new(0)
            .parse_all(&prepared.bytes)
            .find_map(|p| match p {
                Ok(Payload::TypeSection(types)) => Some(types.count()),
                _ => None,
            });
        types.unwrap()
    }

    /// A block type that names a function type needs an entry of its own. Only several results
    /// need one, so a script doesn't get more types than it needs.
    #[test]
    fn a_block_of_one_result_or_none_needs_no_new_type() {
        let (none, one, two): (&[_], &[_], &[_]) =
            (&[], &[ValType::I32], &[ValType::I32, ValType::I64]);
        // The engine adds one type, for its own functions.
        assert_eq!(type_count(&module(&[none], &[])), 2);
        assert_eq!(type_count(&module(&[one], &[])), 2);
        assert_eq!(type_count(&module(&[two], &[])), 3);
        assert_eq!(type_count(&module(&[none, one], &[])), 3);
    }

    /// Code that costs nothing, such as nested blocks, takes nothing from the fuel either.
    #[test]
    fn free_code_does_not_count() {
        let fuel = |bytes: &[u8]| {
            let functions = code(bytes);
            let uses = |code: &Vec<String>| {
                let sets = code
                    .iter()
                    .filter(|o| *o == "GlobalSet { global_index: 0 }");
                sets.count()
            };
            functions.iter().map(uses).collect::<Vec<_>>()
        };
        let block = Instruction::Block(BlockType::Empty);
        let end = Instruction::End;
        let free = [block.clone(), Instruction::Nop, block, end.clone(), end];
        // The script's function, then `pay` and `grow` of the engine.
        assert_eq!(fuel(&module(&[&[]], &free)), [0, 1, 0]);
        let costs = [&free[..], &[Instruction::I32Const(1), Instruction::Drop]].concat();
        assert_eq!(fuel(&module(&[&[]], &costs)), [1, 1, 0]);
    }
}
