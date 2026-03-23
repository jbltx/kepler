#include "kepler/scripting/compiler.hpp"
#include <cstdlib>

namespace kepler::scripting {

std::optional<Program> Compiler::compile(const NodeGraph& graph) const {
    if (!graph.validate()) return std::nullopt;

    auto order = graph.topological_sort();
    if (order.empty() && graph.node_count() > 0) return std::nullopt;

    Program program;
    program.name = graph.name();

    RegisterMap regs;
    std::vector<Instruction> instructions;

    // Allocate output registers for each node in topological order
    for (const auto& node_id : order) {
        const Node* node = graph.find_node(node_id);
        if (!node) return std::nullopt;

        std::vector<u8> out_regs;
        for (std::size_t i = 0; i < node->outputs.size(); ++i) {
            out_regs.push_back(regs.allocate());
        }
        regs.node_output_regs[node_id] = std::move(out_regs);
    }

    // Compile each node
    for (const auto& node_id : order) {
        const Node* node = graph.find_node(node_id);
        if (!node) return std::nullopt;

        if (!compile_node(*node, graph, regs, instructions)) {
            return std::nullopt;
        }
    }

    Instruction halt;
    halt.op = Opcode::Halt;
    instructions.push_back(halt);

    program.instructions = std::move(instructions);
    program.register_count = regs.next_reg;

    // The output register is the last node's first output register
    if (!order.empty()) {
        auto it = regs.node_output_regs.find(order.back());
        if (it != regs.node_output_regs.end() && !it->second.empty()) {
            program.output_register = it->second[0];
        }
    }

    return program;
}

bool Compiler::compile_node(const Node& node, const NodeGraph& graph,
                            RegisterMap& regs,
                            std::vector<Instruction>& instructions) const {
    auto& out_regs = regs.node_output_regs[node.id];

    // Helper to get the register that feeds a specific input pin
    auto get_input_reg = [&](u32 input_pin) -> std::optional<u8> {
        auto source = find_source(graph, node.id, input_pin);
        if (!source) return std::nullopt;

        auto it = regs.node_output_regs.find(source->first);
        if (it == regs.node_output_regs.end()) return std::nullopt;

        // Find the index of the source pin in the source node's outputs
        const Node* src_node = graph.find_node(source->first);
        if (!src_node) return std::nullopt;

        for (std::size_t i = 0; i < src_node->outputs.size(); ++i) {
            if (src_node->outputs[i].id == source->second) {
                if (i < it->second.size()) return it->second[i];
            }
        }
        return std::nullopt;
    };

    const auto& type = node.type_name;

    if (type == "value/constant_float") {
        Instruction instr;
        instr.op = Opcode::LoadConstF;
        instr.dst = out_regs[0];
        auto cit = node.config.find("value");
        instr.immediate.float_val = (cit != node.config.end())
            ? std::strtof(cit->second.c_str(), nullptr) : 0.0f;
        instructions.push_back(instr);
    } else if (type == "value/constant_int") {
        Instruction instr;
        instr.op = Opcode::LoadConstI;
        instr.dst = out_regs[0];
        auto cit = node.config.find("value");
        instr.immediate.int_val = (cit != node.config.end())
            ? static_cast<i32>(std::strtol(cit->second.c_str(), nullptr, 10)) : 0;
        instructions.push_back(instr);
    } else if (type == "value/constant_bool") {
        Instruction instr;
        instr.op = Opcode::LoadConstB;
        instr.dst = out_regs[0];
        auto cit = node.config.find("value");
        instr.immediate.bool_val = (cit != node.config.end()) && cit->second == "true";
        instructions.push_back(instr);
    } else if (type == "math/add" || type == "math/subtract" ||
               type == "math/multiply" || type == "math/divide") {
        auto regA = get_input_reg(0);
        auto regB = get_input_reg(1);
        if (!regA || !regB) return false;

        Instruction instr;
        if (type == "math/add")       instr.op = Opcode::AddF;
        else if (type == "math/subtract")  instr.op = Opcode::SubF;
        else if (type == "math/multiply")  instr.op = Opcode::MulF;
        else                               instr.op = Opcode::DivF;

        instr.dst = out_regs[0];
        instr.srcA = *regA;
        instr.srcB = *regB;
        instructions.push_back(instr);
    } else if (type == "logic/and" || type == "logic/or") {
        auto regA = get_input_reg(0);
        auto regB = get_input_reg(1);
        if (!regA || !regB) return false;

        Instruction instr;
        instr.op = (type == "logic/and") ? Opcode::And : Opcode::Or;
        instr.dst = out_regs[0];
        instr.srcA = *regA;
        instr.srcB = *regB;
        instructions.push_back(instr);
    } else if (type == "logic/not") {
        auto regA = get_input_reg(0);
        if (!regA) return false;

        Instruction instr;
        instr.op = Opcode::Not;
        instr.dst = out_regs[0];
        instr.srcA = *regA;
        instructions.push_back(instr);
    } else if (type == "logic/greater_than" || type == "logic/less_than") {
        auto regA = get_input_reg(0);
        auto regB = get_input_reg(1);
        if (!regA || !regB) return false;

        Instruction instr;
        instr.op = (type == "logic/greater_than") ? Opcode::GreaterThan : Opcode::LessThan;
        instr.dst = out_regs[0];
        instr.srcA = *regA;
        instr.srcB = *regB;
        instructions.push_back(instr);
    } else if (type == "flow/branch") {
        auto regCond = get_input_reg(0);
        if (!regCond) return false;

        // Copy condition to True output
        Instruction copyTrue;
        copyTrue.op = Opcode::CopyReg;
        copyTrue.dst = out_regs[0];
        copyTrue.srcA = *regCond;
        instructions.push_back(copyTrue);

        // Negate condition for False output
        if (out_regs.size() > 1) {
            Instruction notInstr;
            notInstr.op = Opcode::Not;
            notInstr.dst = out_regs[1];
            notInstr.srcA = *regCond;
            instructions.push_back(notInstr);
        }
    } else {
        return false;
    }

    return true;
}

std::optional<std::pair<UUID, u32>> Compiler::find_source(
    const NodeGraph& graph, const UUID& node_id, u32 input_pin) const {
    for (const auto& c : graph.connections()) {
        if (c.target_node == node_id && c.target_pin == input_pin) {
            return std::make_pair(c.source_node, c.source_pin);
        }
    }
    return std::nullopt;
}

} // namespace kepler::scripting
