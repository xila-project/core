/* Probe for the behaviours of the SDK's POSIX layer that a hello-world cannot show: what
 * exit and _exit do to buffered streams, the root directory, directory entries and a few
 * argument checks. The first argument selects the scenario; the host test (executable's
 * tests/sdk.rs) launches it once per scenario and inspects the files it leaves behind.
 *
 *   underscore-exit  buffered writes, then _exit: nothing buffered may reach a file
 *   flush-then-exit  fflush(NULL), more writes, an atexit handler, then exit: all of it
 *   environment      POSIX access and raw ABI interoperation
 *   root             open of the root and "." , readdir inodes, errno values
 *   paths            dot-dot after a symbolic link, dot-dot at the root, trailing slashes,
 *                    chdir (the host creates the /paths tree)
 *   shell-paths      the root of the system, HOME and the current directory of the shell
 *   confined         a program that must stay in its directory, and its child
 *   directory        checks that the current directory is the second argument
 *   statistics       EOVERFLOW when a native metadata value does not fit `struct stat`
 *   volume           statvfs and fstatvfs; the second argument tells if the host has the
 *                    volume_statistics feature ("supported") or not ("unsupported")
 *   spawn            posix_spawn, posix_spawnp, file actions, waitpid and wait on children
 *   spawn-child      the program that the spawn scenario starts (not run on its own)
 */
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <pthread.h>
#include <sched.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/random.h>
#include <sys/ioctl.h>
#include <spawn.h>
#include <sys/stat.h>
#include <sys/statvfs.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
#include <xila/posix.h>
#include <xila/stubs.h>

#define CHECK(step, condition)                                                           \
    do {                                                                                 \
        if (!(condition)) {                                                              \
            fprintf(stderr, "probe: %s failed: errno %d\n", step, errno);                \
            return 1;                                                                    \
        }                                                                                \
    } while (0)

static FILE *late;

static void at_exit(void) { fputs("handler\n", late); }

static int underscore_exit(void) {
    FILE *stream = fopen("/probe-underscore.txt", "w");
    if (stream == NULL)
        return 1;
    fputs("lost\n", stream);   /* buffered: _exit must not write it */
    fputs("partial", stdout);  /* no newline: stays in the stdout buffer */
    fputs("seen", stderr);     /* unbuffered: reaches the host at once */
    _exit(7);
}

static int flush_then_exit(void) {
    late = fopen("/probe-flush.txt", "w");
    FILE *other = fopen("/probe-flush-other.txt", "w");
    if (late == NULL || other == NULL)
        return 1;
    fputs("one\n", late);
    fputs("g1", other);
    fflush(NULL);          /* flushes both and must leave them tracked for exit */
    fputs("two\n", late);
    fputs("g2", other);
    atexit(at_exit);       /* runs before the final flush: its write must be kept */
    fputs("tail", stdout); /* never terminated by a newline */
    exit(8);
}

static int root(void) {
    struct stat information;
    int fd = open("/", O_RDONLY);
    CHECK("open /", fd >= 0);
    CHECK("fstat /", fstat(fd, &information) == 0 && S_ISDIR(information.st_mode));
    CHECK("close /", close(fd) == 0);
    fd = open(".", O_RDONLY);
    CHECK("open .", fd >= 0);
    CHECK("close .", close(fd) == 0);
    fd = open("/", O_RDONLY | O_DIRECTORY);
    CHECK("open / directory", fd >= 0);
    close(fd);
    CHECK("open / for writing", open("/", O_WRONLY) == -1 && errno == EISDIR);
    CHECK("O_DIRECTORY for writing", open("/", O_WRONLY | O_DIRECTORY) == -1 && errno == EISDIR);
    CHECK("O_DIRECTORY read-write", open("/", O_RDWR | O_DIRECTORY) == -1 && errno == EISDIR);

    fd = open("/file-link", O_RDONLY);
    CHECK("follow file link", fd >= 0 && close(fd) == 0);
    CHECK("no follow file link", open("/file-link", O_RDONLY | O_NOFOLLOW) == -1 && errno == ELOOP);
    fd = open("/directory-link", O_RDONLY | O_DIRECTORY);
    CHECK("follow directory link", fd >= 0 && close(fd) == 0);
    CHECK("no follow directory link",
          open("/directory-link", O_RDONLY | O_DIRECTORY | O_NOFOLLOW) == -1 && errno == ELOOP);

    /* A directory entry has a nonzero inode, the same one on every pass. */
    CHECK("mkdir", mkdir("/probe-dir", 0755) == 0);
    int made = open("/probe-dir/a", O_WRONLY | O_CREAT, 0644);
    CHECK("create a", made >= 0 && close(made) == 0);
    made = open("/probe-dir/b", O_WRONLY | O_CREAT, 0644);
    CHECK("create b", made >= 0 && close(made) == 0);
    DIR *directory = opendir("/probe-dir");
    CHECK("opendir", directory != NULL);
    unsigned long long first[2] = {0, 0};
    int count = 0;
    for (struct dirent *entry; (entry = readdir(directory)) != NULL; ++count) {
        CHECK("d_ino", entry->d_ino != 0 && count < 2);
        first[count] = (unsigned long long)entry->d_ino;
    }
    CHECK("two entries", count == 2 && first[0] != first[1]);
    CHECK("64-bit inodes", ((first[0] | first[1]) >> 32) != 0);
    rewinddir(directory);
    for (int index = 0; index < 2; ++index) {
        struct dirent *entry = readdir(directory);
        CHECK("again", entry != NULL && (unsigned long long)entry->d_ino == first[index]);
    }
    CHECK("closedir", closedir(directory) == 0);

    /* openat stays inside its directory; the errno is the one Core's escape status gets. */
    int inside = open("/probe-dir", O_RDONLY | O_DIRECTORY);
    CHECK("open dir", inside >= 0);
    CHECK("openat escape", openat(inside, "../probe-dir/a", O_RDONLY) == -1 && errno == EACCES);
    int same = openat(inside, "./.", O_RDONLY);
    CHECK("openat dot", same >= 0 && close(same) == 0);
    int ok = openat(inside, "a", O_RDONLY);
    CHECK("openat inside", ok >= 0 && close(ok) == 0);
    CHECK("close dir", close(inside) == 0);
    CHECK("unlink a", unlink("/probe-dir/a") == 0 && unlink("/probe-dir/b") == 0);
    CHECK("rmdir", rmdir("/probe-dir") == 0);

    unsigned char random[257];
    CHECK("getentropy 257", getentropy(random, sizeof(random)) == -1 && errno == EINVAL);

    puts("probe: ok");
    return 0;
}

/* ---- paths ------------------------------------------------------------------------
   The host creates:  /paths/real/marker (file), /paths/real/sub (directory) and
   /paths/link, a symbolic link to "real/sub". The parent of the link target is
   /paths/real, the parent of the link itself is /paths: only a resolver that keeps
   the components until the links are substituted tells them apart (POSIX.1-2024
   XBD 4.16, Pathname Resolution). */
static int is_regular(const char *path) {
    struct stat information;
    return stat(path, &information) == 0 && S_ISREG(information.st_mode);
}

static int is_directory(const char *path) {
    struct stat information;
    return stat(path, &information) == 0 && S_ISDIR(information.st_mode);
}

static int fails_with(const char *path, int error) {
    struct stat information;
    return stat(path, &information) == -1 && errno == error;
}

static unsigned long long first_inode(const char *path) {
    DIR *directory = opendir(path);
    if (directory == NULL)
        return 0;
    struct dirent *entry = readdir(directory);
    unsigned long long inode = entry != NULL ? (unsigned long long)entry->d_ino : 0;
    closedir(directory);
    return inode;
}

