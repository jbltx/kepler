#include <KeplerEngine/Application.h>

#include <KeplerEngine/Logger.h>
#include <KeplerEngine/VulkanInstance.h>
#include <KeplerEngine/Window.h>

#include <SDL2/SDL.h>

#include <cstdlib>
#include <vector>

using namespace KeplerEngine;

Application *Application::s_instance = nullptr;

///////////////////////////////////////////////////////////////////////////////

Application::Application(int argc, char *argv[])
    : m_isRunning(true)
    , m_vulkanInstance(new VulkanInstance)
    , m_window(nullptr)
{
    // Setup Logging System
    initializeLogger();
    // Setup Config
    initializeConfig();
    // Override Config
    parseArgs(argc, argv);
    // Store statically
    s_instance = this;
}

///////////////////////////////////////////////////////////////////////////////

Application::~Application()
{
}

///////////////////////////////////////////////////////////////////////////////

int Application::exec()
{
    if (!startup())
    {
        LogError(Logger::Category::ENGINE, "Unable to initialize the engine, application will shut down...");
        shutdown();
        return EXIT_FAILURE;
    }

    // Main loop
    while (m_isRunning)
    {
        if (!executeLoopStep())
        {
            LogError(Logger::Category::ENGINE, "An error has occurred in main loop, application will shut down...");
            shutdown();
            return EXIT_FAILURE;
        }
    }

    shutdown();
    return EXIT_SUCCESS;
}

///////////////////////////////////////////////////////////////////////////////

bool Application::executeLoopStep()
{
    if (!waitForLastPresentationAndGetTimestamp()) // Wait for frame -2 to appear on the screen
    {
        return false;
    }
    handleOSMessages(); // Pump input OS messages & Process input for frame 0
    if (!update()) // Update game state for frame 0 with the input event that we are measuring
    {
        return false;
    }
    if (!waitForRenderThread()) // Wait until all commands from frame -1 are submitted to the GPU
    {
        return false;
    }
    if (!issueRenderingCommands()) // Send rendering commands for frame 0 to the rendering thread
    {
        return false;
    }
    if (!waitForLastPresentationAndGetTimestamp()) // Wait for frame 0 to appear on the screen. This is where the changes from our input event appear.
    {
        return false;
    }
    return true;
}

///////////////////////////////////////////////////////////////////////////////

void Application::initializeConfig()
{
    // Init Engine related settings
}

///////////////////////////////////////////////////////////////////////////////

void Application::initializeLogger()
{

}

///////////////////////////////////////////////////////////////////////////////

bool Application::issueRenderingCommands()
{
    return true;
}

///////////////////////////////////////////////////////////////////////////////

void Application::parseArgs(int argc, char *argv[])
{

}

///////////////////////////////////////////////////////////////////////////////

void Application::quit()
{
    m_isRunning = false;
}

///////////////////////////////////////////////////////////////////////////////

void Application::shutdown()
{
    delete m_window;
    if (m_vulkanInstance)
        m_vulkanInstance->destroy();
    delete m_vulkanInstance;
    SDL_Quit();
}

///////////////////////////////////////////////////////////////////////////////

bool Application::startup()
{
    if (SDL_Init(SDL_INIT_VIDEO) != 0)
    {
        LogError(Logger::Category::ENGINE, "Unable to initialize the video driver");
        return false;
    }

    if (!m_vulkanInstance->create())
    {
        LogError(Logger::Category::VIDEO, "Unable to create VulkanInstance object");
        return false;
    }

    // Setup Window
    m_window = new Window();
    m_window->setVulkanInstance(m_vulkanInstance);

    return true;
}

///////////////////////////////////////////////////////////////////////////////

bool Application::update()
{
    return true;
}

///////////////////////////////////////////////////////////////////////////////

void Application::handleOSMessages()
{
    SDL_Event event;
    while (SDL_PollEvent(&event) > 0)
    {
        if (event.type == SDL_QUIT)
            quit();
    }
}

///////////////////////////////////////////////////////////////////////////////

bool Application::waitForLastPresentationAndGetTimestamp()
{
    return true;
}

///////////////////////////////////////////////////////////////////////////////

bool Application::waitForRenderThread()
{
    return true;
}

///////////////////////////////////////////////////////////////////////////////

const char *Application::name() const
{
    return "A name";
}

///////////////////////////////////////////////////////////////////////////////

uint32_t Application::version() const
{
    return 0;
}

///////////////////////////////////////////////////////////////////////////////

Application *Application::instance()
{
    return s_instance;
}

