#include <dlfcn.h>
#include <pthread.h>
#include <stdint.h>
#include <xila/application.h>

static void *check_error(void *argument) {
    if (dlerror() || dlopen("../libversion.so.1", RTLD_NOW) || !dlerror() || dlerror())
        return argument;
    return NULL;
}

int main(void) {
    if (dlopen("libmissing.so.1", RTLD_NOW))
        return 1;
    pthread_t thread;
    void *result;
    if (pthread_create(&thread, NULL, check_error, &thread) ||
        pthread_join(thread, &result) || result || !dlerror() || dlerror())
        return 2;
    void *first = dlopen("libversion.so.1", RTLD_NOW | RTLD_LOCAL);
    void *second = dlopen("libversion.so.1", RTLD_NOW);
    if (!first || !second || dlclose(first))
        return 3;
    if (dlsym(second, "missing") || !dlerror() || dlerror())
        return 4;
    uint32_t (*version)(void) = (uint32_t (*)(void))dlsym(second, "library_version");
    if (!version || version() != ((XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR))
        return 5;
    if (dlclose(second) || !dlclose(second) || !dlerror())
        return 6;
    /* Leave this handle for process cleanup. */
    return dlopen("libversion.so.1", RTLD_NOW) ? 0 : 7;
}