static int paths(void) {
    struct stat information;
    /* Dot-dot after a symbolic link names the parent of the link target. */
    CHECK("dot-dot after a link", is_regular("/paths/link/../marker"));
    CHECK("dot-dot after a link is not lexical", fails_with("/paths/marker", ENOENT));
    CHECK("dot-dot twice after a link", is_directory("/paths/link/../sub/../sub"));
    CHECK("dot-dot after a real directory", is_regular("/paths/real/sub/../marker"));

    /* The parent of the root is the root, and the components after it still count. */
    CHECK("dot-dot at the root", is_regular("/../paths/real/marker"));
    CHECK("dot-dot twice at the root", is_directory("/../../paths"));
    CHECK("dot and dot-dot at the root", is_regular("/./../paths/./real/marker"));
    CHECK("only dot-dot", is_directory("/.."));

    /* A trailing slash resolves like a final dot: it requires a directory and follows a
       final link. */
    CHECK("file with a trailing slash", fails_with("/paths/real/marker/", ENOTDIR));
    CHECK("file with a trailing dot", fails_with("/paths/real/marker/.", ENOTDIR));
    CHECK("open file with a trailing slash",
          open("/paths/real/marker/", O_RDONLY) == -1 && errno == ENOTDIR);
    CHECK("open cannot create a file with a trailing slash",
          open("/paths/real/absent/", O_WRONLY | O_CREAT, 0600) == -1 &&
              fails_with("/paths/real/absent", ENOENT));
    CHECK("directory with a trailing slash", is_directory("/paths/real/"));
    CHECK("link with a trailing slash", is_directory("/paths/link/"));
    CHECK("lstat of a link", lstat("/paths/link", &information) == 0 && S_ISLNK(information.st_mode));
    CHECK("lstat of a link with a trailing slash",
          lstat("/paths/link/", &information) == 0 && S_ISDIR(information.st_mode));
    dev_t device = information.st_dev;
    CHECK("device of a file", device != 0 && stat("/paths/real/marker", &information) == 0 &&
                                  information.st_dev == device);
    int fd = open("/paths/real/marker", O_RDONLY);
    CHECK("device of a descriptor", fd >= 0 && fstat(fd, &information) == 0 &&
                                        information.st_dev == device && close(fd) == 0);
    fd = open("/paths/link/", O_RDONLY | O_DIRECTORY | O_NOFOLLOW);
    CHECK("open link with a trailing slash", fd >= 0 && close(fd) == 0);
    CHECK("open link without a trailing slash",
          open("/paths/link", O_RDONLY | O_DIRECTORY | O_NOFOLLOW) == -1 && errno == ELOOP);

    /* The inode seed of a directory stream does not depend on the spelling. */
    unsigned long long seed = first_inode("/paths/real");
    CHECK("stream inode", seed != 0);
    CHECK("stream inode spelling", first_inode("/paths/./real/") == seed &&
                                       first_inode("/paths/real/sub/..") == seed &&
                                       first_inode("/../paths//real") == seed);

    /* The current directory: a change through a link keeps the link target's parent. */
    char buffer[64];
    CHECK("chdir link", chdir("/paths/link") == 0);
    CHECK("chdir link parent", chdir("..") == 0 && is_regular("marker"));
    CHECK("chdir /paths", chdir("/paths") == 0 && getcwd(buffer, sizeof(buffer)) != NULL &&
                              strcmp(buffer, "/paths") == 0);
    CHECK("chdir through a link", chdir("link/..") == 0 && is_regular("marker"));
    CHECK("relative dot-dot after a link", chdir("/paths/link") == 0 && is_regular("../marker"));
    CHECK("chdir folds real directories",
          chdir("/paths/real/sub/../..") == 0 && getcwd(buffer, sizeof(buffer)) != NULL &&
              strcmp(buffer, "/paths") == 0);
    CHECK("chdir back to the root",
          chdir("/paths/..") == 0 && getcwd(buffer, sizeof(buffer)) != NULL &&
              strcmp(buffer, "/") == 0);
    CHECK("named component before a root escape", fails_with("/paths/../../paths", EACCES));
    CHECK("missing component before dot-dot", fails_with("/paths/absent/../real", ENOENT));
    CHECK("file component before dot-dot", fails_with("/paths/real/marker/..", ENOTDIR));
    CHECK("chdir above the root", chdir("..") == 0 && is_directory("paths"));
    CHECK("relative path above the root", is_directory("../../paths/real"));
    CHECK("chdir to a file", chdir("/paths/real/marker") == -1 && errno == ENOTDIR);
    CHECK("chdir to a file with a slash", chdir("/paths/real/marker/") == -1 && errno == ENOTDIR);
    CHECK("chdir to nothing", chdir("/paths/absent") == -1 && errno == ENOENT);
    CHECK("chdir to an empty path", chdir("") == -1 && errno == ENOENT);
    CHECK("current directory is kept", getcwd(buffer, sizeof(buffer)) != NULL &&
                                           strcmp(buffer, "/") == 0);

    /* A path that is too long for the layer fails instead of being cut. */
    char long_path[300];
    memset(long_path, 'a', sizeof(long_path) - 1);
    long_path[0] = '/';
    long_path[sizeof(long_path) - 1] = '\0';
    CHECK("long path", fails_with(long_path, ENAMETOOLONG));

    /* A descriptor-relative lookup keeps its components too. */
    int inside = open("/paths/real/sub", O_RDONLY | O_DIRECTORY);
    CHECK("open sub", inside >= 0);
    CHECK("openat leaves the descriptor", openat(inside, "../marker", O_RDONLY) == -1 &&
                                              errno == EACCES);
    CHECK("close sub", close(inside) == 0);
    int real = open("/paths/real", O_RDONLY | O_DIRECTORY);
    CHECK("open real", real >= 0);
    CHECK("openat trailing slash on a file below",
          openat(real, "marker/", O_RDONLY) == -1 && errno == ENOTDIR);
    CHECK("openat directory with a trailing slash",
          fstatat(real, "sub/", &information, 0) == 0 && S_ISDIR(information.st_mode));
    CHECK("close real", close(real) == 0);

    puts("paths: ok");
    return 0;
}

/* ---- statistics -------------------------------------------------------------------
   Inject native values at the limits of the target's struct stat fields. */
static void (*rewrite_statistics)(XilaStatistics *);

XilaStatus __real_xila_directory_get_statistics(XilaDirectory const *, char const *, size_t,
                                                uint32_t, XilaStatistics *);
XilaStatus __real_xila_file_get_statistics(XilaFile *, XilaStatistics *);

XilaStatus __wrap_xila_directory_get_statistics(XilaDirectory const *directory, char const *path,
                                                size_t length, uint32_t flags,
                                                XilaStatistics *output) {
    XilaStatus status = __real_xila_directory_get_statistics(directory, path, length, flags, output);
    if (status == XILA_STATUS_OK && rewrite_statistics != NULL)
        rewrite_statistics(output);
    return status;
}

XilaStatus __wrap_xila_file_get_statistics(XilaFile *file, XilaStatistics *output) {
    XilaStatus status = __real_xila_file_get_statistics(file, output);
    if (status == XILA_STATUS_OK && rewrite_statistics != NULL)
        rewrite_statistics(output);
    return status;
}

/* The largest value of an integer type that has `size` bytes and the given signedness. */
static uint64_t largest(size_t size, int is_signed) {
    size_t bits = size * 8 - (is_signed ? 1 : 0);
    return bits >= 64 ? UINT64_MAX : ((uint64_t)1 << bits) - 1;
}

#define IS_SIGNED(type) ((type)-1 < (type)1)
#define LARGEST(type) largest(sizeof(type), IS_SIGNED(type))

static uint64_t candidate;
static int64_t candidate_nanoseconds;
static int field;
enum { SIZE, LINKS, INODE, USER, GROUP, ACCESS, MODIFICATION, CHANGE };

static void rewrite(XilaStatistics *output) {
    switch (field) {
    case SIZE:
        output->file_size = candidate;
        break;
    case LINKS:
        output->link_count = candidate;
        break;
    case INODE:
        output->inode = candidate;
        break;
    case USER:
        output->owner_user = (uint32_t)candidate;
        break;
    case GROUP:
        output->owner_group = (uint32_t)candidate;
        break;
    case ACCESS:
        output->access_nanoseconds = candidate_nanoseconds;
        break;
    case MODIFICATION:
        output->modification_nanoseconds = candidate_nanoseconds;
        break;
    default:
        output->status_change_nanoseconds = candidate_nanoseconds;
        break;
    }
}

/* `stat`, `lstat`, `fstatat` and `fstat` agree: the member at the limit of its type is
   accepted, the next value is refused with EOVERFLOW and leaves the caller's structure
   alone. `native_maximum` is the largest value that the native field can carry: a type
   that is at least as wide has no next value to refuse. */
