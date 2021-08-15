#! /bin/sh

# Env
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
    --debug)            do_debug=1;;
    --samples)          do_samples="-DBUILD_SAMPLES=ON";;
    --tests)            do_tests="-DBUILD_TESTING=ON";;
    esac 
    shift
done

build_type=Release
if [ "${do_debug}" = "1" ]; then
    build_type=Debug
fi

# Paths
ROOT_DIR=`pwd`
BUILD_DIR="${ROOT_DIR}/build/${platform}/${build_type}"
INSTALL_DIR="${BUILD_DIR}/install"

mkdir -p "${BUILD_DIR}"
mkdir -p "${INSTALL_DIR}"

pushd "${BUILD_DIR}"
    rm -f "CMakeCache.txt"
    cmake \
        -G "${generator}" \
        -DCMAKE_BUILD_TYPE=${build_type} ${do_samples} ${do_tests} \
        -DCMAKE_INSTALL_PREFIX="${INSTALL_DIR}" \
        "${ROOT_DIR}" && \
    cmake --build . --config ${build_type} && \
    cmake --install . --config ${build_type}
popd