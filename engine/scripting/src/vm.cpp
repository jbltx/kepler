#include "kepler/scripting/vm.hpp"
#include <cmath>

namespace kepler::scripting {

Value Value::from_float(f32 v) {
    Value val;
    val.type = Type::Float;
    val.data.float_val = v;
    return val;
}

Value Value::from_int(i32 v) {
    Value val;
    val.type = Type::Int;
    val.data.int_val = v;
    return val;
}

Value Value::from_bool(bool v) {
    Value val;
    val.type = Type::Bool;
    val.data.bool_val = v;
    return val;
}

Value Value::nil() {
    return Value{};
}

f32 Value::as_float() const { return data.float_val; }
i32 Value::as_int() const { return data.int_val; }
bool Value::as_bool() const { return data.bool_val; }

Value VM::execute(const Program& program) {
    instructions_executed_ = 0;

    // Clear registers
    for (u32 i = 0; i < MAX_REGISTERS; ++i) {
        registers_[i] = Value::nil();
    }

    for (const auto& instr : program.instructions) {
        if (instr.op == Opcode::Halt) {
            instructions_executed_++;
            break;
        }
        execute_instruction(instr);
        instructions_executed_++;
    }

    return registers_[program.output_register];
}

void VM::set_register(u8 reg, Value value) {
    registers_[reg] = value;
}

Value VM::get_register(u8 reg) const {
    return registers_[reg];
}

void VM::execute_instruction(const Instruction& instr) {
    switch (instr.op) {
        case Opcode::LoadConstF:
            registers_[instr.dst] = Value::from_float(instr.immediate.float_val);
            break;
        case Opcode::LoadConstI:
            registers_[instr.dst] = Value::from_int(instr.immediate.int_val);
            break;
        case Opcode::LoadConstB:
            registers_[instr.dst] = Value::from_bool(instr.immediate.bool_val);
            break;
        case Opcode::AddF:
            registers_[instr.dst] = Value::from_float(
                registers_[instr.srcA].as_float() + registers_[instr.srcB].as_float());
            break;
        case Opcode::SubF:
            registers_[instr.dst] = Value::from_float(
                registers_[instr.srcA].as_float() - registers_[instr.srcB].as_float());
            break;
        case Opcode::MulF:
            registers_[instr.dst] = Value::from_float(
                registers_[instr.srcA].as_float() * registers_[instr.srcB].as_float());
            break;
        case Opcode::DivF: {
            f32 divisor = registers_[instr.srcB].as_float();
            registers_[instr.dst] = Value::from_float(
                divisor == 0.0f ? 0.0f : registers_[instr.srcA].as_float() / divisor);
            break;
        }
        case Opcode::And:
            registers_[instr.dst] = Value::from_bool(
                registers_[instr.srcA].as_bool() && registers_[instr.srcB].as_bool());
            break;
        case Opcode::Or:
            registers_[instr.dst] = Value::from_bool(
                registers_[instr.srcA].as_bool() || registers_[instr.srcB].as_bool());
            break;
        case Opcode::Not:
            registers_[instr.dst] = Value::from_bool(!registers_[instr.srcA].as_bool());
            break;
        case Opcode::GreaterThan:
            registers_[instr.dst] = Value::from_bool(
                registers_[instr.srcA].as_float() > registers_[instr.srcB].as_float());
            break;
        case Opcode::LessThan:
            registers_[instr.dst] = Value::from_bool(
                registers_[instr.srcA].as_float() < registers_[instr.srcB].as_float());
            break;
        case Opcode::CopyReg:
            registers_[instr.dst] = registers_[instr.srcA];
            break;
        case Opcode::Nop:
        case Opcode::Halt:
            break;
    }
}

} // namespace kepler::scripting