static int limit(const char *name, int member, uint64_t maximum, uint64_t native_maximum) {
    struct stat information;
    int fd = open("/paths/real/marker", O_RDONLY);
    if (fd < 0)
        return 1;
    rewrite_statistics = rewrite;
    field = member;
    candidate = maximum < native_maximum ? maximum : native_maximum;
    if (member >= ACCESS)
        candidate_nanoseconds = (int64_t)candidate * 1000000000LL;
    int fits = stat("/paths/real/marker", &information) == 0 &&
               lstat("/paths/real/marker", &information) == 0 &&
               fstatat(AT_FDCWD, "/paths/real/marker", &information, 0) == 0 &&
               fstat(fd, &information) == 0;
    int refused = 1;
    if (maximum < native_maximum) {
        memset(&information, 0x5a, sizeof(information));
        unsigned char untouched[sizeof(information)];
        memcpy(untouched, &information, sizeof(untouched));
        candidate = maximum + 1;
        if (member >= ACCESS)
            candidate_nanoseconds = (int64_t)candidate * 1000000000LL;
        refused = stat("/paths/real/marker", &information) == -1 && errno == EOVERFLOW &&
                  lstat("/paths/real/marker", &information) == -1 && errno == EOVERFLOW &&
                  fstatat(AT_FDCWD, "/paths/real/marker", &information, 0) == -1 &&
                  errno == EOVERFLOW && fstat(fd, &information) == -1 && errno == EOVERFLOW &&
                  memcmp(&information, untouched, sizeof(information)) == 0;
    }
    rewrite_statistics = NULL;
    close(fd);
    if (!fits || !refused)
        fprintf(stderr, "probe: %s limit failed: fits %d refused %d\n", name, fits, refused);
    return fits && refused ? 0 : 1;
}

/* The native time is a signed count of nanoseconds: the largest count of whole seconds. */
#define NATIVE_SECONDS ((uint64_t)(INT64_MAX / 1000000000LL))

static int statistics(void) {
    struct stat information;
    CHECK("untouched statistics", stat("/paths/real/marker", &information) == 0);
    if (limit("size", SIZE, LARGEST(off_t), UINT64_MAX) ||
        limit("links", LINKS, LARGEST(nlink_t), UINT64_MAX) ||
        limit("inode", INODE, LARGEST(ino_t), UINT64_MAX) ||
        limit("user", USER, LARGEST(uid_t), UINT32_MAX) ||
        limit("group", GROUP, LARGEST(gid_t), UINT32_MAX) ||
        limit("access time", ACCESS, LARGEST(time_t), NATIVE_SECONDS) ||
        limit("modification time", MODIFICATION, LARGEST(time_t), NATIVE_SECONDS) ||
        limit("status change time", CHANGE, LARGEST(time_t), NATIVE_SECONDS))
        return 1;
    rewrite_statistics = rewrite;
    field = ACCESS;
    if (IS_SIGNED(time_t) && sizeof(time_t) < 8) {
        int64_t lowest = -(int64_t)largest(sizeof(time_t), 1) - 1;
        candidate_nanoseconds = lowest * 1000000000LL;
        CHECK("lowest time", stat("/paths/real/marker", &information) == 0 &&
                                 information.st_atim.tv_sec == lowest);
        --candidate_nanoseconds;
        CHECK("time below the lowest", stat("/paths/real/marker", &information) == -1 &&
                                           errno == EOVERFLOW);
    } else if (IS_SIGNED(time_t)) {
        candidate_nanoseconds = INT64_MIN;
        CHECK("lowest native timestamp", stat("/paths/real/marker", &information) == 0 &&
                                             information.st_atim.tv_sec == -9223372037LL &&
                                             information.st_atim.tv_nsec == 145224192L);
    }
    rewrite_statistics = NULL;
    printf("statistics: off_t %zu nlink_t %zu ino_t %zu uid_t %zu gid_t %zu time_t %zu\n",
           sizeof(off_t), sizeof(nlink_t), sizeof(ino_t), sizeof(uid_t), sizeof(gid_t),
           sizeof(time_t));
    puts("statistics: ok");
    return 0;
}

/* ---- volume statistics ------------------------------------------------------------ */
static int volume(const char *support) {
    struct statvfs before, information;
    int fds[2];
    int file = open("/volume.txt", O_CREAT | O_TRUNC | O_RDWR, 0666);
    int directory = open("/", O_RDONLY | O_DIRECTORY);
    CHECK("open volume objects", file >= 0 && directory >= 0 && pipe(fds) == 0);
    CHECK("statvfs of a pipe", fstatvfs(fds[0], &information) == -1 && errno == ENOTSUP);
    CHECK("fstatvfs of a closed descriptor", fstatvfs(255, &information) == -1 && errno == EBADF);
    if (strcmp(support, "supported") == 0) {
        CHECK("statvfs /", statvfs("/", &before) == 0);
        /* The host test formats a volume of 320 KiB. */
        CHECK("volume size", before.f_bsize == before.f_frsize &&
                                 (uint64_t)before.f_blocks * before.f_frsize == 320 * 1024);
        CHECK("free blocks", before.f_bfree > 0 && before.f_bfree < before.f_blocks &&
                                 before.f_bavail == before.f_bfree);
        CHECK("statvfs of a missing path", statvfs("/absent", &information) == -1 &&
                                               errno == ENOENT);
        CHECK("statvfs of a file", statvfs("/volume.txt", &information) == 0 &&
                                       information.f_blocks == before.f_blocks);
        CHECK("fstatvfs of a directory", fstatvfs(directory, &information) == 0 &&
                                             information.f_bfree == before.f_bfree);
        char data[4096];
        memset(data, 'v', sizeof(data));
        CHECK("write a file", write(file, data, sizeof(data)) == (ssize_t)sizeof(data) &&
                                  fsync(file) == 0);
        CHECK("fstatvfs of a file", fstatvfs(file, &information) == 0 &&
                                        information.f_bfree < before.f_bfree);
    } else {
        CHECK("statvfs without the feature", statvfs("/", &before) == -1 && errno == ENOTSUP);
        CHECK("fstatvfs of a file without the feature",
              fstatvfs(file, &information) == -1 && errno == ENOTSUP);
        CHECK("fstatvfs of a directory without the feature",
              fstatvfs(directory, &information) == -1 && errno == ENOTSUP);
    }
    CHECK("close volume objects", close(file) == 0 && close(directory) == 0 &&
                                      close(fds[0]) == 0 && close(fds[1]) == 0 &&
                                      unlink("/volume.txt") == 0);
    puts("volume: ok");
    return 0;
}

static void *write_pipe(void *arg) {
    int fd = *(int *)arg;
    if (write(fd, "ok", 2) != 2 || close(fd) != 0)
        return NULL;
    return arg;
}

struct drain_pipe {
    int fd;
    unsigned char data[XILA_PIPE_CAPACITY];
};

static void *drain_pipe(void *arg) {
    struct drain_pipe *drain = arg;
    if (read(drain->fd, drain->data, 112) != 112 || sched_yield() != 0 ||
        read(drain->fd, drain->data + 112, sizeof(drain->data) - 112) !=
            (ssize_t)(sizeof(drain->data) - 112))
        return NULL;
    return arg;
}

struct pipe_record {
    int fd;
    unsigned char bytes[300];
};

static void *write_record(void *arg) {
    struct pipe_record *record = arg;
    return write(record->fd, record->bytes, sizeof(record->bytes)) ==
                   (ssize_t)sizeof(record->bytes)
               ? arg : NULL;
}

static int atomic_pipe_writes(void) {
    int fds[2];
    CHECK("atomic pipe", pipe(fds) == 0);
    int duplicate = dup(fds[1]);
    CHECK("duplicate pipe writer", duplicate >= 0);
    struct pipe_record first = {.fd = fds[1]}, second = {.fd = duplicate};
    memset(first.bytes, 'a', sizeof(first.bytes));
    memset(second.bytes, 'b', sizeof(second.bytes));
    unsigned char filler[400] = {0};
    CHECK("leave too little free space for a record",
          write(fds[1], filler, sizeof(filler)) == (ssize_t)sizeof(filler));

    pthread_t writers[2];
    CHECK("start record writers", pthread_create(&writers[0], NULL, write_record, &first) == 0 &&
          pthread_create(&writers[1], NULL, write_record, &second) == 0);
    CHECK("allow both writers to block", sched_yield() == 0);
    int queued = 0;
    CHECK("both writers left the pipe intact", ioctl(fds[0], FIONREAD, &queued) == 0 &&
          queued == (int)sizeof(filler));
    CHECK("drain the filler", read(fds[0], filler, sizeof(filler)) == (ssize_t)sizeof(filler));

    unsigned char records[sizeof(first.bytes) + sizeof(second.bytes)];
    for (size_t offset = 0; offset < sizeof(records);) {
        struct pollfd input = {fds[0], POLLIN, 0};
        CHECK("wait for a record", poll(&input, 1, 1000) == 1 && input.revents == POLLIN);
        ssize_t count = read(fds[0], records + offset, sizeof(records) - offset);
        CHECK("read a record", count == (ssize_t)sizeof(first.bytes));
        offset += (size_t)count;
    }
    void *result = NULL;
    CHECK("both record writes completed in one call",
          pthread_join(writers[0], &result) == 0 && result == &first &&
          pthread_join(writers[1], &result) == 0 && result == &second);
    CHECK("records did not interleave",
          (memcmp(records, first.bytes, sizeof(first.bytes)) == 0 &&
           memcmp(records + sizeof(first.bytes), second.bytes, sizeof(second.bytes)) == 0) ||
          (memcmp(records, second.bytes, sizeof(second.bytes)) == 0 &&
           memcmp(records + sizeof(second.bytes), first.bytes, sizeof(first.bytes)) == 0));
    CHECK("close atomic pipe", close(fds[0]) == 0 && close(fds[1]) == 0 && close(duplicate) == 0);
    return 0;
}

