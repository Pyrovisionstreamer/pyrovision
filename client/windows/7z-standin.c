// SPDX-License-Identifier: GPL-3.0-only
// 7z stand-in for moonlight-qt's scripts\build-arch.bat on a machine without 7-Zip.
// build-arch.bat only runs `7z a <zip> <files...>` (the debug-symbols zip). This handles exactly that by running
// PowerShell's Compress-Archive; any other use fails loudly. Being an .exe (not a .cmd), it returns to the batch
// without the `call 7z` edit an earlier .cmd stand-in needed. Build: gcc -O2 -static -o 7z.exe 7z-standin.c
// Each path goes into a PowerShell single-quoted string (a ' is doubled); a path with a " or a %, which the
// cmd.exe that system() runs can't pass through unchanged, a non-ASCII byte (PowerShell also takes U+2018-U+201B
// as single quotes), or a command line over the buffer, fails loudly.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static char cmd[32768];
static size_t len;

// Appends s, or returns 0 when it doesn't fit (cmd stays a terminated string either way).
static int add(const char *s) {
    size_t n = strlen(s);
    if (n >= sizeof cmd - len) return 0;
    memcpy(cmd + len, s, n + 1);
    len += n;
    return 1;
}

// Appends path as a PowerShell single-quoted string literal.
static int add_quoted(const char *path) {
    if (strpbrk(path, "\"%")) {
        fprintf(stderr, "7z stand-in: a path with \" or %% is not supported: %s\n", path);
        return 0;
    }
    for (const unsigned char *p = (const unsigned char *)path; *p; p++) {
        if (*p >= 0x80) {
            fprintf(stderr, "7z stand-in: a path with a non-ASCII character is not supported: %s\n", path);
            return 0;
        }
    }
    if (!add("'")) return 0;
    for (const char *p = path; *p; p++) {
        char c[2] = { *p, 0 };
        if (!add(*p == '\'' ? "''" : c)) return 0;
    }
    return add("'");
}

int main(int argc, char **argv) {
    if (argc < 4 || strcmp(argv[1], "a") != 0) {
        fprintf(stderr, "7z stand-in: only `7z a <archive.zip> <files...>` is supported\n");
        return 2;
    }
    int ok = add("powershell -NoProfile -ExecutionPolicy Bypass -Command \"Compress-Archive -Force -DestinationPath ")
        && add_quoted(argv[2]) && add(" -Path ");
    for (int i = 3; ok && i < argc; i++)
        ok = (i == 3 || add(",")) && add_quoted(argv[i]);
    if (!ok || !add("\"")) {
        fprintf(stderr, "7z stand-in: the command line does not fit in %u bytes, or a path is not supported\n",
                (unsigned)sizeof cmd);
        return 2;
    }
    printf("7z stand-in: %s\n", cmd);
    return system(cmd) == 0 ? 0 : 1;
}
