/* A reference to a parser or one of its public lvalues selects this archive member. */
#include "getopt_state.h"

/* The members of getopt_data have the names of the public lvalues. */
#undef optarg
#undef optind
#undef opterr
#undef optopt

#define SAME_PLACE(variable, member)                                                               \
    _Static_assert(offsetof(struct xila_option_variables, variable) ==                             \
                       offsetof(struct getopt_data, member),                                       \
                   "picolibc changed getopt_data")
SAME_PLACE(argument, optarg);
SAME_PLACE(index, optind);
SAME_PLACE(error, opterr);
SAME_PLACE(option, optopt);

/* POSIX requires 1 in optind before the first call. */
const struct getopt_data xila_getopt_defaults = {
    .optind = 1, .opterr = 1, .optopt = '?', .optwhere = 1};

static struct getopt_data *parser(void) {
    return &((struct parser_runtime *)xila_sdk_state())->parser;
}

struct xila_option_variables *xila_option_state(void) {
    return (struct xila_option_variables *)parser();
}

int getopt(int argc, char *const argv[], const char *options) {
    return __getopt_r(argc, argv, options, parser());
}

int getopt_long(int argc, char *const argv[], const char *options,
                const struct option *long_options, int *index) {
    return __getopt_long_r(argc, argv, options, long_options, index, parser());
}

int getopt_long_only(int argc, char *const argv[], const char *options,
                     const struct option *long_options, int *index) {
    return __getopt_long_only_r(argc, argv, options, long_options, index, parser());
}
