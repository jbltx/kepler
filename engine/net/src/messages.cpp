#include "kepler/net/messages.hpp"

namespace kepler::net {

// --- NetMessage ---

std::vector<u8> NetMessage::serialize() const {
    std::vector<u8> out;
    out.reserve(13 + payload.size());
    out.push_back(static_cast<u8>(type));
    auto write32 = [&](u32 v) {
        out.push_back(static_cast<u8>(v & 0xFF));
        out.push_back(static_cast<u8>((v >> 8) & 0xFF));
        out.push_back(static_cast<u8>((v >> 16) & 0xFF));
        out.push_back(static_cast<u8>((v >> 24) & 0xFF));
    };
    write32(sequence);
    write32(ack);
    write32(static_cast<u32>(payload.size()));
    out.insert(out.end(), payload.begin(), payload.end());
    return out;
}

std::optional<NetMessage> NetMessage::deserialize(const std::vector<u8>& data) {
    if (data.size() < 13) return std::nullopt;
    auto read32 = [&](std::size_t off) -> u32 {
        return static_cast<u32>(data[off])
             | (static_cast<u32>(data[off+1]) << 8)
             | (static_cast<u32>(data[off+2]) << 16)
             | (static_cast<u32>(data[off+3]) << 24);
    };
    NetMessage msg;
    msg.type = static_cast<MessageType>(data[0]);
    msg.sequence = read32(1);
    msg.ack = read32(5);
    msg.payload_size = read32(9);
    if (data.size() < 13 + msg.payload_size) return std::nullopt;
    msg.payload.assign(data.begin() + 13, data.begin() + 13 + msg.payload_size);
    return msg;
}

// --- PayloadWriter ---

void PayloadWriter::write_u8(u8 val) { buffer_.push_back(val); }

void PayloadWriter::write_u16(u16 val) {
    buffer_.push_back(static_cast<u8>(val & 0xFF));
    buffer_.push_back(static_cast<u8>((val >> 8) & 0xFF));
}

void PayloadWriter::write_u32(u32 val) {
    for (int i = 0; i < 4; ++i) buffer_.push_back(static_cast<u8>((val >> (i*8)) & 0xFF));
}

void PayloadWriter::write_u64(u64 val) {
    for (int i = 0; i < 8; ++i) buffer_.push_back(static_cast<u8>((val >> (i*8)) & 0xFF));
}

void PayloadWriter::write_f32(f32 val) {
    u32 bits;
    std::memcpy(&bits, &val, sizeof(bits));
    write_u32(bits);
}

void PayloadWriter::write_string(const std::string& str) {
    write_u32(static_cast<u32>(str.size()));
    buffer_.insert(buffer_.end(), str.begin(), str.end());
}

void PayloadWriter::write_uuid(const UUID& uuid) {
    buffer_.insert(buffer_.end(), uuid.data.begin(), uuid.data.end());
}

// --- PayloadReader ---

PayloadReader::PayloadReader(const std::vector<u8>& data) : data_(data) {}

void PayloadReader::check_remaining(std::size_t needed) const {
    if (offset_ + needed > data_.size())
        throw std::runtime_error("PayloadReader: read past end of buffer");
}

bool PayloadReader::has_remaining() const { return offset_ < data_.size(); }
std::size_t PayloadReader::remaining() const { return data_.size() - offset_; }

u8 PayloadReader::read_u8() { check_remaining(1); return data_[offset_++]; }

u16 PayloadReader::read_u16() {
    check_remaining(2);
    u16 v = static_cast<u16>(data_[offset_]) | (static_cast<u16>(data_[offset_+1]) << 8);
    offset_ += 2;
    return v;
}

u32 PayloadReader::read_u32() {
    check_remaining(4);
    u32 v = 0;
    for (int i = 0; i < 4; ++i) v |= static_cast<u32>(data_[offset_+i]) << (i*8);
    offset_ += 4;
    return v;
}

u64 PayloadReader::read_u64() {
    check_remaining(8);
    u64 v = 0;
    for (int i = 0; i < 8; ++i) v |= static_cast<u64>(data_[offset_+i]) << (i*8);
    offset_ += 8;
    return v;
}

f32 PayloadReader::read_f32() {
    u32 bits = read_u32();
    f32 val;
    std::memcpy(&val, &bits, sizeof(val));
    return val;
}

std::string PayloadReader::read_string() {
    u32 len = read_u32();
    check_remaining(len);
    std::string s(data_.begin() + offset_, data_.begin() + offset_ + len);
    offset_ += len;
    return s;
}

UUID PayloadReader::read_uuid() {
    check_remaining(16);
    UUID uuid;
    std::memcpy(uuid.data.data(), data_.data() + offset_, 16);
    offset_ += 16;
    return uuid;
}

} // namespace kepler::net
