package ca.pyrovision.tv.netcheck;

class LinkSim {
    final double mbps;
    final long bufferBytes;
    double hostShare = 1;
    double pauseAtMs = -1, pauseMs;
    int randomLossEvery;

    LinkSim(double mbps, long bufferBytes) {
        this.mbps = mbps;
        this.bufferBytes = bufferBytes;
    }

    NetTest.Measurement step(int kbps, int durationMs) {
        NetTest.Measurement m = new NetTest.Measurement(kbps, durationMs);
        int expected = NetTest.expectedPackets(kbps, durationMs);
        int sent = (int) Math.floor(expected * hostShare);
        m.expected = expected;
        m.sent = sent;
        double wireBits = NetTest.WIRE_BYTES * 8.0;
        double hostNs = wireBits / 1000.0;
        double linkNs = wireBits / mbps * 1000.0;
        double base = 1_000_000_000L;
        double pathNs = 300_000;
        double free = 0;
        long lastSlot = -1;
        double slotCursor = 0;
        for (int i = 0; i < sent; i++) {
            long slotMs = (long) i * durationMs / expected;
            if (slotMs != lastSlot) {
                lastSlot = slotMs;
                slotCursor = slotMs * 1e6;
            }
            double sendNs = slotCursor;
            slotCursor += hostNs;
            double backlogNs = Math.max(0, free - sendNs);
            double backlogBytes = backlogNs / linkNs * NetTest.WIRE_BYTES;
            if (backlogBytes + NetTest.WIRE_BYTES > bufferBytes) continue;
            free = Math.max(free, sendNs) + linkNs;
            if (randomLossEvery > 0 && i % randomLossEvery == randomLossEvery - 1) continue;
            double arriveNs = free + pathNs;
            if (pauseAtMs >= 0 && arriveNs >= pauseAtMs * 1e6 && arriveNs < (pauseAtMs + pauseMs) * 1e6) {
                arriveNs = (pauseAtMs + pauseMs) * 1e6;
            }
            m.add(i, (long) (base + arriveNs));
        }
        return m;
    }

    NetTest.Prober prober() {
        return this::step;
    }
}
