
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
generator="Ninja"
if [[ ! -z "$(uname -a | grep Darwin)" ]]; then
    platform="mac"
    generator="Xcode"
fi
if [[ ! -z "$(uname -a | grep MINGW64)" ]]; then
    platform="windows"
    generator="Visual Studio 16 2019"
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
    echo -e "\e[91mError: Git is not installed on your computer.\e[0m"
    echo -e "\e[96mPlease visit https://git-scm.com/downloads to install it\e[0m"
    exit 1
fi

if [[ ! -x "$(command -v cmake)" ]]; then
    echo -e "\e[91mError: CMake is not installed on your computer."
    echo -e "\e[96mPlease visit https://cmake.org/download/ to install it\e[0m"
    exit 1
fi

if [[ -z "${VULKAN_SDK}" ]]; then
    echo -e "\e[91mError: Vulkan SDK is not installed on your computer.\e[0m"
    echo -e "\e[96mPlease install it from https://vulkan.lunarg.com/sdk/home \e[0m"
    echo -e "\e[96mthen set VULKAN_SDK to install location path.\e[0m"
    exit 1
fi

if [ "${do_android}" = "1" ]; then
    if [[ -z "${JAVA_HOME}" ]]; then
        echo -e "\e[91mError: JDK not found.\e[0m"
        echo -e "\e[96mPlease install it from https://www.oracle.com/ca-fr/java/technologies/javase/javase-jdk8-downloads.html \e[0m"
        echo -e "\e[96mthen set JAVA_HOME to the install location path.\e[0m"
        exit 1
    fi
    if [[ -z "${ANDROID_SDK_ROOT}" ]]; then
        echo -e "\e[91mError: Android sdk not found.\e[0m"
        echo -e "\e[96mPlease install them from https://developer.android.com/studio#command-tools \e[0m"
        echo -e "\e[96mthen set ANDROID_SDK_ROOT to the install location path.\e[0m"
        exit 1
    fi
    if [[ -z "${ANDROID_NDK_VERSION}" ]]; then
        echo -e "\e[91mError: Android NDK version not found.\e[0m"
        echo -e "\e[96mPlease install it from https://developer.android.com/ndk/downloads \e[0m"
        echo -e "\e[96mthen set ANDROID_NDK_VERSION to the version number.\e[0m"
        exit 1
    fi
    # if [[ ! -x "$(command -v gradle)" ]]; then
    #     echo "Error: Gradle not found."
    #     echo "Please install it from https://gradle.org/install/"
    #     echo "then add it to your PATH."
    #     exit 1
    # fi
    # if [[ -z "${ANDROID_ABI}" ]]; then
    #     echo "Error: ANDROID_ABI not set."
    #     echo "Please set value between [arm64-v8a armeabi-v7a x86 x86_64]."
    #     exit 1
    # fi
    if [[ -z "${ANDROID_PLATFORM}" ]]; then
        echo -e "\e[91mError: ANDROID_PLATFORM not set.\e[0m"
        echo -e "\e[96mPlease set value, like 'android-28'.\e[0m"
        exit 1
    fi

    platform="android"
    generator="Ninja"
fi


################################################################################


echo "Downloading repositories..."
git submodule update --init --recursive .


################################################################################

echo "Fixing SDL2 CMake file for Windows in Release mode"
pushd "${THIRDPARTY_DIR}/SDL"
if [ "${platform}" = "mac" ]; then
    sed -i '' -e 's/EXTRA_LIBS user32/EXTRA_LIBS vcruntime user32/g' CMakeLists.txt
    sed -i '' -e 's/PKG_PREFIX "cmake"/PKG_PREFIX "lib$\{LIB_SUFFIX\}\/cmake\/SDL2"/g' CMakeLists.txt
else
    sed -i -e 's/EXTRA_LIBS user32/EXTRA_LIBS vcruntime user32/g' CMakeLists.txt
    sed -i -e 's/PKG_PREFIX "cmake"/PKG_PREFIX "lib$\{LIB_SUFFIX\}\/cmake\/SDL2"/g' CMakeLists.txt
fi
popd

################################################################################


cmake_android()
{
    project_src_dir="$1"
    project_bin_dir="$2"
    install_dir="$3"
    android_abi=$4
    cmake_args=$5
    mkdir -p "${project_bin_dir}/${android_abi}"
    pushd "${project_bin_dir}/${android_abi}"
    	echo "Compiling CMake project at ${project_src_dir}"
        rm -f CMakeCache.txt
        cmake \
            -G "${generator}" \
            -DANDROID=ON \
            -DCMAKE_BUILD_TYPE=${build_type} \
            -DCMAKE_TOOLCHAIN_FILE="${ANDROID_SDK_ROOT}/ndk/${ANDROID_NDK_VERSION}/build/cmake/android.toolchain.cmake" \
            -DANDROID_STL=c++_shared \
            -DANDROID_TOOLCHAIN=clang \
            -DANDROID_PLATFORM=${ANDROID_PLATFORM} \
            -DANDROID_ABI=${android_abi} \
            -DCMAKE_INSTALL_PREFIX="${install_dir}/${android_abi}" \
            ${cmake_args} \
            "${project_src_dir}"
        cmake --build . --config ${build_type}
        cmake --install . --config ${build_type}
    popd
}

