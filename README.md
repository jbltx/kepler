### References

#### Deployment
 - https://github.com/inexorgame/vulkan-renderer/blob/master/.github/workflows/build.yml
#### SDL2 with Vulkan
 - https://gist.github.com/YukiSnowy/dc31f47448ac61dd6aedee18b5d53858
#### CMake with Vulkan
 - https://github.com/KhronosGroup/Vulkan-Tools/blob/master/cube/CMakeLists.txt
#### Complete Triangle Tutorial
 - http://marcelbraghetto.github.io/a-simple-triangle/
#### SDL2 with Android
 - http://marcelbraghetto.github.io/a-simple-triangle/2019/03/09/part-05/


SDL2 With Android

PATH="/Users/mickaelb/dev/NVPACK/android-ndk-r18b:$PATH"
PATH="/Users/mickaelb/dev/NVPACK/android-sdk-macosx/tools:$PATH"
PATH="/Users/mickaelb/dev/NVPACK/android-sdk-macosx/platform-tools:$PATH"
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