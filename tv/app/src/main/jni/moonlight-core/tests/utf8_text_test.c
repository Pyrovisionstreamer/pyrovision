// Host (gcc) test of utf8_text.c: a Java string's UTF-16 to the standard UTF-8 that simplejni.c's
// sendUtf8Text hands moonlight-common-c. Every case writes into a buffer of exactly
// PYRO_UTF8_CAPACITY(units) bytes, so ASan catches an overrun. Run by tools/test-pyrowave-native.sh.
#include "utf8_text.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failures, checks;

static void check(const char* name, const uint16_t* utf16, size_t units, const char* expected, size_t expectedLength) {
    char* utf8 = malloc(PYRO_UTF8_CAPACITY(units));
    size_t length = pyroUtf16ToUtf8(utf16, units, utf8);
    checks++;
    if (length != expectedLength || memcmp(utf8, expected, expectedLength) != 0 || utf8[length] != '\0') {
        failures++;
        fprintf(stderr, "FAIL %s: got %zu bytes:", name, length);
        for (size_t i = 0; i < length; i++) fprintf(stderr, " %02X", (unsigned char)utf8[i]);
        fprintf(stderr, ", expected %zu\n", expectedLength);
    }
    free(utf8);
}

#define CASE(name, expected, ...) do { \
        const uint16_t units[] = {__VA_ARGS__}; \
        check(name, units, sizeof(units) / sizeof(units[0]), expected, sizeof(expected) - 1); \
    } while (0)

int main(void) {
    check("empty", NULL, 0, "", 0);
    CASE("ascii", "Hi!", 'H', 'i', '!');
    CASE("e acute U+00E9", "\xC3\xA9", 0x00E9);
    CASE("zhong U+4E2D", "\xE4\xB8\xAD", 0x4E2D);
    CASE("U+1F600 (pair)", "\xF0\x9F\x98\x80", 0xD83D, 0xDE00);
    CASE("pair between letters", "a\xF0\x9F\x98\x80" "b", 'a', 0xD83D, 0xDE00, 'b');
    CASE("lone high surrogate", "\xEF\xBF\xBDx", 0xD83D, 'x');
    CASE("lone high surrogate at the end", "a\xEF\xBF\xBD", 'a', 0xD83D);
    CASE("lone low surrogate", "a\xEF\xBF\xBD" "b", 'a', 0xDE00, 'b');
    CASE("low before high", "\xEF\xBF\xBD\xEF\xBF\xBD", 0xDE00, 0xD83D);
    CASE("two high surrogates then a low", "\xEF\xBF\xBD\xF0\x9F\x98\x80", 0xD83D, 0xD83D, 0xDE00);
    // Every length boundary
    CASE("U+007F", "\x7F", 0x007F);
    CASE("U+0080", "\xC2\x80", 0x0080);
    CASE("U+07FF", "\xDF\xBF", 0x07FF);
    CASE("U+0800", "\xE0\xA0\x80", 0x0800);
    CASE("U+D7FF", "\xED\x9F\xBF", 0xD7FF);
    CASE("U+E000", "\xEE\x80\x80", 0xE000);
    CASE("U+FFFF", "\xEF\xBF\xBF", 0xFFFF);
    CASE("U+10000", "\xF0\x90\x80\x80", 0xD800, 0xDC00);
    CASE("U+10FFFF", "\xF4\x8F\xBF\xBF", 0xDBFF, 0xDFFF);
    // The capacity's worst cases: 3 bytes for every unit
    CASE("three BMP characters", "\xE4\xB8\xAD\xE4\xB8\xAD\xE4\xB8\xAD", 0x4E2D, 0x4E2D, 0x4E2D);
    CASE("three lone surrogates", "\xEF\xBF\xBD\xEF\xBF\xBD\xEF\xBF\xBD", 0xDC00, 0xDC00, 0xDC00);

    printf("utf8_text_test: %d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}
