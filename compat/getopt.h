/* Minimal getopt_long for MSVC. Doesn't permute, so the input file must come last. */
#ifndef HACTOOL_GUI_GETOPT_H
#define HACTOOL_GUI_GETOPT_H

#include <stdio.h>
#include <string.h>

#define no_argument 0
#define required_argument 1
#define optional_argument 2

struct option {
    const char *name;
    int has_arg;
    int *flag;
    int val;
};

static char *optarg = NULL;
static int optind = 1;
static int opterr = 1;
static int optopt = 0;
static char *getopt_next_ = NULL;

static int getopt_long(int argc, char *const argv[], const char *optstring,
                       const struct option *longopts, int *longindex) {
    optarg = NULL;

    if (getopt_next_ == NULL || *getopt_next_ == '\0') {
        if (optind >= argc || argv[optind][0] != '-' || argv[optind][1] == '\0')
            return -1;
        if (strcmp(argv[optind], "--") == 0) {
            optind++;
            return -1;
        }

        if (argv[optind][1] == '-') {
            char *name = argv[optind++] + 2;
            char *eq = strchr(name, '=');
            size_t len = eq ? (size_t)(eq - name) : strlen(name);
            for (int i = 0; longopts[i].name; i++) {
                if (strlen(longopts[i].name) != len || strncmp(longopts[i].name, name, len) != 0)
                    continue;
                if (longindex) *longindex = i;
                if (longopts[i].has_arg != no_argument) {
                    if (eq) {
                        optarg = eq + 1;
                    } else if (longopts[i].has_arg == required_argument) {
                        if (optind >= argc) {
                            if (opterr) fprintf(stderr, "%s: option '--%s' requires an argument\n", argv[0], longopts[i].name);
                            return '?';
                        }
                        optarg = argv[optind++];
                    }
                }
                if (longopts[i].flag) {
                    *longopts[i].flag = longopts[i].val;
                    return 0;
                }
                return longopts[i].val;
            }
            if (opterr) fprintf(stderr, "%s: unrecognized option '--%.*s'\n", argv[0], (int)len, name);
            return '?';
        }

        getopt_next_ = argv[optind++] + 1;
    }

    int c = *getopt_next_++;
    const char *spec = strchr(optstring, c);
    if (c == ':' || spec == NULL) {
        optopt = c;
        if (opterr) fprintf(stderr, "%s: invalid option -- '%c'\n", argv[0], c);
        return '?';
    }
    if (spec[1] == ':') {
        if (*getopt_next_ != '\0') {
            optarg = getopt_next_;
        } else if (optind < argc) {
            optarg = argv[optind++];
        } else {
            optopt = c;
            if (opterr) fprintf(stderr, "%s: option requires an argument -- '%c'\n", argv[0], c);
            getopt_next_ = NULL;
            return '?';
        }
        getopt_next_ = NULL;
    }
    return c;
}

#endif
