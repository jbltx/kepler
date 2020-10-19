//
// Created by Mickael Bonfill on 2020-10-12.
//

#pragma once

#include <volk.h>
#include "KeplerEngine_export.h"
#include "Renderer.h"
#include "Extent2D.h"
#include "Vector2.h"

#include <vector>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT Window
    {
    public:
        explicit Window(Window* parent = nullptr);
        ~Window();

        Extent2D drawableSize() const;
        bool isFullscreen() const;
        Vector2 position() const;
        Renderer* renderer() const;
        void setFullScreen(bool fullScreen);
        void setPosition(const Vector2 &position);
        void setRenderer(Renderer* renderer);
        void setSize(const Extent2D &size);
        void setTitle(const char* title);
        Extent2D size() const;
        const char* title() const;
        std::vector<const char*> vkExtNames() const;

    private:
        Renderer* m_renderer;
        void* m_window;
    };
}

