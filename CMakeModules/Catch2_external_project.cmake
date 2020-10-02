include(ExternalProject)

###############################################################################
# Catch2
###############################################################################

ExternalProject_Add(
    Catch2

  GIT_REPOSITORY "https://github.com/catchorg/Catch2.git"
  GIT_TAG "v2.13.1"
  
  UPDATE_COMMAND ""
  PATCH_COMMAND ""
  BUILD_COMMAND ""
  
  SOURCE_DIR "${THIRDPARTY_DIR}/Catch2"
  CMAKE_ARGS 
    -DCATCH_USE_VALGRIND=OFF
	  -DCATCH_BUILD_TESTING=OFF
  	-DCATCH_BUILD_EXAMPLES=OFF
  	-DCATCH_BUILD_EXTRA_TESTS=OFF
  	-DCATCH_ENABLE_COVERAGE=OFF
  	-DCATCH_ENABLE_WERROR=OFF
  	-DCATCH_INSTALL_DOCS=OFF
  	-DCATCH_INSTALL_HELPERS=OFF
    -DCMAKE_INSTALL_PREFIX=${THIRDPARTY_INSTALL_DIR}
  
  TEST_COMMAND ""
)

set_target_properties(Catch2
    PROPERTIES FOLDER "Kepler/3rdParty"
)
