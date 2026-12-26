/* Path resolution: POSIX strings to capability + pointer/length.
 *
 * The startup block provides the root capability. Absolute paths and
 * AT_FDCWD paths are passed to the Core resolver with their components intact, because
 * only the resolver knows which components are symbolic links. POSIX.1-2024 XBD 4.16
 * (Pathname Resolution) makes dot-dot refer to the parent of the directory that the
 * earlier components resolved to, after the substitution of symbolic links, and
 * resolves a trailing slash like a final dot. A lexical rewrite of `a/..` changes the
 * target when `a` is a link.
 *
 * Skip leading dot and dot-dot at the POSIX root. After a named component, the
 * confined resolver handles dot-dot and rejects traversal above the capability root.
 * The same restriction applies to all parent components relative to a descriptor. */
#include <fcntl.h>
#include <string.h>

#include "internal.h"

static const XilaDirectory *root(void) {
    return xila_process.startup != NULL ? xila_process.startup->root : NULL;
}

static XilaStatus cwd_variable(char *value, size_t capacity, size_t *length) {
    return xila_env_get(xila_process.process, XILA_CWD_VARIABLE, sizeof(XILA_CWD_VARIABLE) - 1,
                        value, capacity, length);
}

const char *xila_cwd(void) {
    if (xila_process.cwd != NULL)
        return xila_process.cwd;
    size_t length = 0;
    if (cwd_variable(NULL, 0, &length) != XILA_STATUS_BUFFER_TOO_SMALL)
        return "/";
    char *value = xila_heap_alloc(length + 1);
    if (value == NULL) {
        errno = ENOMEM;
        return NULL;
    }
    if (cwd_variable(value, length, &length) != XILA_STATUS_OK || value[0] != '/') {
        xila_heap_release(value);
        return "/";
    }
    value[length] = '\0';
    return xila_process.cwd = value;
}

int xila_cwd_set(const char *absolute) {
    size_t length = strlen(absolute) + 1;
    char *copy = xila_heap_alloc(length);
    if (copy == NULL)
        return -1;
    /* A child that inherits the environment starts in this directory. */
    XilaStatus status =
        xila_env_set(xila_process.process, XILA_CWD_VARIABLE, sizeof(XILA_CWD_VARIABLE) - 1,
                     absolute, length - 1);
    if (status != XILA_STATUS_OK && xila_process.process != NULL) {
        xila_heap_release(copy);
        return xila_fail(status);
    }
    memcpy(copy, absolute, length);
    xila_heap_release(xila_process.cwd);
    xila_process.cwd = copy;
    return 0;
}

static int is_dot(const char *component, size_t size) {
    return size == 1 && component[0] == '.';
}

static int is_dot_dot(const char *component, size_t size) {
    return size == 2 && component[0] == '.' && component[1] == '.';
}

/* The start of the first component of `path` that is not a slash, a dot or a dot-dot. The
   root directory is its own parent, so these leading components select the root
   whatever the links are. The result is "" if no other component exists. */
static const char *skip_root_components(const char *path) {
    for (;;) {
        while (*path == '/')
            ++path;
        const char *end = path;
        while (*end != '\0' && *end != '/')
            ++end;
        size_t size = (size_t)(end - path);
        if (!is_dot(path, size) && !is_dot_dot(path, size))
            return path;
        path = end;
    }
}

