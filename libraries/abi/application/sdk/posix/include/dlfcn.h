#ifndef XILA_DLFCN_H
#define XILA_DLFCN_H

#ifdef __cplusplus
extern "C" {
#endif

#define RTLD_NOW 2
#define RTLD_LOCAL 0

/* Use a versioned file name and RTLD_NOW | RTLD_LOCAL. Keep the handle
   open until all calls through the returned function pointer finish. */
void *dlopen(const char *file, int mode);
void *dlsym(void *handle, const char *name);
int dlclose(void *handle);
char *dlerror(void);

#ifdef __cplusplus
}
#endif
#endif
