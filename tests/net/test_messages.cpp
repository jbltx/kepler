#include <gtest/gtest.h>
#include "kepler/net/messages.hpp"

using namespace kepler;
using namespace kepler::net;

TEST(NetMessage, SerializeDeserializeRoundTrip) {
    NetMessage msg;
    msg.type = MessageType::EntitySpawn;
    msg.sequence = 42;
    msg.ack = 10;
    msg.payload = {0xDE, 0xAD, 0xBE, 0xEF};

    auto bytes = msg.serialize();
    auto result = NetMessage::deserialize(bytes);

    ASSERT_TRUE(result.has_value());
    EXPECT_EQ(result->type, MessageType::EntitySpawn);
    EXPECT_EQ(result->sequence, 42u);
    EXPECT_EQ(result->ack, 10u);
    EXPECT_EQ(result->payload.size(), 4u);
    EXPECT_EQ(result->payload[0], 0xDE);
}

TEST(NetMessage, DeserializeTooShortReturnsNullopt) {
    std::vector<u8> short_data = {0x01, 0x02};
    auto result = NetMessage::deserialize(short_data);
    EXPECT_FALSE(result.has_value());
}

TEST(NetMessage, EmptyPayloadRoundTrip) {
    NetMessage msg;
    msg.type = MessageType::Heartbeat;
    msg.sequence = 1;
    msg.ack = 0;

    auto bytes = msg.serialize();
    auto result = NetMessage::deserialize(bytes);

    ASSERT_TRUE(result.has_value());
    EXPECT_EQ(result->type, MessageType::Heartbeat);
    EXPECT_TRUE(result->payload.empty());
}

TEST(PayloadWriterReader, U8RoundTrip) {
    PayloadWriter w;
    w.write_u8(0xFF);
    w.write_u8(0x00);
    w.write_u8(42);

    PayloadReader r(w.data());
    EXPECT_EQ(r.read_u8(), 0xFF);
    EXPECT_EQ(r.read_u8(), 0x00);
    EXPECT_EQ(r.read_u8(), 42);
    EXPECT_FALSE(r.has_remaining());
}

TEST(PayloadWriterReader, U16RoundTrip) {
    PayloadWriter w;
    w.write_u16(0x1234);
    w.write_u16(65535);

    PayloadReader r(w.data());
    EXPECT_EQ(r.read_u16(), 0x1234);
    EXPECT_EQ(r.read_u16(), 65535);
}

TEST(PayloadWriterReader, U32AndU64RoundTrip) {
    PayloadWriter w;
    w.write_u32(0xDEADBEEF);
    w.write_u64(0x123456789ABCDEF0ULL);

    PayloadReader r(w.data());
    EXPECT_EQ(r.read_u32(), 0xDEADBEEFu);
    EXPECT_EQ(r.read_u64(), 0x123456789ABCDEF0ULL);
}

TEST(PayloadWriterReader, F32RoundTrip) {
    PayloadWriter w;
    w.write_f32(3.14f);
    w.write_f32(-1.0f);

    PayloadReader r(w.data());
    EXPECT_FLOAT_EQ(r.read_f32(), 3.14f);
    EXPECT_FLOAT_EQ(r.read_f32(), -1.0f);
}

TEST(PayloadWriterReader, StringRoundTrip) {
    PayloadWriter w;
    w.write_string("hello world");
    w.write_string("");
    w.write_string("test");

    PayloadReader r(w.data());
    EXPECT_EQ(r.read_string(), "hello world");
    EXPECT_EQ(r.read_string(), "");
    EXPECT_EQ(r.read_string(), "test");
}

TEST(PayloadWriterReader, UUIDRoundTrip) {
    auto uuid = UUID::generate();
    PayloadWriter w;
    w.write_uuid(uuid);

    PayloadReader r(w.data());
    auto read_uuid = r.read_uuid();
    EXPECT_EQ(read_uuid, uuid);
}

TEST(PayloadReader, ReadPastEndThrows) {
    PayloadWriter w;
    w.write_u8(1);

    PayloadReader r(w.data());
    r.read_u8();
    EXPECT_THROW(r.read_u8(), std::runtime_error);
}
