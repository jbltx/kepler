#! /bin/sh

# Versioning
DEP_VULKAN_VERSION="1.2.148.1"

# Paths
ROOT_DIR=`pwd`
SRC_DIR=${ROOT_DIR}/src
INCLUDE_DIR=${ROOT_DIR}/include
TEST_DIR=${ROOT_DIR}/test
THIRDPARTY_DIR=${ROOT_DIR}/thirdParty 
SAMPLES_DIR=${ROOT_DIR}/samples 

platform="linux"
if [[ -z "$(uname -a | grep Darwin)" ]]; then
    platform="mac"
fi

while [ "$1" != "" ]
do
    case "$1" in 
    --android)          do_android=1;;
    --debug)            do_debug=1;;
    --clear)            do_clear=1;;
    esac 
    shift
done

build_type=Release
if [ "${do_debug}" = "1" ]; then
    build_type=Debug
fi

################################################################################

# Check if tools are here
if [[ ! -x "$(command -v git)" ]]; then
    echo "Error: Git is not installed on your computer."
    echo "Please visit https://git-scm.com/downloads to install it"
    exit 1
fi

if [[ ! -x "$(command -v cmake)" ]]; then
    echo "Error: CMake is not installed on your computer."
    echo "Please visit https://cmake.org/download/ to install it"
    exit 1
fi

if [[ ! -x "$(command -v cmake)" ]]; then
    echo "Error: Curl is not installed on your computer."
    exit 1
fi

if [[ -z "${VULKAN_SDK}" ]]; then
    echo "Error: Vulkan SDK is not installed on your computer."
    echo "Please install it from https://vulkan.lunarg.com/sdk/home"
    echo "then set VULKAN_SDK to install location path."
    exit 1
fi

if [ "${do_android}" = "1" ]; then
    if [[ -z "${JAVA_HOME}" ]]; then
        echo "Error: JDK not found."
        echo "Please install it from https://www.oracle.com/ca-fr/java/technologies/javase/javase-jdk8-downloads.html"
        echo "then set JAVA_HOME to the install location path."
        exit 1
    fi
    if [[ -z "${ANDROID_HOME}" ]]; then
        echo "Error: Android command-line tools not found."
        echo "Please install them from https://developer.android.com/studio#command-tools"
        echo "then set ANDROID_HOME to the install location path."
        exit 1
    fi
    if [[ -z "${ANDROID_NDK_HOME}" ]]; then
        echo "Error: Android NDK not found."
        echo "Please install it from https://developer.android.com/ndk/downloads"
        echo "then set ANDROID_NDK_HOME to the install location path."
        exit 1
    fi
    # if [[ ! -x "$(command -v gradle)" ]]; then
    #     echo "Error: Gradle not found."
    #     echo "Please install it from https://gradle.org/install/"
    #     echo "then add it to your PATH."
    #     exit 1
    # fi
    if [[ -z "${ANDROID_ABI}" ]]; then
        echo "Error: ANDROID_ABI not set."
        echo "Please set value between [arm64-v8a armeabi-v7a x86 x86_64]."
        exit 1
    fi
    if [[ -z "${ANDROID_PLATFORM}" ]]; then
        echo "Error: ANDROID_PLATFORM not set."
        echo "Please set value, like 'android-28'."
        exit 1
    fi

    CMAKE_TOOLCHAIN_FILE="${ANDROID_NDK_HOME}/build/cmake/android.toolchain.cmake"
    export CMAKE_TOOLCHAIN_FILE
    ANDROID_TOOLCHAIN=clang
    export ANDROID_TOOLCHAIN
    ANDROID_STL=c++_shared
    export ANDROID_STL
    android_subpath="/android/${ANDROID_ABI}"
fi


################################################################################

echo "Downloading repositories..."
git submodule update --init --recursive .


################################################################################


pushd thirdParty
    pushd SDL
        mkdir -p build
        [[ "${do_clear}" = "1" ]] && rm -rf build/*
        pushd build
            cmake \
                -GNinja \
                -DCMAKE_BUILD_TYPE=${build_type} \
                -DCMAKE_TOOLCHAIN_FILE="${CMAKE_TOOLCHAIN_FILE}" \
                -DANDROID_STL=${ANDROID_STL} \
                -DANDROID_TOOLCHAIN=${ANDROID_TOOLCHAIN} \
                -DANDROID_PLATFORM=${ANDROID_PLATFORM} \
                -DANDROID_ABI=${ANDROID_ABI} \
                -DCMAKE_INSTALL_PREFIX=../../install${android_subpath} \
                ..
            cmake --build .
            cmake --install .
        popd
    popd

    pushd volk
        mkdir -p build
        [[ "${do_clear}" = "1" ]] && rm -rf build/*
        pushd build
            cmake \
                -GNinja \
                -DCMAKE_BUILD_TYPE=${build_type} \
                -DCMAKE_TOOLCHAIN_FILE="${CMAKE_TOOLCHAIN_FILE}" \
                -DANDROID_STL=${ANDROID_STL} \
                -DANDROID_TOOLCHAIN=${ANDROID_TOOLCHAIN} \
                -DANDROID_PLATFORM=${ANDROID_PLATFORM} \
                -DANDROID_ABI=${ANDROID_ABI} \
                -DCMAKE_INSTALL_PREFIX=../../install${android_subpath} \
                -DVOLK_INSTALL=ON \
                ..
            cmake --build .
            cmake --install .
        popd
    popd

    pushd Catch2
        mkdir -p build
        [[ "${do_clear}" = "1" ]] && rm -rf build/*
        pushd build
            cmake \
                -GNinja \
                -DCMAKE_BUILD_TYPE=${build_type} \
                -DCMAKE_TOOLCHAIN_FILE="${CMAKE_TOOLCHAIN_FILE}" \
                -DANDROID_STL=${ANDROID_STL} \
                -DANDROID_TOOLCHAIN=${ANDROID_TOOLCHAIN} \
                -DANDROID_PLATFORM=${ANDROID_PLATFORM} \
                -DANDROID_ABI=${ANDROID_ABI} \
                -DCMAKE_INSTALL_PREFIX=../../install${android_subpath} \
                ..
            cmake --build .
            cmake --install .
        popd
    popd
popd

################################################################################



exit 0