// Pyrovision: a Java string's UTF-16 to standard UTF-8 for LiSendUtf8TextEvent (simplejni.c).
// JNI's GetStringUTFChars gives modified UTF-8 instead, in which a character above U+FFFF is
// two 3-byte encoded surrogates (U+1F600: ED A0 BD ED B8 80): invalid UTF-8 to the host.
#pragma once

#include <stddef.h>
#include <stdint.h>

// The bytes pyroUtf16ToUtf8 may write for `units` UTF-16 code units, the terminating NUL
// included: at most 3 per unit (a surrogate pair's 4 bytes come from 2 units)
#define PYRO_UTF8_CAPACITY(units) ((size_t)(units) * 3 + 1)

// Writes the `units` UTF-16 code units at `utf16` to `utf8` (room for PYRO_UTF8_CAPACITY(units)
// bytes) as standard UTF-8, then a NUL; returns the bytes written before the NUL. A surrogate
// pair becomes its one 4-byte code point; a lone surrogate (high or low) becomes U+FFFD.
size_t pyroUtf16ToUtf8(const uint16_t* utf16, size_t units, char* utf8);
