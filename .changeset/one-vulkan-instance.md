---
default: patch
---

# Opening graphics cards on many threads at once no longer crashes

The process now has one Vulkan instance, which every `Gpu` and `Screen` shares. Before, a test run on Mesa's software Vulkan could crash in the Vulkan loader.
