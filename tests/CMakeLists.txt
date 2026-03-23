add_executable(kepler_tests
    core/test_uuid.cpp
    core/test_memory.cpp
    core/test_math.cpp
    core/test_engine.cpp
    ecs/test_world.cpp
    ugas/test_attribute.cpp
    ugas/test_ability.cpp
    render/test_render_graph.cpp
    render/test_scene_graph.cpp
    assets/test_asset_serializer.cpp
    assets/test_content_hash.cpp
    assets/test_asset_lock.cpp
    assets/test_version_control.cpp
)

target_link_libraries(kepler_tests PRIVATE
    kepler::core
    kepler::ecs
    kepler::ugas
    kepler::render
    kepler::assets
    GTest::gtest_main
)

include(GoogleTest)
gtest_discover_tests(kepler_tests)
