#include <errno.h>
#include <stdio.h>

#include "filepath.h"

/* Piped stdout is block-buffered, which delays output and reorders it against stderr. */
void hactool_unbuffer_stdout(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
}

/* hactool opens its input with narrow fopen, which on Windows takes the ANSI code page and
   260-character paths. Open it like hactool's outputs instead: UTF-16, past that limit. */
FILE *hactool_open_input(const char *path) {
    filepath_t input;
    filepath_init(&input);
    filepath_set(&input, path);
    if (input.valid != VALIDITY_VALID) {
        errno = ENAMETOOLONG;
        return NULL;
    }
    return os_fopen(input.os_path, OS_MODE_READ);
}
