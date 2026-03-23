#include <gtest/gtest.h>
#include "kepler/mcp/json_rpc.hpp"

using namespace kepler::mcp;

// --- JsonValue construction ---
TEST(JsonValue, NullConstruction) {
    JsonValue v;
    EXPECT_TRUE(v.is_null());
    EXPECT_FALSE(v.is_bool());
    EXPECT_FALSE(v.is_int());
}

TEST(JsonValue, BoolConstruction) {
    JsonValue v(true);
    EXPECT_TRUE(v.is_bool());
    EXPECT_TRUE(v.as_bool());
    JsonValue f(false);
    EXPECT_FALSE(f.as_bool());
}

TEST(JsonValue, IntConstruction) {
    JsonValue v(static_cast<kepler::i64>(42));
    EXPECT_TRUE(v.is_int());
    EXPECT_EQ(v.as_int(), 42);
}

TEST(JsonValue, FloatConstruction) {
    JsonValue v(3.14);
    EXPECT_TRUE(v.is_float());
    EXPECT_DOUBLE_EQ(v.as_float(), 3.14);
}

TEST(JsonValue, StringConstruction) {
    JsonValue v("hello");
    EXPECT_TRUE(v.is_string());
    EXPECT_EQ(v.as_string(), "hello");
}

TEST(JsonValue, ArrayConstruction) {
    JsonValue::Array arr = {JsonValue(1), JsonValue(2), JsonValue(3)};
    JsonValue v(arr);
    EXPECT_TRUE(v.is_array());
    EXPECT_EQ(v.as_array().size(), 3u);
}

TEST(JsonValue, ObjectConstruction) {
    JsonValue::Object obj = {{"key", JsonValue("value")}};
    JsonValue v(obj);
    EXPECT_TRUE(v.is_object());
    EXPECT_EQ(v["key"].as_string(), "value");
}

TEST(JsonValue, ObjectAccessMissing) {
    JsonValue::Object obj = {{"key", JsonValue("value")}};
    JsonValue v(obj);
    EXPECT_TRUE(v["missing"].is_null());
}

// --- Serialization ---
TEST(JsonValue, SerializeNull) {
    EXPECT_EQ(JsonValue(nullptr).to_json(), "null");
}

TEST(JsonValue, SerializeBool) {
    EXPECT_EQ(JsonValue(true).to_json(), "true");
    EXPECT_EQ(JsonValue(false).to_json(), "false");
}

TEST(JsonValue, SerializeInt) {
    EXPECT_EQ(JsonValue(42).to_json(), "42");
}

TEST(JsonValue, SerializeString) {
    EXPECT_EQ(JsonValue("hello").to_json(), "\"hello\"");
}

TEST(JsonValue, SerializeStringEscaping) {
    EXPECT_EQ(JsonValue("a\"b").to_json(), "\"a\\\"b\"");
}

TEST(JsonValue, SerializeArray) {
    JsonValue::Array arr = {JsonValue(1), JsonValue(2)};
    EXPECT_EQ(JsonValue(arr).to_json(), "[1,2]");
}

// --- Parsing ---
TEST(JsonValue, ParseNull) {
    auto v = JsonValue::parse("null");
    ASSERT_TRUE(v.has_value());
    EXPECT_TRUE(v->is_null());
}

TEST(JsonValue, ParseBool) {
    auto t = JsonValue::parse("true");
    ASSERT_TRUE(t.has_value());
    EXPECT_TRUE(t->as_bool());
    auto f = JsonValue::parse("false");
    ASSERT_TRUE(f.has_value());
    EXPECT_FALSE(f->as_bool());
}

TEST(JsonValue, ParseInt) {
    auto v = JsonValue::parse("42");
    ASSERT_TRUE(v.has_value());
    EXPECT_EQ(v->as_int(), 42);
}

TEST(JsonValue, ParseNegativeInt) {
    auto v = JsonValue::parse("-7");
    ASSERT_TRUE(v.has_value());
    EXPECT_EQ(v->as_int(), -7);
}

TEST(JsonValue, ParseFloat) {
    auto v = JsonValue::parse("3.14");
    ASSERT_TRUE(v.has_value());
    EXPECT_TRUE(v->is_float());
    EXPECT_DOUBLE_EQ(v->as_float(), 3.14);
}

