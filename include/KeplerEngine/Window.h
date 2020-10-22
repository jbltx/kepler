//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include "KeplerEngine_export.h"

#include "VulkanInstance.h"

#include "Extent2D.h"
#include "Vector2.h"
#include <cstdint>

namespace KeplerEngine
{
    class VulkanInstance;
    class VulkanRenderer;
    class WindowPrivate;

    class KEPLER_ENGINE_EXPORT Window
    {
    public:
        explicit Window();
        ~Window();

        Extent2D drawableSize() const;
        void hide();
        bool isFullScreen() const;
        bool isVisible() const;
        Vector2 position() const;
        void setFullScreen(bool fullScreen);
        void setPosition(const Vector2 &position);
        void setSize(const Extent2D &size);
        void setTitle(const char* title);
        void setVisible(bool visible);
        void show();
        Extent2D size() const;
        const char* title() const;
        VulkanInstance *vulkanInstance() const;
        uint32_t wId() const;

    protected:
        VulkanRenderer* createRenderer();

    private:
        WindowPrivate* d;
        
        friend class Application;
        friend VulkanRenderer;
        friend WindowPrivate;
    };
}

