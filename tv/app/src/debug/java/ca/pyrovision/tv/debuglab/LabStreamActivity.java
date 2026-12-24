package ca.pyrovision.tv.debuglab;

import android.app.Activity;
import android.content.ComponentName;
import android.content.Intent;
import android.content.ServiceConnection;
import android.media.MediaCodec;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.Trace;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.WindowManager;

import java.io.IOException;
import java.util.HashMap;
import java.util.Map;

import ca.pyrovision.tv.PyroStream;
import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.computers.ComputerManagerService;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.PairingManager;
import ca.pyrovision.tv.link.LinkStore;

/**
 * Starts a stream or plays a clip for the latency rig, without a remote control. Debug builds only:
 * tv/tools/check-debug-only.sh. The result is in the log, as "Pyrovision lab: ...".
 *
 *   am start -n ca.pyrovision.tv.debug/ca.pyrovision.tv.debuglab.LabStreamActivity --es host PC
 *   am start -n ... --es clip /sdcard/Download/clip.mp4
 *
 * A clip needs a container MediaExtractor knows, so no raw .hevc file, and the storage permission
 * of the debug manifest (adb install -g). It plays without the stream's renderer. Use one without
 * B-frames: perfetto_frames.py takes frames that are released out of order for a second stream.
 */
public class LabStreamActivity extends Activity implements SurfaceHolder.Callback {
    private static final long HOST_TIMEOUT_MS = 20_000;
    private static final long END_TIMEOUT_NS = 5_000_000_000L;

    private final Handler main = new Handler(Looper.getMainLooper());
    private String host, clip;
    private boolean bound, starting, resumed;
    private ComputerManagerService.ComputerManagerBinder manager;
    private Thread player;
    private volatile boolean stopped;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        Intent i = getIntent();
        host = i.getStringExtra("host");
        clip = i.getStringExtra("clip");
        LabArgs args = LabArgs.parse(host, i.getStringExtra("source"), clip);
        if (args.error != null) {
            end(args.error);
        } else if (args.mode == LabArgs.Mode.CLIP) {
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            SurfaceView view = new SurfaceView(this);
            view.getHolder().addCallback(this);
            setContentView(view);
        } else {
            bound = bindService(new Intent(this, ComputerManagerService.class), connection, BIND_AUTO_CREATE);
            main.postDelayed(() -> {
                if (!starting) end("host: no paired PC " + host + " answered");
            }, HOST_TIMEOUT_MS);
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
        startPolling();
    }

    @Override
    protected void onPause() {
        super.onPause();
        resumed = false;
        // Not in onDestroy: Home is resumed before that and polls with the same service
        if (manager != null) manager.stopPolling();
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        main.removeCallbacksAndMessages(null);
        if (bound) unbindService(connection);
    }

    private void end(String result) {
        LimeLog.info("Pyrovision lab: " + result);
        runOnUiThread(this::finish);
    }

    // ---- a stream

    private final ServiceConnection connection = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName name, IBinder binder) {
            ComputerManagerService.ComputerManagerBinder b = (ComputerManagerService.ComputerManagerBinder) binder;
            // Home's filter: without one, polling saves every PC it finds
            LinkStore store = new LinkStore(LabStreamActivity.this);
            b.setDiscoveredPcFilter(d -> PyroStream.keepDiscovered(d, store.moonlightUuid(), store.hostAddress()));
            new Thread(() -> {
                b.waitForReady();
                main.post(() -> {
                    if (isFinishing() || isDestroyed()) return;
                    manager = b;
                    startPolling();
                });
            }).start();
        }

        @Override
        public void onServiceDisconnected(ComponentName name) {
            manager = null;
        }
    };

    private void startPolling() {
        if (manager != null && resumed && !starting) manager.startPolling(d -> main.post(() -> startStream(d)));
    }

    private void startStream(ComputerDetails pc) {
        if (starting || manager == null || isFinishing()) return;
        if (!host.equalsIgnoreCase(pc.name) && !PyroStream.addressesOf(pc).contains(host)) return;
        if (pc.state != ComputerDetails.State.ONLINE || pc.activeAddress == null
                || pc.pairState != PairingManager.PairState.PAIRED) return;
        starting = true;
        PyroStream.start(this, pc, manager, null, null, null,
                (started, error) -> end(started ? "stream started" : "stream failed: " + error));
    }

    // ---- a clip

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        player = new Thread(() -> {
            try {
                end(play(holder));
            } catch (IOException | RuntimeException e) {
                end("clip failed: " + e);
            }
        }, "lab-clip");
        player.start();
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        stopped = true;
        try {
            player.join();
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    /** Feeds each frame at its own time, and releases output at once, as Game does on a TV. */
    private String play(SurfaceHolder holder) throws IOException {
        MediaExtractor extractor = new MediaExtractor();
        MediaCodec codec = null;
        try {
            extractor.setDataSource(clip);
            MediaFormat format = null;
            for (int t = 0; t < extractor.getTrackCount() && format == null; t++) {
                MediaFormat f = extractor.getTrackFormat(t);
                if (f.getString(MediaFormat.KEY_MIME).startsWith("video/")) {
                    extractor.selectTrack(t);
                    format = f;
                }
            }
            if (format == null) return "clip failed: no video track in " + clip;
            codec = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME));
            codec.configure(format, holder.getSurface(), null, 0);
            codec.start();

            Map<Long, Integer> frames = new HashMap<>();
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            long firstPts = extractor.getSampleTime();
            long startNs = System.nanoTime();
            int in = -1, submitted = 0, released = 0;
            boolean inputDone = false, ended = false;
            long inputDoneNs = 0;
            while (!stopped && !ended) {
                // Some decoders never return the end-of-stream buffer
                if (inputDone && System.nanoTime() - inputDoneNs > END_TIMEOUT_NS) break;
                if (in < 0 && !inputDone) in = codec.dequeueInputBuffer(0);
                if (in >= 0) {
                    long pts = extractor.getSampleTime();
                    if (pts < 0) {
                        codec.queueInputBuffer(in, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM);
                        in = -1;
                        inputDone = true;
                        inputDoneNs = System.nanoTime();
                    } else if (System.nanoTime() - startNs >= (pts - firstPts) * 1000) {
                        int size = extractor.readSampleData(codec.getInputBuffer(in), 0);
                        frames.put(pts, submitted);
                        codec.queueInputBuffer(in, 0, size, pts, 0);
                        Trace.setCounter("pv.submit", submitted++);
                        in = -1;
                        extractor.advance();
                    }
                }
                int out = codec.dequeueOutputBuffer(info, 2000);
                if (out < 0) continue;
                ended = (info.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
                Integer frame = frames.remove(info.presentationTimeUs);
                if (frame == null) {
                    codec.releaseOutputBuffer(out, false);
                } else {
                    codec.releaseOutputBuffer(out, System.nanoTime());
                    Trace.setCounter("pv.release", frame);
                    released++;
                }
            }
            return "clip " + (ended ? "played" : stopped ? "stopped" : "without an end of stream") + ": " + submitted + " frames in, " + released + " out";
        } finally {
            if (codec != null) codec.release();
            extractor.release();
        }
    }
}
