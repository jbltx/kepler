# Kepler Engine

---
## Building from source

### Requirements

 - req 1

### Dependencies build script




### References

#### Deployments
 - Vulkan & Github Actions : https://github.com/inexorgame/vulkan-renderer/blob/master/.github/workflows/build.yml
#### Configurations
 - CMake & Vulkan : https://github.com/KhronosGroup/Vulkan-Tools/blob/master/cube/CMakeLists.txt
#### Vulkan Tutorials
 - Complete tutorial : http://marcelbraghetto.github.io/a-simple-triangle/
#### Vulkan examples
 - Several examples : https://github.com/ndsol/VolcanoSamples
 - Sascha Willems examples : https://github.com/SaschaWillems/Vulkan
 - Multithread Vulkan : https://github.com/bombomby/optick/tree/master/samples/WindowsVulkan
 - SDL2 & Vulkan : https://gist.github.com/YukiSnowy/dc31f47448ac61dd6aedee18b5d53858
### Vulkan renderers & engines
 - Granite : https://github.com/Themaister/Granite
 - Niagara : https://github.com/zeux/niagara
 - Filament : https://github.com/google/filament
 - Magnum : https://github.com/mosra/magnum
 - Fling Engine : https://github.com/flingengine/FlingEngine


SDL2 With Android

PATH="$ANDROID_NDK_HOME:$PATH"
PATH="$ANDROID_HOME/tools:$PATH"
PATH="$ANDROID_HOME/platform-tools:$PATH"
export ANDROID_HOME="/Users/mickaelb/dev/NVPACK/android-sdk-macosx"
export ANDROID_NDK_HOME="/Users/mickaelb/dev/NVPACK/android-ndk-r18b"

export SDL2_DIR=/Users/mickaelb/dev/libs/sdl2/build/install/android/arm64-v8a/lib/cmake/SDL2


cmake \
    -GNinja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake \
    -DANDROID_STL=c++_shared \
    -DANDROID_TOOLCHAIN=clang \
    -DANDROID_PLATFORM=android-28 \
    -DANDROID_ABI=arm64-v8a \
    -DCMAKE_INSTALL_PREFIX=./install/android/arm64-v8a \
    ..

cmake \
    -GNinja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake \
    -DANDROID_STL=c++_shared \
    -DANDROID_TOOLCHAIN=clang \
    -DANDROID_PLATFORM=android-28 \
    -DANDROID_ABI=armeabi-v7a \
    -DCMAKE_INSTALL_PREFIX=./install/android/armeabi-v7a \
    ..

cmake \
    -GNinja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake \
    -DANDROID_STL=c++_shared \
    -DANDROID_TOOLCHAIN=clang \
    -DANDROID_PLATFORM=android-28 \
    -DANDROID_ABI=x86 \
    -DCMAKE_INSTALL_PREFIX=./install/android/x86 \
    ..

cmake \
    -GNinja \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake \
    -DANDROID_STL=c++_shared \
    -DANDROID_TOOLCHAIN=clang \
    -DANDROID_PLATFORM=android-28 \
    -DANDROID_ABI=x86_64 \
    -DCMAKE_INSTALL_PREFIX=./install/android/x86_64 \
    ..



cmake \
    -GNinja \
    -DSDL2_DIR=/Users/mickaelb/dev/libs/sdl2/build/install/android/arm64-v8a/lib/cmake/SDL2 \
    -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake \
    -DANDROID_STL=c++_shared \
    -DANDROID_TOOLCHAIN=clang \
    -DANDROID_PLATFORM=android-28 \
    -DANDROID_ABI=arm64-v8a \
    -DCMAKE_INSTALL_PREFIX=./install/android/arm64-v8a \
    ..