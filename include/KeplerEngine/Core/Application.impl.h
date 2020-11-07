namespace KeplerEngine
{
    template<class T>
    inline int Application::exec()
    {
        static_assert(std::is_base_of<IGameManager, T>::value, 
            "The application can only be executed with a class which inherits IGameManager");

        m_pGameManager = static_cast<IGameManager*>(new T());
        return execInternal();
    };
    
} // namespace KeplerEngine