int xila_path_resolve(int dirfd, const char *path, char *buffer, struct xila_path *output) {
    if (path == NULL)
        return xila_fail_errno(EFAULT);
    if (path[0] == '\0')
        return xila_fail_errno(ENOENT);
    output->trailing_slash = 0;
    const char *base = NULL; /* the current directory when the path is relative to it */
    if (path[0] != '/') {
        if (dirfd != AT_FDCWD) {
            struct xila_fd *entry = xila_fd_get(dirfd);
            if (entry == NULL)
                return -1;
            if (entry->kind != XILA_FD_DIRECTORY)
                return xila_fail_errno(ENOTDIR);
            while (path[0] == '.' && path[1] == '/') {
                path += 2;
                while (*path == '/')
                    ++path;
            }
            if (path[0] == '.' && path[1] == '\0')
                ++path;
            size_t length = strlen(path);
            if (length >= XILA_PATH_MAX)
                return xila_fail_errno(ENAMETOOLONG);
            output->trailing_slash = length != 0 && path[length - 1] == '/';
            output->directory = entry->object;
            output->relative = path;
            output->length = length;
            return 0;
        }
        base = xila_cwd();
        if (base == NULL)
            return -1;
    }
    const XilaDirectory *directory = root();
    if (directory == NULL)
        return xila_fail_errno(EACCES); /* the host granted no filesystem capability */

    /* The current directory string is absolute: skip its leading slash. */
    size_t base_length = base != NULL ? strlen(base + 1) : 0;
    if (base_length == 0)
        path = skip_root_components(path);
    while (*path == '/')
        ++path;
    size_t length = strlen(path);
    size_t separator = base_length != 0 && length != 0 ? 1 : 0;
    if (base_length + separator > XILA_PATH_MAX - 2 ||
        length > XILA_PATH_MAX - 2 - base_length - separator)
        return xila_fail_errno(ENAMETOOLONG);
    if (base_length != 0)
        memcpy(buffer, base + 1, base_length);
    if (separator)
        buffer[base_length] = '/';
    memcpy(buffer + base_length + separator, path, length + 1);
    output->directory = directory;
    output->relative = buffer;
    output->length = base_length + separator + length;
    output->trailing_slash = length != 0 && path[length - 1] == '/';
    return 0;
}

static int last_component_is_directory(const char *absolute, XilaStatistics *statistics) {
    statistics->size = sizeof(*statistics);
    XilaStatus status = xila_directory_get_statistics(root(), absolute + 1, strlen(absolute + 1),
                                                      XILA_STATISTICS_NO_FOLLOW, statistics);
    return status == XILA_STATUS_OK && statistics->kind == XILA_KIND_DIRECTORY;
}

/* Append the components of `path` to `output`, an absolute path with room for
   XILA_PATH_MAX bytes, and remove a dot-dot with the component that it follows. The text
   is exact as long as that component is a real directory. Use `statistics` to check the
   kind when the path is for lookup. Keep a dot-dot after a symbolic link or a kept
   dot-dot for the resolver. Parents of the root are the root. */
static int append(char *output, size_t *length, const char *path, XilaStatistics *statistics) {
    const char *cursor = path;
    while (*cursor != '\0') {
        while (*cursor == '/')
            ++cursor;
        const char *start = cursor;
        while (*cursor != '\0' && *cursor != '/')
            ++cursor;
        size_t size = (size_t)(cursor - start);
        if (size == 0 || is_dot(start, size))
            continue;
        if (is_dot_dot(start, size)) {
            if (*length <= 1)
                continue; /* the parent of the root directory is the root directory */
            const char *last = output + *length;
            while (last > output && last[-1] != '/')
                --last;
            int kept = is_dot_dot(last, (size_t)(output + *length - last)) ||
                       (statistics != NULL && !last_component_is_directory(output, statistics));
            if (!kept) {
                *length = (size_t)(last - output);
                if (*length > 1)
                    --*length; /* drop the separator before the removed component */
                output[*length] = '\0';
                continue;
            }
        }
        size_t separator = *length > 1 ? 1 : 0;
        if (*length + separator + size + 1 > XILA_PATH_MAX)
            return ENAMETOOLONG;
        if (separator)
            output[(*length)++] = '/';
        memcpy(output + *length, start, size);
        *length += size;
        output[*length] = '\0';
    }
    return 0;
}

int xila_path_absolute(const char *path, char *output, XilaStatistics *statistics) {
    /* The current directory string is already folded: copy it as it is. */
    const char *base = path[0] == '/' ? "/" : xila_cwd();
    if (base == NULL)
        return ENOMEM;
    size_t length = strlen(base);
    if (length >= XILA_PATH_MAX)
        return ENAMETOOLONG;
    memcpy(output, base, length + 1);
    return append(output, &length, path, statistics);
}
