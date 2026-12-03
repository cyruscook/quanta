/* Fail local CLI qualification on internet socket attempts and provide a test clock. */
#if !defined(__APPLE__)
#define _GNU_SOURCE
#endif
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdlib.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

#ifdef __APPLE__
#define PROBE(function) quanta_##function
#define INTERPOSE(replacement, original) \
    __attribute__((used, section("__DATA,__interpose"))) \
    static const struct { const void *replacement; const void *original; } hook_##original = { \
        (const void *)&replacement, (const void *)&original \
    }
#else
#define PROBE(function) function
#endif

int PROBE(socket)(int domain, int type, int protocol) {
    if (domain == AF_INET || domain == AF_INET6) {
        const char *log = getenv("QUANTA_TEST_NETWORK_LOG");
        if (log) {
            int fd = open(log, O_WRONLY | O_CREAT | O_APPEND, 0600);
            if (fd >= 0) {
                write(fd, "internet socket attempted\n", 26);
                close(fd);
            }
        }
        errno = EACCES;
        return -1;
    }
#ifdef __APPLE__
    return socket(domain, type, protocol);
#else
    int (*next)(int, int, int) = dlsym(RTLD_NEXT, "socket");
    return next(domain, type, protocol);
#endif
}

int PROBE(clock_gettime)(clockid_t clock, struct timespec *value) {
#ifdef __APPLE__
    /* References from the interposing image resolve to the original symbols. */
    int status = clock_gettime(clock, value);
#else
    int (*next)(clockid_t, struct timespec *) = dlsym(RTLD_NEXT, "clock_gettime");
    int status = next(clock, value);
#endif
    const char *offset = getenv("QUANTA_TEST_CLOCK_OFFSET");
    if (status == 0 && clock == CLOCK_REALTIME && offset) {
        value->tv_sec += strtol(offset, NULL, 10);
    }
    return status;
}

#ifdef __APPLE__
INTERPOSE(quanta_socket, socket);
INTERPOSE(quanta_clock_gettime, clock_gettime);
#endif
