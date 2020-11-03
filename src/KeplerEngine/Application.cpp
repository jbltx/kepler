#include <KeplerEngine/Application.h>

#include <KeplerEngine/Logger.h>
#include <KeplerEngine/VulkanInstance.h>
#include <KeplerEngine/IRenderPipeline.h>
#include <KeplerEngine/Time.h>
#include "WindowPrivate.h"

#include <SDL2/SDL.h>
#include <SDL2/SDL_vulkan.h>

#include <cstdlib>
#include <vector>

#include <stdexcept>

using namespace KeplerEngine;

Application *Application::s_pInstance = nullptr;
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
    : m_bIsRunning(true)
    , m_pMainWindow(nullptr)
    , m_pGameManager(nullptr)
    , m_pVulkanInstance(new VulkanInstance)
{
    // Initialize drivers
    if (SDL_Init(SDL_INIT_VIDEO) != 0)
    {
        LogError(LOG_CAT_ENGINE, "[Application] Unable to initialize the video driver");
        throw std::runtime_error("Unable to initialize the video driver (SDL)");
    }

    // Setup Logging System
    Logger::init();
    // Setup Config
    initializeConfig();
    // Override Config
    parseArgs(argc, argv);
    // Store statically
    s_pInstance = this;
}

///////////////////////////////////////////////////////////////////////////////

Application::~Application()
{ 
}

///////////////////////////////////////////////////////////////////////////////

int Application::exec()
{
    // Initialize application
    if (!startup())
    {
        LogError(LOG_CAT_ENGINE, "[Application] Unable to initialize the engine, application will shut down...");
        shutdown();
        return EXIT_FAILURE;
    }
    
    // Start GameManager and RenderPipeline
    if (m_pGameManager)
    {
        m_pGameManager->onStart();
    }

    // Main loop
    while (m_bIsRunning)
    {
        // Pump input OS messages & Process input for frame 0
        handleOSMessages(); 
        for (Window *window : s_windows)
        {
            executeLoopStep(window);
        }
    }
    
    // Destroy GameManager and RenderPipeline
    if (m_pGameManager)
    {
        m_pGameManager->onDestroy();
    }

    // Shutdown application
    shutdown();
    return EXIT_SUCCESS;
}

///////////////////////////////////////////////////////////////////////////////

void Application::executeLoopStep(Window *window)
{
    WindowPrivate* wp = window->d;

    // Acquire next frame buffer
    wp->beginFrame();
    // Update time
    Time::addFrameTimestamp();
    // Update the game state
    m_pGameManager->onUpdate();
    // Create draw commands to render the scene
    wp->render();
    // Submit the draw commands and schedule frame presentation
    wp->frameReady(); // todo(jbltx) this method should be called into the update()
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
            //delete window;
            window->close();
        }
    }
    s_windows.clear();
    if (m_pVulkanInstance)
        m_pVulkanInstance->destroy();
    delete m_pVulkanInstance;
    SDL_Quit();
}

///////////////////////////////////////////////////////////////////////////////

bool Application::startup()
{
    // Setup Window
    //m_pMainWindow = new Window(); //todo(jbltx) use custom allocator
    m_pMainWindow = s_windows[0];

    //todo(jbltx) Vulkan Layers should be set per user preferences
    m_pVulkanInstance->setLayers({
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
    SDL_Window* sdlWindow = SDL_GetWindowFromID(m_pMainWindow->wId());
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
    m_pVulkanInstance->setExtensions(extensions);

    // Create the unique Vulkan Instance
    if (!m_pVulkanInstance->create())
    {
        LogError(LOG_CAT_ENGINE, "[Application] Unable to create VulkanInstance object");
        return false;
    }

    // attach renderer pipeline to the window
    // m_pMainWindow->d->m_pRenderer = m_pGameManager->getRenderPipeline();

    // Force show the window to update Vulkan resources
    // in first frame
    // m_pMainWindow->show();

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
            m_bIsRunning = false;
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
    return m_pVulkanInstance;
}

///////////////////////////////////////////////////////////////////////////////

Application *Application::instance() noexcept
{
    return s_pInstance;
}

