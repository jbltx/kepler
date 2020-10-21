
#ifndef KEPLER_ENGINE_EXPORT_H
#define KEPLER_ENGINE_EXPORT_H

#ifdef KEPLER_ENGINE_STATIC_DEFINE
#  define KEPLER_ENGINE_EXPORT
#  define KEPLER_ENGINE_NO_EXPORT
#else
#  ifndef KEPLER_ENGINE_EXPORT
#    ifdef Engine_EXPORTS
        /* We are building this library */
#      define KEPLER_ENGINE_EXPORT __declspec(dllexport)
#    else
        /* We are using this library */
#      define KEPLER_ENGINE_EXPORT __declspec(dllimport)
#    endif
#  endif

#  ifndef KEPLER_ENGINE_NO_EXPORT
#    define KEPLER_ENGINE_NO_EXPORT 
#  endif
#endif

#ifndef KEPLER_ENGINE_DEPRECATED
#  define KEPLER_ENGINE_DEPRECATED __declspec(deprecated)
#endif

#ifndef KEPLER_ENGINE_DEPRECATED_EXPORT
#  define KEPLER_ENGINE_DEPRECATED_EXPORT KEPLER_ENGINE_EXPORT KEPLER_ENGINE_DEPRECATED
#endif

#ifndef KEPLER_ENGINE_DEPRECATED_NO_EXPORT
#  define KEPLER_ENGINE_DEPRECATED_NO_EXPORT KEPLER_ENGINE_NO_EXPORT KEPLER_ENGINE_DEPRECATED
#endif

#if 0 /* DEFINE_NO_DEPRECATED */
#  ifndef KEPLER_ENGINE_NO_DEPRECATED
#    define KEPLER_ENGINE_NO_DEPRECATED
#  endif
#endif

#endif /* KEPLER_ENGINE_EXPORT_H */
