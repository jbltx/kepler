#include <KeplerEngine/Application.h>

#include <KeplerEngine/Logger.h>

#include <SDL2/SDL.h>
#include <cstdlib>

using namespace KeplerEngine;

Application::Application(int argc, char *argv[])
    : m_isRunning(true)
{
}

Application::~Application()
{
}

int Application::exec()
{
    initializeLogger();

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

void Application::initializeLogger()
{

}

bool Application::issueRenderingCommands()
{
    return true;
}

void Application::quit()
{
    m_isRunning = false;
}

void Application::shutdown()
{
    SDL_Quit();
}

bool Application::startup()
{
    SDL_Init(SDL_INIT_VIDEO);

    // Setup Config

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