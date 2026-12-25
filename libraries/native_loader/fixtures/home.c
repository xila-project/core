#include <xila/application.h>

/* ELF note descriptor is the packed version of the header used by the app. */
__attribute__((section(".note.xila.abi"), aligned(4), used))
static const struct {
    uint32_t name_size, descriptor_size, type;
    char name[8];
    uint32_t version;
} abi_note = {5, 4, 1, "XILA", (XILA_VERSION_MAJOR << 16) | XILA_VERSION_MINOR};

/* Create `created` in the home directory. The status is the status of the open call. */
int32_t _xila_start(const XilaStartup *startup) {
    XilaFile *file;
    XilaStatus status = startup->system_table->file_open(
        startup->root, "created", 7, XILA_OPEN_WRITE | XILA_OPEN_CREATE, &file);
    return status == XILA_STATUS_OK ? (int32_t)startup->system_table->file_close(file)
                                    : (int32_t)status;
}
