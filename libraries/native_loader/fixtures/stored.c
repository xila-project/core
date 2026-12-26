#ifdef XILA_FIXTURE_STACK_SIZE
#include <xila/stack.h>
XILA_STACK_SIZE(XILA_FIXTURE_STACK_SIZE);
#endif

#ifdef XILA_FIXTURE_SDK
#include "stubs.h"

extern void *xila_sdk_state(void);

#ifdef XILA_FIXTURE_WORKERS
/* Fail as soon as a resume shows the state of another process. */
static void *worker(void *expected) {
    for (int i = 0; i < 64; ++i)
        if (xila_thread_yield() != XILA_STATUS_OK || xila_sdk_state() != expected)
            return (void *)1;
    return (void *)2;
}

int32_t xila_main(const XilaStartup *startup) {
    void *expected = (void *)startup->arguments, *result = NULL;
    size_t threads[2];
    *startup->sdk_state = expected;
    for (int i = 0; i < 2; ++i)
        if (xila_thread_spawn(startup->process, 0, worker, expected, &threads[i]) != XILA_STATUS_OK)
            return -2;
    for (int i = 0; i < 2; ++i)
        if (xila_thread_join(threads[i], &result) != XILA_STATUS_OK || result != (void *)2 ||
            xila_sdk_state() != expected)
            return -3;
    return startup->arguments[0].data[0];
}
#else
int32_t xila_main(const XilaStartup *startup) {
    *startup->sdk_state = (void *)startup->arguments;
    if (xila_thread_yield() != XILA_STATUS_OK || xila_sdk_state() != startup->arguments)
        return -1;
    int32_t value = startup->arguments[0].data[0];
    return startup->argument_count == 1 ? value : -value;
}
#endif
#else
#include <xila/application.h>

__attribute__((section(".note.xila.abi"), aligned(4), used))
static const struct {
    uint32_t name_size, descriptor_size, type;
    char name[8];
    uint32_t version;
} abi_note = {5, 4, 1, "XILA", (XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR};

#ifdef XILA_FIXTURE_WRITABLE
__attribute__((used)) static volatile int counter = 1;
#endif

#ifdef XILA_FIXTURE_COUNTER
/* The image has no writable storage: count in a word of the test, at this address. */
#define COUNTER (*(volatile size_t *)XILA_FIXTURE_COUNTER)
__attribute__((constructor)) static void construct(void) { COUNTER += 1; }
__attribute__((destructor)) static void destruct(void) { COUNTER += 16; }
__attribute__((section(".note.xila.abi.lifecycle"), aligned(4), used))
static const struct {
    uint32_t name_size, descriptor_size, type;
    char name[8];
} lifecycle_note = {5, 0, 2, "XILA"};
#endif

#ifdef XILA_FIXTURE_UPGRADE
static int32_t same(int32_t value) { return value + 1; }
#else
static int32_t same(int32_t value) { return value; }
#endif
static int32_t opposite(int32_t value) { return -value; }
/* The image holds these relocated addresses. */
static int32_t (*const volatile results[])(int32_t) = {same, opposite};

/* The address of the system table is on the stack of the program. */
static void *worker(void *table) {
    while ((*(const XilaSystemTable *const *)table)->thread_yield() == XILA_STATUS_OK) {
    }
    return NULL;
}

/* Keep a private value across a suspension. Return it, negative with a second argument.
   With a process capability, wait for a worker that never ends. */
int32_t _xila_start(const XilaStartup *startup) {
    const XilaSystemTable *table = startup->system_table;
    const XilaLifecycle *lifecycle = startup->lifecycle;
    void *state;
    size_t thread;
    if (lifecycle != NULL)
        (void)lifecycle->run(lifecycle, 0);
    if (table->heap_allocate(startup->heap, 1, &state) != XILA_STATUS_OK)
        return -1;
    *(char *)state = startup->arguments[0].data[0];
    if (startup->process != NULL) {
        if (table->thread_spawn(startup->process, 0, worker, &table, &thread) == XILA_STATUS_OK)
            table->thread_join(thread, &state);
        return -2;
    }
    if (table->thread_yield() != XILA_STATUS_OK)
        return -3;
    int32_t result = results[startup->argument_count - 1](*(char *)state);
    if (table->heap_free(startup->heap, state) != XILA_STATUS_OK)
        return -4;
    if (lifecycle != NULL)
        (void)lifecycle->run(lifecycle, XILA_LIFECYCLE_FINALIZE);
    return result;
}
#endif
