#include "kepler/mcp/json_rpc.hpp"
#include <cctype>
#include <cstdlib>
#include <stdexcept>

namespace kepler::mcp {

// --- JsonValue type checks ---
bool JsonValue::is_null()   const { return std::holds_alternative<std::nullptr_t>(value_); }
bool JsonValue::is_bool()   const { return std::holds_alternative<bool>(value_); }
bool JsonValue::is_int()    const { return std::holds_alternative<i64>(value_); }
bool JsonValue::is_float()  const { return std::holds_alternative<f64>(value_); }
bool JsonValue::is_string() const { return std::holds_alternative<std::string>(value_); }
bool JsonValue::is_array()  const { return std::holds_alternative<Array>(value_); }
bool JsonValue::is_object() const { return std::holds_alternative<Object>(value_); }

// --- JsonValue accessors ---
bool               JsonValue::as_bool()   const { return std::get<bool>(value_); }
i64                JsonValue::as_int()     const { return std::get<i64>(value_); }
f64                JsonValue::as_float()   const { return std::get<f64>(value_); }
const std::string& JsonValue::as_string()  const { return std::get<std::string>(value_); }
const JsonValue::Array&  JsonValue::as_array()  const { return std::get<Array>(value_); }
const JsonValue::Object& JsonValue::as_object() const { return std::get<Object>(value_); }

JsonValue JsonValue::operator[](const std::string& key) const {
    if (!is_object()) return JsonValue(nullptr);
    auto& obj = as_object();
    auto it = obj.find(key);
    if (it == obj.end()) return JsonValue(nullptr);
    return it->second;
}

// --- Serialization ---
static void escape_string(std::ostream& os, const std::string& s) {
    os << '"';
    for (char c : s) {
        switch (c) {
            case '"':  os << "\\\""; break;
            case '\\': os << "\\\\"; break;
            case '\b': os << "\\b";  break;
            case '\f': os << "\\f";  break;
            case '\n': os << "\\n";  break;
            case '\r': os << "\\r";  break;
            case '\t': os << "\\t";  break;
            default:   os << c;      break;
        }
    }
    os << '"';
}

void JsonValue::serialize(std::ostream& os) const {
    if (is_null()) {
        os << "null";
    } else if (is_bool()) {
        os << (as_bool() ? "true" : "false");
    } else if (is_int()) {
        os << as_int();
    } else if (is_float()) {
        // Use enough precision
        auto old_precision = os.precision();
        os << std::fixed;
        os.precision(15);
        os << as_float();
        os.precision(old_precision);
        os.unsetf(std::ios_base::fixed);
    } else if (is_string()) {
        escape_string(os, as_string());
    } else if (is_array()) {
        os << '[';
        auto& arr = as_array();
        for (std::size_t i = 0; i < arr.size(); ++i) {
            if (i > 0) os << ',';
            arr[i].serialize(os);
        }
        os << ']';
    } else if (is_object()) {
        os << '{';
        auto& obj = as_object();
        bool first = true;
        for (auto& [k, v] : obj) {
            if (!first) os << ',';
            first = false;
            escape_string(os, k);
            os << ':';
            v.serialize(os);
        }
        os << '}';
    }
}

std::string JsonValue::to_json() const {
    std::ostringstream os;
    serialize(os);
    return os.str();
}

// --- Recursive descent parser ---
namespace {

class Parser {
public:
    explicit Parser(const std::string& input) : input_(input), pos_(0) {}

    std::optional<JsonValue> parse() {
        skip_ws();
        auto val = parse_value();
        if (!val) return std::nullopt;
        skip_ws();
        return val;
    }

private:
    const std::string& input_;
    std::size_t pos_;

    char peek() const {
        if (pos_ >= input_.size()) return '\0';
        return input_[pos_];
    }

    char advance() {
        return input_[pos_++];
    }

    bool at_end() const { return pos_ >= input_.size(); }

    void skip_ws() {
        while (!at_end() && std::isspace(static_cast<unsigned char>(peek()))) {
            advance();
        }
    }

    bool match(const std::string& expected) {
        if (input_.compare(pos_, expected.size(), expected) == 0) {
            pos_ += expected.size();
            return true;
        }
        return false;
    }

    std::optional<JsonValue> parse_value() {
        skip_ws();
        if (at_end()) return std::nullopt;
        char c = peek();
        if (c == 'n') return parse_null();
        if (c == 't' || c == 'f') return parse_bool();
        if (c == '"') return parse_string_value();
        if (c == '[') return parse_array();
        if (c == '{') return parse_object();
        if (c == '-' || std::isdigit(static_cast<unsigned char>(c))) return parse_number();
        return std::nullopt;
    }

    std::optional<JsonValue> parse_null() {
        if (match("null")) return JsonValue(nullptr);
        return std::nullopt;
    }

    std::optional<JsonValue> parse_bool() {
        if (match("true")) return JsonValue(true);
        if (match("false")) return JsonValue(false);
        return std::nullopt;
    }

    std::optional<std::string> parse_string() {
        if (peek() != '"') return std::nullopt;
        advance(); // skip opening quote
        std::string result;
        while (!at_end() && peek() != '"') {
            if (peek() == '\\') {
                advance();
                if (at_end()) return std::nullopt;
                char esc = advance();
                switch (esc) {
                    case '"':  result += '"'; break;
                    case '\\': result += '\\'; break;
                    case '/':  result += '/'; break;
                    case 'b':  result += '\b'; break;
                    case 'f':  result += '\f'; break;
                    case 'n':  result += '\n'; break;
                    case 'r':  result += '\r'; break;
                    case 't':  result += '\t'; break;
                    default:   result += esc; break;
                }
            } else {
                result += advance();
            }
        }
        if (at_end()) return std::nullopt;
        advance(); // skip closing quote
        return result;
    }

