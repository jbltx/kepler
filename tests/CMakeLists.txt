add_executable(kepler_tests
    core/test_uuid.cpp
    core/test_memory.cpp
    core/test_math.cpp
    core/test_engine.cpp
    ecs/test_world.cpp
    ugas/test_attribute.cpp
    ugas/test_ability.cpp
)

target_link_libraries(kepler_tests PRIVATE
    kepler::core
    kepler::ecs
    kepler::ugas
    GTest::gtest_main
)

include(GoogleTest)
gtest_discover_tests(kepler_tests)
