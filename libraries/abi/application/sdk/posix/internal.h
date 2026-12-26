/* Internal declarations shared by the libxila_posix translation units. */
#ifndef XILA_POSIX_INTERNAL_H
#define XILA_POSIX_INTERNAL_H

#include <errno.h>
#include <setjmp.h>
#include <stdio.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

#include "stubs.h"

/* Longest absolute path (including the terminating NUL) the layer resolves. Paths are
   normalized into a buffer of this size on the caller's stack. */
#define XILA_PATH_MAX 256

/* Descriptor kinds. A free slot has object == NULL. */
enum { XILA_FD_FILE = 1, XILA_FD_DIRECTORY = 2, XILA_FD_SOCKET = 3 };

/* The three startup streams are borrowed from the host: close() detaches without
   releasing them. */
#define XILA_FD_BORROWED 1
#define XILA_FD_EXIT_FLUSH 2
#define XILA_FD_CLOEXEC 4
#define XILA_OPEN_MAX 256

struct xila_fd {
    void *object; /* XilaFile *, XilaDirectory * or struct xila_socket * */
    uint8_t kind;
    uint8_t flags;
};

struct __lock {
    XilaMutex mutex;
};

/* The process heap owns this record and the streams that follow it. */
struct xila_process_state {
    const XilaStartup *startup;
    const XilaProcess *process;
    struct xila_fd *fds;
    uint16_t fd_count;
    bool finalization_started;
    char *cwd;
    jmp_buf *exit_target;
    int exit_status;
    struct env_value *values;
    struct __lock libc_lock;
    FILE *files;
    FILE *streams[3];
    int fallback_error;
};

void *xila_sdk_state(void) __attribute__((pure));
#define xila_process (*(struct xila_process_state *)xila_sdk_state())

/* The identifier of a process's main thread. Workers get larger ones. */
#define XILA_MAIN_THREAD 1

/* Convert a native status to errno. Returns -1 so callers can `return xila_fail(status)`. */
int xila_fail(XilaStatus status);
int xila_errno_from_status(XilaStatus status);
/* Set errno and return -1. */
int xila_fail_errno(int error);

/* Convert an absolute deadline to nanoseconds. Returns 0, EINVAL for a null deadline or
   an out-of-range tv_nsec, or EOVERFLOW. */
struct timespec;
int xila_deadline_nanoseconds(const struct timespec *deadline, int64_t *nanoseconds);

/* Process heap used by malloc and by the layer itself. */
void *xila_heap_alloc(size_t size);
void xila_heap_release(void *pointer);

/* Descriptor table. */
int xila_fd_allocate(void *object, uint8_t kind, uint8_t flags);
struct xila_fd *xila_fd_get(int fd);
void xila_fd_keep_for_exit_flush(int fd);
void xila_fd_close_before_exit_flush(void);
void xila_fd_close_all(void);
int xila_fd_initialize(const XilaStartup *startup);

/* Sockets (socket.c). The rest of the layer reaches them through weak references, so an
   image that never creates a socket does not link socket.c: only a socket descriptor,
   which socket.c created, leads to these calls. fd.c supplies weak no-op defaults, so the
   calls always target a defined symbol and never an undefined one. */
#ifdef XILA_SOCKET_DEFINITIONS
#define XILA_SOCKET_LINKAGE __attribute__((visibility("hidden")))
#else
#define XILA_SOCKET_LINKAGE __attribute__((weak))
#endif
struct xila_socket;
/* Drop one descriptor's reference; the last one closes the native object. */
XILA_SOCKET_LINKAGE XilaStatus xila_socket_release(struct xila_socket *socket);
/* Add a descriptor's reference: duplicates share one socket. */
XILA_SOCKET_LINKAGE void xila_socket_retain(struct xila_socket *socket);
XILA_SOCKET_LINKAGE ssize_t xila_socket_read(struct xila_socket *socket, void *buffer,
                                             size_t size);
XILA_SOCKET_LINKAGE ssize_t xila_socket_write(struct xila_socket *socket, const void *buffer,
                                              size_t size);
/* Set the entry's kind and handle; a socket with no native object yet is ignored. */
XILA_SOCKET_LINKAGE void xila_socket_poll_entry(const struct xila_socket *socket,
                                                XilaPollEntry *entry);
/* O_RDWR and O_NONBLOCK, as fcntl(F_GETFL) reports and F_SETFL changes them. */
XILA_SOCKET_LINKAGE int xila_socket_get_flags(const struct xila_socket *socket);
XILA_SOCKET_LINKAGE void xila_socket_set_flags(struct xila_socket *socket, int flags);

/* Path resolution: join `path` to the current directory (AT_FDCWD) or a directory
   descriptor and produce the capability plus a relative path inside `buffer`. The
   components reach Core as written: see path.c. A trailing slash makes the lookup follow
   a final symbolic link (POSIX.1-2024 XBD 4.16), so callers that reject or skip a final
   link do so only when `trailing_slash` is clear. */
struct xila_path {
    const XilaDirectory *directory;
    const char *relative;
    size_t length;
    uint8_t trailing_slash;
};
int xila_path_resolve(int dirfd, const char *path, char *buffer, struct xila_path *output);
/* The shell and each parent give the first current directory in this variable.
   `xila_cwd` returns NULL and sets errno if it cannot allocate. */
#define XILA_CWD_VARIABLE "Current_directory"
const char *xila_cwd(void);
int xila_cwd_set(const char *absolute);
/* Write the absolute path of `path` (relative to the current directory unless it starts
   with a slash) into `output`, which has room for XILA_PATH_MAX bytes. Pass a statistics
   buffer to check that dot-dot follows a directory before removing both components.
   Pass NULL to fold the spelling for directory entry identifiers. Returns 0 or an errno value. */
int xila_path_absolute(const char *path, char *output, XilaStatistics *statistics);

/* Commit a validated POSIX environment mutation with the libc lock held.
   A null value removes the name. */
int xila_posix_env_commit(const char *name, size_t name_length, const char *value);

/* Startup and shutdown. */
int xila_posix_initialize(const XilaStartup *startup, int *argc, char ***argv);
void xila_posix_shutdown(void);
void xila_stdio_exit_with_stopped_threads(void);

static inline XilaThreadLibc *xila_libc_state(void) {
    XilaThreadLibc *state = NULL;
    (void)xila_thread_libc(&state);
    return state;
}

#endif
