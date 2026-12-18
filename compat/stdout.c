#include <stdio.h>

/* Piped stdout is block-buffered, which delays output and reorders it against stderr. */
void hactool_unbuffer_stdout(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
}