TEST(JsonValue, ParseString) {
    auto v = JsonValue::parse("\"hello\"");
    ASSERT_TRUE(v.has_value());
    EXPECT_EQ(v->as_string(), "hello");
}

TEST(JsonValue, ParseStringWithEscapes) {
    auto v = JsonValue::parse("\"a\\\"b\"");
    ASSERT_TRUE(v.has_value());
    EXPECT_EQ(v->as_string(), "a\"b");
}

TEST(JsonValue, ParseEmptyArray) {
    auto v = JsonValue::parse("[]");
    ASSERT_TRUE(v.has_value());
    EXPECT_TRUE(v->is_array());
    EXPECT_EQ(v->as_array().size(), 0u);
}

TEST(JsonValue, ParseArray) {
    auto v = JsonValue::parse("[1, 2, 3]");
    ASSERT_TRUE(v.has_value());
    EXPECT_EQ(v->as_array().size(), 3u);
}

TEST(JsonValue, ParseEmptyObject) {
    auto v = JsonValue::parse("{}");
    ASSERT_TRUE(v.has_value());
    EXPECT_TRUE(v->is_object());
}

TEST(JsonValue, ParseObject) {
    auto v = JsonValue::parse("{\"key\": \"value\", \"num\": 42}");
    ASSERT_TRUE(v.has_value());
    EXPECT_EQ((*v)["key"].as_string(), "value");
    EXPECT_EQ((*v)["num"].as_int(), 42);
}

TEST(JsonValue, ParseInvalid) {
    auto v = JsonValue::parse("???");
    EXPECT_FALSE(v.has_value());
}

// --- Round trip ---
TEST(JsonValue, RoundTrip) {
    JsonValue::Object obj = {
        {"name", JsonValue("test")},
        {"count", JsonValue(5)},
        {"active", JsonValue(true)}
    };
    JsonValue original(obj);
    std::string json = original.to_json();
    auto parsed = JsonValue::parse(json);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_EQ((*parsed)["name"].as_string(), "test");
    EXPECT_EQ((*parsed)["count"].as_int(), 5);
    EXPECT_TRUE((*parsed)["active"].as_bool());
}

// --- JsonRpcRequest ---
TEST(JsonRpcRequest, FromJson) {
    std::string json = R"({"jsonrpc":"2.0","method":"scene.query","params":{"id":1},"id":1})";
    auto req = JsonRpcRequest::from_json(json);
    ASSERT_TRUE(req.has_value());
    EXPECT_EQ(req->jsonrpc, "2.0");
    EXPECT_EQ(req->method, "scene.query");
    EXPECT_EQ(req->id.as_int(), 1);
}

TEST(JsonRpcRequest, FromJsonMissingMethod) {
    std::string json = R"({"jsonrpc":"2.0","id":1})";
    auto req = JsonRpcRequest::from_json(json);
    EXPECT_FALSE(req.has_value());
}

TEST(JsonRpcRequest, ToJson) {
    JsonRpcRequest req;
    req.method = "test.method";
    req.id = JsonValue(1);
    std::string json = req.to_json();
    auto parsed = JsonValue::parse(json);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_EQ((*parsed)["method"].as_string(), "test.method");
}

// --- JsonRpcResponse ---
TEST(JsonRpcResponse, SuccessSerialization) {
    auto resp = JsonRpcResponse::success(JsonValue(1), JsonValue("ok"));
    std::string json = resp.to_json();
    auto parsed = JsonValue::parse(json);
    ASSERT_TRUE(parsed.has_value());
    EXPECT_EQ((*parsed)["result"].as_string(), "ok");
    EXPECT_EQ((*parsed)["id"].as_int(), 1);
}

TEST(JsonRpcResponse, ErrorSerialization) {
    auto resp = JsonRpcResponse::error_response(
        JsonValue(1), JsonRpcError::MethodNotFound, "not found");
    std::string json = resp.to_json();
    auto parsed = JsonValue::parse(json);
    ASSERT_TRUE(parsed.has_value());
    auto err = (*parsed)["error"];
    EXPECT_TRUE(err.is_object());
    EXPECT_EQ(err["code"].as_int(), -32601);
    EXPECT_EQ(err["message"].as_string(), "not found");
}