    std::optional<JsonValue> parse_string_value() {
        auto s = parse_string();
        if (!s) return std::nullopt;
        return JsonValue(*s);
    }

    std::optional<JsonValue> parse_number() {
        std::size_t start = pos_;
        bool is_float = false;
        if (peek() == '-') advance();
        if (!std::isdigit(static_cast<unsigned char>(peek()))) return std::nullopt;
        while (!at_end() && std::isdigit(static_cast<unsigned char>(peek()))) advance();
        if (!at_end() && peek() == '.') {
            is_float = true;
            advance();
            while (!at_end() && std::isdigit(static_cast<unsigned char>(peek()))) advance();
        }
        if (!at_end() && (peek() == 'e' || peek() == 'E')) {
            is_float = true;
            advance();
            if (!at_end() && (peek() == '+' || peek() == '-')) advance();
            while (!at_end() && std::isdigit(static_cast<unsigned char>(peek()))) advance();
        }
        std::string num_str = input_.substr(start, pos_ - start);
        if (is_float) {
            return JsonValue(std::stod(num_str));
        } else {
            return JsonValue(static_cast<i64>(std::stoll(num_str)));
        }
    }

    std::optional<JsonValue> parse_array() {
        if (peek() != '[') return std::nullopt;
        advance();
        JsonValue::Array arr;
        skip_ws();
        if (!at_end() && peek() == ']') {
            advance();
            return JsonValue(std::move(arr));
        }
        while (true) {
            auto val = parse_value();
            if (!val) return std::nullopt;
            arr.push_back(std::move(*val));
            skip_ws();
            if (at_end()) return std::nullopt;
            if (peek() == ']') { advance(); break; }
            if (peek() != ',') return std::nullopt;
            advance();
        }
        return JsonValue(std::move(arr));
    }

    std::optional<JsonValue> parse_object() {
        if (peek() != '{') return std::nullopt;
        advance();
        JsonValue::Object obj;
        skip_ws();
        if (!at_end() && peek() == '}') {
            advance();
            return JsonValue(std::move(obj));
        }
        while (true) {
            skip_ws();
            auto key = parse_string();
            if (!key) return std::nullopt;
            skip_ws();
            if (at_end() || peek() != ':') return std::nullopt;
            advance();
            auto val = parse_value();
            if (!val) return std::nullopt;
            obj[*key] = std::move(*val);
            skip_ws();
            if (at_end()) return std::nullopt;
            if (peek() == '}') { advance(); break; }
            if (peek() != ',') return std::nullopt;
            advance();
        }
        return JsonValue(std::move(obj));
    }
};

} // anonymous namespace

std::optional<JsonValue> JsonValue::parse(const std::string& json_str) {
    Parser parser(json_str);
    return parser.parse();
}

// --- JsonRpcRequest ---
std::optional<JsonRpcRequest> JsonRpcRequest::from_json(const std::string& json_str) {
    auto val = JsonValue::parse(json_str);
    if (!val || !val->is_object()) return std::nullopt;

    auto& obj = val->as_object();
    JsonRpcRequest req;

    auto jsonrpc_it = obj.find("jsonrpc");
    if (jsonrpc_it != obj.end() && jsonrpc_it->second.is_string()) {
        req.jsonrpc = jsonrpc_it->second.as_string();
    }

    auto method_it = obj.find("method");
    if (method_it == obj.end() || !method_it->second.is_string()) return std::nullopt;
    req.method = method_it->second.as_string();

    auto params_it = obj.find("params");
    if (params_it != obj.end()) {
        req.params = params_it->second;
    }

    auto id_it = obj.find("id");
    if (id_it != obj.end()) {
        req.id = id_it->second;
    }

    return req;
}

std::string JsonRpcRequest::to_json() const {
    JsonValue::Object obj;
    obj["jsonrpc"] = JsonValue(jsonrpc);
    obj["method"] = JsonValue(method);
    if (!params.is_null()) {
        obj["params"] = params;
    }
    if (!id.is_null()) {
        obj["id"] = id;
    }
    return JsonValue(std::move(obj)).to_json();
}

// --- JsonRpcResponse ---
JsonRpcResponse JsonRpcResponse::success(const JsonValue& id, const JsonValue& result) {
    JsonRpcResponse resp;
    resp.id = id;
    resp.result = result;
    return resp;
}

JsonRpcResponse JsonRpcResponse::error_response(const JsonValue& id, JsonRpcError code,
                                                  const std::string& message) {
    JsonRpcResponse resp;
    resp.id = id;
    resp.error = std::make_pair(static_cast<i32>(code), message);
    return resp;
}

std::string JsonRpcResponse::to_json() const {
    JsonValue::Object obj;
    obj["jsonrpc"] = JsonValue(jsonrpc);

    if (error.has_value()) {
        JsonValue::Object err_obj;
        err_obj["code"] = JsonValue(static_cast<i64>(error->first));
        err_obj["message"] = JsonValue(error->second);
        obj["error"] = JsonValue(std::move(err_obj));
    } else {
        obj["result"] = result;
    }

    if (!id.is_null()) {
        obj["id"] = id;
    } else {
        obj["id"] = JsonValue(nullptr);
    }

    return JsonValue(std::move(obj)).to_json();
}

} // namespace kepler::mcp
