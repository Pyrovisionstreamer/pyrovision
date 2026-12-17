// Host (gcc) test of the termination codes automatic stream recovery (N7,
// ca.pyrovision.tv.stream.StreamRecovery) decides on: moonlight-common-c's ML_ERROR_* values, the
// errno values of StreamRecovery.SOCKET_ERRORS (StreamRecoveryCodesTest reads this file and
// checks that list against the literals below), LastSocketFail()'s -1 without an errno, and that
// it passes a real socket error through: a connected UDP socket to a loopback port nobody
// listens on fails with ECONNREFUSED (on the TV only from the TCP stages of a start:
// StreamRecovery.ECONNREFUSED). Linux errno values are Android's (bionic uses the kernel's).
// Run by tools/test-pyrowave-native.sh.
#include "Limelight-internal.h"

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

static int failures, checks;
#define CHECK(c) do { checks++; if (!(c)) { failures++; fprintf(stderr, "FAIL %s:%d %s\n", __FILE__, __LINE__, #c); } } while (0)
#define CHECK_EQ(a, b) do { checks++; if ((long long)(a) != (long long)(b)) { failures++; \
    fprintf(stderr, "FAIL %s:%d %s == %lld, expected %lld\n", __FILE__, __LINE__, #a, (long long)(a), (long long)(b)); } } while (0)

static void terminationCodes(void) {
    // Limelight.h: the codes StreamRecovery.classify maps (MoonBridge mirrors them)
    CHECK_EQ(ML_ERROR_GRACEFUL_TERMINATION, 0);
    CHECK_EQ(ML_ERROR_NO_VIDEO_TRAFFIC, -100);
    CHECK_EQ(ML_ERROR_NO_VIDEO_FRAME, -101);
    CHECK_EQ(ML_ERROR_UNEXPECTED_EARLY_TERMINATION, -102);
    CHECK_EQ(ML_ERROR_PROTECTED_CONTENT, -103);
    CHECK_EQ(ML_ERROR_FRAME_CONVERSION, -104);
}

static void socketErrors(void) {
    // StreamRecovery.SOCKET_ERRORS, one CHECK_EQ(E..., n) per value (StreamRecoveryCodesTest parses these)
    CHECK_EQ(EPIPE, 32);
    CHECK_EQ(EADDRNOTAVAIL, 99);
    CHECK_EQ(ENETDOWN, 100);
    CHECK_EQ(ENETUNREACH, 101);
    CHECK_EQ(ENETRESET, 102);
    CHECK_EQ(ECONNABORTED, 103);
    CHECK_EQ(ECONNRESET, 104);
    CHECK_EQ(ENOTCONN, 107);
    CHECK_EQ(ETIMEDOUT, 110);
    CHECK_EQ(ECONNREFUSED, 111);
    CHECK_EQ(EHOSTDOWN, 112);
    CHECK_EQ(EHOSTUNREACH, 113);
    // none of them is a termination code moonlight-common-c defines
    CHECK(ML_ERROR_NO_VIDEO_TRAFFIC < 0 && ML_ERROR_FRAME_CONVERSION < 0);
}

static void lastSocketFail(void) {
    // the callbacks get the errno, or -1 when there is none (also the ENet disconnect's code)
    errno = 0;
    CHECK_EQ(LastSocketFail(), -1);
    errno = ECONNREFUSED;
    CHECK_EQ(LastSocketFail(), 111);
    errno = ENETUNREACH;
    CHECK_EQ(LastSocketFail(), 101);
    errno = 0;
}

static void refusedPeer(void) {
    // a port that was just free: bind, read it back, close
    int probe = socket(AF_INET, SOCK_DGRAM, 0);
    CHECK(probe >= 0);
    struct sockaddr_in a;
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    CHECK_EQ(bind(probe, (struct sockaddr*)&a, sizeof(a)), 0);
    socklen_t len = sizeof(a);
    CHECK_EQ(getsockname(probe, (struct sockaddr*)&a, &len), 0);
    close(probe);

    // a connected socket (the stream's UDP sockets aren't): the ICMP port unreachable comes back
    // as ECONNREFUSED on the next receive, and LastSocketFail() passes it on
    int s = socket(AF_INET, SOCK_DGRAM, 0);
    CHECK(s >= 0);
    CHECK_EQ(connect(s, (struct sockaddr*)&a, sizeof(a)), 0);
    CHECK_EQ(send(s, "x", 1, 0), 1);
    struct pollfd p = {s, POLLIN, 0};
    CHECK(poll(&p, 1, 2000) == 1);
    char b[4];
    errno = 0;
    CHECK_EQ(recv(s, b, sizeof(b), MSG_DONTWAIT), -1);
    CHECK_EQ(LastSocketFail(), ECONNREFUSED);
    close(s);
}

int main(void) {
    terminationCodes();
    socketErrors();
    lastSocketFail();
    refusedPeer();
    printf("termination_codes_test: %d checks, %d failures\n", checks, failures);
    return failures ? 1 : 0;
}
