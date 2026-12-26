#include "stubs.h"
#ifdef XILA_SDK_LINKED
#include "version.h"
#endif

#ifndef XILA_SDK_LINKED
/* The loader requires this PT_NOTE record: name "XILA", type 1, and the Xila version of the
   header the image was built against, packed as (major << 16) | minor. */
__attribute__((section(".note.xila.abi"), aligned(4), used)) static const struct {
    uint32_t name_size, descriptor_size, type;
    char name[8];
    uint32_t version;
} xila_abi_note = {5, 4, 1, "XILA", (XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR};
/* The entry drives validated lifecycle arrays. */
__attribute__((section(".note.xila.abi.lifecycle"), aligned(4), used)) static const struct {
    uint32_t name_size, descriptor_size, type;
    char name[8];
} xila_lifecycle_note = {5, 0, 2, "XILA"};
#endif

#ifdef XILA_SDK_LINKED
extern const XilaStartup *__xila_current_startup(void);
#else
extern const XilaStartup *(*const __xila_startup_slot)(void) __attribute__((visibility("hidden")));
#define __xila_current_startup __xila_startup_slot
#endif

extern const XilaSystemTable xila_sdk_fallback_system_table;

void *xila_sdk_state(void) {
    return *__xila_current_startup()->sdk_state;
}

const XilaSystemTable *xila_sdk_current_table(void) {
    const XilaStartup *startup = __xila_current_startup();
#ifdef XILA_SDK_LINKED
    /* Only firmware can call a stub outside a running program. Let the
       standalone link discard the fallback table and all its relocations. */
    if (!startup)
        return &xila_sdk_fallback_system_table;
#endif
    return startup->system_table;
}

const XilaProcess *xila_sdk_current_process(void) {
    const XilaStartup *startup = __xila_current_startup();
    return startup ? startup->process : NULL;
}

extern int32_t xila_main(const XilaStartup *startup);

/* Whether this program can run on the Xila version of the host. */
static bool supports_version(uint32_t running) {
#ifdef XILA_SDK_LINKED
    /* No loader checks a linked program, and its SDK can be older than the firmware. */
    return xila_version_compatible((XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR, running);
#else
    /* The loader decides which minor versions it runs. A check here would stay in the program,
       and no later firmware could change it. */
    return running >> 16 == XILA_VERSION_MAJOR;
#endif
}

/* Whether the host has a supported version and the part of the system table that this program
   needs. */
static bool can_start(const XilaStartup *startup) {
    return startup != NULL && startup->size >= sizeof(*startup) && startup->system_table != NULL &&
           supports_version(startup->system_table->version) &&
           startup->system_table->size >= sizeof(XilaSystemTable);
}

#ifndef XILA_SDK_LINKED

/* C++ objects use this identifier when they register an exit handler. */
__attribute__((weak, visibility("hidden"))) void *const __dso_handle = (void *)&__dso_handle;

/* The POSIX startup overrides this when it owns the lifecycle. */
__attribute__((weak, visibility("hidden"), noinline)) bool xila_posix_owns_lifecycle(void) {
    return false;
}

int32_t _xila_start(const XilaStartup *startup) {
    if (!can_start(startup))
        return -1;

    const XilaLifecycle *lifecycle = startup->lifecycle;
    if (lifecycle != NULL && xila_posix_owns_lifecycle())
        lifecycle = NULL;
    if (lifecycle != NULL)
        (void)lifecycle->run(lifecycle, 0);
    int32_t result = xila_main(startup);
    if (lifecycle != NULL) {
        bool live = false;
        (void)startup->system_table->thread_has_workers(&live);
        if (!live)
            (void)lifecycle->run(lifecycle, XILA_LIFECYCLE_FINALIZE);
    }
    return result;
}

#else /* XILA_SDK_LINKED */

/* A program linked into the firmware has no image for a loader to check: no ABI note and
   no _xila_start. The host calls xila_linked_start once per running instance. Unlike
   _xila_start, it also checks the minor version. */
int32_t xila_linked_start(const XilaStartup *startup) {
    if (!can_start(startup) || __xila_current_startup() != startup)
        return -1;
    return xila_main(startup);
}

#endif /* XILA_SDK_LINKED */
