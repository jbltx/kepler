#include <KeplerEngine/Application.h>
#include <KeplerEngine/Window.h>
//#include <SDL2/SDL_main.h>

#include "GameManager.h"
#include "CubeRenderPipeline.h"

using namespace KeplerEngine;

int main(int argc, char* argv[])
{
    Application app(argc, argv);
    GameManager game;
    app.setGameManager(&game);

    Window window;
    CubeRenderPipeline renderer;
    // window.setRenderer(&renderer);
    window.show();

    return app.exec();
}

#if WIN32
#include <Windows.h>
int __stdcall WinMain(HINSTANCE hInstance, HINSTANCE hPrevInstance, char*, int nShowCmd)
{
    return main(__argc, __argv);
}
#endif