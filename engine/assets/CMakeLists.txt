add_library(kepler_assets
    src/asset_manager.cpp
    src/asset_serializer.cpp
    src/content_hash.cpp
    src/asset_lock.cpp
    src/version_control.cpp
    src/hot_reload.cpp
)

target_include_directories(kepler_assets PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_assets PUBLIC kepler::core yaml-cpp::yaml-cpp)
target_compile_features(kepler_assets PUBLIC cxx_std_20)

add_library(kepler::assets ALIAS kepler_assets)
