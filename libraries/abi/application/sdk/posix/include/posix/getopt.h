#ifndef XILA_POSIX_GETOPT_H
#define XILA_POSIX_GETOPT_H

/* <unistd.h> can define these first. The next header declares variables. */
#undef optarg
#undef optind
#undef opterr
#undef optopt
#include_next <getopt.h>
#include <option_variables.h>

#endif