static int64_t monotonic_ns(void) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0)
        return -1;
    return (int64_t)now.tv_sec * 1000000000 + now.tv_nsec;
}

static int descriptors(void) {
    int fd = open("/positional.txt", O_CREAT | O_TRUNC | O_RDWR | O_CLOEXEC, 0666);
    CHECK("create file", fd >= 0 && write(fd, "abcd", 4) == 4);
    CHECK("offset reset", lseek(fd, 0, SEEK_SET) == 0);
    CHECK("flags on open", fcntl(fd, F_GETFD) == FD_CLOEXEC);
    int copy = dup(fd);
    CHECK("lowest dup slot", copy == fd + 1 && fcntl(copy, F_GETFD) == 0);
    int high = fcntl(fd, F_DUPFD_CLOEXEC, 20);
    CHECK("dup minimum and flag", high == 20 && fcntl(high, F_GETFD) == FD_CLOEXEC);
    CHECK("dup2 with same fd preserves flag", dup2(high, high) == high &&
          fcntl(high, F_GETFD) == FD_CLOEXEC);
    CHECK("dup2 invalid source preserves destination", dup2(255, high) == -1 &&
          errno == EBADF && fcntl(high, F_GETFD) == FD_CLOEXEC);
    CHECK("dup2 clears flag", dup2(fd, high) == high && fcntl(high, F_GETFD) == 0);
    CHECK("file status flags exclude descriptor flags", fcntl(fd, F_GETFL) == O_RDWR);
    CHECK("status flags shared by duplicates",
          fcntl(copy, F_SETFL, O_RDONLY | O_NONBLOCK | O_APPEND) == 0 &&
          fcntl(fd, F_GETFL) == (O_RDWR | O_NONBLOCK | O_APPEND) &&
          fcntl(high, F_GETFL) == (O_RDWR | O_NONBLOCK | O_APPEND) &&
          fcntl(fd, F_GETFD) == FD_CLOEXEC);
    CHECK("clear shared status flags", fcntl(high, F_SETFL, 0) == 0 &&
          fcntl(copy, F_GETFL) == O_RDWR);

    char data[8] = {0};
    CHECK("read updates shared offset", read(copy, data, 1) == 1 && data[0] == 'a' &&
          lseek(high, 0, SEEK_CUR) == 1);
    CHECK("pread short at EOF", pread(high, data, sizeof(data), 2) == 2 &&
          memcmp(data, "cd", 2) == 0 && lseek(fd, 0, SEEK_CUR) == 1);
    CHECK("pwrite leaves offset", pwrite(high, "xy", 2, 2) == 2 &&
          lseek(copy, 0, SEEK_CUR) == 1);
    CHECK("zero-length positional I/O", pread(fd, NULL, 0, 0) == 0 &&
          pwrite(fd, NULL, 0, 0) == 0);
    CHECK("positional invalid offset", pread(fd, data, 1, -1) == -1 && errno == EINVAL);
    CHECK("dups survive close", close(fd) == 0 && read(copy, data, sizeof(data)) == 3 &&
          memcmp(data, "bxy", 3) == 0);
    struct pollfd file = {copy, POLLIN | POLLOUT, 0};
    CHECK("file ready at EOF", poll(&file, 1, 0) == 1 && file.revents == (POLLIN | POLLOUT));
    CHECK("write appends after setting O_APPEND on a duplicate",
          fcntl(high, F_SETFL, O_APPEND) == 0 && lseek(copy, 0, SEEK_SET) == 0 &&
          write(copy, "!", 1) == 1 && lseek(copy, 0, SEEK_CUR) == 5 &&
          pread(high, data, sizeof(data), 0) == 5 && memcmp(data, "abxy!", 5) == 0);
    CHECK("regular file is not a terminal", isatty(copy) == 0 && errno == ENOTTY);
    CHECK("isatty invalid fd", isatty(fd) == 0 && errno == EBADF);
    CHECK("close copies", close(copy) == 0 && close(high) == 0);

    int write_only = open("/positional.txt", O_WRONLY);
    CHECK("open write-only file", write_only >= 0);
    file = (struct pollfd){write_only, POLLIN | POLLOUT, 0};
    CHECK("write-only file reports only output readiness",
          poll(&file, 1, 0) == 1 && file.revents == POLLOUT);
    file.events = POLLIN;
    CHECK("write-only file has no input readiness", poll(&file, 1, 0) == 0 && file.revents == 0);
    CHECK("close write-only file", close(write_only) == 0);

    int directory = open("/", O_RDONLY | O_DIRECTORY);
    int directory_copy = fcntl(directory, F_DUPFD, 17);
    CHECK("duplicate directory", directory == fd && directory_copy == 17 &&
          close(directory) == 0);
    int relative = openat(directory_copy, "positional.txt", O_RDONLY);
    CHECK("duplicated directory is usable", relative == directory && close(relative) == 0 &&
          close(directory_copy) == 0);

    int pipefd[2];
    CHECK("pipe2 flags", pipe2(pipefd, O_NONBLOCK | O_CLOEXEC) == 0 &&
          fcntl(pipefd[0], F_GETFD) == FD_CLOEXEC && fcntl(pipefd[1], F_GETFD) == FD_CLOEXEC);
    CHECK("pipe status and access flags",
          fcntl(pipefd[0], F_GETFL) == (O_RDONLY | O_NONBLOCK) &&
          fcntl(pipefd[1], F_GETFL) == (O_WRONLY | O_NONBLOCK));
    int reader_copy = dup(pipefd[0]);
    CHECK("clear nonblocking on the duplicate",
          reader_copy >= 0 && fcntl(reader_copy, F_SETFL, 0) == 0 &&
          fcntl(pipefd[0], F_GETFL) == O_RDONLY &&
          fcntl(pipefd[1], F_GETFL) == (O_WRONLY | O_NONBLOCK));
    CHECK("set nonblocking on the original", fcntl(pipefd[0], F_SETFL, O_NONBLOCK) == 0 &&
          fcntl(reader_copy, F_GETFL) == (O_RDONLY | O_NONBLOCK));
    unsigned char byte;
    CHECK("shared nonblocking affects reads", read(reader_copy, &byte, 1) == -1 && errno == EAGAIN);
    CHECK("close duplicate reader", close(reader_copy) == 0);

    struct pollfd waiting[] = {{pipefd[0], POLLIN, 0}, {-1, POLLIN, 1}, {255, 0, 0}};
    errno = EDOM;
    CHECK("invalid and ignored entries", poll(waiting, 3, 0) == 1 && errno == EDOM &&
          waiting[0].revents == 0 && waiting[1].revents == 0 && waiting[2].revents == POLLNVAL);
    unsigned char big[XILA_PIPE_CAPACITY + 8] = {0};
    CHECK("short write at capacity", write(pipefd[1], big, sizeof(big)) == XILA_PIPE_CAPACITY);
    CHECK("write would block", write(pipefd[1], big, 1) == -1 && errno == EAGAIN);
    struct pollfd output = {pipefd[1], POLLOUT, 0};
    CHECK("full pipe not writable", poll(&output, 1, 0) == 0 && output.revents == 0);
    int available = 0;
    CHECK("FIONREAD", ioctl(pipefd[0], FIONREAD, &available) == 0 &&
          available == XILA_PIPE_CAPACITY);
    CHECK("drain just 112 bytes", read(pipefd[0], big, 112) == 112);
    CHECK("partial space is not writable", poll(&output, 1, 0) == 0 && output.revents == 0);
    CHECK("200-byte write needs the whole record's space",
          write(pipefd[1], big, 200) == -1 && errno == EAGAIN);
    CHECK("failed atomic write queued nothing", ioctl(pipefd[0], FIONREAD, &available) == 0 &&
          available == 400);
    CHECK("unsupported ioctl", ioctl(pipefd[0], TIOCLINUX, NULL) == -1 && errno == ENOTTY);
    CHECK("pipe lseek ESPIPE", lseek(pipefd[0], 0, SEEK_SET) == -1 && errno == ESPIPE);
    CHECK("pipe pread ESPIPE", pread(pipefd[0], big, 1, 0) == -1 && errno == ESPIPE);
    CHECK("drain pipe", read(pipefd[0], big, sizeof(big)) == 400);
    CHECK("space makes pipe writable", poll(&output, 1, 0) == 1 && output.revents == POLLOUT);
    int64_t before = monotonic_ns();
    CHECK("empty pipe finite timeout", before >= 0 && poll(waiting, 1, 5) == 0 &&
          waiting[0].revents == 0 && monotonic_ns() - before >= 5000000);
    before = monotonic_ns();
    CHECK("empty descriptor set sleeps", before >= 0 && poll(NULL, 0, 3) == 0 &&
          monotonic_ns() - before >= 3000000);
    CHECK("close reader", close(pipefd[0]) == 0);
    CHECK("broken pipe readiness", poll(&output, 1, 0) == 1 && output.revents == POLLERR);
    CHECK("write to broken pipe", write(pipefd[1], "x", 1) == -1 && errno == EPIPE);
    CHECK("close writer", close(pipefd[1]) == 0);

    CHECK("blocking pipe", pipe(pipefd) == 0);
    int writer_copy = dup(pipefd[1]);
    CHECK("duplicate keeps pipe writer alive", writer_copy >= 0 && close(pipefd[1]) == 0);
    waiting[0] = (struct pollfd){pipefd[0], POLLIN, 0};
    CHECK("no hangup while writer copy is open", poll(waiting, 1, 0) == 0);
    int other[2];
    CHECK("second pipe", pipe(other) == 0);
    waiting[1] = (struct pollfd){other[0], POLLIN, 0};
    pthread_t writer;
    CHECK("spawn writer", pthread_create(&writer, NULL, write_pipe, &writer_copy) == 0);
    CHECK("peer wakes blocking multi-handle poll", poll(waiting, 2, 1000) == 1 &&
          (waiting[0].revents & POLLIN) && waiting[1].revents == 0);
    void *result = NULL;
    CHECK("join writer", pthread_join(writer, &result) == 0 && result == &writer_copy);
    CHECK("remote close after write", poll(waiting, 2, 0) == 1 &&
          waiting[0].revents == (POLLIN | POLLHUP) && waiting[1].revents == 0);
    CHECK("close second pipe", close(other[0]) == 0 && close(other[1]) == 0);
    CHECK("consume data after hangup", read(pipefd[0], data, sizeof(data)) == 2 &&
          memcmp(data, "ok", 2) == 0 && read(pipefd[0], data, sizeof(data)) == 0);
    CHECK("close reader", close(pipefd[0]) == 0);

    CHECK("create pipe for blocking POLLOUT", pipe(pipefd) == 0);
    CHECK("fill pipe for POLLOUT", write(pipefd[1], big, XILA_PIPE_CAPACITY) == XILA_PIPE_CAPACITY);
    struct drain_pipe drain = {.fd = pipefd[0]};
    pthread_t drainer;
    CHECK("start draining peer", pthread_create(&drainer, NULL, drain_pipe, &drain) == 0);
    output = (struct pollfd){pipefd[1], POLLOUT, 0};
    CHECK("blocking POLLOUT wakes after the pipe drains",
          poll(&output, 1, 1000) == 1 && output.revents == POLLOUT &&
          ioctl(pipefd[0], FIONREAD, &available) == 0 && available == 0);
    CHECK("join draining peer", pthread_join(drainer, &result) == 0 && result == &drain);
    CHECK("close drained pipe", close(pipefd[0]) == 0 && close(pipefd[1]) == 0);
    int records = atomic_pipe_writes();
    if (records != 0)
        return records;

    puts("descriptors: ok");
    return 0;
}

