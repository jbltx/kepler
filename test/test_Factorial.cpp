#define CATCH_CONFIG_MAIN
#include <catch2/catch.hpp>

#include <KeplerEngine/IGameManager.h>

TEST_CASE( "Factorials are computed", "[factorial]" ) {
    REQUIRE( KeplerEngine::Factorial(1) == 1 );
    REQUIRE( KeplerEngine::Factorial(2) == 2 );
    REQUIRE( KeplerEngine::Factorial(3) == 6 );
    REQUIRE( KeplerEngine::Factorial(10) == 3628800 );
}
