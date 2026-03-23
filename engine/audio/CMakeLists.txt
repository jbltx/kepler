add_library(kepler_audio
    src/audio_engine.cpp
    src/sound_manager.cpp
)

target_include_directories(kepler_audio PUBLIC
    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>
    $<INSTALL_INTERFACE:include>
)

target_link_libraries(kepler_audio PUBLIC kepler::core)
target_compile_features(kepler_audio PUBLIC cxx_std_20)

add_library(kepler::audio ALIAS kepler_audio)
