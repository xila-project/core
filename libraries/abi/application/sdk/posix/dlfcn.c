#include <dlfcn.h>
#include <string.h>
#include "internal.h"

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

/* The loading functions of the host. Without them, set the error and return null. */
static const XilaLoading *host_loading(void) {
    const XilaStartup *startup = xila_process.startup;
    if (startup && startup->size >= sizeof(*startup) && startup->loading &&
        startup->loading->size >= sizeof(*startup->loading))
        return startup->loading;
    fail("Dynamic loading unavailable");
    return NULL;
}

void *dlopen(const char *file, int mode) {
    if (!file || mode != (RTLD_NOW | RTLD_LOCAL)) {
        fail("Invalid library name or mode");
        return NULL;
    }
    const XilaLoading *loading = host_loading();
    if (!loading)
        return NULL;
    size_t library;
    if (loading->library_open(loading, file, strlen(file), 0, &library) != XILA_STATUS_OK) {
        fail("Cannot load library");
        return NULL;
    }
    return (void *)library;
}

void *dlsym(void *handle, const char *name) {
    if (!handle || !name) {
        fail("Invalid handle or symbol");
        return NULL;
    }
    const XilaLoading *loading = host_loading();
    if (!loading)
        return NULL;
    void *address;
    if (loading->library_symbol(loading, (size_t)handle, name, strlen(name), &address) !=
        XILA_STATUS_OK) {
        fail("Cannot find symbol");
        return NULL;
    }
    return address;
}

int dlclose(void *handle) {
    const XilaLoading *loading = host_loading();
    if (!loading)
        return -1;
    if (loading->library_close(loading, (size_t)handle) != XILA_STATUS_OK) {
        fail("Invalid library handle");
        return -1;
    }
    return 0;
}
