#define _GNU_SOURCE
#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <unistd.h>

// Inject ENOSPC in the transaction's temporary sibling on the Linux reference target.
ssize_t write(int file, const void *buffer, size_t length) {
    const char *directory = getenv("QUANTA_TEST_ENOSPC_DIR");
    if (directory && file > STDERR_FILENO && length > 0) {
        char descriptor[64];
        char path[PATH_MAX];
        snprintf(descriptor, sizeof(descriptor), "/proc/self/fd/%d", file);
        ssize_t size = readlink(descriptor, path, sizeof(path) - 1);
        if (size >= 0) {
            path[size] = '\0';
            size_t prefix = strlen(directory);
            if (strncmp(path, directory, prefix) == 0 &&
                (strncmp(path + prefix, "/.tmp", 5) == 0 ||
                 strncmp(path + prefix, "/.staging-", 10) == 0)) {
                errno = ENOSPC;
                return -1;
            }
        }
    }
    return syscall(SYS_write, file, buffer, length);
}
