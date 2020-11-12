#include <KeplerEngine/Core/Application.h>

#include "GameManager.h"
#include "TriangleRenderPipeline.h"
#include "Triangle2RenderPipeline.h"
#include "Triangle3RenderPipeline.h"
#include "Triangle4RenderPipeline.h"

#include <SDL2/SDL_main.h>

//#if WIN32
//#include <Windows.h>
//#endif

using namespace KeplerEngine; 

int main(int argc, char* argv[]) 
{ 
    Application app(argc, argv); 
 
    Triangle4RenderPipeline r;
    Window window;
    window.switchToRenderPipeline(&r);
    window.show(); 
 
    return app.exec<SprayPaint>(); 
} 
 
//#if WIN32
//int __stdcall WinMain(HINSTANCE, HINSTANCE, char*, int)
//{
//    return main(__argc, __argv);
//}
//#endif
