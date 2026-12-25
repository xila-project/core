/* The POSIX C program of the real-SDK linked-archive end-to-end test
   (test_link_archive.py, RealSdkLinkedProgramTest): printf, getenv, malloc, atexit,
   getopt, strerror, arc4random, pthread_create and a blocking stdin read, compiled with
   -fPIE and localized with link-archive. */
#include <errno.h>
#include <getopt.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void handler(void) { fprintf(stderr, "atexit\n"); }

static void *unused_worker(void *arg) { return arg; }

/* Suspend the first process inside a cluster of short options. The harness
   runs a second process of this same image before it releases the first. */
static int parse_options(int argc, char **argv) {
    if (optind != 1 || optarg != NULL || opterr != 1 || optopt != '?')
        return 1;
    if (strcmp(argv[1], "-ab") == 0) {
        opterr = 0;
        if (getopt(argc, argv, "+ab") != 'a')
            return 2;
        optarg = argv[1];
        char byte;
        if (write(2, "R", 1) != 1 || read(0, &byte, 1) != 1)
            return 3;
        if (optarg != argv[1] || optind != 1 || opterr != 0 || optopt != 'a')
            return 4;
        if (getopt(argc, argv, "+ab") != 'b' || getopt(argc, argv, "+ab") != -1)
            return 5;
        optind = 0;
        return getopt(argc, argv, "+ab") == 'a' ? 0 : 6;
    }
    const struct option options[] = {{"name", required_argument, NULL, 'n'}, {0}};
    int index = -1;
    if (getopt_long(argc, argv, "+", options, &index) != 'n' || index != 0 ||
        !optarg || strcmp(optarg, "two") != 0)
        return 7;
    optind = 0;
    ++argv[1]; /* A single dash for getopt_long_only. */
    return getopt_long_only(argc, argv, "+", options, NULL) == 'n' && optind == 2 ? 0 : 8;
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "-a") != 0)
        return parse_options(argc, argv);
    /* Fully buffered: nothing leaves stdout before exit or an explicit flush, so a
       cancelled run leaves its bytes in the buffer, where a relaunch must not find them. */
    setvbuf(stdout, NULL, _IOFBF, 512);
    fprintf(stderr, "R"); /* unbuffered ready signal */
    int saw_flag = 0;
    int option;
    while ((option = getopt(argc, argv, "a")) != -1) {
        if (option == 'a')
            saw_flag++;
    }
    /* Pull in thread.o, strerror.o and arc4random.o so every weak hook in POSIX and
       picolibc is tested against PIE linking. */
    pthread_t dummy_thread;
    if (argc < 0)
        (void)pthread_create(&dummy_thread, NULL, unused_worker, NULL);
    uint32_t sample = arc4random();
    const char *enoent = strerror(ENOENT);
    char *value = getenv("XILA_E2E");
    printf("hello %s flag=%d err=%d rnd=%d\n", value != NULL ? value : "<null>", saw_flag,
           enoent != NULL && enoent[0] != '\0', (sample | 1u) != 0);
    void *p = malloc(100);
    memset(p, 0x41, 100);
    free(p);
    atexit(handler);
    printf("partial");
    char line[64];
    if (fgets(line, sizeof line, stdin) != NULL)
        printf("read:%s", line);
    return 0;
}
