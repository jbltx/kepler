# Engine Modules Reference

Complete API reference for each Kepler engine module.

The same engine modules are linked into three binaries — `kepler-editor`
(editor/shell/, SDL3 + CEF), `kepler-player` (player/, SDL3 only), and
`kepler-daemon` (daemon/, headless + WebSocket). See `docs/architecture.md`
for the cross-binary layout and `docs/editor.md` for the editor shell
specifics.

---

## Table of Contents

- [Core](#core)
- [ECS](#ecs)
- [Render](#render)
- [Assets](#assets)
- [UGAS](#ugas)
- [Scripting](#scripting)
- [MCP](#mcp)
- [Net](#net)

---

## Core

**Library:** `kepler::core`
**Headers:** `kepler/core/{types,uuid,math,log,memory,engine,platform}.hpp`
**Dependencies:** GLM 1.0.1

### Type Aliases (`types.hpp`)

| Type | Definition |
|------|-----------|
| `u8`, `u16`, `u32`, `u64` | Unsigned integers |
| `i8`, `i16`, `i32`, `i64` | Signed integers |
| `f32` | `float` |
| `f64` | `double` |

### UUID (`uuid.hpp`)

128-bit universally unique identifier (v4, random).

```cpp
UUID id = UUID::generate();
std::string str = id.to_string();  // "550e8400-e29b-41d4-a716-446655440000"
UUID parsed = UUID::from_string(str);
bool empty = id.is_nil();
```

UUIDs are hashable (`std::hash<UUID>`) and usable as map keys.

### Math (`math.hpp`)

GLM-based aliases and a Transform struct:

| Type | GLM Type | Description |
|------|----------|-------------|
| `Vec2` | `glm::vec2` | 2D vector |
| `Vec3` | `glm::vec3` | 3D vector |
| `Vec4` | `glm::vec4` | 4D vector |
| `Mat3` | `glm::mat3` | 3×3 matrix |
| `Mat4` | `glm::mat4` | 4×4 matrix |
| `Quat` | `glm::quat` | Quaternion |

```cpp
Transform t;
t.position = Vec3(1, 2, 3);
t.rotation = Quat(1, 0, 0, 0);  // identity
t.scale    = Vec3(1, 1, 1);
Mat4 model = t.to_matrix();
```

### Logging (`log.hpp`)

```cpp
Log::set_level(LogLevel::Debug);
Log::write(LogLevel::Info, "MySystem", "initialized successfully");
```

Levels: `Trace`, `Debug`, `Info`, `Warn`, `Error`, `Fatal`.

### Memory (`memory.hpp`)

```cpp
LinearAllocator alloc(4096);     // 4 KB buffer
void* p = alloc.allocate(128);   // bump-pointer allocation
alloc.used();                     // bytes used
alloc.reset();                    // free all at once
```

### Engine (`engine.hpp`)

```cpp
Engine engine;
EngineConfig config;
config.project_name = "MyGame";
config.headless = true;
engine.initialize(config);
// ... run game loop ...
engine.shutdown();
```

### Platform (`platform.hpp`)

```cpp
Platform p = current_platform();  // Windows, Linux, MacOS, Unknown
const char* name = platform_name();  // "Linux"
```

---

## ECS

**Library:** `kepler::ecs`
**Headers:** `kepler/ecs/{world,components}.hpp`
**Dependencies:** `kepler::core`, Flecs v4.0.4

### World (`world.hpp`)

```cpp
ecs::World world;
auto entity = world.create_entity("Player", Transform{});
world.tick(0.016f);  // simulate one frame
world.entity_count(); // count of named entities
world.destroy_entity(entity);
```

### Components (`components.hpp`)

| Component | Fields | Description |
|-----------|--------|-------------|
| `TransformComponent` | `local` (Transform), `world_matrix` (Mat4) | Spatial transform |
| `NameComponent` | `name` (string) | Human-readable name |
| `SceneRoot` | — | Tag for scene root entities |

---

## Render

**Library:** `kepler::render`
**Headers:** `kepler/render/{rhi,dx12_rhi,pipeline,resources,render_graph,scene_graph,shader_compiler}.hpp`
**Dependencies:** `kepler::core`

### RHI (`rhi.hpp`)

Abstract render hardware interface:

```cpp
// Headless backend
NullRHI null_rhi;
null_rhi.initialize({.backend = BackendType::None});
null_rhi.backend_name();  // "Null"
null_rhi.shutdown();
```

Backend types: `None`, `Vulkan`, `DX12`, `AGC`, `NVN2`.

### DX12 RHI (`dx12_rhi.hpp`)

Stub implementation for DirectX 12:

```cpp
DX12RHI dx12;
dx12.initialize({.backend = BackendType::DX12, .width = 1920, .height = 1080});
dx12.create_command_queue();
dx12.create_swap_chain(1920, 1080);
dx12.create_root_signature();
dx12.create_pipeline_state("forward_pass");
dx12.create_descriptor_heap(1024);
dx12.execute_command_list();
dx12.present();
dx12.wait_for_gpu();
dx12.adapter_description();  // "DX12 Stub Adapter (no GPU)"
dx12.shutdown();
```

### Render Graph (`render_graph.hpp`)

DAG-based render pass scheduling:

```cpp
RenderGraph graph;
u32 gbuffer = graph.add_pass({
    .name = "GBuffer",
    .type = RenderPassType::Graphics,
    .outputs = {{albedo_handle, ResourceAccess::Write}}
});
u32 lighting = graph.add_pass({
    .name = "Lighting",
    .type = RenderPassType::Compute,
    .inputs = {{albedo_handle, ResourceAccess::Read}},
    .outputs = {{hdr_handle, ResourceAccess::Write}}
});
graph.compile();  // topological sort, cycle detection
auto& order = graph.execution_order();  // [gbuffer, lighting]
```

### Scene Graph (`scene_graph.hpp`)

Spatial hierarchy with recursive world-matrix propagation:

```cpp
SceneGraph scene;
auto root = scene.add_node("Root", Transform{});
auto child = scene.add_node("Child", Transform{.position = {1,0,0}}, root);
scene.update_transforms();  // propagates parent → child
auto* node = scene.find_node(child);
Mat4 world = node->world_matrix;
```

### Shader Compiler (`shader_compiler.hpp`)

Cross-platform shader compilation skeleton:

```cpp
ShaderCompiler compiler;
auto result = compiler.compile({
    .name = "forward_vs",
    .source = hlsl_source,
    .source_language = ShaderLanguage::HLSL,
    .target = ShaderTarget::SPIRV_Vulkan,
    .entry_point = "VSMain",
    .profile = "vs_6_0"
});
// result.success, result.bytecode, result.warnings, result.errors
```

Supported paths: HLSL → all targets, GLSL → SPIR-V only.

### Pipeline State (`pipeline.hpp`)

```cpp
PipelineDesc desc;
desc.name = "forward";
desc.shaders = {{.name = "vs", .stage = ShaderStage::Vertex, .bytecode = {...}}};
desc.rasterization.cull_mode = CullMode::Back;
desc.depth_stencil.depth_test = true;
desc.blend.enabled = false;
```

### GPU Resources (`resources.hpp`)

```cpp
TextureDesc color_buffer{
    .name = "color", .width = 1920, .height = 1080,
    .format = TextureFormat::RGBA8,
    .usage = TextureUsage::RenderTarget | TextureUsage::Sampled
};

BufferDesc vertex_buf{
    .name = "vertices", .size = 65536,
    .usage = BufferUsage::Vertex | BufferUsage::TransferDst
};
```

---

## Assets

**Library:** `kepler::assets`
**Headers:** `kepler/assets/{asset_manager,asset_serializer,content_hash,asset_lock,version_control}.hpp`
**Dependencies:** `kepler::core`, yaml-cpp

### AssetManager (`asset_manager.hpp`)

```cpp
AssetManager mgr;
UUID id = mgr.register_asset("hero_mesh", AssetType::Mesh, "models/hero.fbx");
auto meta = mgr.find(id);      // std::optional<AssetMeta>
mgr.remove(id);
mgr.count();
```

Asset types: `Unknown`, `Mesh`, `Texture`, `Material`, `Scene`, `Prefab`, `Script`, `Audio`, `Animation`, `Shader`.

### AssetSerializer (`asset_serializer.hpp`)

```cpp
std::string yaml = AssetSerializer::to_yaml(meta);
AssetMeta restored = AssetSerializer::from_yaml(yaml);
AssetSerializer::save_to_file(meta, "assets/hero.meta");
auto loaded = AssetSerializer::load_from_file("assets/hero.meta");
```

### ContentHash (`content_hash.hpp`)

FNV-1a 64-bit hashing:

```cpp
std::string hash = ContentHash::compute("file contents");
std::string file_hash = ContentHash::compute_file("models/hero.fbx");
```

### LockManager (`asset_lock.hpp`)

Lease-based pessimistic locking:

```cpp
LockManager locks;
locks.acquire(asset_id, "alice", std::chrono::seconds{60});
locks.is_locked(asset_id);
locks.release(asset_id, "alice");
locks.cleanup_expired();
```

### VersionTracker (`version_control.hpp`)

```cpp
VersionTracker vcs;
u32 v = vcs.commit(asset_id, hash, "Initial import");
auto latest = vcs.latest_version(asset_id);
auto history = vcs.history(asset_id);
auto specific = vcs.get_version(asset_id, 1);
```

---

## UGAS

**Library:** `kepler::ugas`
**Headers:** `kepler/ugas/{attribute,effect,ability,gameplay_system,gameplay_components,ugas_serializer}.hpp`
**Dependencies:** `kepler::core`, `kepler::ecs`, yaml-cpp

### Attributes (`attribute.hpp`)

```cpp
AttributeSet attrs("Hero");
attrs.add({.name = "Health", .base_value = 100, .current_value = 100, .max_value = 100});
attrs.modify("Health", -25);       // Health = 75
attrs.set_value("Health", 50);     // clamps to [min, max]
attrs.reset_to_base();             // Health = 100
```

### Effects (`effect.hpp`)

```cpp
Effect burn;
burn.name = "BurnDamage";
burn.duration_policy = DurationPolicy::Duration;
burn.duration = 5.0f;
burn.modifiers.push_back({.attribute_name = "Health", .op = ModifierOp::Add, .value = -10});
burn.tags = {"Fire", "DoT"};
```

### Abilities (`ability.hpp`)

```cpp
Ability fireball;
fireball.name = "Fireball";
fireball.trigger = AbilityTrigger::OnInput;
fireball.cooldown_duration = 3.0f;
fireball.effects = {burn};

fireball.can_activate();  // true if not on cooldown
fireball.activate();      // transitions to Active, starts cooldown
fireball.tick(dt);        // advance cooldown timer
```

### GameplaySystem (`gameplay_system.hpp`)

```cpp
// Per-entity components
AttributeSetComponent attrs_comp{.attributes = attrs};
ActiveEffectsComponent effects_comp;
AbilitySetComponent abilities_comp{.abilities = {fireball}};

// Tick (advance timers, apply effects, update attributes)
GameplaySystem::tick(attrs_comp, effects_comp, abilities_comp, 0.016f);

// Activate ability → applies its effects
GameplaySystem::activate_ability("Fireball", abilities_comp, effects_comp, attrs_comp);
```

### UGASSerializer (`ugas_serializer.hpp`)

```cpp
std::string yaml = UGASSerializer::ability_to_yaml(fireball);
Ability restored = UGASSerializer::ability_from_yaml(yaml);
```

---

## Scripting

**Library:** `kepler::scripting`
**Headers:** `kepler/scripting/{node_graph,node_types,compiler,vm}.hpp`
**Dependencies:** `kepler::core`

### NodeGraph (`node_graph.hpp`)

```cpp
NodeGraph graph("damage_calc");
UUID add_node = graph.add_node("Math.Add",
    {{.id=0, .name="A", .type=PinType::Float, .direction=PinDirection::Input},
     {.id=1, .name="B", .type=PinType::Float, .direction=PinDirection::Input}},
    {{.id=0, .name="Result", .type=PinType::Float, .direction=PinDirection::Output}});

graph.connect(src_node, 0, add_node, 0);
graph.validate();
auto sorted = graph.topological_sort();
```

### NodeTypeRegistry (`node_types.hpp`)

13 built-in types across 3 categories:

| Category | Types |
|----------|-------|
| Math | Add, Subtract, Multiply, Divide, Negate |
| Logic | And, Or, Not, GreaterThan, LessThan |
| Flow | Constant, Branch, Output |

```cpp
NodeTypeRegistry registry;
registry.register_builtins();
auto desc = registry.find("Math.Add");
auto math_types = registry.types_in_category("Math");
```

### Compiler & VM (`compiler.hpp`, `vm.hpp`)

```cpp
Compiler compiler;
auto program = compiler.compile(graph);  // std::optional<Program>

VM vm;
vm.set_register(0, Value::from_float(10.0f));
vm.set_register(1, Value::from_float(5.0f));
Value result = vm.execute(*program);
float output = result.as_float();  // 15.0
```

15 opcodes: `Nop`, `LoadConstF`, `LoadConstI`, `LoadConstB`, `AddF`, `SubF`, `MulF`, `DivF`, `And`, `Or`, `Not`, `GreaterThan`, `LessThan`, `CopyReg`, `Halt`.

---

## MCP

**Library:** `kepler::mcp`
**Headers:** `kepler/mcp/{json_rpc,command_router,mcp_server}.hpp`
**Dependencies:** `kepler::core`

### JSON-RPC 2.0 (`json_rpc.hpp`)

```cpp
// Parse JSON
auto val = JsonValue::parse(R"({"name": "test", "count": 42})");
std::string name = (*val)["name"].as_string();

// Build JSON
JsonValue obj(JsonValue::Object{
    {"method", "scene.query"},
    {"params", JsonValue::Object{{"filter", "all"}}}
});
std::string json = obj.to_json();

// Request/Response
auto req = JsonRpcRequest::from_json(raw_message);
auto resp = JsonRpcResponse::success(req->id, result);
```

### CommandRouter (`command_router.hpp`)

```cpp
CommandRouter router;
router.register_tool({
    .name = "scene.query",
    .description = "Query entities in the scene",
    .category = "scene",
    .handler = [](const JsonValue& params) -> JsonValue {
        return JsonValue::Object{{"entities", JsonValue::Array{}}};
    }
});
auto response = router.process(request);
```

### MCPServer (`mcp_server.hpp`)

```cpp
MCPServer server;
server.initialize({.host = "127.0.0.1", .port = 9090});
std::string response = server.process_message(raw_json_rpc);
server.shutdown();
```

19 registered tools:

| Category | Tools |
|----------|-------|
| scene | `query`, `spawn`, `modify_transform`, `destroy` |
| asset | `create`, `import`, `list` |
| ugas | `create_attribute_set`, `define_effect`, `construct_ability` |
| collab | `lock_request`, `lock_release`, `vcs_commit` |
| sim | `start`, `inject_input`, `assert_state` |
| vs | `create_graph`, `add_node`, `connect` |

---

## Net

**Library:** `kepler::net`
**Headers:** `kepler/net/{messages,snapshot,replication,prediction}.hpp`
**Dependencies:** `kepler::core`

### Messages (`messages.hpp`)

```cpp
// Serialize
NetMessage msg;
msg.type = MessageType::EntitySpawn;
msg.sequence = 42;
msg.ack = 10;
msg.payload = {0xDE, 0xAD};
auto bytes = msg.serialize();

// Deserialize
auto result = NetMessage::deserialize(bytes);

// Payload building
PayloadWriter writer;
writer.write_u32(entity_count);
writer.write_string("player_1");
writer.write_uuid(entity_id);
writer.write_f32(3.14f);

PayloadReader reader(writer.data());
u32 count = reader.read_u32();
```

Message types: `Connect`, `Disconnect`, `Heartbeat`, `Snapshot`, `SnapshotDelta`, `SnapshotAck`, `ClientInput`, `InputAck`, `EntitySpawn`, `EntityDestroy`, `ComponentUpdate`, `RpcCall`.

### Snapshots (`snapshot.hpp`)

```cpp
SnapshotManager mgr;
mgr.set_history_size(64);
mgr.store(snapshot);  // stores with tick number
auto latest = mgr.latest();
auto delta = mgr.compute_delta(from_tick, to_tick);
auto merged = SnapshotManager::apply_delta(base, *delta);
```

### Replication (`replication.hpp`)

```cpp
ReplicationManager repl;
repl.register_entity({
    .entity_id = id,
    .priority = ReplicationPriority::High,
    .update_frequency = 30.0f,
    .interpolate = true,
    .predict = false
});
auto due = repl.entities_due_for_update(current_time);
```

### Prediction (`prediction.hpp`)

```cpp
PredictionManager pred;
pred.record_input(tick, input);
pred.store_prediction(entity_id, tick, predicted_transform);
bool ok = pred.confirm_state(entity_id, tick, server_transform);
if (!ok) { /* rollback and re-simulate */ }
pred.discard_before(confirmed_tick);
```
