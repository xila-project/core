/* The public variables of the option parser, for <getopt.h> and <unistd.h>. */
#ifndef XILA_POSIX_OPTION_VARIABLES_H
#define XILA_POSIX_OPTION_VARIABLES_H

#ifdef __cplusplus
extern "C" {
#endif

/* The first members of picolibc's getopt_data. <unistd.h> must not declare that type,
   nor `struct option`: a program can use these names. */
struct __attribute__((may_alias)) xila_option_variables {
    char *argument;
    int index, error, option;
};

struct xila_option_variables *xila_option_state(void) __attribute__((pure));

#define XILA_OPTION(type, name, member)                       \
    static inline type *xila_option_##name(void) {            \
        return &xila_option_state()->member;                  \
    }
XILA_OPTION(char *, optarg, argument)
XILA_OPTION(int, optind, index)
XILA_OPTION(int, opterr, error)
XILA_OPTION(int, optopt, option)
#undef XILA_OPTION

#ifdef __cplusplus
}
#endif

#endif

/* Outside the guard: each of the two headers removes these before it reads picolibc's. */
#define optarg (*xila_option_optarg())
#define optind (*xila_option_optind())
#define opterr (*xila_option_opterr())
#define optopt (*xila_option_optopt())
