#include "application.h"

#define CHECK(condition) do { if (!(condition)) return __LINE__; } while (0)
#define OK(call) CHECK((call) == XILA_STATUS_OK)

struct Shared {
    const XilaSystemTable *system_table;
    const XilaProcess *process;
    XilaMutex mutex;
    XilaCondition condition;
    size_t key;
    size_t main_id;
    size_t peer_id;
    bool ready;
};

static void *worker(void *argument) {
    struct Shared *shared = argument;
    const XilaSystemTable *system_table = shared->system_table;
    size_t id = 0;
    void *value = shared;
    if (system_table->thread_current(&id) != XILA_STATUS_OK || id == shared->main_id ||
        system_table->thread_join(shared->main_id, NULL) != XILA_STATUS_NO_SUCH_TASK ||
        system_table->thread_join(shared->peer_id, NULL) != XILA_STATUS_NO_CHILD ||
        system_table->thread_tls_get(shared->key, &value) != XILA_STATUS_OK || value != NULL ||
        system_table->thread_tls_set(shared->key, shared) != XILA_STATUS_OK ||
        system_table->mutex_lock(&shared->mutex, 0) != XILA_STATUS_OK)
        (void)system_table->process_exit(shared->process, __LINE__);

    shared->ready = true;
    if (system_table->condition_notify(&shared->condition, false) != XILA_STATUS_OK ||
        system_table->mutex_unlock(&shared->mutex) != XILA_STATUS_OK)
        return NULL;
    return shared;
}

static void *peer(void *argument) { return argument; }

struct PipeThread {
    const XilaSystemTable *system_table;
    XilaFile *reader;
};

static void *poll_reader(void *argument) {
    const struct PipeThread *pipe = argument;
    XilaPollEntry entry = {pipe->reader, XILA_POLL_FILE, XILA_POLL_IN, 0};
    size_t ready = 0;
    if (pipe->system_table->poll_wait(&entry, 1, 1000, &ready) == XILA_STATUS_OK &&
        ready == 1 && entry.revents == XILA_POLL_IN)
        return argument;
    return NULL;
}

