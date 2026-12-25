#ifndef XILA_GETOPT_STATE_H
#define XILA_GETOPT_STATE_H

/* Picolibc declares getopt_data and the reentrant functions only on request. */
#define __need_getopt_newlib
#include <getopt.h>
#include <stdio-bufio.h>

#include "internal.h"

/* The process record of a program that links the option parser. */
struct parser_runtime {
    struct xila_process_state state;
    struct getopt_data parser;
    struct __file_bufio files[];
};

#endif