/* Capture the raw capability only for the interoperation tests. */
static const XilaProcess *process;
/* Count live SDK allocations across raw rewrites and inject guest heap failures. */
static size_t live_blocks;
static bool fail_allocation;
static bool shrank_probe;
static bool retried_entry;

XilaStatus __real_xila_env_entry(const XilaProcess *, size_t, char *, size_t, size_t *);

XilaStatus __wrap_xila_env_entry(const XilaProcess *capability, size_t index, char *buffer,
                                size_t capacity, size_t *length) {
    XilaStatus status = __real_xila_env_entry(capability, index, buffer, capacity, length);
    if (status == XILA_STATUS_BUFFER_TOO_SMALL && index == 0) {
        if (buffer == NULL && !shrank_probe && *length > 1) {
            /* Simulate an entry that grows before startup copies it. */
            --*length;
            shrank_probe = true;
        } else if (buffer != NULL && shrank_probe) {
            retried_entry = true;
        }
    }
    return status;
}

XilaStatus __real_xila_heap_allocate(XilaHeap *, size_t, void **);
XilaStatus __real_xila_heap_reallocate(XilaHeap *, void *, size_t, void **);
XilaStatus __real_xila_heap_free(XilaHeap *, void *);

XilaStatus __wrap_xila_heap_allocate(XilaHeap *heap, size_t size, void **allocation) {
    if (fail_allocation)
        return XILA_STATUS_OUT_OF_MEMORY;
    XilaStatus status = __real_xila_heap_allocate(heap, size, allocation);
    if (status == XILA_STATUS_OK)
        ++live_blocks;
    return status;
}

XilaStatus __wrap_xila_heap_reallocate(XilaHeap *heap, void *allocation, size_t size, void **output) {
    XilaStatus status = __real_xila_heap_reallocate(heap, allocation, size, output);
    if (status == XILA_STATUS_OK && allocation == NULL)
        ++live_blocks;
    return status;
}

XilaStatus __wrap_xila_heap_free(XilaHeap *heap, void *allocation) {
    XilaStatus status = __real_xila_heap_free(heap, allocation);
    if (status == XILA_STATUS_OK && allocation != NULL)
        --live_blocks;
    return status;
}

int32_t __real_xila_main(const XilaStartup *startup);

int32_t __wrap_xila_main(const XilaStartup *startup) {
    process = startup->process;
    return __real_xila_main(startup);
}

static void *environment_worker(void *expected) {
    if (getenv("SDK_PROBE") == expected && unsetenv("") == -1 && errno == EINVAL)
        return expected;
    return NULL;
}

static const char *environment_entry(const char *name) {
    size_t length = strlen(name);
    for (char **entry = environ; *entry != NULL; ++entry)
        if (strncmp(*entry, name, length) == 0 && (*entry)[length] == '=')
            return *entry + length + 1;
    return NULL;
}

static bool environment_value_is(const char *name, const char *expected) {
    const char *value = environment_entry(name);
    return value != NULL && strcmp(value, expected) == 0;
}

