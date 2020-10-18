include(CTest)
enable_testing()

set(Catch2_DIR "${THIRDPARTY_INSTALL_DIR}/lib/cmake/Catch2")
list(APPEND CMAKE_MODULE_PATH "${Catch2_DIR}")
find_package(Catch2 REQUIRED)
include(ParseAndAddCatchTests)

file(GLOB TEST_FILES
        "${CMAKE_CURRENT_SOURCE_DIR}/*.cpp")

foreach(TEST_FILE ${TEST_FILES})

    get_filename_component(TEST_NAME "${TEST_FILE}" NAME_WE)

    add_executable(${TEST_NAME} "${TEST_FILE}")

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

    ParseAndAddCatchTests(${TEST_NAME})

    install(
            TARGETS ${TEST_NAME}
            RUNTIME DESTINATION bin
    )
endforeach()