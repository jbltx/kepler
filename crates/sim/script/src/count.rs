//! Puts limits into the code of a script, and the same NaN.
//!
//! **Instructions.** Each stretch of code without a jump starts by taking its number of instructions
//! from a global. Below zero, the script stops. Instructions that clear or copy memory also cost
//! their length.
//!
//! **Nested calls.** Each function takes the size of its frame from another global, and gives it back
//! at its end. Engines have different stacks, and different frames for the same function. The limit
//! is far below what any of them has, so this one always comes first.
//!
//! **NaN.** The standard leaves the bits open that a calculation gives, and x64 and arm64 differ. A
//! script can see them, for example with `to_bits`. So each calculation that can give a NaN is
//! followed by a check that puts the usual one in its place. Only calculations need it: loads,
//! stores and constants keep their bits. It can't wait until the script stores the number, because a
//! compiler may move whole numbers as an `f64`, and some of them look like a NaN.

use wasm_encoder::{
    BlockType, Function, InstructionSink, ValType,
    reencode::{Reencode, RoundtripReencoder},
};
use wasmparser::{FuncType, FuncValidator, FunctionBody, Operator, WasmModuleResources};

/// What the calls inside each other can take together, in bytes as [`frame`] counts them. wasmtime
/// has 512 KiB, and browsers have about as much in a worker and more in a page.
pub const MAX_DEPTH: i32 = 128 * 1024;

/// Clearing or copying 2^3 bytes costs as much as an instruction.
const BYTES_SHIFT: i32 = 3;

/// The indices of the globals and functions that the engine adds.
pub struct Counters {
    pub fuel: u32,
    pub depth: u32,
    pub no_memory: u32,
    /// Takes a length from the stack, pays for it and puts it back.
    pay: u32,
    /// Does what `memory.grow` does.
    grow: u32,
}

impl Counters {
    /// They come after those of the script.
    pub fn after(functions: usize, globals: u32) -> Result<Self, String> {
        let functions = u32::try_from(functions).map_err(|e| e.to_string())?;
        Ok(Self {
            fuel: globals,
            depth: globals + 1,
            no_memory: globals + 2,
            pay: functions,
            grow: functions + 1,
        })
    }

    /// The code of `pay` and `grow`. `pages` is the most that the memory can have, if there is one.
    pub fn functions(&self, pages: Option<u64>) -> [Function; 2] {
        let mut pay = Function::new([]);
        pay.instructions()
            .global_get(self.fuel)
            .local_get(0)
            .i32_const(BYTES_SHIFT)
            .i32_shr_u()
            .i32_sub()
            .global_set(self.fuel);
        stop_below_zero(&mut pay.instructions(), self.fuel);
        pay.instructions().local_get(0).end();

        let mut grow = Function::new([]);
        if let Some(pages) = pages {
            let pages = i32::try_from(pages).expect("at most `MAX_PAGES`");
            grow.instructions()
                .local_get(0)
                .i32_const(pages)
                .memory_size(0)
                .i32_sub()
                .i32_gt_u()
                .if_(BlockType::Empty)
                .i32_const(-1)
                .return_()
                .end()
                // There is room, so this only fails if the machine has no memory left. A -1 would
                // let the script go on in another way than on other machines.
                .local_get(0)
                .memory_grow(0)
                .local_tee(0)
                .i32_const(-1)
                .i32_eq()
                .if_(BlockType::Empty)
                .i32_const(1)
                .global_set(self.no_memory)
                .unreachable()
                .end();
        }
        grow.instructions().local_get(0).end();
        [pay, grow]
    }
}

fn stop_below_zero(code: &mut InstructionSink, global: u32) {
    code.global_get(global)
        .i32_const(0)
        .i32_lt_s()
        .if_(BlockType::Empty)
        .unreachable()
        .end();
}

/// What a function takes from the stack, in bytes. An engine keeps some values in registers and
/// needs some space of its own, so this is about the most and not exact.
fn frame(locals: u32, operands: u32) -> i32 {
    let values = i64::from(locals) + i64::from(operands);
    i32::try_from(64 + 16 * values).unwrap_or(i32::MAX)
}

/// Code whose first part needs its number of instructions, which only the end tells.
struct Code {
    done: Vec<u8>,
    /// Since the last place that a jump can come to or leave from.
    stretch: Vec<u8>,
    cost: i32,
    fuel: u32,
}

impl Code {
    fn end_stretch(&mut self) {
        if self.cost > 0 {
            let mut code = InstructionSink::new(&mut self.done);
            code.global_get(self.fuel)
                .i32_const(self.cost)
                .i32_sub()
                .global_set(self.fuel);
            stop_below_zero(&mut code, self.fuel);
        }
        self.done.append(&mut self.stretch);
        self.cost = 0;
    }
}

