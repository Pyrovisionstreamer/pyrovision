// Pyrovision: see utf8_text.h. Pure C, no JNI, so tests/utf8_text_test.c runs it on the host.
#include "utf8_text.h"

size_t pyroUtf16ToUtf8(const uint16_t* utf16, size_t units, char* utf8) {
    unsigned char* out = (unsigned char*)utf8;
    size_t i = 0;

    while (i < units) {
        uint32_t codePoint = utf16[i++];

        if (codePoint >= 0xD800 && codePoint <= 0xDFFF) {
            if (codePoint <= 0xDBFF && i < units && utf16[i] >= 0xDC00 && utf16[i] <= 0xDFFF) {
                // A high surrogate followed by a low one: one code point above U+FFFF
                codePoint = 0x10000 + ((codePoint - 0xD800) << 10) + (uint32_t)(utf16[i++] - 0xDC00);
            }
            else {
                // A lone surrogate is no character: the replacement character
                codePoint = 0xFFFD;
            }
        }

        if (codePoint < 0x80) {
            *out++ = (unsigned char)codePoint;
        }
        else if (codePoint < 0x800) {
            *out++ = (unsigned char)(0xC0 | (codePoint >> 6));
            *out++ = (unsigned char)(0x80 | (codePoint & 0x3F));
        }
        else if (codePoint < 0x10000) {
            *out++ = (unsigned char)(0xE0 | (codePoint >> 12));
            *out++ = (unsigned char)(0x80 | ((codePoint >> 6) & 0x3F));
            *out++ = (unsigned char)(0x80 | (codePoint & 0x3F));
        }
        else {
            *out++ = (unsigned char)(0xF0 | (codePoint >> 18));
            *out++ = (unsigned char)(0x80 | ((codePoint >> 12) & 0x3F));
            *out++ = (unsigned char)(0x80 | ((codePoint >> 6) & 0x3F));
            *out++ = (unsigned char)(0x80 | (codePoint & 0x3F));
        }
    }

    *out = '\0';
    return (size_t)(out - (unsigned char*)utf8);
}