static int environment(const char *program) {
    CHECK("retry a growing startup entry", retried_entry);
    CHECK("iterate inherited environ",
          environ != NULL && environment_value_is("SDK_PROBE", "inherited") &&
          environment_value_is("SDK_OTHER", "a=b"));
    uint32_t id = 0, parent = 0;
    CHECK("getpid reads the process capability",
          xila_process_id(process, &id) == XILA_STATUS_OK && getpid() == (pid_t)id);
    CHECK("getppid reads the process capability",
          xila_process_parent_id(process, &parent) == XILA_STATUS_OK && getppid() == (pid_t)parent);

    const char *name = "SDK_PROBE";
    char *initial = getenv(name);
    CHECK("inherited environment", initial != NULL && strcmp(initial, "inherited") == 0);
    CHECK("program name", strcmp(program, "probe") == 0);
    errno = EDOM;
    CHECK("missing value preserves errno", getenv("SDK_MISSING") == NULL && errno == EDOM);
    pthread_t worker;
    void *worker_value = NULL;
    CHECK("start environment reader", pthread_create(&worker, NULL, environment_worker, initial) == 0);
    CHECK("worker sees the same value and has its own errno",
          pthread_join(worker, &worker_value) == 0 && worker_value == initial && errno == EDOM);
    CHECK("existing value without overwrite", setenv(name, "ignored", 0) == 0 &&
          getenv(name) == initial);

    CHECK("set empty value", setenv("SDK_EMPTY", "", 0) == 0);
    CHECK("environ includes new empty value", environment_value_is("SDK_EMPTY", ""));
    const char *empty = getenv("SDK_EMPTY");
    CHECK("get empty value", empty != NULL && *empty == '\0');
    CHECK("empty value counts as present", setenv("SDK_EMPTY", "ignored", 0) == 0 &&
          getenv("SDK_EMPTY") == empty);
    CHECK("unrelated set and get preserve the pointer", strcmp(initial, "inherited") == 0);

    CHECK("overwrite", setenv(name, "new", 1) == 0);
    CHECK("environ includes overwritten value", environment_value_is(name, "new"));
    const char *current = getenv(name);
    CHECK("read overwritten value", current != NULL && strcmp(current, "new") == 0);
    char raw[3];
    size_t length;
    CHECK("POSIX change visible to ABI",
          xila_env_get(process, name, strlen(name), raw, sizeof(raw), &length) == XILA_STATUS_OK &&
          length == sizeof(raw) && memcmp(raw, "new", sizeof(raw)) == 0);

    size_t cached_blocks = live_blocks;
    char large[513];
    memset(large, 'x', sizeof(large) - 1);
    large[sizeof(large) - 1] = '\0';
    CHECK("set long value through ABI",
          xila_env_set(process, name, strlen(name), large, strlen(large)) == XILA_STATUS_OK);
    const char *long_value = getenv(name);
    CHECK("get long value with terminator", long_value != NULL && strcmp(long_value, large) == 0);
    CHECK("replacing a cached value keeps one allocation per name", live_blocks == cached_blocks);
    CHECK("repeated long lookup", getenv(name) == long_value);
    for (char byte = 'a'; byte <= 'z'; ++byte) {
        large[0] = byte;
        CHECK("rewrite through ABI",
              xila_env_set(process, name, strlen(name), large, strlen(large)) == XILA_STATUS_OK);
        const char *updated = getenv(name);
        CHECK("get rewritten value", updated != NULL && strcmp(updated, large) == 0);
        CHECK("raw rewrites do not grow the cache", live_blocks == cached_blocks);
        CHECK("other name retains its cached pointer", getenv("SDK_EMPTY") == empty);
    }
    CHECK("raw removal is visible",
          xila_env_remove(process, name, strlen(name)) == XILA_STATUS_OK && getenv(name) == NULL);
    CHECK("raw removal releases the cached value", live_blocks == cached_blocks - 1);
    CHECK("unset absent name", unsetenv(name) == 0);

    CHECK("set after removal", setenv(name, "again", 0) == 0);
    CHECK("unset present name", unsetenv(name) == 0 && getenv(name) == NULL);
    CHECK("ABI sees unset",
          xila_env_get(process, name, strlen(name), raw, sizeof(raw), &length) == XILA_STATUS_NOT_FOUND);
    CHECK("environ no longer includes unset name", environment_entry(name) == NULL);
    char assignment[] = "SDK_EMPTY=put";
    CHECK("putenv updates through setenv", putenv(assignment) == 0);
    assignment[sizeof(assignment) - 2] = 'x';
    CHECK("environ includes copied putenv value", environment_value_is("SDK_EMPTY", "put"));
    const char *put = getenv("SDK_EMPTY");
    CHECK("get putenv value", put != NULL && strcmp(put, "put") == 0);
    CHECK("invalid set name", setenv("A=B", "bad", 0) == -1 && errno == EINVAL);
    errno = 0;
    CHECK("empty set name", setenv("", "bad", 1) == -1 && errno == EINVAL);
    errno = 0;
    CHECK("invalid get name", getenv("A=B") == NULL && errno == EINVAL);
    errno = 0;
    CHECK("invalid unset name", unsetenv("") == -1 && errno == EINVAL);
    errno = 0;
    CHECK("NULL set name", setenv(NULL, "bad", 1) == -1 && errno == EINVAL);
    errno = 0;
    CHECK("NULL unset name", unsetenv(NULL) == -1 && errno == EINVAL);
    CHECK("set prefix names", setenv("A", "a", 1) == 0 && setenv("AB", "ab", 1) == 0);
    CHECK("environ contains both prefix names",
          environment_value_is("A", "a") && environment_value_is("AB", "ab"));
    const char *ab = getenv("AB");
    const char *a = getenv("A");
    CHECK("look up prefix names independently",
          ab != NULL && strcmp(ab, "ab") == 0 && a != NULL && strcmp(a, "a") == 0);
    CHECK("unset prefix while retaining the longer name",
          unsetenv("A") == 0 && getenv("A") == NULL && getenv("AB") == ab);
    CHECK("environ distinguishes prefix names after removal",
          environment_entry("A") == NULL && environment_value_is("AB", "ab"));
    fail_allocation = true;
    errno = 0;
    int result = setenv("AB", "cannot store", 1);
    int update_errno = errno;
    errno = 0;
    const char *uncached = getenv("SDK_OTHER");
    int allocation_errno = errno;
    fail_allocation = false;
    CHECK("environ and the host preserve the old value after an allocation failure",
          result == -1 && update_errno == ENOMEM && environment_value_is("AB", "ab") &&
          getenv("AB") == ab);
    CHECK("getenv allocation failure", uncached == NULL && allocation_errno == ENOMEM);

    char **before_last_unset = environ;
    CHECK("remove all table entries",
          unsetenv("SDK_GREETING") == 0 && unsetenv("SDK_OTHER") == 0 &&
          unsetenv("SDK_EMPTY") == 0 && unsetenv("AB") == 0 &&
          unsetenv("HOME") == 0 && unsetenv("Current_directory") == 0 &&
          environ == before_last_unset && before_last_unset[0] == NULL);
    CHECK("add after emptying the table",
          setenv("A", "again", 1) == 0 && environment_value_is("A", "again") &&
          environ[1] == NULL);

    CHECK("write a host-only variable",
          xila_env_set(process, "RAW", 3, "present", 7) == XILA_STATUS_OK);
    static char *custom[] = {
        "SDK_CUSTOM=a=b", "malformed", "SDK_CUSTOM=later", "SDK_STATIC=keep", NULL,
    };
    char **saved = environ;
    environ = custom;
    const char *temporary = getenv("SDK_CUSTOM");
    CHECK("getenv adopts the temporary table", temporary != NULL && strcmp(temporary, "a=b") == 0);
    environ = saved;
    const char *restored = getenv("A");
    CHECK("getenv adopts a saved SDK table",
          restored != NULL && strcmp(restored, "again") == 0 &&
          environment_value_is("A", "again") && getenv("SDK_CUSTOM") == NULL);
    environ = custom;
    const char *adopted = getenv("SDK_CUSTOM");
    CHECK("getenv reads the assigned environment", adopted != NULL && strcmp(adopted, "a=b") == 0);
    CHECK("getenv publishes an SDK-owned copy", environ != custom);
    CHECK("adoption removes the old environment", getenv("A") == NULL && getenv("RAW") == NULL);
    CHECK("adoption keeps valid entries and skips malformed ones",
          environment_value_is("SDK_STATIC", "keep") && environ[2] == NULL);
    CHECK("replace and remove entries after adopting a static environ",
          setenv("SDK_CUSTOM", "updated", 1) == 0 && unsetenv("SDK_STATIC") == 0 &&
          environment_value_is("SDK_CUSTOM", "updated") && environ[1] == NULL &&
          strcmp(custom[0], "SDK_CUSTOM=a=b") == 0 && strcmp(custom[3], "SDK_STATIC=keep") == 0);
    static char *invalid[] = {
        "SDK_INVALID=\xff", "SDK_OVERLONG=\xe0\x80\x80", "SDK_SURROGATE=\xed\xa0\x80",
        "SDK_TOO_HIGH=\xf4\x90\x80\x80", "SDK_TRUNCATED=\xc2", "\xff=value",
        "SDK_UTF8=\xc3\xa9\xe2\x82\xac\xf0\x9f\x98\x80", NULL,
    };
    environ = invalid;
    const char *utf8 = getenv("SDK_UTF8");
    CHECK("adoption skips invalid UTF-8 and installs the valid entries",
          utf8 != NULL && strcmp(utf8, "\xc3\xa9\xe2\x82\xac\xf0\x9f\x98\x80") == 0 &&
          environment_value_is("SDK_UTF8", utf8) && environ[1] == NULL &&
          getenv("SDK_INVALID") == NULL && getenv("SDK_CUSTOM") == NULL);

    static char *remove_first[] = {"SDK_REMOVE=present", NULL};
    environ = remove_first;
    CHECK("unsetenv adopts before removing the name",
          unsetenv("SDK_REMOVE") == 0 && environ[0] == NULL && getenv("SDK_UTF8") == NULL);
    environ = NULL;
    CHECK("adopting another table discards the oldest table", getenv("SDK_REMOVE") == NULL);
    size_t empty_blocks = live_blocks;

    char **allocated = malloc(2 * sizeof(*allocated));
    char *allocated_entry = strdup("SDK_ALLOCATED=original");
    CHECK("allocate a caller-owned environ", allocated != NULL && allocated_entry != NULL);
    allocated[0] = allocated_entry;
    allocated[1] = NULL;
    environ = allocated;
    fail_allocation = true;
    int adoption_result = setenv("SDK_ALLOCATED", "ignored", 0);
    fail_allocation = false;
    CHECK("allocation failure leaves the assigned table available for retry",
          adoption_result == -1 && errno == ENOMEM && environ == allocated &&
          live_blocks == empty_blocks + 2);
    CHECK("setenv adopts before checking overwrite",
          setenv("SDK_ALLOCATED", "ignored", 0) == 0 && environ != allocated &&
          environment_value_is("SDK_ALLOCATED", "original"));
    CHECK("only the caller owns the supplied table and string",
          allocated[0] == allocated_entry && allocated[1] == NULL &&
          strcmp(allocated_entry, "SDK_ALLOCATED=original") == 0);
    free(allocated_entry);
    free(allocated);

    environ = NULL;
    CHECK("setenv adopts a NULL environ",
          setenv("SDK_AFTER_CLEAR", "present", 1) == 0 &&
          environment_value_is("SDK_AFTER_CLEAR", "present"));
    const char *after_clear = getenv("SDK_AFTER_CLEAR");
    CHECK("NULL assignment clears the host environment",
          after_clear != NULL && strcmp(after_clear, "present") == 0 &&
          getenv("SDK_ALLOCATED") == NULL);
    CHECK("the current empty array and one previous table remain allocated",
          unsetenv("SDK_AFTER_CLEAR") == 0 && environ[0] == NULL &&
          live_blocks <= empty_blocks + 4);
    environ = NULL;
    CHECK("another adoption releases the previous table's strings",
          getenv("SDK_AFTER_CLEAR") == NULL && environ[0] == NULL);

    /* Restoring a table saved before the most recent adoption is unsupported
     * but safe: the array is kept, so it reads as that slot's current content. */
    CHECK("set the base value", setenv("REVIEW_BASE", "base", 1) == 0);
    static char *first[] = {"REVIEW_ONE=1", NULL};
    static char *second[] = {"REVIEW_TWO=2", NULL};
    char **older = environ;
    environ = first;
    CHECK("adopt the first temporary table",
          getenv("REVIEW_ONE") != NULL && getenv("REVIEW_BASE") == NULL);
    char **newer = environ;
    environ = second;
    CHECK("adopt the second temporary table",
          getenv("REVIEW_TWO") != NULL && getenv("REVIEW_ONE") == NULL);
    environ = older;
    CHECK("restoring the older save reads its slot without crashing",
          getenv("REVIEW_BASE") == NULL && getenv("REVIEW_ONE") == NULL &&
          getenv("REVIEW_TWO") == NULL && environ[0] == NULL);
    environ = newer;
    CHECK("restoring the newer save reads its slot without crashing",
          getenv("REVIEW_BASE") == NULL && getenv("REVIEW_ONE") == NULL &&
          getenv("REVIEW_TWO") == NULL);
    CHECK("the environment works after stale restores",
          setenv("REVIEW_AFTER", "ok", 1) == 0 && environment_value_is("REVIEW_AFTER", "ok"));

    /* Each cycle adopts a table, and every second one saves and restores. */
    static char *cycle[] = {"CYCLE_A=a", "CYCLE_B=b", "CYCLE_C=c", "CYCLE_D=d", "CYCLE_E=e", NULL};
    environ = cycle;
    getenv("CYCLE_A");
    size_t cycle_blocks = live_blocks;
    bool cycles_ok = true;
    for (int cycle_index = 0; cycle_index < 300; ++cycle_index) {
        char **cycle_saved = environ;
        environ = cycle;
        cycles_ok = cycles_ok && getenv("CYCLE_E") != NULL;
        if (cycle_index % 2 == 0) {
            environ = cycle_saved;
            cycles_ok = cycles_ok && getenv("CYCLE_E") != NULL;
        }
        cycles_ok = cycles_ok && live_blocks <= cycle_blocks + 16;
    }
    CHECK("hundreds of adoptions keep the heap bounded", cycles_ok &&
          live_blocks <= cycle_blocks + 16);
    environ = NULL;
    getenv("CYCLE_A");

    puts("environment: ok");
    return 0;
}

