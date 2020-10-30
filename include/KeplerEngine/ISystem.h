#pragma once

#include <KeplerEngine/IComponent.h>

#include <array>

namespace KeplerEngine
{
    class KEPLER_ENGINE_EXPORT EntityQuery
    {
    public:
        explicit EntityQuery() noexcept;
    };

    template<class ...Ts>
    class KEPLER_ENGINE_EXPORT ISystem
    {
    public:
        explicit ISystem() noexcept;
        virtual ~ISystem();

        inline bool enabled() const;
        class EntityManager* entityManager() const;
        void setEnabled(bool enabled);
        class World* world() const;

    protected:

        inline EntityQuery* entityQuery() const
        {

        }

        virtual void onCreate() = 0;
        virtual void onStartRunning() = 0;
        virtual void onDestroy() = 0;
        virtual void onStopRunning() = 0;
        virtual void onUpdate() = 0;

    private:
        bool m_isEnabled;
    };
}