cmake_host()
{
    project_src_dir="$1"
    project_bin_dir="$2"
    install_dir="$3"
    cmake_args=$4
    mkdir -p "${project_bin_dir}"
    pushd "${project_bin_dir}"
    	rm -f CMakeCache.txt
        cmake \
            -G "${generator}" \
            -DCMAKE_BUILD_TYPE=${build_type} \
            -DCMAKE_INSTALL_PREFIX="${install_dir}" \
            ${cmake_args} \
            "${project_src_dir}"
        cmake --build . --config ${build_type}
        cmake --install . --config ${build_type}
    popd
}

configure_build_install_cmake()
{
    project_src_dir="$1"
    project_bin_dir="$2"
    install_dir="$3"
    cmake_args=$4
    if [ "${do_android}" = "1" ]; then
        cmake_android "${project_src_dir}" "${project_bin_dir}" "${install_dir}" "arm64-v8a" ${cmake_args[@]}
        cmake_android "${project_src_dir}" "${project_bin_dir}" "${install_dir}" "armeabi-v7a" ${cmake_args[@]}
        cmake_android "${project_src_dir}" "${project_bin_dir}" "${install_dir}" "x86" ${cmake_args[@]}
        cmake_android "${project_src_dir}" "${project_bin_dir}" "${install_dir}" "x86_64" ${cmake_args[@]}
    else
        cmake_host "${project_src_dir}" "${project_bin_dir}" "${install_dir}" ${cmake_args[@]}
    fi 
}

build_dep()
{
    dep_name=$1
    cmake_args=$2
    configure_build_install_cmake \
        "${THIRDPARTY_DIR}/${dep_name}" \
        "${THIRDPARTY_DIR}/${dep_name}/build/${platform}" \
        "${THIRDPARTY_DIR}/install/${platform}" \
        ${cmake_args[@]}
}

dep_args=()
build_dep SDL ${dep_args[@]}

dep_args=("-DVOLK_INSTALL=ON")

case "$platform" in 
    "mac")
        dep_args+=("-DVOLK_STATIC_DEFINES=VK_USE_PLATFORM_MACOS_MVK")
        ;;
    "windows")
        dep_args+=("-DVOLK_STATIC_DEFINES=VK_USE_PLATFORM_WIN32_KHR")
        ;;
esac

build_dep volk ${dep_args[@]}

dep_args=("-DCATCH_BUILD_TESTING=OFF"  \
          "-DCATCH_INSTALL_DOCS=OFF"   \
          "-DCATCH_BUILD_EXAMPLES=OFF" \ 
          "-DCATCH_BUILD_EXTRA_TESTS=OFF")
build_dep Catch2 ${dep_args[@]}

dep_args=("-DGLM_TEST_ENABLE=OFF")
build_dep glm ${dep_args[@]}

dep_args=()
build_dep VulkanMemoryAllocator ${dep_args[@]}
cp "${THIRDPARTY_DIR}/VulkanMemoryAllocator/include/vk_mem_alloc."* "${THIRDPARTY_DIR}/install/${platform}/include/"
cp "${THIRDPARTY_DIR}/VulkanMemoryAllocator/build/${platform}/src/${build_type}/libVulkanMemoryAllocator.a" "${THIRDPARTY_DIR}/install/${platform}/lib/"

################################################################################

# if [ "${do_android}" = "1" ]; then
#     cp "${THIRDPARTY_DIR}/VulkanMemoryAllocator/src/vk_mem_alloc."* "${THIRDPARTY_DIR}/install/android/arm64-v8a/include/"
#     cp "${THIRDPARTY_DIR}/VulkanMemoryAllocator/src/vk_mem_alloc."* "${THIRDPARTY_DIR}/install/android/armeabi-v7a/include/"
#     cp "${THIRDPARTY_DIR}/VulkanMemoryAllocator/src/vk_mem_alloc."* "${THIRDPARTY_DIR}/install/android/x86/include/"
#     cp "${THIRDPARTY_DIR}/VulkanMemoryAllocator/src/vk_mem_alloc."* "${THIRDPARTY_DIR}/install/android/x86_64/include/"
# else 
#     cp "${THIRDPARTY_DIR}/VulkanMemoryAllocator/src/vk_mem_alloc."* "${THIRDPARTY_DIR}/install/${platform}/include/"
#     cp "${THIRDPARTY_DIR}/VulkanMemoryAllocator/include/vk_mem_alloc."* "${THIRDPARTY_DIR}/install/${platform}/include/"
# fi

exit 0
