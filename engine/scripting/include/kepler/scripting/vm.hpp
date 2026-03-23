#pragma once
#include "kepler/scripting/compiler.hpp"

namespace kepler::scripting {

/// Maximum number of registers in the VM.
constexpr u32 MAX_REGISTERS = 256;

/// A value that can be stored in a VM register.
struct Value {
    enum class Type { Float, Int, Bool, Nil };
    Type type = Type::Nil;
    union {
        f32 float_val;
        i32 int_val;
        bool bool_val;
    } data{};

    static Value from_float(f32 v);
    static Value from_int(i32 v);
    static Value from_bool(bool v);
    static Value nil();

    f32 as_float() const;
    i32 as_int() const;
    bool as_bool() const;
};

/// Simple register-based virtual machine for executing compiled node graphs.
class VM {
public:
    /// Execute a compiled program. Returns the value of the output register.
    Value execute(const Program& program);

    /// Set an input register value before execution.
    void set_register(u8 reg, Value value);

    /// Get the value of a register after execution.
    Value get_register(u8 reg) const;

    /// Get the number of instructions executed in the last run.
    u32 instructions_executed() const { return instructions_executed_; }

private:
    Value registers_[MAX_REGISTERS]{};
    u32 instructions_executed_ = 0;

    void execute_instruction(const Instruction& instr);
};

} // namespace kepler::scripting
