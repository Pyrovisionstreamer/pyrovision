package ca.pyrovision.tv;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.List;

public final class AtomicFiles {
    private AtomicFiles() {}

    public enum Status { OK, MISSING, UNREADABLE }

    public static final class Read {
        public final Status status;
        public final byte[] bytes;
        public final IOException error;

        Read(Status status, byte[] bytes, IOException error) {
            this.status = status;
            this.bytes = bytes;
            this.error = error;
        }
    }

    public static Read stat(File f) {
        try {
            java.nio.file.Files.readAttributes(f.toPath(), java.nio.file.attribute.BasicFileAttributes.class);
            return new Read(Status.OK, null, null);
        } catch (java.nio.file.NoSuchFileException e) {
            return new Read(Status.MISSING, null, null);
        } catch (IOException e) {
            return new Read(Status.UNREADABLE, null, e);
        } catch (RuntimeException e) {
            return new Read(Status.UNREADABLE, null, new IOException(e));
        }
    }

    public static Read read(File f) {
        Read there = stat(f);
        if (there.status != Status.OK) {
            return there;
        }
        try (FileInputStream in = new FileInputStream(f)) {
            ByteArrayOutputStream out = new ByteArrayOutputStream((int) Math.max(16, Math.min(f.length(), 1 << 20)));
            byte[] buf = new byte[4096];
            int n;
            while ((n = in.read(buf)) > 0) {
                out.write(buf, 0, n);
            }
            return new Read(Status.OK, out.toByteArray(), null);
        } catch (IOException e) {
            return new Read(Status.UNREADABLE, null, e);
        }
    }

    public static void write(File target, byte[] data) throws IOException {
        File dir = target.getAbsoluteFile().getParentFile();
        File tmp = new File(dir, target.getName() + ".tmp");
        try (FileOutputStream out = new FileOutputStream(tmp)) {
            out.write(data);
            out.flush();
            out.getFD().sync();
        } catch (IOException e) {
            //noinspection ResultOfMethodCallIgnored
            tmp.delete();
            throw e;
        }
        if (!tmp.renameTo(target)) {
            //noinspection ResultOfMethodCallIgnored
            tmp.delete();
            throw new IOException("Couldn't rename " + tmp + " to " + target);
        }
        syncDirectory(dir);
    }

    static void syncDirectory(File dir) {
        try {
            java.io.FileDescriptor fd = android.system.Os.open(dir.getPath(), android.system.OsConstants.O_RDONLY, 0);
            if (fd == null) {
                return;
            }
            try {
                android.system.Os.fsync(fd);
            } finally {
                android.system.Os.close(fd);
            }
        } catch (android.system.ErrnoException | RuntimeException e) {
        }
    }

    public static String asideName(String name, long seq, long nowMs) {
        return name + ".bad-" + seq + "-" + nowMs;
    }

    static long seqOf(String n, String name) {
        String prefix = name + ".bad-";
        if (n == null || !n.startsWith(prefix)) return -1;
        String rest = n.substring(prefix.length());
        int dash = rest.indexOf('-');
        if (dash <= 0 || !isNumber(rest.substring(0, dash)) || !isNumber(rest.substring(dash + 1))) return -1;
        return Long.parseLong(rest.substring(0, dash));
    }

    static long nextSeq(String[] names, String name) {
        long max = 0;
        if (names != null) {
            for (String n : names) max = Math.max(max, seqOf(n, name));
        }
        return max + 1;
    }

    private static boolean isNumber(String s) {
        if (s.isEmpty() || s.length() > 18) return false;
        for (int i = 0; i < s.length(); i++) {
            if (s.charAt(i) < '0' || s.charAt(i) > '9') return false;
        }
        return true;
    }

    interface Renamer {
        boolean rename(File from, File to);
    }

    static Renamer renamer = File::renameTo;

    public static File setAside(File f, long nowMs) {
        return setAside(f, nowMs, null);
    }

    public static File setAside(File f, long nowMs, File asideDir) {
        return setAsideEvent(java.util.Collections.singletonList(f), nowMs, asideDir).get(f);
    }

    public static java.util.Map<File, File> setAsideEvent(List<File> files, long nowMs) {
        return setAsideEvent(files, nowMs, null);
    }

    public static int moveAsideCopies(File fromDir, File toDir, List<String> names) {
        String[] there = fromDir != null ? fromDir.list() : null;
        if (there == null || toDir == null || names == null) return 0;
        int moved = 0;
        for (String n : there) {
            boolean copy = false;
            for (String name : names) copy |= seqOf(n, name) >= 0;
            if (!copy) continue;
            //noinspection ResultOfMethodCallIgnored
            toDir.mkdirs();
            File to = new File(toDir, n);
            if (stat(to).status != Status.MISSING) continue;
            if (renamer.rename(new File(fromDir, n), to)) moved++;
        }
        if (moved > 0) {
            syncDirectory(toDir);
            syncDirectory(fromDir);
        }
        return moved;
    }

    public static java.util.Map<File, File> setAsideEvent(List<File> files, long nowMs, File asideDir) {
        java.util.Map<File, File> moved = new java.util.LinkedHashMap<>();
        if (files == null || files.isEmpty()) return moved;
        File lead = files.get(0);
        File dir = asideDir != null ? asideDir.getAbsoluteFile() : lead.getAbsoluteFile().getParentFile();
        //noinspection ResultOfMethodCallIgnored
        dir.mkdirs();
        String[] before = dir.list();
        long seq = 0;
        for (File f : files) seq = Math.max(seq, nextSeq(before, f.getName()));
        long oldest = -1;
        if (before != null) {
            for (String n : before) {
                long s2 = seqOf(n, lead.getName());
                if (s2 >= 0 && (oldest < 0 || s2 < oldest)) oldest = s2;
            }
        }
        for (File f : files) {
            if (stat(f).status == Status.MISSING) continue;
            File aside = new File(dir, asideName(f.getName(), seq, nowMs));
            if (renamer.rename(f, aside)) {
                moved.put(f, aside);
            } else {
                java.util.Map<File, File> stillMoved = new java.util.LinkedHashMap<>();
                for (java.util.Map.Entry<File, File> e : moved.entrySet()) {
                    if (!renamer.rename(e.getValue(), e.getKey())) stillMoved.put(e.getKey(), e.getValue());
                }
                return stillMoved;
            }
        }
        if (moved.isEmpty()) return moved;
        String[] after = dir.list();
        if (after != null) {
            for (String n : after) {
                for (File f : files) {
                    long s2 = seqOf(n, f.getName());
                    if (s2 >= 0 && s2 != seq && s2 != oldest) {
                        //noinspection ResultOfMethodCallIgnored
                        new File(dir, n).delete();
                    }
                }
            }
        }
        syncDirectory(dir);
        File home = lead.getAbsoluteFile().getParentFile();
        if (!dir.equals(home)) syncDirectory(home);
        return moved;
    }

    public static boolean restore(File aside, File f) {
        boolean ok = renamer.rename(aside, f);
        syncDirectory(f.getAbsoluteFile().getParentFile());
        return ok;
    }
}
