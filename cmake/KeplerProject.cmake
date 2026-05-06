# kepler_add_project(<project_dir>)
#
# Registers a Kepler project so it is cooked at build time. Creates a target
# named `cook_<project_name>` that runs `kepler-cook --project <project_dir>`,
# and (when KEPLER_AUTOCOOK_PROJECTS=ON, the default) wires it as a build
# dependency of `kepler-player` and `kepler-editor`.
#
# Re-cooks are hash-skipped by kepler-cook itself so this is cheap on
# incremental builds.

function(kepler_add_project PROJECT_DIR)
    if(NOT EXISTS "${PROJECT_DIR}/kepler.yaml")
        message(FATAL_ERROR "kepler_add_project: ${PROJECT_DIR} has no kepler.yaml")
    endif()

    get_filename_component(_name "${PROJECT_DIR}" NAME)
    set(_target "cook_${_name}")

    add_custom_target(${_target}
        COMMAND $<TARGET_FILE:kepler-cook> --project "${PROJECT_DIR}"
        DEPENDS kepler-cook
        COMMENT "kepler-cook: ${_name}"
        VERBATIM)

    if(KEPLER_AUTOCOOK_PROJECTS)
        if(TARGET kepler-player)
            add_dependencies(kepler-player ${_target})
        endif()
        if(TARGET kepler-editor)
            add_dependencies(kepler-editor ${_target})
        endif()
    endif()
endfunction()
