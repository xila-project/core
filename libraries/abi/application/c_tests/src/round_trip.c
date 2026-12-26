#include "application.h"
#include <string.h>

int application_c_round_trip(const XilaSystemTable *system_table, const XilaDirectory *directory) {
    XilaFile *file = NULL;
    size_t count = 99;
    uint64_t position = 99;
    char buffer[5] = {0};
    if (system_table->version != ((XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR)) return 1;
    if (system_table->file_open(directory, "c-file", 6, XILA_OPEN_READ | XILA_OPEN_WRITE | XILA_OPEN_CREATE, &file) != XILA_STATUS_OK) return 2;
    if (system_table->file_write(file, "hello", 5, &count) != XILA_STATUS_OK || count != 5) return 3;
    if (system_table->file_seek(file, 0, XILA_SEEK_START, &position) != XILA_STATUS_OK || position != 0) return 4;
    if (system_table->file_read(file, buffer, sizeof buffer, &count) != XILA_STATUS_OK || count != 5 || memcmp(buffer, "hello", 5) != 0) return 5;
    if (system_table->file_flush(file) != XILA_STATUS_OK) return 6;
    return system_table->file_close(file) == XILA_STATUS_OK ? 0 : 7;
}

#define CHECK(expression) do { if (!(expression)) return __LINE__; } while (0)

int application_c_file_system(const XilaSystemTable *system_table, const XilaDirectory *directory) {
    XilaFile *file = NULL;
    XilaDirectory *read_only = NULL;
    XilaDirectory *write_only = NULL;
    XilaDirectoryIterator *iterator = NULL;
    XilaStatistics stats = {.size = sizeof stats};
    XilaVolumeStatistics volume = {.size = sizeof volume};
    struct { XilaStatistics stats; uint64_t tail; } extended = {{.size = sizeof extended}, UINT64_C(0x12345678)};
    size_t length = 99;
    uint32_t kind = 99;
    char names[32];
    uint64_t position = 99;
    CHECK(sizeof stats == 72);
    CHECK(system_table->directory_create(directory, "entries", 7) == XILA_STATUS_OK);
    CHECK(system_table->directory_create(directory, "entries", 7) == XILA_STATUS_ALREADY_EXISTS);
    CHECK(system_table->directory_open(directory, "entries", 7, XILA_RIGHT_READ, &read_only) == XILA_STATUS_OK);
    CHECK(system_table->directory_open(directory, "entries", 7, XILA_RIGHT_WRITE, &write_only) == XILA_STATUS_OK);
    CHECK(system_table->directory_create(read_only, "bad", 3) == XILA_STATUS_PERMISSION_DENIED);
    CHECK(system_table->directory_remove(read_only, "bad", 3, 0) == XILA_STATUS_PERMISSION_DENIED);
    CHECK(system_table->directory_rename(read_only, "bad", 3, directory, "bad", 3) == XILA_STATUS_PERMISSION_DENIED);
    CHECK(system_table->directory_rename(directory, "bad", 3, read_only, "bad", 3) == XILA_STATUS_PERMISSION_DENIED);
    CHECK(system_table->directory_iterator_open(write_only, "", 0, &iterator) == XILA_STATUS_PERMISSION_DENIED);
    CHECK(system_table->directory_get_statistics(write_only, "", 0, 0, &stats) == XILA_STATUS_PERMISSION_DENIED);
    CHECK(system_table->directory_get_statistics(read_only, "", 0, 0, &stats) == XILA_STATUS_OK);
    CHECK(stats.kind == XILA_KIND_DIRECTORY && stats.mount != 0);
    const uint32_t mount = stats.mount;
    stats.size = 4;
    stats.kind = 99;
    CHECK(system_table->directory_get_statistics(directory, "entries", 7, 0, &stats) == XILA_STATUS_INVALID_ARGUMENT && stats.kind == 99 && stats.size == 4);
    CHECK(system_table->directory_get_statistics(directory, "entries", 7, XILA_STATISTICS_NO_FOLLOW, &extended.stats) == XILA_STATUS_OK);
    CHECK(extended.stats.size == sizeof stats && extended.tail == UINT64_C(0x12345678));
    CHECK(system_table->directory_get_statistics(directory, "entries", 7, 2, &extended.stats) == XILA_STATUS_INVALID_ARGUMENT);
    CHECK(system_table->file_open(directory, "entries/alpha", 13, XILA_OPEN_CREATE | XILA_OPEN_READ | XILA_OPEN_WRITE, &file) == XILA_STATUS_OK);
    CHECK(system_table->file_write(file, "abcdef", 6, &length) == XILA_STATUS_OK);
    stats.size = sizeof stats;
    CHECK(system_table->file_get_statistics(file, &stats) == XILA_STATUS_OK && stats.kind == XILA_KIND_FILE && stats.file_size == 6 && stats.mount == mount);
    stats.size = 4;
    stats.kind = 99;
    CHECK(system_table->file_get_statistics(file, &stats) == XILA_STATUS_INVALID_ARGUMENT && stats.kind == 99);
    stats.size = sizeof stats;
    CHECK(system_table->file_set_size(file, UINT64_MAX) == XILA_STATUS_FILE_TOO_LARGE);
    CHECK(system_table->file_set_size(file, 2) == XILA_STATUS_OK);
    CHECK(system_table->file_seek(file, 0, XILA_SEEK_CURRENT, &position) == XILA_STATUS_OK && position == 6);
    CHECK(system_table->file_get_statistics(file, &stats) == XILA_STATUS_OK && stats.file_size == 2);
    CHECK(system_table->directory_get_volume_statistics(write_only, "", 0, &volume) == XILA_STATUS_PERMISSION_DENIED);
    CHECK(system_table->directory_get_volume_statistics(read_only, "", 0, NULL) == XILA_STATUS_INVALID_ARGUMENT);
    CHECK(system_table->directory_get_volume_statistics(directory, "missing", 7, &volume) == XILA_STATUS_NOT_FOUND);
    CHECK(system_table->directory_get_volume_statistics(read_only, "", 0, &volume) == XILA_STATUS_OK);
    CHECK(volume.size == sizeof volume && volume.block_size == 512 && volume.block_count == 1024);
    CHECK(volume.free_block_count > 0 && volume.free_block_count < volume.block_count);
    position = volume.free_block_count;
    volume.free_block_count = 0;
    CHECK(system_table->file_get_volume_statistics(file, &volume) == XILA_STATUS_OK && volume.free_block_count == position);
    volume.size = 4;
    CHECK(system_table->file_get_volume_statistics(file, &volume) == XILA_STATUS_INVALID_ARGUMENT);
    CHECK(system_table->file_set_size(file, 8) == XILA_STATUS_OK);
    CHECK(system_table->file_get_statistics(file, &stats) == XILA_STATUS_OK && stats.file_size == 8);
    CHECK(system_table->file_seek(file, 0, XILA_SEEK_START, NULL) == XILA_STATUS_OK);
    CHECK(system_table->file_read(file, names, sizeof names, &length) == XILA_STATUS_OK && length == 8);
    CHECK(memcmp(names, "ab\0\0\0\0\0\0", 8) == 0);
    CHECK(system_table->file_close(file) == XILA_STATUS_OK);
    CHECK(system_table->file_open(read_only, "alpha", 5, XILA_OPEN_READ, &file) == XILA_STATUS_OK);
    CHECK(system_table->file_set_size(file, 0) == XILA_STATUS_BAD_DESCRIPTOR);
    CHECK(system_table->file_close(file) == XILA_STATUS_OK);
    CHECK(system_table->directory_create(directory, "entries/beta", 12) == XILA_STATUS_OK);
    CHECK(system_table->directory_remove(directory, "entries", 7, 0) == XILA_STATUS_IS_A_DIRECTORY);
    /* LittleFS keeps the directory name pinned while either capability is open. */
    CHECK(system_table->directory_remove(directory, "entries", 7, XILA_REMOVE_DIRECTORY) == XILA_STATUS_RESOURCE_BUSY);
    CHECK(system_table->directory_iterator_open(read_only, "", 0, &iterator) == XILA_STATUS_OK);
    kind = 99;
    CHECK(system_table->directory_iterator_next(iterator, NULL, 0, &length, &kind) == XILA_STATUS_BUFFER_TOO_SMALL && length == 5 && kind == 99);
    CHECK(system_table->directory_iterator_next(iterator, names, 1, &length, &kind) == XILA_STATUS_BUFFER_TOO_SMALL && length == 5);
    CHECK(system_table->directory_iterator_next(iterator, names, sizeof names, &length, &kind) == XILA_STATUS_OK && length == 5 && memcmp(names, "alpha", 5) == 0 && kind == XILA_KIND_FILE);
    CHECK(system_table->directory_iterator_rewind(iterator) == XILA_STATUS_OK);
    CHECK(system_table->directory_iterator_next(iterator, names, sizeof names, &length, &kind) == XILA_STATUS_OK && length == 5 && memcmp(names, "alpha", 5) == 0);
    CHECK(system_table->directory_iterator_next(iterator, names, sizeof names, &length, &kind) == XILA_STATUS_OK && length == 4 && memcmp(names, "beta", 4) == 0 && kind == XILA_KIND_DIRECTORY);
    length = 99;
    kind = 99;
    CHECK(system_table->directory_iterator_next(iterator, names, sizeof names, &length, &kind) == XILA_STATUS_END && length == 99 && kind == 99);
    CHECK(system_table->directory_iterator_close(iterator) == XILA_STATUS_OK);
    CHECK(system_table->directory_rename(directory, "entries/alpha", 13, directory, "entries/gamma", 13) == XILA_STATUS_OK);
    CHECK(system_table->directory_remove(directory, "entries/alpha", 13, 0) == XILA_STATUS_NOT_FOUND);
    CHECK(system_table->directory_rename(directory, "entries/alpha", 13, directory, "entries/delta", 13) == XILA_STATUS_NOT_FOUND);
    CHECK(system_table->directory_remove(directory, "entries/gamma", 13, XILA_REMOVE_DIRECTORY_ONLY) == XILA_STATUS_NOT_A_DIRECTORY);
    CHECK(system_table->directory_remove(directory, "entries/beta", 12, XILA_REMOVE_DIRECTORY_ONLY) == XILA_STATUS_OK);
    CHECK(system_table->directory_remove(directory, "entries/gamma", 13, 0) == XILA_STATUS_OK);
    system_table->directory_close(read_only);
    system_table->directory_close(write_only);
    CHECK(system_table->directory_remove(directory, "entries", 7, XILA_REMOVE_DIRECTORY) == XILA_STATUS_OK);
    CHECK(system_table->directory_create(directory, "missing/child", 13) == XILA_STATUS_NOT_FOUND);
    return 0;
}

extern void application_c_pause(void);
static XilaStatus receive_udp(const XilaSystemTable *system_table, XilaUdp *socket, char *buffer, size_t size,
                              XilaNetworkAddress *address, size_t *count) {
    for (unsigned i = 0; i < 2000; ++i) {
        XilaStatus status = system_table->udp_receive_from(socket, buffer, size, address, count);
        if (status != XILA_STATUS_WOULD_BLOCK) return status;
        application_c_pause();
    }
    return XILA_STATUS_TIMED_OUT;
}

/* Wait until the peer acknowledged all the bytes but `expected`, or until an error. */
static XilaStatus wait_unacknowledged(const XilaSystemTable *system_table, const XilaTcp *socket, size_t expected) {
    for (unsigned i = 0; i < 2000; ++i) {
        size_t count = SIZE_MAX;
        XilaStatus status = system_table->tcp_unacknowledged(socket, &count);
        if (status != XILA_STATUS_OK || count == expected) return status;
        system_table->time_sleep(1000000);
    }
    return XILA_STATUS_TIMED_OUT;
}

/* Send or receive exactly `size` bytes. */
static bool transfer(const XilaSystemTable *system_table, XilaTcp *socket, bool send, size_t size) {
    char block[256] = {0};
    while (size != 0) {
        size_t part = size < sizeof block ? size : sizeof block, count = 0;
        XilaStatus status = send ? system_table->tcp_send(socket, block, part, &count)
                                 : system_table->tcp_receive(socket, block, part, &count);
        if (status != XILA_STATUS_OK || count == 0) return false;
        size -= count;
    }
    return true;
}

/* A peer that reads slowly. The buffers of a connection have 1024 bytes in each direction. */
static int unacknowledged_bytes(const XilaSystemTable *system_table, XilaTcp *client, XilaTcp *server) {
    size_t count = 99;
    CHECK(system_table->tcp_unacknowledged(NULL, &count) == XILA_STATUS_INVALID_ARGUMENT && count == 99);
    CHECK(system_table->tcp_unacknowledged(client, NULL) == XILA_STATUS_INVALID_ARGUMENT);
    CHECK(system_table->tcp_unacknowledged(client, &count) == XILA_STATUS_OK && count == 0);
    /* The first 1024 bytes fill the buffer of the peer, which acknowledges them. */
    CHECK(transfer(system_table, client, true, 2048));
    CHECK(wait_unacknowledged(system_table, client, 1024) == XILA_STATUS_OK);
    CHECK(transfer(system_table, server, false, 512));
    CHECK(wait_unacknowledged(system_table, client, 512) == XILA_STATUS_OK);
    CHECK(transfer(system_table, server, false, 1536));
    CHECK(wait_unacknowledged(system_table, client, 0) == XILA_STATUS_OK);
    /* The bytes are lost when the peer resets the connection. A shutdown does not hide it. */
    CHECK(transfer(system_table, client, true, 2048));
    CHECK(system_table->tcp_shutdown(client, XILA_SHUTDOWN_WRITE) == XILA_STATUS_OK);
    CHECK(wait_unacknowledged(system_table, client, 1024) == XILA_STATUS_OK);
    CHECK(system_table->tcp_close(server) == XILA_STATUS_OK);
    CHECK(wait_unacknowledged(system_table, client, SIZE_MAX) == XILA_STATUS_CONNECTION_RESET);
    CHECK(system_table->tcp_close(client) == XILA_STATUS_OK);
    return 0;
}

int application_c_network(const XilaSystemTable *system_table, const XilaNetwork *network, const XilaNetwork *denied,
                          const XilaNetwork *listen_only, bool cooperative) {
    XilaNetworkAddress address = {XILA_ADDRESS_IPV4, {127, 0, 0, 1}, 52001, 0, 0};
    XilaNetworkAddress endpoint = {0};
    XilaTcp *client = NULL, *server = NULL;
    XilaTcpListener *listener = NULL;
    XilaUdp *sender = NULL, *receiver = NULL;
    size_t count = 99;
    char buffer[8] = {0};
    _Static_assert(sizeof(XilaNetworkAddress) == 28, "address layout");
    if (system_table->tcp_connect(denied, &address, 1, &client) != XILA_STATUS_PERMISSION_DENIED || client != NULL) return 10;
    if (system_table->tcp_listen(denied, &address, &listener) != XILA_STATUS_PERMISSION_DENIED) return 11;
    if (system_table->udp_bind(denied, &address, &sender) != XILA_STATUS_PERMISSION_DENIED) return 12;
    if (system_table->network_resolve(denied, "127.0.0.1", 9, XILA_ADDRESS_IPV4, &endpoint, &count) != XILA_STATUS_PERMISSION_DENIED || count != 99) return 13;
    address.family = 99;
    if (system_table->tcp_connect(network, &address, 1, &client) != XILA_STATUS_INVALID_ARGUMENT) return 14;
    address.family = XILA_ADDRESS_IPV4;
    address.scope_id = 1;
    if (system_table->udp_bind(network, &address, &sender) != XILA_STATUS_INVALID_ARGUMENT) return 15;
    address.scope_id = 0;
    if (system_table->tcp_listen(network, &address, &listener) != XILA_STATUS_OK) return 16;
    if (system_table->tcp_connect(network, &address, 2000, &client) != XILA_STATUS_OK) return 17;
    XilaPollEntry pending = {listener, XILA_POLL_TCP_LISTENER, XILA_POLL_IN, 0};
    size_t ready = 0;
    if (cooperative && (system_table->poll_wait(&pending, 1, 2000, &ready) != XILA_STATUS_OK ||
                        ready != 1 || pending.revents != XILA_POLL_IN)) return 49;
    if (system_table->tcp_accept(listener, &server) != XILA_STATUS_OK) return 18;
    if (system_table->tcp_local_address(server, &endpoint) != XILA_STATUS_OK || memcmp(&address, &endpoint, sizeof address)) return 19;
    if (system_table->tcp_peer_address(client, &endpoint) != XILA_STATUS_OK || memcmp(&address, &endpoint, sizeof address)) return 20;
    if (system_table->tcp_send(client, "ping", 4, &count) != XILA_STATUS_OK || count != 4) return 21;
    pending = (XilaPollEntry){server, XILA_POLL_TCP, XILA_POLL_IN, 0};
    if (cooperative && (system_table->poll_wait(&pending, 1, 2000, &ready) != XILA_STATUS_OK ||
                        ready != 1 || pending.revents != XILA_POLL_IN)) return 50;
    if (system_table->tcp_receive(server, buffer, sizeof buffer, &count) != XILA_STATUS_OK || count != 4 || memcmp(buffer, "ping", 4)) return 22;
    if (system_table->tcp_send(server, buffer, count, &count) != XILA_STATUS_OK || count != 4) return 23;
    if (system_table->tcp_receive(client, buffer, sizeof buffer, &count) != XILA_STATUS_OK || count != 4 || memcmp(buffer, "ping", 4)) return 24;
    if (system_table->tcp_send(client, NULL, 0, &count) != XILA_STATUS_OK || count) return 25;
    if (system_table->tcp_shutdown(client, 99) != XILA_STATUS_INVALID_ARGUMENT) return 26;
    if (system_table->tcp_shutdown(client, XILA_SHUTDOWN_WRITE) != XILA_STATUS_OK) return 27;
    if (cooperative && (system_table->poll_wait(&pending, 1, 2000, &ready) != XILA_STATUS_OK ||
                        ready != 1 || pending.revents != XILA_POLL_HUP)) return 51;
    if (system_table->tcp_receive(server, buffer, sizeof buffer, &count) != XILA_STATUS_OK || count) return 28;
    if (system_table->tcp_close(client) || system_table->tcp_close(server)) return 29;
    if (system_table->tcp_connect(network, &address, 2000, &client) != XILA_STATUS_OK ||
        system_table->tcp_accept(listener, &server) != XILA_STATUS_OK) return 58;
    int line = unacknowledged_bytes(system_table, client, server);
    if (line) return line;
    if (cooperative) {
        if (system_table->tcp_connect(network, &address, 2000, &client) != XILA_STATUS_OK ||
            system_table->tcp_accept(listener, &server) != XILA_STATUS_OK) return 53;
        if (system_table->tcp_close(client) != XILA_STATUS_OK) return 54;
        pending = (XilaPollEntry){server, XILA_POLL_TCP, 0, 0};
        if (system_table->poll_wait(&pending, 1, 2000, &ready) != XILA_STATUS_OK ||
            ready != 1 || pending.revents != (XILA_POLL_ERR | XILA_POLL_HUP)) return 55;
        if (system_table->tcp_close(server) != XILA_STATUS_OK) return 56;
    }
    if (system_table->tcp_listener_close(listener) != XILA_STATUS_OK) return 57;
    address.port = 52002;
    if (system_table->udp_bind(listen_only, &address, &receiver) != XILA_STATUS_OK) return 30;
    count = 99;
    if (system_table->udp_send_to(receiver, "x", 1, &address, &count) != XILA_STATUS_PERMISSION_DENIED || count != 99) return 31;
    if (system_table->udp_receive_from(receiver, buffer, sizeof buffer, &endpoint, &count) != XILA_STATUS_WOULD_BLOCK || count != 99) return 32;
    address.port = 52003;
    if (system_table->udp_bind(network, &address, &sender) != XILA_STATUS_OK) return 33;
    address.port = 52002;
    if (system_table->udp_send_to(sender, "udp", 3, &address, &count) != XILA_STATUS_OK || count != 3) return 34;
    pending = (XilaPollEntry){receiver, XILA_POLL_UDP, XILA_POLL_IN | XILA_POLL_OUT, 0};
    if (cooperative && (system_table->poll_wait(&pending, 1, 2000, &ready) != XILA_STATUS_OK ||
                        ready != 1 || pending.revents != XILA_POLL_IN)) return 52;
    if (receive_udp(system_table, receiver, buffer, sizeof buffer, &endpoint, &count) != XILA_STATUS_OK || count != 3 || memcmp(buffer, "udp", 3) || endpoint.port != 52003) return 35;
    /* A LISTEN-only socket may receive, but needs CONNECT to send. */
    if (system_table->udp_close(receiver) || system_table->udp_close(sender)) return 36;
    if (system_table->udp_bind(network, &address, &receiver) != XILA_STATUS_OK) return 37;
    address.port = 52003;
    if (system_table->udp_bind(network, &address, &sender) != XILA_STATUS_OK) return 38;
    address.port = 52002;
    if (system_table->udp_send_to(sender, "echo", 4, &address, &count)) return 39;
    count = 99;
    if (receive_udp(system_table, receiver, buffer, 1, &endpoint, &count) != XILA_STATUS_OVERFLOW || count != 99) return 47;
    if (receive_udp(system_table, receiver, buffer, sizeof buffer, &endpoint, &count) || count != 4) return 40;
    if (system_table->udp_send_to(receiver, buffer, count, &endpoint, &count)) return 41;
    if (receive_udp(system_table, sender, buffer, sizeof buffer, &endpoint, &count) || count != 4 || memcmp(buffer, "echo", 4)) return 42;
    if (system_table->udp_close(receiver) || system_table->udp_close(sender)) return 43;
    count = 0;
    if (system_table->network_resolve(network, "127.0.0.1", 9, XILA_ADDRESS_IPV4, NULL, &count) || count != 1) return 44;
    if (system_table->network_resolve(network, "127.0.0.1", 9, XILA_ADDRESS_IPV4, &endpoint, &count) || count != 1 || endpoint.port != 0 || endpoint.bytes[0] != 127) return 45;
    /* Keep unresolved-neighbor discovery from affecting the traffic tests. */
    address.bytes[3] = 2;
    client = NULL;
    if (system_table->tcp_connect(network, &address, 10, &client) != XILA_STATUS_TIMED_OUT || client != NULL) return 48;
    if (system_table->tcp_close(NULL) || system_table->tcp_listener_close(NULL) || system_table->udp_close(NULL) || system_table->network_close(NULL)) return 46;
    return 0;
}
