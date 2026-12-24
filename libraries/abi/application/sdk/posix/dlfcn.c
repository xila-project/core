#include <dlfcn.h>
#include <string.h>
#include "internal.h"

struct loading {
    uintptr_t (*call)(const struct loading *, uintptr_t, const unsigned char *, size_t);
};

struct extended_startup {
    XilaStartup startup;
    const struct loading *loading;
};

static size_t error_key;
static bool initialized;

/* The host discards the key with the run (see startup.c). */
__attribute__((visibility("hidden"))) void xila_dlfcn_reset(void) {
    initialized = false;
}

static void fail(char *reason) {
    if (!initialized)
        initialized = xila_thread_key_create(&error_key) == XILA_STATUS_OK;
    if (initialized)
        (void)xila_thread_tls_set(error_key, reason);
}

char *dlerror(void) {
    void *reason = NULL;
    if (initialized && xila_thread_tls_get(error_key, &reason) == XILA_STATUS_OK && reason)
        (void)xila_thread_tls_set(error_key, NULL);
    return reason;
}

static uintptr_t call(void *handle, const char *name, char *error) {
    const XilaStartup *startup = xila_process.startup;
    if (!startup || startup->size < sizeof(struct extended_startup)) {
        fail("Dynamic loading unavailable");
        return 0;
    }
    const struct loading *loading = ((const struct extended_startup *)startup)->loading;
    if (!loading) {
        fail("Dynamic loading unavailable");
        return 0;
    }
    uintptr_t result = loading->call(loading, (uintptr_t)handle, (const unsigned char *)name,
                                     name ? strlen(name) : 0);
    if (!result)
        fail(error);
    return result;
}

void *dlopen(const char *file, int mode) {
    if (!file || mode != (RTLD_NOW | RTLD_LOCAL)) {
        fail("Invalid library name or mode");
        return NULL;
    }
    return (void *)call(NULL, file, "Cannot load library");
}

void *dlsym(void *handle, const char *name) {
    if (!handle || !name) {
        fail("Invalid handle or symbol");
        return NULL;
    }
    return (void *)call(handle, name, "Cannot find symbol");
}

int dlclose(void *handle) {
    return call(handle, NULL, "Invalid library handle") ? 0 : -1;
}
