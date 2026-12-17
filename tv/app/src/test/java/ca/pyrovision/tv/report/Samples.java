package ca.pyrovision.tv.report;

final class Samples {
    private Samples() {}

    static StutterAnalysis.Sample clean(long atMs) {
        StutterAnalysis.Sample s = new StutterAnalysis.Sample(atMs, 60);
        s.pcMs = 3f;
        s.frameLossPct = 0f;
        s.packetLossPct = 0f;
        s.repairedPct = 0f;
        s.jitterMs = 1f;
        s.rttMs = 3f;
        s.decodeMs = 5f;
        s.receivedFps = 60f;
        s.renderedFps = 60f;
        s.displayHz = 60f;
        s.refreshes = 0;
        s.shownBaseline = 1f;
        return s;
    }

    static StutterAnalysis.Sample lossy(long atMs) {
        StutterAnalysis.Sample s = clean(atMs);
        s.frameLossPct = 6f;
        s.packetLossPct = 9f;
        s.repairedPct = 3f;
        return s;
    }

    static StutterAnalysis.Sample slowPc(long atMs) {
        StutterAnalysis.Sample s = clean(atMs);
        s.pcMs = 19f;
        return s;
    }

    static StutterAnalysis.Sample slowDecode(long atMs) {
        StutterAnalysis.Sample s = clean(atMs);
        s.decodeMs = 40f;
        return s;
    }

    static StutterAnalysis.Sample skipped(long atMs) {
        StutterAnalysis.Sample s = clean(atMs);
        s.renderedFps = 41f;
        return s;
    }
}
