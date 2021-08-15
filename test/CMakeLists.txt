include(CTest)
enable_testing()

cmake_policy(SET CMP0110 NEW)

set(Catch2_DIR "${THIRDPARTY_INSTALL_DIR}/lib/cmake/Catch2")
list(APPEND CMAKE_MODULE_PATH "${Catch2_DIR}")
find_package(Catch2 REQUIRED)
include(Catch)

file(GLOB TEST_FILES
        "${CMAKE_CURRENT_SOURCE_DIR}/*.cpp")

set(TEST_NAME "test_KeplerEngine")

add_executable(${TEST_NAME} "${TEST_FILES}")
set_target_properties(${TEST_NAME} PROPERTIES
        FOLDER Kepler)

add_dependencies(${TEST_NAME} Kepler::Engine)

target_link_libraries(${TEST_NAME}
        Kepler::Engine
        Catch2::Catch2
        ${EXTRA_LIBS})

if ( CMAKE_CXX_COMPILER_ID MATCHES "Clang|AppleClang|GNU" )
    target_compile_options(${TEST_NAME}
            PRIVATE -Wall)
endif()
if ( CMAKE_CXX_COMPILER_ID MATCHES "MSVC" )
    target_compile_options(${TEST_NAME}
            PRIVATE /Wall)
endif()

catch_discover_tests(${TEST_NAME})

install(
        TARGETS ${TEST_NAME}
        RUNTIME DESTINATION bin
)