/// Checks a function of the module `bytes` and writes it again with the counting.
pub fn function(
    bytes: &[u8],
    body: &FunctionBody,
    ty: &FuncType,
    check: &mut FuncValidator<impl WasmModuleResources>,
    counters: &Counters,
) -> Result<Function, String> {
    let text = |e: wasmparser::BinaryReaderError| e.to_string();
    let value = |ty| {
        let ty = RoundtripReencoder.val_type(ty);
        ty.map_err(|e| e.to_string())
    };
    let result = match ty.results() {
        [] => BlockType::Empty,
        &[ty] => BlockType::Result(value(ty)?),
        _ => return Err("a function has more than one result".into()),
    };

    check
        .read_locals(&mut body.get_binary_reader())
        .map_err(text)?;
    let mut locals = vec![];
    for group in body.get_locals_reader().map_err(text)? {
        let (count, ty) = group.map_err(text)?;
        locals.push((count, value(ty)?));
    }
    // To look at a number twice.
    let f32_local = check.len_locals();
    let f64_local = f32_local + 1;
    locals.extend([(1, ValType::F32), (1, ValType::F64)]);

    let mut code = Code {
        done: vec![],
        stretch: vec![],
        cost: 0,
        fuel: counters.fuel,
    };
    let mut operands = 0;
    let mut reader = body.get_operators_reader().map_err(text)?;
    while !reader.eof() {
        let (operator, start) = reader.read_with_offset().map_err(text)?;
        let end = reader.original_position();
        let blocks = check.control_stack_height();
        check.op(start, &operator).map_err(text)?;
        operands = operands.max(check.operand_stack_height());
        refuse(&operator)?;

        code.cost += i32::from(!is_free(&operator));
        let mut out = InstructionSink::new(&mut code.stretch);
        match operator {
            // The function's own code becomes a block, see below. This leaves it.
            Operator::Return => {
                out.br(blocks - 1);
            }
            Operator::MemoryGrow { .. } => {
                out.call(counters.grow);
            }
            _ => {
                if let Operator::MemoryFill { .. }
                | Operator::MemoryCopy { .. }
                | Operator::MemoryInit { .. } = operator
                {
                    out.call(counters.pay);
                }
                // The parser just read these bytes.
                code.stretch
                    .extend_from_slice(&bytes[start as usize..end as usize]);
            }
        }
        let mut out = InstructionSink::new(&mut code.stretch);
        match open_nan(&operator) {
            Some(ValType::F32) => {
                out.local_tee(f32_local)
                    .f32_const(f32::from_bits(0x7fc0_0000).into())
                    .local_get(f32_local)
                    .local_get(f32_local)
                    .f32_eq()
                    .select();
            }
            Some(_) => {
                out.local_tee(f64_local)
                    .f64_const(f64::from_bits(0x7ff8_0000_0000_0000).into())
                    .local_get(f64_local)
                    .local_get(f64_local)
                    .f64_eq()
                    .select();
            }
            None => {}
        }
        if matches!(
            operator,
            Operator::Loop { .. }
                | Operator::If { .. }
                | Operator::Else
                | Operator::End
                | Operator::BrIf { .. }
        ) {
            code.end_stretch();
        }
    }
    reader.finish().map_err(text)?;

    let frame = frame(f64_local + 1, operands);
    let mut whole = Function::new(locals);
    let mut out = whole.instructions();
    out.global_get(counters.depth)
        .i32_const(frame)
        .i32_sub()
        .global_set(counters.depth);
    stop_below_zero(&mut out, counters.depth);
    // Every way out of the function ends this block: its last `end` closes it, and a jump to the
    // function's own label now means the block.
    out.block(result);
    whole.raw(code.done);
    whole
        .instructions()
        .global_get(counters.depth)
        .i32_const(frame)
        .i32_add()
        .global_set(counters.depth)
        .end();
    Ok(whole)
}

/// These give no machine code, or next to none.
fn is_free(operator: &Operator) -> bool {
    matches!(
        operator,
        Operator::Nop
            | Operator::Drop
            | Operator::Block { .. }
            | Operator::Loop { .. }
            | Operator::Else
            | Operator::End
            | Operator::Return
            | Operator::Unreachable
    )
}

/// The type of the result, if it can be a NaN whose bits the standard leaves open.
fn open_nan(operator: &Operator) -> Option<ValType> {
    use Operator as O;
    match operator {
        O::F32Add
        | O::F32Sub
        | O::F32Mul
        | O::F32Div
        | O::F32Min
        | O::F32Max
        | O::F32Sqrt
        | O::F32Ceil
        | O::F32Floor
        | O::F32Trunc
        | O::F32Nearest
        | O::F32DemoteF64 => Some(ValType::F32),
        O::F64Add
        | O::F64Sub
        | O::F64Mul
        | O::F64Div
        | O::F64Min
        | O::F64Max
        | O::F64Sqrt
        | O::F64Ceil
        | O::F64Floor
        | O::F64Trunc
        | O::F64Nearest
        | O::F64PromoteF32 => Some(ValType::F64),
        _ => None,
    }
}

fn refuse(operator: &Operator) -> Result<(), String> {
    // Tables and dropped segments can't be read back.
    if matches!(
        operator,
        Operator::TableSet { .. }
            | Operator::TableGrow { .. }
            | Operator::TableFill { .. }
            | Operator::TableCopy { .. }
            | Operator::TableInit { .. }
            | Operator::ElemDrop { .. }
            | Operator::DataDrop { .. }
    ) {
        return Err(format!("a snapshot would miss what {operator:?} changes"));
    }
    match simd(operator) {
        // `F32x4...` and `F64x2...`. Several numbers at once would need a NaN check of their own.
        Some(name) if name.starts_with('F') => {
            Err(format!("{name} calculates with several floats at once"))
        }
        _ => Ok(()),
    }
}

/// The name of an instruction that works on several numbers at once.
fn simd(operator: &Operator) -> Option<&'static str> {
    macro_rules! name {
        ($(@$proposal:ident $name:ident $({ $($field:ident: $ty:ty),* })?
            => $visit:ident ($($arity:tt)*))*) => {
            match operator {
                $(Operator::$name { .. } => Some(stringify!($name)),)*
                _ => None,
            }
        };
    }
    wasmparser::for_each_visit_simd_operator!(name)
}
