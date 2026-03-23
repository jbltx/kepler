# Building Kepler

Comprehensive build instructions for the Kepler engine and editor.

---

## Prerequisites

### Required

| Tool | Minimum Version | Purpose |
|------|-----------------|---------|
| C++ Compiler | C++20 support | Engine compilation |
| CMake | 3.21 | Build system |
| Git | Any recent | Dependency fetching |

### Compiler Support

| Compiler | Minimum Version | Platform |
|----------|-----------------|----------|
| GCC | 12.0 | Linux |
| Clang | 14.0 | Linux, macOS |
| MSVC | 17.4 (VS 2022) | Windows |
| Apple Clang | 14.0 (Xcode 14) | macOS |

### Optional (Editor)

| Tool | Minimum Version | Purpose |
|------|-----------------|---------|
| Node.js | 18.0 | Editor runtime |
| npm | 9.0 | Package management |

---

## Building the Engine

### Quick Start

```bash
git clone https://github.com/jbltx/kepler.git
cd kepler
cmake -B build -DCMAKE_BUILD_TYPE=Release -DKEPLER_BUILD_TESTS=ON
cmake --build build --config Release -j$(nproc)
```

### CMake Options

| Option | Type | Default | Description |
|--------|------|---------|-------------|
| `KEPLER_BUILD_TESTS` | BOOL | ON | Build the GoogleTest test executable |
| `CMAKE_BUILD_TYPE` | STRING | — | Build type: `Debug`, `Release`, `RelWithDebInfo`, `MinSizeRel` |
| `CMAKE_EXPORT_COMPILE_COMMANDS` | BOOL | ON | Generate `compile_commands.json` for IDE support |

### Build Types

```bash
# Debug — no optimization, full debug symbols
cmake -B build -DCMAKE_BUILD_TYPE=Debug

# Release — full optimization, no debug symbols
cmake -B build -DCMAKE_BUILD_TYPE=Release

# RelWithDebInfo — optimization with debug symbols
cmake -B build -DCMAKE_BUILD_TYPE=RelWithDebInfo
```

### Dependencies

All C++ dependencies are fetched automatically via CMake's `FetchContent`:

| Library | Version | Repository |
|---------|---------|------------|
| Flecs | v4.0.4 | https://github.com/SanderMertens/flecs |
| GLM | 1.0.1 | https://github.com/g-truc/glm |
| yaml-cpp | 0.8.0 | https://github.com/jbeder/yaml-cpp |
| GoogleTest | v1.15.2 | https://github.com/google/googletest |

On first build, CMake will download these into `build/_deps/`. Subsequent builds use the cached versions.

---

## Running Tests

```bash
# Run all 215 tests
ctest --test-dir build -C Release --output-on-failure

# Run with verbose output
cd build && ./tests/kepler_tests --gtest_print_time=0

# Run specific test suite
cd build && ./tests/kepler_tests --gtest_filter="UUID.*"

# Run tests matching a pattern
cd build && ./tests/kepler_tests --gtest_filter="*Snapshot*"

# List all available tests
cd build && ./tests/kepler_tests --gtest_list_tests
```

### Test Categories

| Filter Pattern | Module | Test Count |
|---------------|--------|------------|
| `UUID.*`, `LinearAllocator.*`, `Math.*`, `Engine.*` | Core | ~20 |
| `World.*` | ECS | ~5 |
| `RenderGraph.*`, `SceneGraph.*`, `DX12RHI.*`, `ShaderCompiler.*` | Render | ~25 |
| `AssetSerializer.*`, `ContentHash.*`, `LockManager.*`, `VersionTracker.*` | Assets | ~30 |
| `AttributeSet.*`, `Ability.*`, `GameplaySystem.*`, `UGASSerializer.*` | UGAS | ~25 |
| `NodeGraph.*`, `NodeTypeRegistry.*`, `CompilerVM.*` | Scripting | ~40 |
| `JsonValue.*`, `JsonRpc.*`, `CommandRouter.*`, `MCPServer.*` | MCP | ~40 |
| `NetMessage.*`, `PayloadWriterReader.*`, `SnapshotManager.*`, `ReplicationManager.*`, `PredictionManager.*` | Net | ~30 |

---

## Platform-Specific Notes

### Linux

```bash
# Install build tools (Ubuntu/Debian)
sudo apt update
sudo apt install build-essential cmake git

# Build
cmake -B build -DCMAKE_BUILD_TYPE=Release -DKEPLER_BUILD_TESTS=ON
cmake --build build -j$(nproc)
```

### macOS

```bash
# Install Xcode command line tools
xcode-select --install

# Install CMake (via Homebrew)
brew install cmake

# Build
cmake -B build -DCMAKE_BUILD_TYPE=Release -DKEPLER_BUILD_TESTS=ON
cmake --build build -j$(sysctl -n hw.ncpu)
```

### Windows

```powershell
# Using Visual Studio 2022 generator
cmake -B build -G "Visual Studio 17 2022" -A x64 -DKEPLER_BUILD_TESTS=ON
cmake --build build --config Release

# Using Ninja (faster)
cmake -B build -G Ninja -DCMAKE_BUILD_TYPE=Release -DKEPLER_BUILD_TESTS=ON
cmake --build build
```

---

## Building the Editor

The editor is an Electron + React + TypeScript application. Currently a scaffolding — not yet connected to a running engine.

```bash
cd editor

# Install dependencies
npm install

# Development mode (starts Electron with hot reload)
npm run dev

# Type-check
npm run build

# Lint
npm run lint
```

### Editor Dependencies

| Package | Version | Purpose |
|---------|---------|---------|
| react | ^18.3.0 | UI framework |
| react-dom | ^18.3.0 | React DOM renderer |
| yjs | ^13.6.0 | CRDT collaboration |
| y-websocket | ^2.0.0 | WebSocket provider for Yjs |
| electron | ^30.0.0 | Desktop shell |
| typescript | ^5.4.0 | Type-safe development |

---

## IDE Setup

### VS Code

The project generates `compile_commands.json` for C++ IntelliSense. Recommended extensions:

- **C/C++** (Microsoft) or **clangd** — C++ IntelliSense
- **CMake Tools** — CMake integration
- **ESLint** — TypeScript linting (editor)

Recommended `.vscode/settings.json`:
```json
{
    "cmake.buildDirectory": "${workspaceFolder}/build",
    "C_Cpp.default.compileCommands": "${workspaceFolder}/build/compile_commands.json"
}
```

### CLion

Open the root `CMakeLists.txt` directly. CLion will configure CMake automatically.

---

## Troubleshooting

### FetchContent download fails

If you're behind a proxy or firewall:

```bash
# Set git proxy
git config --global http.proxy http://proxy:port

# Or use SSH for GitHub
git config --global url."git@github.com:".insteadOf "https://github.com/"
```

### Tests not found

Ensure `KEPLER_BUILD_TESTS` is ON:

```bash
cmake -B build -DKEPLER_BUILD_TESTS=ON
```

### Compiler too old

C++20 features used: `concepts` (via Flecs), `std::optional`, `std::variant`, `std::string_view`, designated initializers, `<=>` operator. Ensure your compiler supports these features.

### Build out of disk space

FetchContent downloads and builds dependencies in `build/_deps/`. If space is limited:

```bash
# Clean and rebuild
rm -rf build
cmake -B build ...
```
