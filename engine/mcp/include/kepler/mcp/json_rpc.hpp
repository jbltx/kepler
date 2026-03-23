#pragma once
#include "kepler/core/types.hpp"
#include <string>
#include <variant>
#include <vector>
#include <unordered_map>
#include <optional>
#include <sstream>

namespace kepler::mcp {

/// Simple JSON value type for MCP communication.
class JsonValue {
public:
    using Object = std::unordered_map<std::string, JsonValue>;
    using Array = std::vector<JsonValue>;
    using Value = std::variant<std::nullptr_t, bool, i64, f64, std::string, Array, Object>;

    JsonValue() : value_(nullptr) {}
    JsonValue(std::nullptr_t) : value_(nullptr) {}
    JsonValue(bool v) : value_(v) {}
    JsonValue(i64 v) : value_(v) {}
    JsonValue(int v) : value_(static_cast<i64>(v)) {}
    JsonValue(f64 v) : value_(v) {}
    JsonValue(const std::string& v) : value_(v) {}
    JsonValue(const char* v) : value_(std::string(v)) {}
    JsonValue(Array v) : value_(std::move(v)) {}
    JsonValue(Object v) : value_(std::move(v)) {}

    bool is_null() const;
    bool is_bool() const;
    bool is_int() const;
    bool is_float() const;
    bool is_string() const;
    bool is_array() const;
    bool is_object() const;

    bool as_bool() const;
    i64 as_int() const;
    f64 as_float() const;
    const std::string& as_string() const;
    const Array& as_array() const;
    const Object& as_object() const;

    /// Access object member by key. Returns null JsonValue if not found.
    JsonValue operator[](const std::string& key) const;

    /// Serialize to JSON string.
    std::string to_json() const;

    /// Parse from JSON string. Returns nullopt on parse failure.
    static std::optional<JsonValue> parse(const std::string& json_str);

private:
    Value value_;
    void serialize(std::ostream& os) const;
};

/// JSON-RPC 2.0 error codes.
enum class JsonRpcError : i32 {
    ParseError = -32700,
    InvalidRequest = -32600,
    MethodNotFound = -32601,
    InvalidParams = -32602,
    InternalError = -32603
};

/// A JSON-RPC 2.0 request.
struct JsonRpcRequest {
    std::string jsonrpc = "2.0";
    std::string method;
    JsonValue params;
    JsonValue id;

    /// Parse a request from a JSON string.
    static std::optional<JsonRpcRequest> from_json(const std::string& json_str);

    /// Serialize to JSON string.
    std::string to_json() const;
};

/// A JSON-RPC 2.0 response.
struct JsonRpcResponse {
    std::string jsonrpc = "2.0";
    JsonValue result;
    std::optional<std::pair<i32, std::string>> error;
    JsonValue id;

    /// Create a success response.
    static JsonRpcResponse success(const JsonValue& id, const JsonValue& result);

    /// Create an error response.
    static JsonRpcResponse error_response(const JsonValue& id, JsonRpcError code,
                                          const std::string& message);

    /// Serialize to JSON string.
    std::string to_json() const;
};

} // namespace kepler::mcp
