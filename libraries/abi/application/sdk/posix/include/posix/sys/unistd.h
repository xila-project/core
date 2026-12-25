#ifndef XILA_POSIX_SYS_UNISTD_H
#define XILA_POSIX_SYS_UNISTD_H

/* <getopt.h> can define these first. The next header declares variables. */
#undef optarg
#undef optind
#undef opterr
#undef optopt
#include_next <sys/unistd.h>
#include <option_variables.h>

#endif
