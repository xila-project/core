/* stdout: descriptor 1 over the host-granted stream, in its own object so that an
 * image which never touches it carries neither the FILE nor its buffer. The buffer
 * size is a build-time constant (XILA_STDOUT_BUFFER). Line buffered. Defined
 * here rather than by picolibc's POSIX console, whose destructor the loader rejects;
 * exit() flushes it. */
#include <stdio.h>

#ifndef XILA_STDOUT_BUFFER
#define XILA_STDOUT_BUFFER 128
#endif

const struct xila_stream xila_stdout = {1, XILA_STDOUT_BUFFER};
