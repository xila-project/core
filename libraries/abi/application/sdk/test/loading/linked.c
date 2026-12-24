#include <dlfcn.h>
#include <pthread.h>

/* A program in the firmware has no libraries. Each run must report that, and the error
   key of an earlier run must not write to a key of this run. */
int main(int argc, char **argv) {
    static int value;
    pthread_key_t key = 0;
    (void)argv;
    if (argc > 1 && (pthread_key_create(&key, NULL) || pthread_setspecific(key, &value)))
        return 1;
    if (dlerror())
        return 2;
    if (dlopen("libmore.so.1", RTLD_NOW) || !dlerror() || dlerror())
        return 3;
    return argc > 1 && pthread_getspecific(key) != &value ? 4 : 0;
}
