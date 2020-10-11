include(CTest)
enable_testing()

include(Catch2_external_project)

add_executable(unit_tests
    main.cpp
    test_Factorial.cpp
)

add_dependencies(unit_tests Catch2 Kepler::Engine)

target_link_libraries(unit_tests
    Kepler::Engine
    ${EXTRA_LIBS}
)

if ( CMAKE_CXX_COMPILER_ID MATCHES "Clang|AppleClang|GNU" )
target_compile_options(unit_tests
    PRIVATE -Wall
)
endif()
if ( CMAKE_CXX_COMPILER_ID MATCHES "MSVC" )
target_compile_options(unit_tests
    PRIVATE /Wall
)
endif()

include(ParseAndAddCatchTests)
ParseAndAddCatchTests(unit_tests)

install(
    TARGETS unit_tests
    RUNTIME DESTINATION bin
)
