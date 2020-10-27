#include <KeplerEngine/Application.h>

#include <KeplerEngine/Logger.h>
#include <KeplerEngine/VulkanInstance.h>
#include "WindowPrivate.h"

#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>

#include <cstdlib>
#include <vector>

using namespace KeplerEngine;

Application *Application::s_instance = nullptr;
std::vector<Window*> Application::s_windows = {};

///////////////////////////////////////////////////////////////////////////////

static Window* getWindowPerID(uint32_t id) noexcept
{
    for (Window* w : Application::s_windows)
    {
        if (w && w->wId() == id)
            return w;
    }
    return nullptr;
}

///////////////////////////////////////////////////////////////////////////////

Application::Application(int argc, char **argv)
    : m_isRunning(true)
    , m_pGameManager(nullptr)
    , m_vulkanInstance(new VulkanInstance)
{
    // Setup Logging System
    Logger::init();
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
        LogError(LOG_CAT_ENGINE, "[Application] Unable to initialize the engine, application will shut down...");
        shutdown();
        return EXIT_FAILURE;
    }

    // Main loop
    while (m_isRunning)
    {
        if (!executeLoopStep())
        {
            LogError(LOG_CAT_ENGINE, "[Application] An error has occurred in main loop, application will shut down...");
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

void Application::initializeConfig() noexcept
{
    //todo(jbltx) Init Engine related settings
}

///////////////////////////////////////////////////////////////////////////////

bool Application::issueRenderingCommands() noexcept
{
    return true;
}

///////////////////////////////////////////////////////////////////////////////

void Application::parseArgs(int argc, char **argv) noexcept
{
    //todo (jbltx) parseArgs
}

///////////////////////////////////////////////////////////////////////////////

void Application::quit() noexcept
{
    SDL_Event event;
    event.type = SDL_QUIT;
    SDL_PushEvent(&event);
}

///////////////////////////////////////////////////////////////////////////////

void Application::setGameManager(IGameManager* pGameManager)
{
    m_pGameManager = pGameManager;
}

///////////////////////////////////////////////////////////////////////////////

void Application::shutdown()
{
    for (int i = s_windows.size() - 1; i >= 0; i--)
    {
        Window* window = s_windows.at(i);
        if (window)
        {
            delete window;
        }
    }
    s_windows.clear();
    if (m_vulkanInstance)
        m_vulkanInstance->destroy();
    delete m_vulkanInstance;
    SDL_Quit();
}

///////////////////////////////////////////////////////////////////////////////

bool Application::startup()
{
    // Initialize drivers
    if (SDL_Init(SDL_INIT_VIDEO) != 0)
    {
        LogError(LOG_CAT_ENGINE, "[Application] Unable to initialize the video driver");
        return false;
    }

    // Setup Window
    Window* window = new Window(); //todo(jbltx) use custom allocator

    //todo(jbltx) Vulkan Layers should be set per user preferences
    m_vulkanInstance->setLayers({
#if !NDEBUG
    #if ANDROID
        "VK_LAYER_GOOGLE_threading",
        "VK_LAYER_LUNARG_core_validation",
        "VK_LAYER_LUNARG_parameter_validation",
        "VK_LAYER_LUNARG_object_tracker",
        "VK_LAYER_GOOGLE_unique_objects"
    #elif __APPLE__
        //"VK_LAYER_LUNARG_api_dump",
        "VK_LAYER_KHRONOS_validation"
    #elif WIN32
        //"VK_LAYER_LUNARG_api_dump",
        "VK_LAYER_KHRONOS_validation",
        "VK_LAYER_LUNARG_monitor"
    #endif
#endif
    });

    // Add required Vulkan extensions to draw on the window
    std::vector<const char*> extensions = {
        VK_EXT_DEBUG_REPORT_EXTENSION_NAME
    };
    uint32_t extCount = 0;
    SDL_Window* sdlWindow = SDL_GetWindowFromID(window->wId());
    if (sdlWindow)
    {
        SDL_Vulkan_GetInstanceExtensions(sdlWindow, &extCount, nullptr);
        std::vector<const char*> sdlExtensions(extCount);
        SDL_Vulkan_GetInstanceExtensions(sdlWindow, &extCount, sdlExtensions.data());
        for (const char* ext : sdlExtensions)
            extensions.push_back(ext);
    }
    else
    {
        LogWarn(LOG_CAT_ENGINE, "[Application] Unable to retrieve SDL_Window instance");
    }
    m_vulkanInstance->setExtensions(extensions);

    // Create the unique Vulkan Instance
    if (!m_vulkanInstance->create())
    {
        LogError(LOG_CAT_ENGINE, "[Application] Unable to create VulkanInstance object");
        return false;
    }

    // Force show the window to update Vulkan resources
    // in first frame
    window->show();

    return true;
}

///////////////////////////////////////////////////////////////////////////////

bool Application::update() noexcept
{
    //todo(jbltx) Check for exceptions during update
    m_pGameManager->onUpdate();
    return true;
}

///////////////////////////////////////////////////////////////////////////////

void Application::handleOSMessages()
{
    SDL_Event event;
    while (SDL_PollEvent(&event) > 0)
    {
        if (event.type == SDL_QUIT)
        {
            m_isRunning = false;
            break;
        }
        for (Window* window : s_windows)
        {
            window->handleEvent(&event);
        }
    }
}
 
///////////////////////////////////////////////////////////////////////////////

bool Application::waitForLastPresentationAndGetTimestamp() noexcept
{
    return true;
}

///////////////////////////////////////////////////////////////////////////////

bool Application::waitForRenderThread() noexcept
{
    return true;
}

///////////////////////////////////////////////////////////////////////////////

const char *Application::name() const noexcept
{
    return "A name";
}

///////////////////////////////////////////////////////////////////////////////

uint32_t Application::version() const noexcept
{
    return 0;
}

///////////////////////////////////////////////////////////////////////////////

VulkanInstance* Application::inst() const noexcept
{
    return m_vulkanInstance;
}

///////////////////////////////////////////////////////////////////////////////

Application *Application::instance() noexcept
{
    return s_instance;
}

