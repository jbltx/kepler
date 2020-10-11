#include <KeplerEngine/Application.h>

#include <KeplerEngine/Logger.h>

#define VOLK_IMPLEMENTATION
#include <volk.h>

#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>

#include <cstdlib>

using namespace KeplerEngine;

Application::Application(int argc, char *argv[])
    : m_isRunning(true)
{
    // Setup Logging System
    initializeLogger();
    // Setup Config
    initializeConfig();
    // Override Config
    parseArgs(argc, argv);
}

Application::~Application()
{
}

int Application::exec()
{
    if (!startup())
    {
        LOG_CRITICAL(Logger::Category::ENGINE, "Unable to initialize the engine, application will shut down...");
        shutdown();
        return EXIT_FAILURE;
    }

    // Main loop
    while (m_isRunning)
    {
        if (!executeLoopStep())
        {
            LOG_CRITICAL(Logger::Category::ENGINE, "An error has occured in main loop, application will shut down...");
            shutdown();
            return EXIT_FAILURE;
        }
    }

    shutdown();
    return EXIT_SUCCESS;
}

bool Application::executeLoopStep()
{
    if (waitForLastPresentationAndGetTimestamp()) // Wait for frame -2 to appear on the screen
    {
        return false;
    }
    handleOSMessages(); // Pump input OS messages & Process input for frame 0
    if (update()) // Update game state for frame 0 with the input event that we are measuring
    {
        return false;
    }
    if (waitForRenderThread()) // Wait until all commands from frame -1 are submitted to the GPU
    {
        return false;
    }
    if (issueRenderingCommands()) // Send rendering commands for frame 0 to the rendering thread
    {
        return false;
    }
    if (waitForLastPresentationAndGetTimestamp()) // Wait for frame 0 to appear on the screen. This is where the changes from our input event appear.
    {
        return false;
    }
    return true;
}

void Application::initializeConfig()
{

}

void Application::initializeLogger()
{

}

bool Application::issueRenderingCommands()
{
    return true;
}

void Application::parseArgs(int argc, char *argv[])
{

}

void Application::quit()
{
    m_isRunning = false;
}

void Application::shutdown()
{
    SDL_Vulkan_UnloadLibrary();
    SDL_Quit();
}

bool Application::startup()
{
    if (SDL_Init(SDL_INIT_VIDEO) != 0)
    {
        LOG_CRITICAL(Logger::Category::ENGINE, "Unable to initialize the video driver");
        return false;
    }

    if (SDL_Vulkan_LoadLibrary(nullptr) == -1)
    {
        LOG_CRITICAL(Logger::Category::ENGINE, "Unable to load dynamically the Vulkan library");
        return false;
    }

    if (volkInitialize() != VK_SUCCESS)
    {
        LOG_CRITICAL(Logger::Category::ENGINE, "Unable to get InstanceProcAddr from Vulkan library");
        return false;
    }

    // Setup Debug Tools

    // Setup Window

    // Setup Renderer

    return true;
}

bool Application::update()
{
    return true;
}

void Application::handleOSMessages()
{
    SDL_Event event;
    while (SDL_PollEvent(&event) > 0)
    {
        
    }
}

bool Application::waitForLastPresentationAndGetTimestamp()
{
    return true;
}

bool Application::waitForRenderThread()
{
    return true;
}