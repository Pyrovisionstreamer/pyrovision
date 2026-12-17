package ca.pyrovision.tv.report;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;

import ca.pyrovision.tv.AtomicFiles;

public final class ReportStore {
    public static final String FILE = "stream-report.json";

    private final File file;

    public ReportStore(File noBackupDir) {
        this.file = new File(noBackupDir, FILE);
    }

    public StreamReport load() {
        AtomicFiles.Read r = AtomicFiles.read(file);
        if (r.status != AtomicFiles.Status.OK) return null;
        StreamReport report = StreamReport.fromJson(new String(r.bytes, StandardCharsets.UTF_8));
        if (report == null && !file.delete()) return null;
        return report;
    }

    public boolean save(StreamReport report) {
        try {
            AtomicFiles.write(file, report.toJson().getBytes(StandardCharsets.UTF_8));
            return true;
        } catch (IOException e) {
            return false;
        }
    }

    public void streamEnded(StreamReport report) {
        if (report == null) return;
        report.noticeShown = false;
        save(report);
    }

    public void streamStarted() {
        StreamReport r = load();
        if (r != null && !r.noticeShown) {
            r.noticeShown = true;
            save(r);
        }
    }

    public StreamReport takeNotice() {
        StreamReport r = load();
        if (r == null || r.noticeShown) return null;
        r.noticeShown = true;
        save(r);
        return r;
    }
}
