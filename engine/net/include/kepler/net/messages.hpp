#pragma once

#include "kepler/core/types.hpp"
#include "kepler/core/uuid.hpp"

#include <cstring>
#include <optional>
#include <stdexcept>
#include <string>
#include <vector>

namespace kepler::net {

enum class MessageType : u8 {
    Connect = 1,
    Disconnect = 2,
    Heartbeat = 3,
    Snapshot = 10,
    SnapshotDelta = 11,
    SnapshotAck = 12,
    ClientInput = 20,
    InputAck = 21,
    EntitySpawn = 30,
    EntityDestroy = 31,
    ComponentUpdate = 32,
    RpcCall = 40
};

struct NetMessage {
    MessageType type = MessageType::Heartbeat;
    u32 sequence = 0;
    u32 ack = 0;
    u32 payload_size = 0;
    std::vector<u8> payload;

    std::vector<u8> serialize() const;
    static std::optional<NetMessage> deserialize(const std::vector<u8>& data);
};

class PayloadWriter {
public:
    void write_u8(u8 val);
    void write_u16(u16 val);
    void write_u32(u32 val);
    void write_u64(u64 val);
    void write_f32(f32 val);
    void write_string(const std::string& str);
    void write_uuid(const UUID& uuid);

    const std::vector<u8>& data() const { return buffer_; }
    std::size_t size() const { return buffer_.size(); }

private:
    std::vector<u8> buffer_;
};

class PayloadReader {
public:
    explicit PayloadReader(const std::vector<u8>& data);

    u8 read_u8();
    u16 read_u16();
    u32 read_u32();
    u64 read_u64();
    f32 read_f32();
    std::string read_string();
    UUID read_uuid();

    bool has_remaining() const;
    std::size_t remaining() const;

private:
    const std::vector<u8>& data_;
    std::size_t offset_ = 0;
    void check_remaining(std::size_t needed) const;
};

} // namespace kepler::net
