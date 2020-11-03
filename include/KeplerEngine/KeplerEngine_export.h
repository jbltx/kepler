
#ifndef KEPLER_ENGINE_EXPORT_H
#define KEPLER_ENGINE_EXPORT_H

#ifdef KEPLER_ENGINE_STATIC_DEFINE
#  define KEPLER_ENGINE_EXPORT
#  define KEPLER_ENGINE_NO_EXPORT
#else
#  ifndef KEPLER_ENGINE_EXPORT
#    ifdef Engine_EXPORTS
        /* We are building this library */
#      define KEPLER_ENGINE_EXPORT __attribute__((visibility("default")))
#    else
        /* We are using this library */
#      define KEPLER_ENGINE_EXPORT __attribute__((visibility("default")))
#    endif
#  endif

#  ifndef KEPLER_ENGINE_NO_EXPORT
#    define KEPLER_ENGINE_NO_EXPORT __attribute__((visibility("hidden")))
#  endif
#endif

#ifndef KEPLER_ENGINE_DEPRECATED
#  define KEPLER_ENGINE_DEPRECATED __attribute__ ((__deprecated__))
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