int32_t threads_main(const XilaStartup *startup) {
    const XilaSystemTable *system_table = startup->system_table;
    struct Shared shared = { .system_table = system_table, .process = startup->process };
    const XilaProcess *process = startup->process;
    size_t id = 0;
    OK(system_table->thread_current(&shared.main_id));
    CHECK(system_table->thread_spawn(process, 1, worker, &shared, &id) == XILA_STATUS_INVALID_ARGUMENT);
    CHECK(id == 0);
    CHECK(system_table->thread_spawn(process, 0, NULL, &shared, &id) == XILA_STATUS_INVALID_ARGUMENT);

    OK(system_table->thread_key_create(&shared.key));
    OK(system_table->thread_tls_set(shared.key, &shared.mutex));
    XilaMutex reserved = {.flags = 2};
    CHECK(system_table->mutex_lock(&reserved, 0) == XILA_STATUS_INVALID_ARGUMENT);
    OK(system_table->mutex_init(&shared.mutex, XILA_MUTEX_RECURSIVE));
    OK(system_table->mutex_lock(&shared.mutex, 0));
    OK(system_table->mutex_lock(&shared.mutex, 0));
    OK(system_table->mutex_unlock(&shared.mutex));

    OK(system_table->thread_spawn(process, 32768, peer, &shared, &shared.peer_id));
    OK(system_table->thread_spawn(process, 32768, worker, &shared, &id));
    bool live = false;
    OK(system_table->thread_has_workers(&live));
    CHECK(live);
    while (!shared.ready)
        OK(system_table->condition_wait(&shared.condition, &shared.mutex, 0, NULL));
    OK(system_table->mutex_unlock(&shared.mutex));

    void *value = NULL;
    OK(system_table->thread_join(id, &value));
    CHECK(value == &shared);
    OK(system_table->thread_has_workers(&live));
    CHECK(!live); /* The finished peer is still joinable. */
    OK(system_table->thread_join(shared.peer_id, NULL));
    CHECK(system_table->thread_join(id, NULL) == XILA_STATUS_NO_SUCH_TASK);
    OK(system_table->thread_tls_get(shared.key, &value));
    CHECK(value == &shared.mutex);
    size_t stale_key = shared.key;
    OK(system_table->thread_key_delete(stale_key));
    OK(system_table->thread_key_create(&shared.key));
    CHECK(system_table->thread_tls_get(stale_key, &value) == XILA_STATUS_INVALID_ARGUMENT);
    OK(system_table->thread_tls_get(shared.key, &value));
    CHECK(value == NULL);
    OK(system_table->thread_key_delete(shared.key));
    OK(system_table->condition_destroy(&shared.condition));
    OK(system_table->mutex_destroy(&shared.mutex));
    XilaFile *reader = NULL, *writer = NULL;
    OK(system_table->pipe_create(process, XILA_OPEN_NON_BLOCKING, &reader, &writer));
    struct PipeThread pipe = {system_table, reader};
    size_t pollers[2];
    for (size_t i = 0; i < 2; ++i)
        OK(system_table->thread_spawn(process, 0, poll_reader, &pipe, &pollers[i]));
    OK(system_table->time_sleep(2000000));

    XilaPollEntry entries[] = {
        {reader, XILA_POLL_FILE, XILA_POLL_IN, 0},
        {NULL, XILA_POLL_FILE, 0, 0},
    };
    size_t ready = 0, count = 0;
    OK(system_table->poll_wait(entries, 2, 0, &ready));
    CHECK(ready == 1 && entries[0].revents == 0 && entries[1].revents == XILA_POLL_NVAL);
    /* Only IN and OUT can be requested, with and without a wait. */
    for (int32_t timeout = 0; timeout < 2; timeout++) {
        entries[0].events = XILA_POLL_IN | 32;
        OK(system_table->poll_wait(entries, 1, timeout, &ready));
        CHECK(ready == 1 && entries[0].revents == XILA_POLL_NVAL);
    }
    entries[0].events = XILA_POLL_IN;
    OK(system_table->poll_wait(entries, 1, 2, &ready));
    CHECK(ready == 0 && entries[0].revents == 0);

    OK(system_table->file_write(writer, "hi", 2, &count));
    CHECK(count == 2);
    for (size_t i = 0; i < 2; ++i) {
        OK(system_table->thread_join(pollers[i], &value));
        CHECK(value == &pipe);
    }
    uint32_t available = 0;
    OK(system_table->file_control(reader, XILA_CONTROL_BYTES_AVAILABLE, NULL, 0,
                         &available, sizeof(available)));
    CHECK(available == 2);
    CHECK(system_table->file_control(reader, XILA_CONTROL_BYTES_AVAILABLE, NULL, 0,
                            &available, 1) == XILA_STATUS_INVALID_ARGUMENT);
    CHECK(available == 2);
    CHECK(system_table->file_control(reader, 0, NULL, 0, NULL, 0) == XILA_STATUS_UNSUPPORTED);
    OK(system_table->file_close(writer));
    OK(system_table->poll_wait(entries, 1, 0, &ready));
    CHECK(ready == 1 && entries[0].revents == (XILA_POLL_IN | XILA_POLL_HUP));

    char data[4] = {0};
    OK(system_table->file_read(reader, data, sizeof(data), &count));
    CHECK(count == 2 && data[0] == 'h' && data[1] == 'i');
    OK(system_table->file_read(reader, data, sizeof(data), &count));
    CHECK(count == 0);
    OK(system_table->file_close(reader));

    OK(system_table->pipe_create(process, 0, &reader, &writer));
    OK(system_table->file_close(reader));
    entries[0] = (XilaPollEntry){writer, XILA_POLL_FILE, 0, 0};
    OK(system_table->poll_wait(entries, 1, 0, &ready));
    CHECK(ready == 1 && entries[0].revents == XILA_POLL_ERR);
    CHECK(system_table->file_write(writer, "x", 1, &count) == XILA_STATUS_BROKEN_PIPE);
    OK(system_table->file_close(writer));
    return 0;
}
