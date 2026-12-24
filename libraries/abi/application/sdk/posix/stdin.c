/* stdin: descriptor 0 over the host-granted stream, in its own object so that an
 * image which never touches it carries neither the FILE nor its buffer. The buffer
 * size is a build-time constant (XILA_STDIN_BUFFER). Defined
 * here rather than by picolibc's POSIX console, whose destructor the loader rejects;
 * stdin has nothing to flush. */
#include <stdio.h>

#ifndef XILA_STDIN_BUFFER
#define XILA_STDIN_BUFFER 64
#endif

const struct xila_stream xila_stdin = {0, XILA_STDIN_BUFFER};
