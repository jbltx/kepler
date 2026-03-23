#include <gtest/gtest.h>
#include "kepler/mcp/command_router.hpp"
#include <algorithm>
#include <stdexcept>

using namespace kepler::mcp;

TEST(CommandRouter, RegisterAndLookup) {
    CommandRouter router;
    router.register_tool(ToolDescriptor{
        "test.tool", "A test tool", "test",
        [](const JsonValue&) { return JsonValue("ok"); }
    });
    EXPECT_TRUE(router.has_method("test.tool"));
    EXPECT_FALSE(router.has_method("nonexistent"));
    EXPECT_EQ(router.tool_count(), 1u);
}

TEST(CommandRouter, ProcessCallsHandler) {
    CommandRouter router;
    router.register_tool(ToolDescriptor{
        "echo", "Echo tool", "test",
        [](const JsonValue& params) { return params; }
    });

    JsonRpcRequest req;
    req.method = "echo";
    req.params = JsonValue("hello");
    req.id = JsonValue(1);

    auto resp = router.process(req);
    EXPECT_FALSE(resp.error.has_value());
    EXPECT_EQ(resp.result.as_string(), "hello");
}

TEST(CommandRouter, ProcessUnknownMethod) {
    CommandRouter router;
    JsonRpcRequest req;
    req.method = "unknown";
    req.id = JsonValue(1);

    auto resp = router.process(req);
    ASSERT_TRUE(resp.error.has_value());
    EXPECT_EQ(resp.error->first, static_cast<kepler::i32>(JsonRpcError::MethodNotFound));
}

TEST(CommandRouter, HandlerExceptionReturnsInternalError) {
    CommandRouter router;
    router.register_tool(ToolDescriptor{
        "fail", "Failing tool", "test",
        [](const JsonValue&) -> JsonValue { throw std::runtime_error("boom"); }
    });

    JsonRpcRequest req;
    req.method = "fail";
    req.id = JsonValue(1);

    auto resp = router.process(req);
    ASSERT_TRUE(resp.error.has_value());
    EXPECT_EQ(resp.error->first, static_cast<kepler::i32>(JsonRpcError::InternalError));
    EXPECT_EQ(resp.error->second, "boom");
}

TEST(CommandRouter, AllToolsAndCategory) {
    CommandRouter router;
    router.register_tool(ToolDescriptor{"a.one", "", "a", [](const JsonValue&) { return JsonValue(); }});
    router.register_tool(ToolDescriptor{"a.two", "", "a", [](const JsonValue&) { return JsonValue(); }});
    router.register_tool(ToolDescriptor{"b.one", "", "b", [](const JsonValue&) { return JsonValue(); }});

    auto all = router.all_tools();
    EXPECT_EQ(all.size(), 3u);

    auto cat_a = router.tools_in_category("a");
    EXPECT_EQ(cat_a.size(), 2u);

    auto cat_b = router.tools_in_category("b");
    EXPECT_EQ(cat_b.size(), 1u);

    auto cat_c = router.tools_in_category("c");
    EXPECT_EQ(cat_c.size(), 0u);
}

TEST(CommandRouter, GetTool) {
    CommandRouter router;
    router.register_tool(ToolDescriptor{
        "my.tool", "My description", "cat",
        [](const JsonValue&) { return JsonValue(); }
    });
    auto tool = router.get_tool("my.tool");
    ASSERT_TRUE(tool.has_value());
    EXPECT_EQ(tool->name, "my.tool");
    EXPECT_EQ(tool->description, "My description");
    EXPECT_EQ(tool->category, "cat");

    EXPECT_FALSE(router.get_tool("nonexistent").has_value());
}
