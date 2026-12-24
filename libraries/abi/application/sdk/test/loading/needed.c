#include <dlfcn.h>
#include <stddef.h>

/* Open a library that needs libbase.so.1, close it and load it again. */
int main(void) {
    if (dlopen("libmore.so.1", RTLD_LOCAL) || !dlerror() || dlopen(NULL, RTLD_NOW) || !dlerror())
        return 1;
    for (int round = 0; round < 2; ++round) {
        void *library = dlopen("libmore.so.1", RTLD_NOW);
        int (*answer)(void) = library ? (int (*)(void))dlsym(library, "answer") : NULL;
        if (!answer || answer() != 41)
            return 2;
        /* A lookup does not search the needed library. */
        if (dlsym(library, "value") || !dlerror() || dlclose(library))
            return 3;
    }
    return 0;
}