/* The program the spawn scenario starts: report the arguments and two environment
   variables on stdout, optionally sleep, and exit with the status in argv[2]. */
static int spawn_child(int argc, char **argv) {
    const char *inherited = getenv("SDK_SPAWN_INHERITED");
    const char *explicit_value = getenv("SDK_SPAWN_EXPLICIT");
    printf("child: argc=%d argv1=%s argv2=%s inherited=%s explicit=%s\n", argc, argv[1], argv[2],
           inherited != NULL ? inherited : "(unset)",
           explicit_value != NULL ? explicit_value : "(unset)");
    fflush(stdout);
    if (argc > 3 && strcmp(argv[3], "sleep") == 0) {
        struct timespec pause = {.tv_sec = 0, .tv_nsec = 300 * 1000000};
        nanosleep(&pause, NULL);
    }
    return atoi(argv[2]);
}

/* Spawn the probe's own child scenario with `exit_status` and `extra` as arguments. */
static int start_child(pid_t *pid, int use_path, const posix_spawn_file_actions_t *actions,
                       char *const environment[], const char *exit_status, const char *extra) {
    char *arguments[] = {(char *)(use_path ? "probe" : "/probe"), (char *)"spawn-child",
                         (char *)exit_status, (char *)extra, NULL};
    if (extra == NULL)
        arguments[3] = NULL;
    return use_path ? posix_spawnp(pid, "probe", actions, NULL, arguments, environment)
                    : posix_spawn(pid, "/probe", actions, NULL, arguments, environment);
}

/* Read a whole small file into `buffer`. */
static int read_file(const char *path, char *buffer, size_t size) {
    int fd = open(path, O_RDONLY);
    if (fd < 0)
        return -1;
    ssize_t length = read(fd, buffer, size - 1);
    close(fd);
    if (length < 0)
        return -1;
    buffer[length] = '\0';
    return 0;
}

