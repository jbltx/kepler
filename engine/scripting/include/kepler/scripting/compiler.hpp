#pragma once
#include "kepler/scripting/node_graph.hpp"
#include "kepler/core/types.hpp"
#include <vector>
#include <optional>

namespace kepler::scripting {

/// Opcodes for the Kepler scripting VM.
enum class Opcode : u8 {
    Nop = 0,
    LoadConstF,
    LoadConstI,
    LoadConstB,

    AddF,
    SubF,
    MulF,
    DivF,

    And,
    Or,
    Not,

    GreaterThan,
    LessThan,

    CopyReg,

    Halt
};

/// A single bytecode instruction.
struct Instruction {
    Opcode op = Opcode::Nop;
    u8 dst = 0;
    u8 srcA = 0;
    u8 srcB = 0;

    union {
        f32 float_val;
        i32 int_val;
        bool bool_val;
    } immediate{};
};

/// Compiled bytecode program.
struct Program {
    std::string name;
    std::vector<Instruction> instructions;
    u8 register_count = 0;
    u8 output_register = 0;
};

/// Compiles a NodeGraph into bytecode for the VM.
class Compiler {
public:
    /// Compile a node graph into a program. Returns std::nullopt on failure.
    std::optional<Program> compile(const NodeGraph& graph) const;

private:
    struct RegisterMap {
        std::unordered_map<UUID, std::vector<u8>> node_output_regs;
        u8 next_reg = 0;

        u8 allocate() { return next_reg++; }
    };

    bool compile_node(const Node& node, const NodeGraph& graph,
                      RegisterMap& regs, std::vector<Instruction>& instructions) const;

    std::optional<std::pair<UUID, u32>> find_source(
        const NodeGraph& graph, const UUID& node_id, u32 input_pin) const;
};

} // namespace kepler::scripting