static int spawn_children(void) {
    char text[256];
    int status = 0;
    pid_t pid = 0;
    posix_spawn_file_actions_t actions;

    /* The child inherits this environment when no array is given, and its standard output
       is redirected into a file with addopen. */
    CHECK("set inherited", setenv("SDK_SPAWN_INHERITED", "from-parent", 1) == 0);
    CHECK("init actions", posix_spawn_file_actions_init(&actions) == 0);
    CHECK("addopen", posix_spawn_file_actions_addopen(&actions, 1, "/spawn-inherit.txt",
                                                      O_WRONLY | O_CREAT | O_TRUNC, 0644) == 0);
    CHECK("spawn inheriting", start_child(&pid, 0, &actions, NULL, "3", NULL) == 0);
    CHECK("spawn pid", pid > 0 && pid != getpid());
    CHECK("wait by pid", waitpid(pid, &status, 0) == pid);
    CHECK("exit status", WIFEXITED(status) && WEXITSTATUS(status) == 3);
    CHECK("reaped child is gone", waitpid(pid, &status, 0) == -1 && errno == ECHILD);
    CHECK("read inherit output", read_file("/spawn-inherit.txt", text, sizeof(text)) == 0);
    CHECK("inherited output",
          strcmp(text, "child: argc=3 argv1=spawn-child argv2=3 inherited=from-parent "
                       "explicit=(unset)\n") == 0);
    CHECK("destroy actions", posix_spawn_file_actions_destroy(&actions) == 0);

    /* A file action that replaces a stream opened by an earlier one leaves the parent no
       descriptor behind, whether the spawn succeeds or fails. */
    int free_descriptor = open("/spawn-inherit.txt", O_RDONLY);
    CHECK("free descriptor", free_descriptor >= 3 && close(free_descriptor) == 0);
    CHECK("init replacing actions", posix_spawn_file_actions_init(&actions) == 0);
    CHECK("addopen first", posix_spawn_file_actions_addopen(&actions, 1, "/spawn-first.txt",
                                                            O_WRONLY | O_CREAT | O_TRUNC,
                                                            0644) == 0);
    CHECK("addopen second", posix_spawn_file_actions_addopen(&actions, 1, "/spawn-second.txt",
                                                             O_WRONLY | O_CREAT | O_TRUNC,
                                                             0644) == 0);
    CHECK("spawn replacing", start_child(&pid, 0, &actions, NULL, "7", NULL) == 0);
    CHECK("wait replacing", waitpid(pid, &status, 0) == pid && WEXITSTATUS(status) == 7);
    CHECK("replaced output", read_file("/spawn-second.txt", text, sizeof(text)) == 0 &&
                                 strcmp(text, "child: argc=3 argv1=spawn-child argv2=7 "
                                              "inherited=from-parent explicit=(unset)\n") == 0);
    CHECK("addclose opened", posix_spawn_file_actions_addclose(&actions, 1) == 0);
    CHECK("spawn closing opened", start_child(&pid, 0, &actions, NULL, "0", NULL) == EBADF);
    posix_spawn_file_actions_destroy(&actions);
    int reused = open("/spawn-inherit.txt", O_RDONLY);
    CHECK("no descriptor left", reused == free_descriptor && close(reused) == 0);
    CHECK("replaced stream unused",
          read_file("/spawn-first.txt", text, sizeof(text)) == 0 && text[0] == '\0');

    /* An explicit array is the child's whole environment; adddup2 hands it an open file. */
    int target = open("/spawn-explicit.txt", O_WRONLY | O_CREAT | O_TRUNC, 0644);
    CHECK("open target", target >= 0);
    CHECK("init actions again", posix_spawn_file_actions_init(&actions) == 0);
    CHECK("adddup2", posix_spawn_file_actions_adddup2(&actions, target, 1) == 0);
    char *explicit_environment[] = {(char *)"SDK_SPAWN_EXPLICIT=from-array", NULL};
    CHECK("spawn explicit",
          start_child(&pid, 0, &actions, explicit_environment, "4", NULL) == 0);
    CHECK("wait explicit", waitpid(pid, &status, 0) == pid && WEXITSTATUS(status) == 4);
    close(target);
    CHECK("read explicit output", read_file("/spawn-explicit.txt", text, sizeof(text)) == 0);
    CHECK("explicit output",
          strcmp(text, "child: argc=3 argv1=spawn-child argv2=4 inherited=(unset) "
                       "explicit=from-array\n") == 0);
    posix_spawn_file_actions_destroy(&actions);

    /* WNOHANG reports a running child, then a blocking wait collects it. */
    CHECK("spawn sleeper", start_child(&pid, 0, NULL, NULL, "5", "sleep") == 0);
    CHECK("no hang while running", waitpid(pid, &status, WNOHANG) == 0);
    CHECK("collect sleeper", waitpid(pid, &status, 0) == pid && WEXITSTATUS(status) == 5);

    /* wait collects any child; posix_spawnp searches PATH, skipping a missing entry. */
    CHECK("set path", setenv("PATH", "/missing::/", 1) == 0);
    CHECK("spawn through path", start_child(&pid, 1, NULL, NULL, "6", NULL) == 0);
    pid_t waited = wait(&status);
    CHECK("wait any", waited == pid && WEXITSTATUS(status) == 6);
    CHECK("wait without children", wait(&status) == -1 && errno == ECHILD);
    CHECK("wait for a stranger", waitpid(pid + 1000, &status, 0) == -1 && errno == ECHILD);
    CHECK("spawnp without a match",
          posix_spawnp(&pid, "nothing-here", NULL, NULL, explicit_environment, NULL) == ENOENT);

    /* Closing the standard error leaves the child short of a stream. */
    CHECK("init actions third", posix_spawn_file_actions_init(&actions) == 0);
    CHECK("addclose", posix_spawn_file_actions_addclose(&actions, 2) == 0);
    CHECK("spawn without stderr", start_child(&pid, 0, &actions, NULL, "0", NULL) == EBADF);
    posix_spawn_file_actions_destroy(&actions);

    /* A descriptor above 2 cannot be handed to a child. */
    CHECK("init actions fourth", posix_spawn_file_actions_init(&actions) == 0);
    CHECK("adddup2 high", posix_spawn_file_actions_adddup2(&actions, 1, 5) == 0);
    CHECK("spawn onto high", start_child(&pid, 0, &actions, NULL, "0", NULL) == ENOTSUP);
    posix_spawn_file_actions_destroy(&actions);

    puts("spawn: ok");
    return 0;
}

/* ---- the root of the paths ------------------------------------------------------- */

static int is_text(const char *path, const char *expected) {
    char text[16];
    return read_file(path, text, sizeof(text)) == 0 && strcmp(text, expected) == 0;
}

static int does_not_open(const char *path, int error) {
    return open(path, O_RDONLY) == -1 && errno == error;
}

static int directory_is(const char *expected) {
    char text[64];
    return getcwd(text, sizeof(text)) != NULL && strcmp(text, expected) == 0;
}

/* Run the probe again. Returns its exit status, or -1. */
static int run_probe(const char *probe, const char *mode, const char *argument,
                     char *const environment[]) {
    char *arguments[] = {(char *)probe, (char *)mode, (char *)argument, NULL};
    pid_t pid = 0;
    int status = 0;
    if (posix_spawn(&pid, probe, NULL, NULL, arguments, environment) != 0 ||
        waitpid(pid, &status, 0) != pid)
        return -1;
    return WEXITSTATUS(status);
}

/* The host gives the current directory /work with the file "notes" and the absolute link
   "link", a volume at /temporary, and /private, which this user cannot search. */
static int shell_paths(void) {
    const char *home = getenv("HOME");
    CHECK("home of the account", home != NULL && strcmp(home, "/users/reader") == 0);
    CHECK("current directory of the shell", directory_is("/work"));
    CHECK("relative path", is_text("notes", "work"));
    CHECK("absolute path", is_text("/work/notes", "work"));
    CHECK("absolute path across a mount", is_text("/temporary/file", "volume"));
    CHECK("absolute link", is_text("link", "volume"));
    CHECK("relative path above the root", is_text("../../temporary/file", "volume"));
    CHECK("absolute path above the root", is_text("/work/../../temporary/file", "volume"));
    CHECK("directory without a right", does_not_open("/private/file", EACCES));

    /* A child starts in the current directory, whatever its environment is. */
    CHECK("chdir", chdir("/temporary") == 0 && is_text("file", "volume"));
    char *stale[] = {(char *)"Current_directory=/work", NULL};
    char *empty[] = {NULL};
    CHECK("child with a copy", run_probe("/probe", "directory", "/temporary", NULL) == 0);
    CHECK("child with an environment",
          run_probe("/probe", "directory", "/temporary", stale) == 0);
    CHECK("child without variables", run_probe("/probe", "directory", "/temporary", empty) == 0);
    puts("shell-paths: ok");
    return 0;
}

/* The host confines the program to /work, which also has the directory "sub". */
static int confined(int is_child) {
    const char *home = getenv("HOME");
    CHECK("home of a confined program", home != NULL && strcmp(home, "/") == 0);
    CHECK("current directory of a confined program", directory_is("/"));
    CHECK("file of the directory", is_text("/notes", "work") && is_text("notes", "work"));
    CHECK("absolute path of the system", does_not_open("/work/notes", ENOENT) &&
                                             does_not_open("/temporary/file", ENOENT));
    CHECK("parent of the root", does_not_open("../temporary/file", ENOENT) &&
                                    does_not_open("/../work/notes", ENOENT));
    CHECK("parent after a component", does_not_open("sub/../../temporary/file", EACCES));
    CHECK("absolute link", does_not_open("link", EACCES));
    if (!is_child) {
        CHECK("confined child", run_probe("/probe", "confined", "child", NULL) == 0);
        puts("confined: ok");
    }
    return 0;
}

int main(int argc, char **argv) {
    const char *mode = argc > 1 ? argv[1] : "";
    if (strcmp(mode, "shell-paths") == 0)
        return shell_paths();
    if (strcmp(mode, "confined") == 0)
        return confined(argc > 2);
    if (strcmp(mode, "directory") == 0 && argc > 2)
        return !directory_is(argv[2]);
    if (strcmp(mode, "underscore-exit") == 0)
        return underscore_exit();
    if (strcmp(mode, "flush-then-exit") == 0)
        return flush_then_exit();
    if (strcmp(mode, "root") == 0)
        return root();
    if (strcmp(mode, "paths") == 0)
        return paths();
    if (strcmp(mode, "statistics") == 0)
        return statistics();
    if (strcmp(mode, "volume") == 0 && argc >= 3)
        return volume(argv[2]);
    if (strcmp(mode, "environment") == 0)
        return environment(argv[0]);
    if (strcmp(mode, "descriptors") == 0)
        return descriptors();
    if (strcmp(mode, "spawn") == 0)
        return spawn_children();
    if (strcmp(mode, "spawn-child") == 0 && argc >= 3)
        return spawn_child(argc, argv);
    fprintf(stderr, "probe: unknown scenario \"%s\"\n", mode);
    return 2;
}
