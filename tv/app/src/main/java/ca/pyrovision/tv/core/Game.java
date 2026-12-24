package ca.pyrovision.tv.core;


import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.binding.PlatformBinding;
import ca.pyrovision.tv.core.binding.audio.AndroidAudioRenderer;
import ca.pyrovision.tv.core.binding.input.ControllerHandler;
import ca.pyrovision.tv.core.binding.input.KeyboardTranslator;
import ca.pyrovision.tv.core.binding.input.capture.InputCaptureManager;
import ca.pyrovision.tv.core.binding.input.capture.InputCaptureProvider;
import ca.pyrovision.tv.core.binding.input.touch.AbsoluteTouchContext;
import ca.pyrovision.tv.core.binding.input.touch.RelativeTouchContext;
import ca.pyrovision.tv.core.binding.input.driver.UsbDriverService;
import ca.pyrovision.tv.core.binding.input.evdev.EvdevListener;
import ca.pyrovision.tv.core.binding.input.touch.TouchContext;
import ca.pyrovision.tv.core.binding.input.virtual_controller.VirtualController;
import ca.pyrovision.tv.core.binding.video.CrashListener;
import ca.pyrovision.tv.core.binding.video.MediaCodecDecoderRenderer;
import ca.pyrovision.tv.core.binding.video.MediaCodecHelper;
import ca.pyrovision.tv.core.binding.video.PerfOverlayListener;
import ca.pyrovision.tv.core.nvstream.NvConnection;
import ca.pyrovision.tv.core.nvstream.NvConnectionListener;
import ca.pyrovision.tv.core.nvstream.StreamConfiguration;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.NvApp;
import ca.pyrovision.tv.core.nvstream.http.NvHTTP;
import ca.pyrovision.tv.core.nvstream.input.KeyboardPacket;
import ca.pyrovision.tv.core.nvstream.input.MouseButtonPacket;
import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;
import ca.pyrovision.tv.stream.Ac3Encoder;
import ca.pyrovision.tv.stream.SurroundProbe;
import ca.pyrovision.tv.stream.SurroundRoute;
import ca.pyrovision.tv.core.preferences.GlPreferences;
import ca.pyrovision.tv.core.preferences.PreferenceConfiguration;
import ca.pyrovision.tv.core.ui.GameGestures;
import ca.pyrovision.tv.core.ui.StreamView;
import ca.pyrovision.tv.core.utils.Dialog;
import ca.pyrovision.tv.core.utils.SpinnerDialog;
import ca.pyrovision.tv.core.utils.UiHelper;

import android.annotation.SuppressLint;
import android.annotation.TargetApi;
import android.app.Activity;
import android.app.PictureInPictureParams;
import android.app.Service;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.ServiceConnection;
import android.content.SharedPreferences;
import android.content.pm.ActivityInfo;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Rect;
import android.hardware.input.InputManager;
import android.media.AudioManager;
import android.net.ConnectivityManager;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.IBinder;
import android.util.Rational;
import android.view.Display;
import android.view.InputDevice;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.View;
import android.view.View.OnGenericMotionListener;
import android.view.View.OnSystemUiVisibilityChangeListener;
import android.view.View.OnTouchListener;
import android.view.Window;
import android.view.WindowManager;
import android.widget.FrameLayout;
import android.view.inputmethod.InputMethodManager;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.security.cert.CertificateException;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.util.Locale;


public class Game extends Activity implements SurfaceHolder.Callback,
        OnGenericMotionListener, OnTouchListener, NvConnectionListener, EvdevListener,
        OnSystemUiVisibilityChangeListener, GameGestures, StreamView.InputCallbacks,
        PerfOverlayListener, UsbDriverService.UsbDriverStateListener, View.OnKeyListener {
    private int lastButtonState = 0;

    private final TouchContext[] touchContextMap = new TouchContext[2];
    private long threeFingerDownTime = 0;

    private static final int REFERENCE_HORIZ_RES = 1280;
    private static final int REFERENCE_VERT_RES = 720;

    private static final int STYLUS_DOWN_DEAD_ZONE_DELAY = 100;
    private static final int STYLUS_DOWN_DEAD_ZONE_RADIUS = 20;

    private static final int STYLUS_UP_DEAD_ZONE_DELAY = 150;
    private static final int STYLUS_UP_DEAD_ZONE_RADIUS = 50;

    private static final int THREE_FINGER_TAP_THRESHOLD = 300;

    private ControllerHandler controllerHandler;
    private KeyboardTranslator keyboardTranslator;
    private VirtualController virtualController;

    private PreferenceConfiguration prefConfig;
    private SharedPreferences tombstonePrefs;

    private NvConnection conn;
    private SpinnerDialog spinner;
    private boolean displayedFailureDialog = false;
    private boolean pyroQuitRequested;
    private boolean pyroSurroundAc3;
    private boolean pyroEndRequested;
    private boolean pyroLeftShared;
    private boolean connecting = false;
    private boolean connected = false;
    private boolean autoEnterPip = false;
    private boolean surfaceCreated = false;
    private boolean attemptedConnection = false;
    private int suppressPipRefCount = 0;
    private String pcName;
    private String appName;
    private NvApp app;
    private float desiredRefreshRate;

    private InputCaptureProvider inputCaptureProvider;
    private final ca.pyrovision.tv.stream.KeyCombo keyCombo = new ca.pyrovision.tv.stream.KeyCombo();
    private boolean grabbedInput = true;
    private boolean cursorVisible = false;
    private StreamView streamView;
    private long lastAbsTouchUpTime = 0;
    private long lastAbsTouchDownTime = 0;
    private float lastAbsTouchUpX, lastAbsTouchUpY;
    private float lastAbsTouchDownX, lastAbsTouchDownY;

    private boolean isHidingOverlays;
    private TextView performanceOverlayView;

    private ca.pyrovision.tv.stream.StreamOverlay pyroOverlay;
    private ca.pyrovision.tv.stream.SessionSettings pyroSession;
    private ca.pyrovision.tv.stream.TraceSession pyroTrace;
    private boolean pyroBadgeAlways;
    private volatile Intent pyroRestartIntent;
    private ca.pyrovision.tv.stream.ExternalDisplay.Decision pyroTv;
    private ca.pyrovision.tv.stream.TvOutput.Screen pyroTvScreen;
    private volatile boolean pyroTvLost;
    private volatile boolean pyroGpuMemoryFailed;
    private volatile boolean pyroPcLocked;
    private volatile String pyroGpuMemoryDetail;
    private boolean pyroGpuMemoryToPyroWave;
    private boolean pyroStopRequested;

    private Object pyroNetPin;
    private String pyroStreamNet;
    private ca.pyrovision.tv.stream.StreamRecovery.Series pyroRecovery;
    private Runnable pyroRecoveryCheck;
    private int pyroRecoveryCode;
    private ca.pyrovision.tv.stream.StreamRecovery.Series pyroRecoveredFrom;
    private long pyroConnectedAt = -1;
    private boolean pyroRecoveryRestarting;
    private boolean pyroStopped;
    private volatile boolean pyroResumeRefused;
    private final Handler pyroRecoveryHandler = new Handler(android.os.Looper.getMainLooper());

    private MediaCodecDecoderRenderer decoderRenderer;
    private boolean reportedCrash;
    private boolean pyroCrashCounted;
    private volatile boolean pyroStreamEnding;
    private boolean pyroTelevision;
    private volatile long pyroDisplayEventMs = -1;
    private volatile boolean pyroDisplayOff;
    private volatile long pyroOwnDisplayChangeMs = -1;
    private final android.hardware.display.DisplayManager.DisplayListener pyroDisplayListener =
            new android.hardware.display.DisplayManager.DisplayListener() {
                @Override
                public void onDisplayAdded(int displayId) {}

                @Override
                public void onDisplayRemoved(int displayId) {
                    pyroNoteDisplay(displayId, true);
                }

                @Override
                public void onDisplayChanged(int displayId) {
                    pyroNoteDisplay(displayId, false);
                }
            };

    private void pyroNoteDisplay(int displayId, boolean removed) {
        Display display = getDisplay();
        if (display == null || display.getDisplayId() != displayId) {
            return;
        }
        long now = android.os.SystemClock.uptimeMillis();
        boolean off = removed || !display.isValid() || display.getState() == Display.STATE_OFF;
        if (!off && pyroOwnDisplayChangeMs >= 0 && now - pyroOwnDisplayChangeMs < ca.pyrovision.tv.stream.DecoderCrash.DISPLAY_WINDOW_MS) {
            return;
        }
        pyroDisplayEventMs = now;
        pyroDisplayOff = off;
    }

    private boolean pyroDisplayOffNow() {
        try {
            Display display = getDisplay();
            return display == null || !display.isValid() || display.getState() == Display.STATE_OFF;
        } catch (RuntimeException e) {
            return false;
        }
    }

    private WifiManager.WifiLock highPerfWifiLock;
    private WifiManager.WifiLock lowLatencyWifiLock;

    private boolean connectedToUsbDriverService = false;
    private ServiceConnection usbDriverServiceConnection = new ServiceConnection() {
        @Override
        public void onServiceConnected(ComponentName componentName, IBinder iBinder) {
            UsbDriverService.UsbDriverBinder binder = (UsbDriverService.UsbDriverBinder) iBinder;
            binder.setListener(controllerHandler);
            binder.setStateListener(Game.this);
            binder.start();
            connectedToUsbDriverService = true;
        }

        @Override
        public void onServiceDisconnected(ComponentName componentName) {
            connectedToUsbDriverService = false;
        }
    };

    public static final String EXTRA_HOST = "Host";
    public static final String EXTRA_PORT = "Port";
    public static final String EXTRA_HTTPS_PORT = "HttpsPort";
    public static final String EXTRA_APP_NAME = "AppName";
    public static final String EXTRA_APP_ID = "AppId";
    public static final String EXTRA_UNIQUEID = "UniqueId";
    public static final String EXTRA_PC_UUID = "UUID";
    public static final String EXTRA_PC_NAME = "PcName";
    public static final String EXTRA_APP_HDR = "HDR";
    public static final String EXTRA_SERVER_CERT = "ServerCert";

    @Override
    protected void attachBaseContext(Context base) {
        UiHelper.applyTvScale(this, base);
        super.attachBaseContext(base);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        ca.pyrovision.tv.pyrowave.PyroProbe.streamStarts();

        UiHelper.setLocale(this);

        requestWindowFeature(Window.FEATURE_NO_TITLE);

        getWindow().addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);

        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_LAYOUT_STABLE |
                        View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION |
                        View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);

        getWindow().addFlags(WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN);

        getWindow().getDecorView().setOnSystemUiVisibilityChangeListener(this);

        setVolumeControlStream(AudioManager.STREAM_MUSIC);

        setContentView(R.layout.activity_game);

        pyroTv = ca.pyrovision.tv.stream.TvOutput.decide(this,
                getIntent().getBooleanExtra(ca.pyrovision.tv.PyroStream.EXTRA_TV_LOST, false));
        if (pyroTv.external) {
            pyroShowOnTv();
        }

        pyroRecoveredFrom = ca.pyrovision.tv.PyroStream.recovery(getIntent());
        if (pyroRecoveredFrom != null) {
            pyroRecoveryCode = getIntent().getIntExtra(ca.pyrovision.tv.PyroStream.EXTRA_RECOVERY_CODE,
                    ca.pyrovision.tv.stream.StreamEnd.LOST_CONNECTION);
        }

        spinner = SpinnerDialog.displayDialog(this,
                getString(pyroRecoveredFrom != null ? R.string.pyro_recovery_title : R.string.conn_establishing_title),
                getString(pyroRecoveredFrom != null ? R.string.pyro_recovery_msg : R.string.conn_establishing_msg), true);

        prefConfig = PreferenceConfiguration.readPreferences(this);
        tombstonePrefs = Game.this.getSharedPreferences(UiHelper.DECODER_TOMBSTONE_PREFS, 0);

        pyroNetPin = ca.pyrovision.tv.stream.NetBinding.pin();
        pyroSession = ca.pyrovision.tv.stream.SessionSettings.apply(this, prefConfig, getIntent(),
                pyroTvScreen != null ? pyroTv : null);
        pyroStreamNet = pyroSession.streamNetwork;
        if (pyroTvScreen != null) {
            pyroAdaptPrefsForTv();
        }
        pyroBadgeAlways = prefConfig.enablePerfOverlay;
        prefConfig.enablePerfOverlay = true;

        setPreferredOrientationForCurrentDisplay();

        if (prefConfig.stretchVideo || shouldIgnoreInsetsForResolution(prefConfig.width, prefConfig.height)) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                getWindow().getAttributes().layoutInDisplayCutoutMode =
                        WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
            }
            else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                getWindow().getAttributes().layoutInDisplayCutoutMode =
                        WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES;
            }
        }

        streamView = findViewById(R.id.surfaceView);
        streamView.setOnGenericMotionListener(this);
        streamView.setOnKeyListener(this);
        streamView.setInputCallbacks(this);

        View backgroundTouchView = findViewById(R.id.backgroundTouchView);
        backgroundTouchView.setOnTouchListener(this);

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            streamView.requestUnbufferedDispatch(
                    InputDevice.SOURCE_CLASS_BUTTON |
                    InputDevice.SOURCE_CLASS_JOYSTICK |
                    InputDevice.SOURCE_CLASS_POINTER |
                    InputDevice.SOURCE_CLASS_POSITION |
                    InputDevice.SOURCE_CLASS_TRACKBALL
            );
            backgroundTouchView.requestUnbufferedDispatch(
                    InputDevice.SOURCE_CLASS_BUTTON |
                    InputDevice.SOURCE_CLASS_JOYSTICK |
                    InputDevice.SOURCE_CLASS_POINTER |
                    InputDevice.SOURCE_CLASS_POSITION |
                    InputDevice.SOURCE_CLASS_TRACKBALL
            );
        }

        performanceOverlayView = findViewById(R.id.performanceOverlay);

        inputCaptureProvider = InputCaptureManager.getInputCaptureProvider(this, this);

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            streamView.setOnCapturedPointerListener(new View.OnCapturedPointerListener() {
                @Override
                public boolean onCapturedPointer(View view, MotionEvent motionEvent) {
                    return handleMotionEvent(view, motionEvent);
                }
            });
        }

        ConnectivityManager connMgr = (ConnectivityManager) getSystemService(Context.CONNECTIVITY_SERVICE);
        if (connMgr.isActiveNetworkMetered()) {
            displayTransientMessage(getResources().getString(R.string.conn_metered));
        }

        WifiManager wifiMgr = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
        try {
            highPerfWifiLock = wifiMgr.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "Moonlight High Perf Lock");
            highPerfWifiLock.setReferenceCounted(false);
            highPerfWifiLock.acquire();

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                lowLatencyWifiLock = wifiMgr.createWifiLock(WifiManager.WIFI_MODE_FULL_LOW_LATENCY, "Moonlight Low Latency Lock");
                lowLatencyWifiLock.setReferenceCounted(false);
                lowLatencyWifiLock.acquire();
            }
        } catch (SecurityException e) {
            e.printStackTrace();
        }

        appName = Game.this.getIntent().getStringExtra(EXTRA_APP_NAME);
        pcName = Game.this.getIntent().getStringExtra(EXTRA_PC_NAME);

        String host = Game.this.getIntent().getStringExtra(EXTRA_HOST);
        int port = Game.this.getIntent().getIntExtra(EXTRA_PORT, NvHTTP.DEFAULT_HTTP_PORT);
        int httpsPort = Game.this.getIntent().getIntExtra(EXTRA_HTTPS_PORT, 0);
        int appId = Game.this.getIntent().getIntExtra(EXTRA_APP_ID, StreamConfiguration.INVALID_APP_ID);
        String uniqueId = Game.this.getIntent().getStringExtra(EXTRA_UNIQUEID);
        boolean appSupportsHdr = Game.this.getIntent().getBooleanExtra(EXTRA_APP_HDR, false);
        byte[] derCertData = Game.this.getIntent().getByteArrayExtra(EXTRA_SERVER_CERT);

        app = new NvApp(appName != null ? appName : "app", appId, appSupportsHdr);

        X509Certificate serverCert = null;
        try {
            if (derCertData != null) {
                serverCert = (X509Certificate) CertificateFactory.getInstance("X.509")
                        .generateCertificate(new ByteArrayInputStream(derCertData));
            }
        } catch (CertificateException e) {
            e.printStackTrace();
        }

        if (appId == StreamConfiguration.INVALID_APP_ID) {
            finish();
            return;
        }

        GlPreferences glPrefs = GlPreferences.readPreferences(this);
        MediaCodecHelper.initialize(this, glPrefs.glRenderer);

        boolean willStreamHdr = false;
        if (prefConfig.enableHdr) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                willStreamHdr = pyroDisplayHdr10();

                if (!willStreamHdr) {
                    pyroNotice(getString(R.string.stream_no_hdr_device));
                }
            }
            else {
                pyroNotice(getString(R.string.stream_no_hdr_android));
            }
        }

        performanceOverlayView.setVisibility(View.GONE);
        String pyroKind = getIntent().getStringExtra(ca.pyrovision.tv.PyroStream.EXTRA_SOURCE_KIND);
        String pyroId = getIntent().getStringExtra(ca.pyrovision.tv.PyroStream.EXTRA_SOURCE_ID);
        pyroOverlay = new ca.pyrovision.tv.stream.StreamOverlay(this, pyroHost,
                (FrameLayout) findViewById(android.R.id.content), pyroSession,
                prefConfig.width, prefConfig.height, prefConfig.bitrate, pyroBadgeAlways,
                pyroKind != null && pyroId != null ? new ca.pyrovision.tv.link.LinkModels.SourceRef(pyroKind, pyroId) : null,
                getIntent().getStringExtra(ca.pyrovision.tv.PyroStream.EXTRA_SOURCE_NAME),
                pyroLinkedStream());
        try {
            boolean pyroRestarted = getIntent().getBooleanExtra(ca.pyrovision.tv.PyroStream.EXTRA_RESTARTED, false);
            pyroReport = ca.pyrovision.tv.report.ReportRecorder.begin(pyroRestarted);
            if (!pyroRestarted) new ca.pyrovision.tv.report.ReportStore(getNoBackupFilesDir()).streamStarted();
            pyroOverlay.setReportRecorder(pyroReport,
                    getIntent().hasExtra(ca.pyrovision.tv.PyroStream.EXTRA_RECOVERY_SINCE));
        } catch (Throwable e) {
            if (e instanceof VirtualMachineError) throw (VirtualMachineError) e;
            LimeLog.warning("Pyrovision: stream report off: " + e);
            if (pyroReport != null) pyroReport.fail();
        }
        if (ca.pyrovision.tv.ui.TouchUi.streamMenuButton(ca.pyrovision.tv.ui.TouchUi.touchOnly(this),
                pyroTvScreen != null)) {
            pyroOverlay.showMenuButton();
        }
        for (CharSequence n : pyroEarlyNotices) {
            pyroOverlay.cards().notice(n);
        }
        pyroEarlyNotices.clear();

        final ca.pyrovision.tv.pyrowave.CodecPlanner.Plan pyroPlan = pyroSession.codecPlan;
        if (pyroPlan.pyrowave() && willStreamHdr) {
            LimeLog.info("Pyrovision: PyroWave streams are SDR; HDR is off for this stream");
            willStreamHdr = false;
        }
        pyroTelevision = getPackageManager().hasSystemFeature(PackageManager.FEATURE_LEANBACK)
                || getPackageManager().hasSystemFeature(PackageManager.FEATURE_TELEVISION);
        ((android.hardware.display.DisplayManager) getSystemService(Context.DISPLAY_SERVICE))
                .registerDisplayListener(pyroDisplayListener, null);
        CrashListener crashListener =
                new CrashListener() {
                    @Override
                    public void notifyCrash(Exception e) {
                        ca.pyrovision.tv.stream.DecoderCrash.Verdict verdict = ca.pyrovision.tv.stream.DecoderCrash.classify(
                                pyroStreamEnding, pyroTelevision, android.os.SystemClock.uptimeMillis(),
                                pyroDisplayEventMs, pyroDisplayOff || pyroDisplayOffNow());
                        if (verdict != ca.pyrovision.tv.stream.DecoderCrash.Verdict.COUNT) {
                            LimeLog.warning("Pyrovision: decoder failure not counted as a crash (" + verdict + "): " + e);
                            return;
                        }

                        synchronized (tombstonePrefs) {
                            if (pyroCrashCounted) {
                                return;
                            }
                            pyroCrashCounted = true;
                        }

                        tombstonePrefs.edit().putInt("CrashCount", tombstonePrefs.getInt("CrashCount", 0) + 1).commit();
                        reportedCrash = true;
                    }

                    @Override
                    public void notifyRecoveries(Exception e) {
                        ca.pyrovision.tv.stream.DecoderCrash.Verdict verdict = ca.pyrovision.tv.stream.DecoderCrash.classify(
                                pyroStreamEnding, pyroTelevision, android.os.SystemClock.uptimeMillis(),
                                pyroDisplayEventMs, pyroDisplayOff || pyroDisplayOffNow());
                        if (verdict != ca.pyrovision.tv.stream.DecoderCrash.Verdict.COUNT) {
                            LimeLog.warning("Pyrovision: decoder recoveries not counted as a crash (" + verdict + "): " + e);
                            return;
                        }
                        synchronized (tombstonePrefs) {
                            if (pyroCrashCounted) {
                                return;
                            }
                            pyroCrashCounted = true;
                        }
                        LimeLog.warning("Pyrovision: counted as a decoder crash: " + e);
                        tombstonePrefs.edit().putInt("CrashCount", tombstonePrefs.getInt("CrashCount", 0) + 1).apply();
                        reportedCrash = true;
                    }
                };
        if (pyroPlan.pyrowave()) {
            decoderRenderer = new ca.pyrovision.tv.pyrowave.PyroDecoderRenderer(this, prefConfig, crashListener,
                    tombstonePrefs.getInt("CrashCount", 0), connMgr.isActiveNetworkMetered(), willStreamHdr,
                    glPrefs.glRenderer, this, pyroPlan);
        } else {
            decoderRenderer = new MediaCodecDecoderRenderer(this, prefConfig, crashListener,
                    tombstonePrefs.getInt("CrashCount", 0), connMgr.isActiveNetworkMetered(), willStreamHdr,
                    glPrefs.glRenderer, this);
        }
        if (ca.pyrovision.tv.stream.TraceSession.enabled(this)) {
            pyroTrace = ca.pyrovision.tv.stream.TraceSession.start(this, decoderRenderer, pyroLinkedStream());
        }

        if (willStreamHdr && !decoderRenderer.isHevcMain10Hdr10Supported() && !decoderRenderer.isAv1Main10Supported()) {
            willStreamHdr = false;
            pyroNotice(getString(R.string.stream_no_hdr_decoder));
        }

        if (prefConfig.videoFormat == PreferenceConfiguration.FormatOption.FORCE_HEVC && !decoderRenderer.isHevcSupported()) {
            pyroNotice(getString(R.string.stream_no_hevc));
        }

        if (prefConfig.videoFormat == PreferenceConfiguration.FormatOption.FORCE_AV1 && !decoderRenderer.isAv1Supported()) {
            pyroNotice(getString(R.string.stream_no_av1));
        }

        int supportedVideoFormats = MoonBridge.VIDEO_FORMAT_H264;
        if (decoderRenderer.isHevcSupported()) {
            supportedVideoFormats |= MoonBridge.VIDEO_FORMAT_H265;
            if (willStreamHdr && decoderRenderer.isHevcMain10Hdr10Supported()) {
                supportedVideoFormats |= MoonBridge.VIDEO_FORMAT_H265_MAIN10;
            }
        }
        if (decoderRenderer.isAv1Supported()) {
            supportedVideoFormats |= MoonBridge.VIDEO_FORMAT_AV1_MAIN8;
            if (willStreamHdr && decoderRenderer.isAv1Main10Supported()) {
                supportedVideoFormats |= MoonBridge.VIDEO_FORMAT_AV1_MAIN10;
            }
        }

        supportedVideoFormats = ca.pyrovision.tv.pyrowave.CodecPlanner.withPlannedFormats(pyroPlan, supportedVideoFormats);

        int gamepadMask = ControllerHandler.getAttachedControllerMask(this);
        if (!prefConfig.multiController) {
            gamepadMask = 1;
        }
        if (prefConfig.onscreenController) {
            gamepadMask |= 1;
        }

        pyroApplyHighFrameRate(pyroPlan.pyrowave());
        pyroNotice(pyroSession.startNotice(this));

        float displayRefreshRate = prepareDisplayForRendering();
        LimeLog.info("Display refresh rate: "+displayRefreshRate);

        int roundedRefreshRate = Math.round(displayRefreshRate);
        int chosenFrameRate = prefConfig.fps;
        if (prefConfig.framePacing == PreferenceConfiguration.FRAME_PACING_CAP_FPS) {
            if (prefConfig.fps >= roundedRefreshRate) {
                if (prefConfig.fps > roundedRefreshRate + 3) {
                    prefConfig.framePacing = PreferenceConfiguration.FRAME_PACING_BALANCED;
                    LimeLog.info("Using drop mode for FPS > Hz");
                } else if (roundedRefreshRate <= 49) {
                    prefConfig.framePacing = PreferenceConfiguration.FRAME_PACING_BALANCED;
                    LimeLog.info("Bogus refresh rate: " + roundedRefreshRate);
                }
                else {
                    chosenFrameRate = roundedRefreshRate - 1;
                    LimeLog.info("Adjusting FPS target for screen to " + chosenFrameRate);
                }
            }
        }

        boolean decoderNudge = decoderRenderer.wantsDecoderNudge();
        if (decoderNudge) {
            LimeLog.info("Pyrovision: asking for decoder nudges");
        }

        MoonBridge.AudioConfiguration audioConfig = prefConfig.audioConfiguration;
        if (prefConfig.surroundMode != SurroundRoute.Mode.PCM_ONLY
                && audioConfig.channelCount >= SurroundRoute.AC3_CHANNELS) {
            SurroundRoute.Route route = SurroundProbe.read(48000, Ac3Encoder.available(),
                    prefConfig.surroundMode == SurroundRoute.Mode.AUTOMATIC);
            SurroundRoute.Decision d = SurroundRoute.decide(prefConfig.surroundMode, audioConfig.channelCount, route);
            LimeLog.info("Pyrovision: surround: " + d);
            pyroSurroundAc3 = d.output == SurroundRoute.Output.AC3;
            if (SurroundRoute.hostChannels(d, audioConfig.channelCount) != audioConfig.channelCount) {
                audioConfig = MoonBridge.AUDIO_CONFIGURATION_51_SURROUND;
            }
        }

        StreamConfiguration config = new StreamConfiguration.Builder()
                .setResolution(prefConfig.width, prefConfig.height)
                .setLaunchRefreshRate(prefConfig.fps)
                .setRefreshRate(chosenFrameRate)
                .setApp(app)
                .setBitrate(prefConfig.bitrate)
                .setEnableSops(prefConfig.enableSops)
                .enableLocalAudioPlayback(prefConfig.playHostAudio)
                .setMaxPacketSize(1392)
                .setRemoteConfiguration(StreamConfiguration.STREAM_CFG_AUTO)
                .setSupportedVideoFormats(supportedVideoFormats)
                .setAttachedGamepadMask(gamepadMask)
                .setClientRefreshRateX100((int)(displayRefreshRate * 100))
                .setAudioConfiguration(audioConfig)
                .setColorSpace(decoderRenderer.getPreferredColorSpace())
                .setColorRange(decoderRenderer.getPreferredColorRange())
                .setPersistGamepadsAfterDisconnect(!prefConfig.multiController)
                .setPyroWaveAnnouncements(pyroPlan.linkClaimMbps, pyroPlan.paceMbps)
                .setDecoderNudge(decoderNudge)
                .setLinkAnnouncement(pyroSession.announcedLinkMbps)
                .setRouteAnnouncement(pyroSession.announcedRoute)
                .setShowPcMonitor(pyroLaunchShowsMonitor())
                .build();

        conn = new NvConnection(getApplicationContext(),
                new ComputerDetails.AddressTuple(host, port),
                httpsPort, uniqueId, config,
                PlatformBinding.getCryptoProvider(this), serverCert);
        conn.setResumeOnly(pyroRecoveredFrom != null);
        controllerHandler = new ControllerHandler(this, conn, this, prefConfig);
        keyboardTranslator = new KeyboardTranslator();
        controllerHandler.setPadKeys(pyroPadKeys, pyroPadKeysGame);

        InputManager inputManager = (InputManager) getSystemService(Context.INPUT_SERVICE);
        inputManager.registerInputDeviceListener(keyboardTranslator, null);
        inputManager.registerInputDeviceListener(pyroStickDevices, null);

        for (int i = 0; i < touchContextMap.length; i++) {
            if (!prefConfig.touchscreenTrackpad) {
                touchContextMap[i] = new AbsoluteTouchContext(conn, i, streamView);
            }
            else {
                touchContextMap[i] = new RelativeTouchContext(conn, i,
                        REFERENCE_HORIZ_RES, REFERENCE_VERT_RES,
                        streamView, prefConfig);
            }
        }

        if (prefConfig.onscreenController) {
            virtualController = new VirtualController(controllerHandler,
                    (FrameLayout)streamView.getParent(),
                    this);
            virtualController.refreshLayout();
            virtualController.show();
        }

        if (prefConfig.usbDriver) {
            bindService(new Intent(this, UsbDriverService.class),
                    usbDriverServiceConnection, Service.BIND_AUTO_CREATE);
        }

        if (!decoderRenderer.isAvcSupported()) {
            if (spinner != null) {
                spinner.dismiss();
                spinner = null;
            }

            Dialog.displayDialog(this, getResources().getString(R.string.conn_error_title),
                    getString(R.string.conn_error_no_h264), true);
            return;
        }

        pyroRenderView().getHolder().addCallback(this);
    }

    private void setPreferredOrientationForCurrentDisplay() {
        Display display = getWindowManager().getDefaultDisplay();

        if (PreferenceConfiguration.isSquarishScreen(display)) {
            int desiredOrientation = Configuration.ORIENTATION_UNDEFINED;

            if (prefConfig.onscreenController) {
                desiredOrientation = Configuration.ORIENTATION_LANDSCAPE;
            }

            if (PreferenceConfiguration.isNativeResolution(prefConfig.width, prefConfig.height)) {
                if (prefConfig.width > prefConfig.height) {
                    desiredOrientation = Configuration.ORIENTATION_LANDSCAPE;
                }
                else {
                    desiredOrientation = Configuration.ORIENTATION_PORTRAIT;
                }
            }

            if (desiredOrientation == Configuration.ORIENTATION_LANDSCAPE) {
                setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_USER_LANDSCAPE);
            }
            else if (desiredOrientation == Configuration.ORIENTATION_PORTRAIT) {
                setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_USER_PORTRAIT);
            }
            else {
                setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_FULL_USER);
            }
        }
        else {
            setRequestedOrientation(ActivityInfo.SCREEN_ORIENTATION_USER_LANDSCAPE);
        }
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);

        setPreferredOrientationForCurrentDisplay();

        if (virtualController != null) {
            virtualController.refreshLayout();
            if (pyroHeld.captured()) {
                virtualController.hide();
            }
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            if (isInPictureInPictureMode()) {
                isHidingOverlays = true;

                if (virtualController != null) {
                    virtualController.hide();
                }
                if (pyroOverlay != null) {
                    pyroOverlay.setPictureInPicture(true);
                }

                performanceOverlayView.setVisibility(View.GONE);

                controllerHandler.disableSensors();

                UiHelper.notifyStreamEnteringPiP(this);
            }
            else {
                isHidingOverlays = false;

                if (virtualController != null && !pyroHeld.captured()) {
                    virtualController.show();
                }
                if (pyroOverlay != null) {
                    pyroOverlay.setPictureInPicture(false);
                }

                controllerHandler.enableSensors();

                UiHelper.notifyStreamExitingPiP(this);
            }
        }
    }

    @TargetApi(Build.VERSION_CODES.O)
    private PictureInPictureParams getPictureInPictureParams(boolean autoEnter) {
        PictureInPictureParams.Builder builder =
                new PictureInPictureParams.Builder()
                        .setAspectRatio(new Rational(prefConfig.width, prefConfig.height))
                        .setSourceRectHint(new Rect(
                                streamView.getLeft(), streamView.getTop(),
                                streamView.getRight(), streamView.getBottom()));

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setAutoEnterEnabled(autoEnter);
            builder.setSeamlessResizeEnabled(true);
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (appName != null) {
                builder.setTitle(appName);
                if (pcName != null) {
                    builder.setSubtitle(pcName);
                }
            }
            else if (pcName != null) {
                builder.setTitle(pcName);
            }
        }

        return builder.build();
    }

    private void updatePipAutoEnter() {
        if (!prefConfig.enablePip) {
            return;
        }

        boolean autoEnter = connected && suppressPipRefCount == 0;

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            setPictureInPictureParams(getPictureInPictureParams(autoEnter));
        }
        else {
            autoEnterPip = autoEnter;
        }
    }

    public void setMetaKeyCaptureState(boolean enabled) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA && Build.VERSION.SDK_INT_FULL >= Build.VERSION_CODES_FULL.BAKLAVA_1) {
            WindowManager.LayoutParams windowLayoutParams = getWindow().getAttributes();
            windowLayoutParams.setKeyboardCaptureEnabled(enabled);
            getWindow().setAttributes(windowLayoutParams);
        }
        else {
            try {
                Class<?> semWindowManager = Class.forName("com.samsung.android.view.SemWindowManager");
                Method getInstanceMethod = semWindowManager.getMethod("getInstance");
                Object manager = getInstanceMethod.invoke(null);

                if (manager != null) {
                    Class<?>[] parameterTypes = new Class<?>[2];
                    parameterTypes[0] = ComponentName.class;
                    parameterTypes[1] = boolean.class;
                    Method requestMetaKeyEventMethod = semWindowManager.getDeclaredMethod("requestMetaKeyEvent", parameterTypes);
                    requestMetaKeyEventMethod.invoke(manager, this.getComponentName(), enabled);
                }
                else {
                    LimeLog.warning("SemWindowManager.getInstance() returned null");
                }
            } catch (ClassNotFoundException ignored) {
            } catch (NoSuchMethodException e) {
                e.printStackTrace();
            } catch (InvocationTargetException e) {
                e.printStackTrace();
            } catch (IllegalAccessException e) {
                e.printStackTrace();
            }
        }
    }

    @Override
    public void onUserLeaveHint() {
        super.onUserLeaveHint();

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && Build.VERSION.SDK_INT < Build.VERSION_CODES.R) {
            if (autoEnterPip) {
                try {
                    enterPictureInPictureMode(getPictureInPictureParams(false));
                } catch (Exception e) {
                    e.printStackTrace();
                }
            }
        }
    }

    @Override
    @TargetApi(Build.VERSION_CODES.R)
    public boolean onPictureInPictureRequested() {
        if (autoEnterPip && Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            enterPictureInPictureMode(getPictureInPictureParams(false));
        }
        return true;
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);

        keyCombo.clear();
        if (!hasFocus) {
            pyroDpadEcho.reset();
        }

        pyroFocusLost = !hasFocus && connected;
        pyroApplyCapture();

        inputCaptureProvider.onWindowFocusChanged(hasFocus);
    }

    private boolean isRefreshRateEqualMatch(float refreshRate) {
        return refreshRate >= prefConfig.fps &&
                refreshRate <= prefConfig.fps + 3;
    }

    private static boolean isExactRefreshRate(float refreshRate) {
        return Math.abs(refreshRate - Math.round(refreshRate)) < 0.02f;
    }

    private boolean isRefreshRateGoodMatch(float refreshRate) {
        return refreshRate >= prefConfig.fps &&
                Math.round(refreshRate) % prefConfig.fps <= 3;
    }

    private boolean shouldIgnoreInsetsForResolution(int width, int height) {
        if (!PreferenceConfiguration.isNativeResolution(width, height)) {
            return false;
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            Display display = getWindowManager().getDefaultDisplay();
            for (Display.Mode candidate : display.getSupportedModes()) {
                if ((width == candidate.getPhysicalWidth() && height == candidate.getPhysicalHeight()) ||
                        (height == candidate.getPhysicalWidth() && width == candidate.getPhysicalHeight())) {
                    return true;
                }
            }
        }

        return false;
    }

    private boolean mayReduceRefreshRate() {
        return prefConfig.framePacing == PreferenceConfiguration.FRAME_PACING_CAP_FPS ||
                prefConfig.framePacing == PreferenceConfiguration.FRAME_PACING_MAX_SMOOTHNESS ||
                (prefConfig.framePacing == PreferenceConfiguration.FRAME_PACING_BALANCED && prefConfig.reduceRefreshRate);
    }

    private float prepareDisplayForRendering() {
        if (pyroTvScreen != null) {
            return pyroPrepareTvForRendering();
        }
        Display display = getWindowManager().getDefaultDisplay();
        WindowManager.LayoutParams windowLayoutParams = getWindow().getAttributes();
        float displayRefreshRate;

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            Display.Mode bestMode = display.getMode();
            boolean isNativeResolutionStream = PreferenceConfiguration.isNativeResolution(prefConfig.width, prefConfig.height);
            boolean refreshRateIsGood = isRefreshRateGoodMatch(bestMode.getRefreshRate());
            boolean refreshRateIsEqual = isRefreshRateEqualMatch(bestMode.getRefreshRate());

            LimeLog.info("Current display mode: "+bestMode.getPhysicalWidth()+"x"+
                    bestMode.getPhysicalHeight()+"x"+bestMode.getRefreshRate());

            for (Display.Mode candidate : display.getSupportedModes()) {
                boolean refreshRateReduced = candidate.getRefreshRate() < bestMode.getRefreshRate();
                boolean resolutionReduced = candidate.getPhysicalWidth() < bestMode.getPhysicalWidth() ||
                        candidate.getPhysicalHeight() < bestMode.getPhysicalHeight();
                boolean resolutionFitsStream = candidate.getPhysicalWidth() >= prefConfig.width &&
                        candidate.getPhysicalHeight() >= prefConfig.height;

                LimeLog.info("Examining display mode: "+candidate.getPhysicalWidth()+"x"+
                        candidate.getPhysicalHeight()+"x"+candidate.getRefreshRate());

                if (candidate.getPhysicalWidth() > 4096 && prefConfig.width <= 4096) {
                    continue;
                }

                if (prefConfig.width < 3840 && prefConfig.fps <= 60 && !isNativeResolutionStream) {
                    if (display.getMode().getPhysicalWidth() != candidate.getPhysicalWidth() ||
                            display.getMode().getPhysicalHeight() != candidate.getPhysicalHeight()) {
                        continue;
                    }
                }

                if (resolutionReduced && !(prefConfig.fps > 60 && resolutionFitsStream)) {
                    continue;
                }

                if (mayReduceRefreshRate() && refreshRateIsEqual && !isRefreshRateEqualMatch(candidate.getRefreshRate())) {
                    continue;
                }
                else if (refreshRateIsGood) {
                    if (!isRefreshRateGoodMatch(candidate.getRefreshRate())) {
                        continue;
                    }

                    if (mayReduceRefreshRate()) {
                        if (candidate.getRefreshRate() > bestMode.getRefreshRate()) {
                            continue;
                        }
                    }
                    else {
                        if (refreshRateReduced) {
                            continue;
                        }
                    }
                }
                else if (!isRefreshRateGoodMatch(candidate.getRefreshRate())) {
                    if (refreshRateReduced) {
                        continue;
                    }
                } else {
                }

                bestMode = candidate;
                refreshRateIsGood = isRefreshRateGoodMatch(candidate.getRefreshRate());
                refreshRateIsEqual = isRefreshRateEqualMatch(candidate.getRefreshRate());
            }

            if (!isExactRefreshRate(bestMode.getRefreshRate())) {
                for (Display.Mode candidate : display.getSupportedModes()) {
                    if (candidate.getPhysicalWidth() == bestMode.getPhysicalWidth() &&
                            candidate.getPhysicalHeight() == bestMode.getPhysicalHeight() &&
                            isExactRefreshRate(candidate.getRefreshRate()) &&
                            isRefreshRateGoodMatch(candidate.getRefreshRate()) &&
                            (!isRefreshRateGoodMatch(bestMode.getRefreshRate()) ||
                             Math.round(candidate.getRefreshRate()) == Math.round(bestMode.getRefreshRate()) ||
                             Math.round(candidate.getRefreshRate()) == prefConfig.fps)) {
                        LimeLog.info("Pyrovision: preferring exact "+candidate.getRefreshRate()+
                                " Hz over "+bestMode.getRefreshRate()+" Hz");
                        bestMode = candidate;
                        break;
                    }
                }
            }

            {
                java.util.List<ca.pyrovision.tv.stream.DisplayModes.Mode> offered = new java.util.ArrayList<>();
                ca.pyrovision.tv.stream.DisplayModes.Mode chosenMode = null;
                for (Display.Mode m : display.getSupportedModes()) {
                    ca.pyrovision.tv.stream.DisplayModes.Mode dm = new ca.pyrovision.tv.stream.DisplayModes.Mode(
                            m.getModeId(), m.getPhysicalWidth(), m.getPhysicalHeight(), m.getRefreshRate());
                    offered.add(dm);
                    if (m.getModeId() == bestMode.getModeId()) chosenMode = dm;
                }
                ca.pyrovision.tv.stream.DisplayModes.Mode pick = ca.pyrovision.tv.stream.DisplayModes.prefer120(
                        offered, chosenMode, prefConfig.fps, mayReduceRefreshRate());
                if (pick != null && pick != chosenMode) {
                    for (Display.Mode m : display.getSupportedModes()) {
                        if (m.getModeId() == pick.id) bestMode = m;
                    }
                    LimeLog.info("Pyrovision: preferring 120 Hz " + pick + " over " + chosenMode);
                }
                if (android.preference.PreferenceManager.getDefaultSharedPreferences(this)
                        .getBoolean(ca.pyrovision.tv.stream.DisplayModes.MATCH_STREAM_KEY, false)) {
                    ca.pyrovision.tv.stream.DisplayModes.Mode match = ca.pyrovision.tv.stream.DisplayModes.matchStream(
                            offered, pick, prefConfig.width, prefConfig.height);
                    if (match != null && match != pick) {
                        for (Display.Mode m : display.getSupportedModes()) {
                            if (m.getModeId() == match.id) bestMode = m;
                        }
                        LimeLog.info("Pyrovision: TV output at the stream's resolution " + match + " instead of " + pick);
                        pick = match;
                    }
                }
                LimeLog.info("Pyrovision: display modes offered " + offered + "; chosen " + pick
                        + " for a " + prefConfig.width + "x" + prefConfig.height + "@" + prefConfig.fps
                        + " stream (pacing " + prefConfig.framePacing + ")");
            }

            LimeLog.info("Best display mode: "+bestMode.getPhysicalWidth()+"x"+
                    bestMode.getPhysicalHeight()+"x"+bestMode.getRefreshRate());

            if (display.getMode().getModeId() != bestMode.getModeId()) {
                if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S ||
                        display.getMode().getPhysicalWidth() != bestMode.getPhysicalWidth() ||
                        display.getMode().getPhysicalHeight() != bestMode.getPhysicalHeight()) {
                    pyroOwnDisplayChangeMs = android.os.SystemClock.uptimeMillis();
                    windowLayoutParams.preferredDisplayModeId = bestMode.getModeId();
                    getWindow().setAttributes(windowLayoutParams);
                }
                else {
                    LimeLog.info("Using setFrameRate() instead of preferredDisplayModeId due to matching resolution");
                }
            }
            else {
                LimeLog.info("Current display mode is already the best display mode");
            }

            displayRefreshRate = bestMode.getRefreshRate();
        }
        else {
            float bestRefreshRate = display.getRefreshRate();
            for (float candidate : display.getSupportedRefreshRates()) {
                LimeLog.info("Examining refresh rate: "+candidate);

                if (candidate > bestRefreshRate) {
                    if (prefConfig.fps <= 60) {
                        if (candidate >= 63) {
                            continue;
                        }
                    }

                    bestRefreshRate = candidate;
                }
            }

            LimeLog.info("Selected refresh rate: "+bestRefreshRate);
            windowLayoutParams.preferredRefreshRate = bestRefreshRate;
            displayRefreshRate = bestRefreshRate;

            getWindow().setAttributes(windowLayoutParams);
        }

        if (prefConfig.stretchVideo) {
            streamView.getHolder().setFixedSize(prefConfig.width, prefConfig.height);
        }
        else {
            streamView.setDesiredAspectRatio((double)prefConfig.width / (double)prefConfig.height);
        }

        desiredRefreshRate = displayRefreshRate;

        if (getPackageManager().hasSystemFeature(PackageManager.FEATURE_TELEVISION) ||
                getPackageManager().hasSystemFeature(PackageManager.FEATURE_LEANBACK)) {
            return displayRefreshRate;
        }
        else {
            return Math.min(getWindowManager().getDefaultDisplay().getRefreshRate(), displayRefreshRate);
        }
    }

    @SuppressLint("InlinedApi")
    private final Runnable hideSystemUi = new Runnable() {
            @Override
            public void run() {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInMultiWindowMode()) {
                    Game.this.getWindow().getDecorView().setSystemUiVisibility(
                            View.SYSTEM_UI_FLAG_LAYOUT_STABLE);
                }
                else {
                    Game.this.getWindow().getDecorView().setSystemUiVisibility(
                            View.SYSTEM_UI_FLAG_LAYOUT_STABLE |
                            View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION |
                            View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN |
                            View.SYSTEM_UI_FLAG_HIDE_NAVIGATION |
                            View.SYSTEM_UI_FLAG_FULLSCREEN |
                            View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
                }
            }
    };

    private void hideSystemUi(int delay) {
        Handler h = getWindow().getDecorView().getHandler();
        if (h != null) {
            h.removeCallbacks(hideSystemUi);
            h.postDelayed(hideSystemUi, delay);
        }
    }

    @Override
    @TargetApi(Build.VERSION_CODES.N)
    public void onMultiWindowModeChanged(boolean isInMultiWindowMode) {
        super.onMultiWindowModeChanged(isInMultiWindowMode);

        if (isInMultiWindowMode) {
            getWindow().clearFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);
            decoderRenderer.notifyVideoBackground();
        }
        else {
            getWindow().addFlags(WindowManager.LayoutParams.FLAG_FULLSCREEN);
            decoderRenderer.notifyVideoForeground();
        }

        hideSystemUi(50);
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        ca.pyrovision.tv.pyrowave.PyroProbe.streamEnds();
        ca.pyrovision.tv.stream.NetBinding.unpin(pyroNetPin);
        pyroNetPin = null;

        ((android.hardware.display.DisplayManager) getSystemService(Context.DISPLAY_SERVICE))
                .unregisterDisplayListener(pyroDisplayListener);

        for (int i = 0; i < pyroLastStick.size(); i++) {
            pyroLastStick.valueAt(i).recycle();
        }
        pyroLastStick.clear();

        if (pyroTvScreen != null) {
            pyroTvScreen.close();
            pyroTvScreen = null;
        }

        if (pyroRestartIntent != null && pyroGpuMemoryFailed && !pyroGpuMemoryToPyroWave) {
            LimeLog.warning("Pyrovision: no reconnect, the PC is out of graphics memory");
            pyroRestartIntent = null;
            pyroFinishReport();
        }
        if (pyroRestartIntent != null) {
            pyroRestartIntent.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_PAD_KEYS_OFF,
                    pyroOverlay != null && pyroOverlay.padKeysEndHere());
            getApplicationContext().startActivity(pyroRestartIntent);
            pyroRestartIntent = null;
        }

        if (controllerHandler != null) {
            controllerHandler.destroy();
        }
        if (keyboardTranslator != null) {
            InputManager inputManager = (InputManager) getSystemService(Context.INPUT_SERVICE);
            inputManager.unregisterInputDeviceListener(keyboardTranslator);
            inputManager.unregisterInputDeviceListener(pyroStickDevices);
        }

        if (lowLatencyWifiLock != null) {
            lowLatencyWifiLock.release();
        }
        if (highPerfWifiLock != null) {
            highPerfWifiLock.release();
        }

        if (connectedToUsbDriverService) {
            unbindService(usbDriverServiceConnection);
        }

        inputCaptureProvider.destroy();
    }

    @Override
    protected void onPause() {
        if (isFinishing()) {
            if (connected && !pyroQuitRequested && !pyroLeftShared && pyroRestartIntent == null
                    && !displayedFailureDialog) {
                ca.pyrovision.tv.stream.StreamLeft.left(getIntent().getIntExtra(EXTRA_APP_ID, 0),
                        android.os.SystemClock.elapsedRealtime());
            }

            if (pyroOverlay != null) {
                pyroOverlay.saveLastSession();
            }
            pyroFinishReport();

            if (controllerHandler != null) {
                controllerHandler.stop();
            }

            setInputGrabState(false);
        }
        else if (controllerHandler != null) {
            controllerHandler.setBackground(true);
        }

        super.onPause();
    }

    @Override
    protected void onResume() {
        super.onResume();

        if (controllerHandler != null) {
            controllerHandler.setBackground(false);
        }
    }

    @Override
    protected void onStop() {
        super.onStop();

        pyroStopped = true;
        if (isFinishing() && pyroRestartIntent != null) {
            pyroCarryRecovery(pyroRestartIntent);
        }
        pyroRecoveryCancel(isFinishing() ? "the stream was left" : "the app went to the background");

        SpinnerDialog.closeDialogs(this);
        Dialog.closeDialogs();

        if (pyroOverlay != null) {
            pyroOverlay.onStop();
        }
        pyroFinishReport();

        if (virtualController != null) {
            virtualController.hide();
        }

        if (conn != null) {
            int videoFormat = decoderRenderer.getActiveVideoFormat();

            displayedFailureDialog = true;
            stopConnection();

            if (prefConfig.enableLatencyToast) {
                int averageEndToEndLat = decoderRenderer.getAverageEndToEndLatency();
                int averageDecoderLat = decoderRenderer.getAverageDecoderLatency();
                String format;
                if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_H264) != 0) {
                    format = "H.264";
                }
                else if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_H265) != 0) {
                    format = "HEVC";
                }
                else if ((videoFormat & MoonBridge.VIDEO_FORMAT_MASK_AV1) != 0) {
                    format = "AV1";
                }
                else {
                    format = null;
                }
                if (format != null && (videoFormat & MoonBridge.VIDEO_FORMAT_MASK_10BIT) != 0) {
                    format += " HDR";
                }

                String latency = null;
                if (averageEndToEndLat > 0 && averageDecoderLat > 0) {
                    latency = getString(R.string.conn_client_latency_hw, averageEndToEndLat, averageDecoderLat);
                }
                else if (averageEndToEndLat > 0) {
                    latency = getString(R.string.conn_client_latency, averageEndToEndLat);
                }
                else if (averageDecoderLat > 0) {
                    latency = getString(R.string.conn_hardware_latency, averageDecoderLat);
                }
                String message = latency == null || format == null ? latency
                        : getString(R.string.conn_latency_format, latency, format);

                if (message != null) {
                    Toast.makeText(this, message, Toast.LENGTH_LONG).show();
                }
            }

            if (!reportedCrash && tombstonePrefs.getInt("CrashCount", 0) != 0) {
                tombstonePrefs.edit()
                        .putInt("CrashCount", 0)
                        .putInt("LastNotifiedCrashCount", 0)
                        .apply();
            }
        }

        finish();
    }

    private void setInputGrabState(boolean grab) {
        if (grab) {
            inputCaptureProvider.enableCapture();

            if (cursorVisible) {
                inputCaptureProvider.showCursor();
            }
        }
        else {
            inputCaptureProvider.disableCapture();
        }

        setMetaKeyCaptureState(grab);

        grabbedInput = grab;
    }

    private final Runnable toggleGrab = new Runnable() {
        @Override
        public void run() {
            setInputGrabState(!grabbedInput);
        }
    };

    private boolean handleSpecialKeys(int androidKeyCode, boolean down) {
        boolean consumed = keyCombo.onKey(androidKeyCode, down);
        switch (keyCombo.takeFired()) {
            case KeyEvent.KEYCODE_Z:
                Handler h = getWindow().getDecorView().getHandler();
                if (h != null) {
                    h.postDelayed(toggleGrab, 250);
                }
                break;

            case KeyEvent.KEYCODE_Q:
                finish();
                break;

            case KeyEvent.KEYCODE_C:
                if (!grabbedInput) {
                    inputCaptureProvider.enableCapture();
                    grabbedInput = true;
                }
                cursorVisible = !cursorVisible;
                if (cursorVisible) {
                    inputCaptureProvider.showCursor();
                } else {
                    inputCaptureProvider.hideCursor();
                }
                break;

            default:
                break;
        }
        return consumed;
    }

    private byte getModifierState(KeyEvent event) {
        byte modifier = getModifierState();
        if (event.isShiftPressed()) {
            modifier |= KeyboardPacket.MODIFIER_SHIFT;
        }
        if (event.isCtrlPressed()) {
            modifier |= KeyboardPacket.MODIFIER_CTRL;
        }
        if (event.isAltPressed()) {
            modifier |= KeyboardPacket.MODIFIER_ALT;
        }
        if (event.isMetaPressed()) {
            modifier |= KeyboardPacket.MODIFIER_META;
        }
        return applyKeySpecificModifiers(event.getKeyCode(), modifier);
    }

    private byte getModifierState(int keyCode) {
        return applyKeySpecificModifiers(keyCode, getModifierState());
    }

    private byte applyKeySpecificModifiers(int keyCode, byte modifier) {
        if (keyCode == KeyEvent.KEYCODE_PLUS) {
            modifier |= KeyboardPacket.MODIFIER_SHIFT;
        }
        return modifier;
    }

    private byte getModifierState() {
        return (byte) keyCombo.modifiers();
    }

    @Override
    public boolean onKeyDown(int keyCode, KeyEvent event) {
        if (pyroOverlay != null && pyroOverlay.capturesInput()) {
            return true;
        }
        return handleKeyDown(event) || super.onKeyDown(keyCode, event);
    }

    @Override
    public boolean interceptKey(KeyEvent event) {
        return pyroOverlay != null && pyroOverlay.dispatchKeyPreIme(event);
    }

    @Override
    public boolean handleKeyDown(KeyEvent event) {
        if ((event.getFlags() & KeyEvent.FLAG_VIRTUAL_HARD_KEY) != 0) {
            return false;
        }

        int eventSource = event.getSource();
        if ((eventSource == InputDevice.SOURCE_MOUSE ||
                eventSource == InputDevice.SOURCE_MOUSE_RELATIVE) &&
                event.getKeyCode() == KeyEvent.KEYCODE_BACK) {

            if (!prefConfig.mouseNavButtons) {
                conn.sendMouseButtonDown(MouseButtonPacket.BUTTON_RIGHT);
                pyroHeld.mouseDown(MouseButtonPacket.BUTTON_RIGHT);
            }

            return true;
        }

        boolean handled = false;

        if (ca.pyrovision.tv.stream.TvRemote.toGamepad(ca.pyrovision.tv.stream.TvRemote.isRemote(event),
                ControllerHandler.isGameControllerDevice(event.getDevice()))) {
            handled = controllerHandler.handleButtonDown(event);
        }

        if (!handled) {
            if (handleSpecialKeys(event.getKeyCode(), true)) {
                return true;
            }

            if (!grabbedInput) {
                return false;
            }

            short translated = keyboardTranslator.translate(event.getKeyCode(), event.getDeviceId());
            if (translated == 0) {
                int unicodeChar = event.getUnicodeChar();
                if ((unicodeChar & KeyCharacterMap.COMBINING_ACCENT) == 0 && (unicodeChar & KeyCharacterMap.COMBINING_ACCENT_MASK) != 0
                        && Character.isValidCodePoint(unicodeChar)) {
                    conn.sendUtf8Text(new String(Character.toChars(unicodeChar)));
                    return true;
                }

                return false;
            }

            if (event.getRepeatCount() > 0) {
                return true;
            }

            byte kbFlags = keyboardTranslator.hasNormalizedMapping(event.getKeyCode(), event.getDeviceId()) ? 0 : MoonBridge.SS_KBE_FLAG_NON_NORMALIZED;
            conn.sendKeyboardInput(translated, KeyboardPacket.KEY_DOWN, getModifierState(event), kbFlags);
            pyroHeld.keyDown(translated, kbFlags);
        }

        return true;
    }

    @Override
    public boolean onKeyUp(int keyCode, KeyEvent event) {
        if (pyroOverlay != null && pyroOverlay.capturesInput()) {
            return true;
        }
        return handleKeyUp(event) || super.onKeyUp(keyCode, event);
    }

    @Override
    public boolean handleKeyUp(KeyEvent event) {
        if ((event.getFlags() & KeyEvent.FLAG_VIRTUAL_HARD_KEY) != 0) {
            return false;
        }

        int eventSource = event.getSource();
        if ((eventSource == InputDevice.SOURCE_MOUSE ||
                eventSource == InputDevice.SOURCE_MOUSE_RELATIVE) &&
                event.getKeyCode() == KeyEvent.KEYCODE_BACK) {

            if (!prefConfig.mouseNavButtons) {
                conn.sendMouseButtonUp(MouseButtonPacket.BUTTON_RIGHT);
                pyroHeld.mouseUp(MouseButtonPacket.BUTTON_RIGHT);
            }

            return true;
        }

        boolean handled = false;
        if (ca.pyrovision.tv.stream.TvRemote.toGamepad(ca.pyrovision.tv.stream.TvRemote.isRemote(event),
                ControllerHandler.isGameControllerDevice(event.getDevice()))) {
            handled = controllerHandler.handleButtonUp(event);
        }

        if (!handled) {
            if (handleSpecialKeys(event.getKeyCode(), false)) {
                return true;
            }

            if (!grabbedInput) {
                return false;
            }

            short translated = keyboardTranslator.translate(event.getKeyCode(), event.getDeviceId());
            if (translated == 0) {
                int unicodeChar = event.getUnicodeChar();
                return (unicodeChar & KeyCharacterMap.COMBINING_ACCENT) == 0 && (unicodeChar & KeyCharacterMap.COMBINING_ACCENT_MASK) != 0;
            }

            conn.sendKeyboardInput(translated, KeyboardPacket.KEY_UP, getModifierState(event),
                    keyboardTranslator.hasNormalizedMapping(event.getKeyCode(), event.getDeviceId()) ? 0 : MoonBridge.SS_KBE_FLAG_NON_NORMALIZED);
            pyroHeld.keyUp(translated);
        }

        return true;
    }

    @Override
    public boolean onKeyMultiple(int keyCode, int repeatCount, KeyEvent event) {
        return handleKeyMultiple(event) || super.onKeyMultiple(keyCode, repeatCount, event);
    }

    private boolean handleKeyMultiple(KeyEvent event) {
        if (event.getKeyCode() != KeyEvent.KEYCODE_UNKNOWN || event.getCharacters() == null) {
            return false;
        }

        conn.sendUtf8Text(event.getCharacters());
        return true;
    }

    private TouchContext getTouchContext(int actionIndex)
    {
        if (actionIndex < touchContextMap.length) {
            return touchContextMap[actionIndex];
        }
        else {
            return null;
        }
    }

    @Override
    public void toggleKeyboard() {
        LimeLog.info("Toggling keyboard overlay");
        InputMethodManager inputManager = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
        inputManager.toggleSoftInput(0, 0);
    }

    private byte getLiTouchTypeFromEvent(MotionEvent event) {
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
            case MotionEvent.ACTION_POINTER_DOWN:
                return MoonBridge.LI_TOUCH_EVENT_DOWN;

            case MotionEvent.ACTION_UP:
            case MotionEvent.ACTION_POINTER_UP:
                if ((event.getFlags() & MotionEvent.FLAG_CANCELED) != 0) {
                    return MoonBridge.LI_TOUCH_EVENT_CANCEL;
                }
                else {
                    return MoonBridge.LI_TOUCH_EVENT_UP;
                }

            case MotionEvent.ACTION_MOVE:
                return MoonBridge.LI_TOUCH_EVENT_MOVE;

            case MotionEvent.ACTION_CANCEL:
                return MoonBridge.LI_TOUCH_EVENT_CANCEL_ALL;

            case MotionEvent.ACTION_HOVER_ENTER:
            case MotionEvent.ACTION_HOVER_MOVE:
                return MoonBridge.LI_TOUCH_EVENT_HOVER;

            case MotionEvent.ACTION_HOVER_EXIT:
                return MoonBridge.LI_TOUCH_EVENT_HOVER_LEAVE;

            case MotionEvent.ACTION_BUTTON_PRESS:
            case MotionEvent.ACTION_BUTTON_RELEASE:
                return MoonBridge.LI_TOUCH_EVENT_BUTTON_ONLY;

            default:
               return -1;
        }
    }

    private float[] getStreamViewRelativeNormalizedXY(View view, MotionEvent event, int pointerIndex) {
        float normalizedX = event.getX(pointerIndex);
        float normalizedY = event.getY(pointerIndex);

        if (view != streamView) {
            normalizedX -= streamView.getX();
            normalizedY -= streamView.getY();
        }

        normalizedX = Math.max(normalizedX, 0.0f);
        normalizedY = Math.max(normalizedY, 0.0f);

        normalizedX = Math.min(normalizedX, streamView.getWidth());
        normalizedY = Math.min(normalizedY, streamView.getHeight());

        normalizedX /= streamView.getWidth();
        normalizedY /= streamView.getHeight();

        return new float[] { normalizedX, normalizedY };
    }

    private static float normalizeValueInRange(float value, InputDevice.MotionRange range) {
        return (value - range.getMin()) / range.getRange();
    }

    private static float getPressureOrDistance(MotionEvent event, int pointerIndex) {
        InputDevice dev = event.getDevice();
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_HOVER_ENTER:
            case MotionEvent.ACTION_HOVER_MOVE:
            case MotionEvent.ACTION_HOVER_EXIT:
                if (dev != null) {
                    InputDevice.MotionRange distanceRange = dev.getMotionRange(MotionEvent.AXIS_DISTANCE, event.getSource());
                    if (distanceRange != null) {
                        return normalizeValueInRange(event.getAxisValue(MotionEvent.AXIS_DISTANCE, pointerIndex), distanceRange);
                    }
                }
                return 0.0f;

            default:
                return event.getPressure(pointerIndex);
        }
    }

    private static short getRotationDegrees(MotionEvent event, int pointerIndex) {
        InputDevice dev = event.getDevice();
        if (dev != null) {
            if (dev.getMotionRange(MotionEvent.AXIS_ORIENTATION, event.getSource()) != null) {
                short rotationDegrees = (short) Math.toDegrees(event.getOrientation(pointerIndex));
                if (rotationDegrees < 0) {
                    rotationDegrees += 360;
                }
                return rotationDegrees;
            }
        }
        return MoonBridge.LI_ROT_UNKNOWN;
    }

    private static float[] polarToCartesian(float r, float theta) {
        return new float[] { (float)(r * Math.cos(theta)), (float)(r * Math.sin(theta)) };
    }

    private static float cartesianToR(float[] point) {
        return (float)Math.sqrt(Math.pow(point[0], 2) + Math.pow(point[1], 2));
    }

    private float[] getStreamViewNormalizedContactArea(MotionEvent event, int pointerIndex) {
        float orientation;

        if (event.getDevice() == null || event.getDevice().getMotionRange(MotionEvent.AXIS_ORIENTATION, event.getSource()) == null) {
            orientation = (float)(Math.PI / 4);
        }
        else {
            orientation = event.getOrientation(pointerIndex);
        }

        float contactAreaMajor, contactAreaMinor;
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_HOVER_ENTER:
            case MotionEvent.ACTION_HOVER_MOVE:
            case MotionEvent.ACTION_HOVER_EXIT:
                contactAreaMajor = event.getToolMajor(pointerIndex);
                contactAreaMinor = event.getToolMinor(pointerIndex);
                break;

            default:
                contactAreaMajor = event.getTouchMajor(pointerIndex);
                contactAreaMinor = event.getTouchMinor(pointerIndex);
                break;
        }

        float[] contactAreaMajorCartesian = polarToCartesian(contactAreaMajor, orientation);

        float[] contactAreaMinorCartesian = polarToCartesian(contactAreaMinor, (float)(orientation + (Math.PI / 2)));

        contactAreaMajorCartesian[0] = Math.min(Math.abs(contactAreaMajorCartesian[0]), streamView.getWidth()) / streamView.getWidth();
        contactAreaMinorCartesian[0] = Math.min(Math.abs(contactAreaMinorCartesian[0]), streamView.getWidth()) / streamView.getWidth();
        contactAreaMajorCartesian[1] = Math.min(Math.abs(contactAreaMajorCartesian[1]), streamView.getHeight()) / streamView.getHeight();
        contactAreaMinorCartesian[1] = Math.min(Math.abs(contactAreaMinorCartesian[1]), streamView.getHeight()) / streamView.getHeight();

        return new float[] { cartesianToR(contactAreaMajorCartesian), cartesianToR(contactAreaMinorCartesian) };
    }

    private boolean sendPenEventForPointer(View view, MotionEvent event, byte eventType, byte toolType, int pointerIndex) {
        byte penButtons = 0;
        if ((event.getButtonState() & MotionEvent.BUTTON_STYLUS_PRIMARY) != 0) {
            penButtons |= MoonBridge.LI_PEN_BUTTON_PRIMARY;
        }
        if ((event.getButtonState() & MotionEvent.BUTTON_STYLUS_SECONDARY) != 0) {
            penButtons |= MoonBridge.LI_PEN_BUTTON_SECONDARY;
        }

        byte tiltDegrees = MoonBridge.LI_TILT_UNKNOWN;
        InputDevice dev = event.getDevice();
        if (dev != null) {
            if (dev.getMotionRange(MotionEvent.AXIS_TILT, event.getSource()) != null) {
                tiltDegrees = (byte)Math.toDegrees(event.getAxisValue(MotionEvent.AXIS_TILT, pointerIndex));
            }
        }

        float[] normalizedCoords = getStreamViewRelativeNormalizedXY(view, event, pointerIndex);
        float[] normalizedContactArea = getStreamViewNormalizedContactArea(event, pointerIndex);
        return conn.sendPenEvent(eventType, toolType, penButtons,
                normalizedCoords[0], normalizedCoords[1],
                getPressureOrDistance(event, pointerIndex),
                normalizedContactArea[0], normalizedContactArea[1],
                getRotationDegrees(event, pointerIndex), tiltDegrees) != MoonBridge.LI_ERR_UNSUPPORTED;
    }

    private static byte convertToolTypeToStylusToolType(MotionEvent event, int pointerIndex) {
        switch (event.getToolType(pointerIndex)) {
            case MotionEvent.TOOL_TYPE_ERASER:
                return MoonBridge.LI_TOOL_TYPE_ERASER;
            case MotionEvent.TOOL_TYPE_STYLUS:
                return MoonBridge.LI_TOOL_TYPE_PEN;
            default:
                return MoonBridge.LI_TOOL_TYPE_UNKNOWN;
        }
    }

    private boolean trySendPenEvent(View view, MotionEvent event) {
        byte eventType = getLiTouchTypeFromEvent(event);
        if (eventType < 0) {
            return false;
        }

        if (event.getActionMasked() == MotionEvent.ACTION_MOVE) {
            boolean handledStylusEvent = false;
            for (int i = 0; i < event.getPointerCount(); i++) {
                byte toolType = convertToolTypeToStylusToolType(event, i);
                if (toolType == MoonBridge.LI_TOOL_TYPE_UNKNOWN) {
                    continue;
                }
                else {
                    handledStylusEvent = true;
                }

                if (!sendPenEventForPointer(view, event, eventType, toolType, i)) {
                    return false;
                }
            }
            return handledStylusEvent;
        }
        else if (event.getActionMasked() == MotionEvent.ACTION_CANCEL) {
            return conn.sendPenEvent(MoonBridge.LI_TOUCH_EVENT_CANCEL_ALL, MoonBridge.LI_TOOL_TYPE_UNKNOWN, (byte)0,
                    0, 0, 0, 0, 0,
                    MoonBridge.LI_ROT_UNKNOWN, MoonBridge.LI_TILT_UNKNOWN) != MoonBridge.LI_ERR_UNSUPPORTED;
        }
        else {
            byte toolType = convertToolTypeToStylusToolType(event, event.getActionIndex());
            if (toolType == MoonBridge.LI_TOOL_TYPE_UNKNOWN) {
                return false;
            }
            return sendPenEventForPointer(view, event, eventType, toolType, event.getActionIndex());
        }
    }

    private boolean sendTouchEventForPointer(View view, MotionEvent event, byte eventType, int pointerIndex) {
        float[] normalizedCoords = getStreamViewRelativeNormalizedXY(view, event, pointerIndex);
        float[] normalizedContactArea = getStreamViewNormalizedContactArea(event, pointerIndex);
        return conn.sendTouchEvent(eventType, event.getPointerId(pointerIndex),
                normalizedCoords[0], normalizedCoords[1],
                getPressureOrDistance(event, pointerIndex),
                normalizedContactArea[0], normalizedContactArea[1],
                getRotationDegrees(event, pointerIndex)) != MoonBridge.LI_ERR_UNSUPPORTED;
    }

    private boolean trySendTouchEvent(View view, MotionEvent event) {
        byte eventType = getLiTouchTypeFromEvent(event);
        if (eventType < 0) {
            return false;
        }

        if (event.getActionMasked() == MotionEvent.ACTION_MOVE) {
            for (int i = 0; i < event.getPointerCount(); i++) {
                if (!sendTouchEventForPointer(view, event, eventType, i)) {
                    return false;
                }
            }
            return true;
        }
        else if (event.getActionMasked() == MotionEvent.ACTION_CANCEL) {
            return conn.sendTouchEvent(MoonBridge.LI_TOUCH_EVENT_CANCEL_ALL, 0,
                    0, 0, 0, 0, 0,
                    MoonBridge.LI_ROT_UNKNOWN) != MoonBridge.LI_ERR_UNSUPPORTED;
        }
        else {
            return sendTouchEventForPointer(view, event, eventType, event.getActionIndex());
        }
    }

    private boolean handleMotionEvent(View view, MotionEvent event) {
        if (!grabbedInput) {
            return false;
        }

        ca.pyrovision.tv.stream.InputCapture.Motion captured = pyroCapturedMotion(event);
        if (captured != ca.pyrovision.tv.stream.InputCapture.Motion.GAME) {
            return captured == ca.pyrovision.tv.stream.InputCapture.Motion.POINTER
                    ? pyroOverlay.pointerWhileCaptured(event)
                    : captured == ca.pyrovision.tv.stream.InputCapture.Motion.SWALLOW;
        }

        int eventSource = event.getSource();
        int deviceSources = event.getDevice() != null ? event.getDevice().getSources() : 0;
        if ((eventSource & InputDevice.SOURCE_CLASS_JOYSTICK) != 0) {
            if (controllerHandler.handleMotionEvent(event)) {
                return true;
            }
        }
        else if ((deviceSources & InputDevice.SOURCE_CLASS_JOYSTICK) != 0 && controllerHandler.tryHandleTouchpadEvent(event)) {
            return true;
        }
        else if ((eventSource & InputDevice.SOURCE_CLASS_POINTER) != 0 ||
                 (eventSource & InputDevice.SOURCE_CLASS_POSITION) != 0 ||
                 eventSource == InputDevice.SOURCE_MOUSE_RELATIVE)
        {
            if (eventSource == InputDevice.SOURCE_MOUSE ||
                    (eventSource & InputDevice.SOURCE_CLASS_POSITION) != 0 ||
                    eventSource == InputDevice.SOURCE_MOUSE_RELATIVE ||
                    (event.getPointerCount() >= 1 &&
                            (event.getToolType(0) == MotionEvent.TOOL_TYPE_MOUSE ||
                                    event.getToolType(0) == MotionEvent.TOOL_TYPE_STYLUS ||
                                    event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER)) ||
                    eventSource == 12290)
            {
                int buttonState = event.getButtonState();
                int changedButtons = buttonState ^ lastButtonState;

                if (eventSource == 12290) {
                    if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                        buttonState |= MotionEvent.BUTTON_PRIMARY;
                    }
                    else if (event.getAction() == MotionEvent.ACTION_UP) {
                        buttonState &= ~MotionEvent.BUTTON_PRIMARY;
                    }
                    else {
                        buttonState |= (lastButtonState & MotionEvent.BUTTON_PRIMARY);
                    }

                    changedButtons = buttonState ^ lastButtonState;
                }

                if (!inputCaptureProvider.isCapturingActive()) {
                    return true;
                }

                if (inputCaptureProvider.eventHasRelativeMouseAxes(event)) {
                    short deltaX = (short)inputCaptureProvider.getRelativeAxisX(event);
                    short deltaY = (short)inputCaptureProvider.getRelativeAxisY(event);

                    if (deltaX != 0 || deltaY != 0) {
                        if (prefConfig.absoluteMouseMode) {
                            conn.sendMouseMoveAsMousePosition(deltaX, deltaY, (short)streamView.getWidth(), (short)streamView.getHeight());
                        }
                        else {
                            conn.sendMouseMove(deltaX, deltaY);
                        }
                    }
                }
                else if ((eventSource & InputDevice.SOURCE_CLASS_POSITION) != 0) {
                    InputDevice device = event.getDevice();
                    if (device != null) {
                        InputDevice.MotionRange xRange = device.getMotionRange(MotionEvent.AXIS_X, eventSource);
                        InputDevice.MotionRange yRange = device.getMotionRange(MotionEvent.AXIS_Y, eventSource);

                        if (xRange != null && yRange != null && xRange.getMin() == 0 && yRange.getMin() == 0) {
                            int xMax = (int)xRange.getMax();
                            int yMax = (int)yRange.getMax();

                            if (xMax <= Short.MAX_VALUE && yMax <= Short.MAX_VALUE) {
                                conn.sendMousePosition((short)event.getX(), (short)event.getY(),
                                                       (short)xMax, (short)yMax);
                            }
                        }
                    }
                }
                else if (view != null && trySendPenEvent(view, event)) {
                    return true;
                }
                else if (view != null) {
                    updateMousePosition(view, event);
                }

                if (event.getActionMasked() == MotionEvent.ACTION_SCROLL) {
                    conn.sendMouseHighResScroll((short)(event.getAxisValue(MotionEvent.AXIS_VSCROLL) * 120));
                    conn.sendMouseHighResHScroll((short)(event.getAxisValue(MotionEvent.AXIS_HSCROLL) * 120));
                }

                if ((changedButtons & MotionEvent.BUTTON_PRIMARY) != 0) {
                    if ((buttonState & MotionEvent.BUTTON_PRIMARY) != 0) {
                        conn.sendMouseButtonDown(MouseButtonPacket.BUTTON_LEFT);
                    }
                    else {
                        conn.sendMouseButtonUp(MouseButtonPacket.BUTTON_LEFT);
                    }
                }

                if ((changedButtons & (MotionEvent.BUTTON_SECONDARY | MotionEvent.BUTTON_STYLUS_PRIMARY)) != 0) {
                    if ((buttonState & (MotionEvent.BUTTON_SECONDARY | MotionEvent.BUTTON_STYLUS_PRIMARY)) != 0) {
                        conn.sendMouseButtonDown(MouseButtonPacket.BUTTON_RIGHT);
                    }
                    else {
                        conn.sendMouseButtonUp(MouseButtonPacket.BUTTON_RIGHT);
                    }
                }

                if ((changedButtons & (MotionEvent.BUTTON_TERTIARY | MotionEvent.BUTTON_STYLUS_SECONDARY)) != 0) {
                    if ((buttonState & (MotionEvent.BUTTON_TERTIARY | MotionEvent.BUTTON_STYLUS_SECONDARY)) != 0) {
                        conn.sendMouseButtonDown(MouseButtonPacket.BUTTON_MIDDLE);
                    }
                    else {
                        conn.sendMouseButtonUp(MouseButtonPacket.BUTTON_MIDDLE);
                    }
                }

                if (prefConfig.mouseNavButtons) {
                    if ((changedButtons & MotionEvent.BUTTON_BACK) != 0) {
                        if ((buttonState & MotionEvent.BUTTON_BACK) != 0) {
                            conn.sendMouseButtonDown(MouseButtonPacket.BUTTON_X1);
                        }
                        else {
                            conn.sendMouseButtonUp(MouseButtonPacket.BUTTON_X1);
                        }
                    }

                    if ((changedButtons & MotionEvent.BUTTON_FORWARD) != 0) {
                        if ((buttonState & MotionEvent.BUTTON_FORWARD) != 0) {
                            conn.sendMouseButtonDown(MouseButtonPacket.BUTTON_X2);
                        }
                        else {
                            conn.sendMouseButtonUp(MouseButtonPacket.BUTTON_X2);
                        }
                    }
                }

                if (event.getPointerCount() == 1 && event.getActionIndex() == 0) {
                    if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                        if (event.getToolType(0) == MotionEvent.TOOL_TYPE_STYLUS) {
                            lastAbsTouchDownTime = event.getEventTime();
                            lastAbsTouchDownX = event.getX(0);
                            lastAbsTouchDownY = event.getY(0);

                            conn.sendMouseButtonDown(MouseButtonPacket.BUTTON_LEFT);
                        } else if (event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER) {
                            lastAbsTouchDownTime = event.getEventTime();
                            lastAbsTouchDownX = event.getX(0);
                            lastAbsTouchDownY = event.getY(0);

                            conn.sendMouseButtonDown(MouseButtonPacket.BUTTON_RIGHT);
                        }
                    }
                    else if (event.getActionMasked() == MotionEvent.ACTION_UP || event.getActionMasked() == MotionEvent.ACTION_CANCEL) {
                        if (event.getToolType(0) == MotionEvent.TOOL_TYPE_STYLUS) {
                            lastAbsTouchUpTime = event.getEventTime();
                            lastAbsTouchUpX = event.getX(0);
                            lastAbsTouchUpY = event.getY(0);

                            conn.sendMouseButtonUp(MouseButtonPacket.BUTTON_LEFT);
                        } else if (event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER) {
                            lastAbsTouchUpTime = event.getEventTime();
                            lastAbsTouchUpX = event.getX(0);
                            lastAbsTouchUpY = event.getY(0);

                            conn.sendMouseButtonUp(MouseButtonPacket.BUTTON_RIGHT);
                        }
                    }
                }

                lastButtonState = buttonState;
            }
            else
            {
                if (virtualController != null &&
                        (virtualController.getControllerMode() == VirtualController.ControllerMode.MoveButtons ||
                         virtualController.getControllerMode() == VirtualController.ControllerMode.ResizeButtons)) {
                    return true;
                }

                float xOffset, yOffset;
                if (view != streamView && !prefConfig.touchscreenTrackpad) {
                    xOffset = -streamView.getX();
                    yOffset = -streamView.getY();
                }
                else {
                    xOffset = 0.f;
                    yOffset = 0.f;
                }

                int actionIndex = event.getActionIndex();

                int eventX = (int)(event.getX(actionIndex) + xOffset);
                int eventY = (int)(event.getY(actionIndex) + yOffset);

                if (event.getActionMasked() == MotionEvent.ACTION_POINTER_DOWN &&
                        event.getPointerCount() == 3) {
                    threeFingerDownTime = event.getEventTime();
                    LimeLog.info("Pyrovision: three fingers down on the stream");

                    for (TouchContext aTouchContext : touchContextMap) {
                        aTouchContext.cancelTouch();
                    }

                    return true;
                }

                TouchContext context = getTouchContext(actionIndex);
                if (context == null) {
                    return false;
                }

                switch (event.getActionMasked())
                {
                case MotionEvent.ACTION_POINTER_DOWN:
                case MotionEvent.ACTION_DOWN:
                    for (TouchContext touchContext : touchContextMap) {
                        touchContext.setPointerCount(event.getPointerCount());
                    }
                    context.touchDownEvent(eventX, eventY, event.getEventTime(), true);
                    break;
                case MotionEvent.ACTION_POINTER_UP:
                case MotionEvent.ACTION_UP:
                    if (event.getPointerCount() == 1 &&
                            (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU || (event.getFlags() & MotionEvent.FLAG_CANCELED) == 0)) {
                        if (event.getEventTime() - threeFingerDownTime < THREE_FINGER_TAP_THRESHOLD) {
                            toggleKeyboard();
                            return true;
                        }
                    }

                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && (event.getFlags() & MotionEvent.FLAG_CANCELED) != 0) {
                        context.cancelTouch();
                    }
                    else {
                        context.touchUpEvent(eventX, eventY, event.getEventTime());
                    }

                    for (TouchContext touchContext : touchContextMap) {
                        touchContext.setPointerCount(event.getPointerCount() - 1);
                    }
                    if (actionIndex == 0 && event.getPointerCount() > 1 && !context.isCancelled()) {
                        context.touchDownEvent(
                                (int)(event.getX(1) + xOffset),
                                (int)(event.getY(1) + yOffset),
                                event.getEventTime(), false);
                    }
                    break;
                case MotionEvent.ACTION_MOVE:

                    for (int i = 0; i < event.getHistorySize(); i++) {
                        for (TouchContext aTouchContextMap : touchContextMap) {
                            if (aTouchContextMap.getActionIndex() < event.getPointerCount())
                            {
                                aTouchContextMap.touchMoveEvent(
                                        (int)(event.getHistoricalX(aTouchContextMap.getActionIndex(), i) + xOffset),
                                        (int)(event.getHistoricalY(aTouchContextMap.getActionIndex(), i) + yOffset),
                                        event.getHistoricalEventTime(i));
                            }
                        }
                    }

                    for (TouchContext aTouchContextMap : touchContextMap) {
                        if (aTouchContextMap.getActionIndex() < event.getPointerCount())
                        {
                            aTouchContextMap.touchMoveEvent(
                                    (int)(event.getX(aTouchContextMap.getActionIndex()) + xOffset),
                                    (int)(event.getY(aTouchContextMap.getActionIndex()) + yOffset),
                                    event.getEventTime());
                        }
                    }
                    break;
                case MotionEvent.ACTION_CANCEL:
                    for (TouchContext aTouchContext : touchContextMap) {
                        aTouchContext.cancelTouch();
                        aTouchContext.setPointerCount(0);
                    }
                    break;
                default:
                    return false;
                }
            }

            return true;
        }

        return false;
    }

    @Override
    public boolean onGenericMotionEvent(MotionEvent event) {
        ca.pyrovision.tv.stream.InputCapture.Motion captured = pyroCapturedMotion(event);
        if (captured != ca.pyrovision.tv.stream.InputCapture.Motion.GAME) {
            return captured == ca.pyrovision.tv.stream.InputCapture.Motion.SWALLOW;
        }
        return handleMotionEvent(null, event) || super.onGenericMotionEvent(event);

    }

    private void updateMousePosition(View touchedView, MotionEvent event) {
        float eventX, eventY;

        if (touchedView == streamView) {
            eventX = event.getX(0);
            eventY = event.getY(0);
        }
        else {
            eventX = event.getX(0) - streamView.getX();
            eventY = event.getY(0) - streamView.getY();
        }

        if (event.getPointerCount() == 1 && event.getActionIndex() == 0 &&
                (event.getToolType(0) == MotionEvent.TOOL_TYPE_ERASER ||
                event.getToolType(0) == MotionEvent.TOOL_TYPE_STYLUS))
        {
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                case MotionEvent.ACTION_HOVER_ENTER:
                case MotionEvent.ACTION_HOVER_EXIT:
                case MotionEvent.ACTION_HOVER_MOVE:
                    if (event.getEventTime() - lastAbsTouchUpTime <= STYLUS_UP_DEAD_ZONE_DELAY &&
                            Math.sqrt(Math.pow(eventX - lastAbsTouchUpX, 2) + Math.pow(eventY - lastAbsTouchUpY, 2)) <= STYLUS_UP_DEAD_ZONE_RADIUS) {
                        return;
                    }
                    break;

                case MotionEvent.ACTION_MOVE:
                case MotionEvent.ACTION_UP:
                    if (event.getEventTime() - lastAbsTouchDownTime <= STYLUS_DOWN_DEAD_ZONE_DELAY &&
                            Math.sqrt(Math.pow(eventX - lastAbsTouchDownX, 2) + Math.pow(eventY - lastAbsTouchDownY, 2)) <= STYLUS_DOWN_DEAD_ZONE_RADIUS) {
                        return;
                    }
                    break;
            }
        }

        eventX = Math.min(Math.max(eventX, 0), streamView.getWidth());
        eventY = Math.min(Math.max(eventY, 0), streamView.getHeight());

        conn.sendMousePosition((short)eventX, (short)eventY, (short)streamView.getWidth(), (short)streamView.getHeight());
    }

    @Override
    public boolean onGenericMotion(View view, MotionEvent event) {
        return handleMotionEvent(view, event);
    }

    @SuppressLint("ClickableViewAccessibility")
    @Override
    public boolean onTouch(View view, MotionEvent event) {
        if (event.getAction() == MotionEvent.ACTION_DOWN) {
            view.requestUnbufferedDispatch(event);
        }

        return handleMotionEvent(view, event);
    }

    @Override
    public void stageStarting(final String stage) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (spinner != null) {
                    spinner.setMessage(getString(R.string.conn_starting, stage));
                }
            }
        });
    }

    @Override
    public void stageComplete(String stage) {
    }

    private void stopConnection() {
        if (pyroTrace != null) {
            pyroTrace.finish("stream=" + prefConfig.width + "x" + prefConfig.height + "@" + prefConfig.fps
                    + " bitrate=" + prefConfig.bitrate + " pacing=" + prefConfig.framePacing
                    + " decoder=" + (decoderRenderer != null ? decoderRenderer.getActiveDecoderName() : "?")
                    + " display_hz=" + desiredRefreshRate);
            pyroTrace = null;
        }
        pyroStreamEnding = true;
        if (connecting || connected) {
            connecting = connected = false;
            pyroStopRequested = true;
            updatePipAutoEnter();

            controllerHandler.stop();

            UiHelper.notifyStreamEnded(this);

            new Thread() {
                public void run() {
                    conn.stop();
                }
            }.start();
        }
        else if (attemptedConnection && !pyroStopRequested) {
            LimeLog.info("Pyrovision: the stream ended before it started; stopping the connection");
            pyroStopRequested = true;
            controllerHandler.stop();
            UiHelper.notifyStreamEnded(this);
            new Thread() {
                public void run() {
                    conn.stop();
                }
            }.start();
        }
    }

    @Override
    public void stageFailed(final String stage, final int portFlags, final int errorCode) {
        if (ca.pyrovision.tv.stream.GpuMemory.launchRefused(errorCode)) {
            pyroGpuMemoryFailed = true;
        }
        if (ca.pyrovision.tv.stream.PcLocked.launchRefused(errorCode)) {
            pyroPcLocked = true;
        }
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (pyroRecoverAfterStartFailure(stage, portFlags, errorCode)) {
                    return;
                }

                if (spinner != null) {
                    spinner.dismiss();
                    spinner = null;
                }

                if (pyroGpuMemoryFailed) {
                    LimeLog.severe(stage + " failed: " + errorCode + ", the PC is out of graphics memory");
                    pyroGpuMemoryFailure();
                    return;
                }

                if (pyroPcLocked) {
                    LimeLog.severe(stage + " failed: " + errorCode + ", the PC is locked");
                    pyroPcLockedFailure();
                    return;
                }

                if (!displayedFailureDialog && pyroOverlay != null
                        && decoderRenderer instanceof ca.pyrovision.tv.pyrowave.PyroDecoderRenderer
                        && ((ca.pyrovision.tv.pyrowave.PyroDecoderRenderer) decoderRenderer).bitstreamMismatch()) {
                    displayedFailureDialog = true;
                    pyroOverlay.pyroWaveMismatch("the host's PyroWave bitstream differs from ours");
                    return;
                }

                if (!displayedFailureDialog) {
                    displayedFailureDialog = true;
                    LimeLog.severe(stage + " failed: " + errorCode);

                    if (stage.contains("video") && pyroRenderView().getHolder().getSurface().isValid()) {
                        Toast.makeText(Game.this, getResources().getText(R.string.video_decoder_init_failed), Toast.LENGTH_LONG).show();
                    }

                    String dialogText = errorCode != 0
                            ? getString(R.string.conn_error_msg_code, stage, errorCode)
                            : getString(R.string.conn_error_msg, stage);

                    ca.pyrovision.tv.link.LinkManager pyroLink = ca.pyrovision.tv.link.LinkManager.get(Game.this);
                    if (portFlags != 0 && pyroLink.state() == ca.pyrovision.tv.link.LinkManager.State.ONLINE
                            && ca.pyrovision.tv.link.EngineState.of(pyroLink.lastStatus()).down()) {
                        dialogText += "\n\n" + getString(R.string.pyro_pc_offline_stopped);
                    }
                    else if (portFlags != 0) {
                        dialogText += "\n\n" + getResources().getString(R.string.check_ports_msg) + "\n" +
                                MoonBridge.stringifyPortFlags(portFlags, "\n");
                    }

                    Dialog.displayDialog(Game.this, getResources().getString(R.string.conn_error_title), dialogText, true);
                }
            }
        });
    }

    @Override
    public void connectionTerminated(final int errorCode) {
        pyroStreamEnding = true;

        final int portFlags = MoonBridge.getPortFlagsFromTerminationErrorCode(errorCode);

        final boolean gpuMemory = ca.pyrovision.tv.stream.GpuMemory.terminated(errorCode);
        if (gpuMemory) {
            pyroGpuMemoryFailed = true;
            if (decoderRenderer instanceof ca.pyrovision.tv.pyrowave.PyroDecoderRenderer) {
                ((ca.pyrovision.tv.pyrowave.PyroDecoderRenderer) decoderRenderer).hostOutOfMemory();
            }
        }

        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);

                controllerHandler.stop();

                setInputGrabState(false);

                if (gpuMemory) {
                    LimeLog.severe("Connection terminated: " + errorCode + ", the PC is out of graphics memory");
                    stopConnection();
                    pyroGpuMemoryFailure();
                    return;
                }

                if (!displayedFailureDialog) {
                    displayedFailureDialog = true;
                    LimeLog.severe("Connection terminated: " + errorCode);
                    final boolean wasStreaming = connected;
                    stopConnection();

                    if (errorCode != MoonBridge.ML_ERROR_GRACEFUL_TERMINATION) {
                        if (!pyroAskHostAboutLostConnection(errorCode, portFlags, wasStreaming)) {
                            pyroEndOrRecover(errorCode, portFlags, wasStreaming,
                                    android.os.SystemClock.elapsedRealtime());
                        }
                    }
                    else {
                        if (pyroEndedByPc()) {
                            ca.pyrovision.tv.stream.StreamEnd.endedByPc(android.os.SystemClock.elapsedRealtime());
                        }
                        finish();
                    }
                }
            }
        });
    }

    private void pyroShowTerminated(int errorCode, int portFlags) {
        String message;

        switch (errorCode) {
            case MoonBridge.ML_ERROR_NO_VIDEO_TRAFFIC:
                message = getResources().getString(R.string.no_video_received_error);
                break;

            case MoonBridge.ML_ERROR_NO_VIDEO_FRAME:
                message = getResources().getString(R.string.no_frame_received_error);
                break;

            case MoonBridge.ML_ERROR_UNEXPECTED_EARLY_TERMINATION:
            case MoonBridge.ML_ERROR_PROTECTED_CONTENT:
                message = getResources().getString(R.string.early_termination_error);
                break;

            case MoonBridge.ML_ERROR_FRAME_CONVERSION:
                message = getResources().getString(R.string.frame_conversion_error);
                break;

            case ca.pyrovision.tv.stream.DecoderRecovery.CLIENT_ERROR_DECODER:
                message = getString(R.string.pyro_decoder_stopped);
                break;

            default:
                String errorCodeString;
                if (Math.abs(errorCode) > 1000) {
                    errorCodeString = Integer.toHexString(errorCode);
                }
                else {
                    errorCodeString = Integer.toString(errorCode);
                }
                message = getString(R.string.conn_terminated_msg, errorCodeString);
                break;
        }

        if (portFlags != 0) {
            message += "\n\n" + getResources().getString(R.string.check_ports_msg) + "\n" +
                    MoonBridge.stringifyPortFlags(portFlags, "\n");
        }

        Dialog.displayDialog(Game.this, getResources().getString(R.string.conn_terminated_title),
                message, true);
    }

    private boolean pyroEndedByPc() {
        return !pyroQuitRequested && !pyroEndRequested && pyroLinkedStream();
    }

    private volatile long pyroLastVideoAt = -1;

    private boolean pyroAskHostAboutLostConnection(final int errorCode, final int portFlags, final boolean wasStreaming) {
        if (errorCode == ca.pyrovision.tv.stream.StreamEnd.LOST_CONNECTION && (pyroQuitRequested || pyroEndRequested)) {
            finish();
            return true;
        }
        if (errorCode != ca.pyrovision.tv.stream.StreamEnd.LOST_CONNECTION || !pyroLinkedStream()) {
            return false;
        }
        final ca.pyrovision.tv.link.LinkManager link = ca.pyrovision.tv.link.LinkManager.get(this);
        if (link.state() != ca.pyrovision.tv.link.LinkManager.State.ONLINE) {
            return false;
        }
        final long endedAt = android.os.SystemClock.elapsedRealtime();
        final long lastAlive = Math.max(pyroLastVideoAt, link.lastStatusAt());
        final long sinceAlive = lastAlive < 0 ? Long.MAX_VALUE : endedAt - lastAlive;
        if (!ca.pyrovision.tv.stream.StreamRecovery.askHostFirst(pyroWouldRecover(errorCode, wasStreaming, endedAt), sinceAlive)) {
            LimeLog.info("Pyrovision: connection ended without a reason (-1) after " + sinceAlive
                    + " ms of silence: not asking Pyrovision Host");
            return false;
        }
        if (ca.pyrovision.tv.stream.StreamRecovery.cardAtOnce(pyroWouldRecover(errorCode, wasStreaming, endedAt),
                pyroStreamNetLost(wasStreaming, endedAt)) && pyroOverlay != null) {
            pyroOverlay.onRecovering();
        }
        final Handler h = new Handler(android.os.Looper.getMainLooper());
        link.refresh();
        h.postDelayed(new Runnable() {
            @Override
            public void run() {
                if (isFinishing() || isDestroyed()) {
                    return;
                }
                ca.pyrovision.tv.link.LinkModels.Status st = link.lastStatus();
                final long netLostAt = ca.pyrovision.tv.stream.NetBinding.lostAt(pyroStreamNet);
                final boolean boundNetLost = pyroStreamNetLost(wasStreaming, endedAt);
                ca.pyrovision.tv.stream.StreamEnd.Lost v = ca.pyrovision.tv.stream.StreamEnd.judgeLost(
                        link.state() == ca.pyrovision.tv.link.LinkManager.State.ONLINE,
                        link.lastStatusAt() >= endedAt, ca.pyrovision.tv.link.EngineState.of(st),
                        st != null && st.session != null, sinceAlive, boundNetLost);
                long now = android.os.SystemClock.elapsedRealtime();
                if (v == ca.pyrovision.tv.stream.StreamEnd.Lost.ASK_AGAIN
                        && now - endedAt < ca.pyrovision.tv.stream.StreamEnd.ASK_MS) {
                    link.refresh();
                    h.postDelayed(this, 500);
                    return;
                }
                LimeLog.info("Pyrovision: connection ended without a reason (-1): " + v
                        + " (engine " + ca.pyrovision.tv.link.EngineState.of(st) + ", alive "
                        + (sinceAlive == Long.MAX_VALUE ? "never" : sinceAlive + " ms") + " before"
                        + (boundNetLost ? ", its network " + pyroStreamNet + " was lost " + Math.abs(endedAt - netLostAt)
                                + (netLostAt <= endedAt ? " ms before the end" : " ms after the end") : "")
                        + ")");
                if (v == ca.pyrovision.tv.stream.StreamEnd.Lost.PC_ENDED
                        && ca.pyrovision.tv.stream.StreamRecovery.trustHostEnd(ca.pyrovision.tv.link.EngineState.of(st),
                                pyroWouldRecover(errorCode, wasStreaming, endedAt))) {
                    if (pyroEndedByPc()) {
                        ca.pyrovision.tv.stream.StreamEnd.endedByPc(now);
                    }
                    finish();
                    return;
                }
                pyroEndOrRecover(errorCode, portFlags, wasStreaming, endedAt);
            }
        }, 400);
        return true;
    }

    @Override
    public void resumeOnlyRefused(String why) {
        LimeLog.info("Pyrovision: the recovery's resume found the stream gone: " + why);
        pyroResumeRefused = true;
    }

    private void pyroEndOrRecover(int errorCode, int portFlags, boolean wasStreaming, long lostAt) {
        long now = android.os.SystemClock.elapsedRealtime();
        ca.pyrovision.tv.stream.StreamRecovery.Series series =
                ca.pyrovision.tv.stream.StreamRecovery.Series.onLoss(pyroRecoveredFrom, pyroConnectedAt, lostAt);
        ca.pyrovision.tv.stream.StreamRecovery.Verdict v = ca.pyrovision.tv.stream.StreamRecovery.afterLoss(
                errorCode, pyroRecoverySituation(wasStreaming), series, now);
        if (v != ca.pyrovision.tv.stream.StreamRecovery.Verdict.RECONNECT) {
            if (ca.pyrovision.tv.stream.StreamRecovery.lostConnection(errorCode)) {
                ca.pyrovision.tv.Diagnostics.note(this, "stream lost (code " + errorCode + "); no reconnect: " + v
                        + " (" + series + ", " + (now - series.since) + " ms since the loss)");
            }
            ca.pyrovision.tv.stream.StreamCards cards = pyroOverlay != null ? pyroOverlay.cards() : null;
            if (cards != null) {
                cards.close("recovery");
            }
            if (v == ca.pyrovision.tv.stream.StreamRecovery.Verdict.SPENT) {
                pyroRecoveryCode = errorCode;
                pyroRecoveryFailedDialog();
                return;
            }
            pyroShowTerminated(errorCode, portFlags);
            return;
        }
        pyroRecoveryCode = errorCode;
        if (pyroOverlay != null) {
            pyroOverlay.onRecovering();
        }
        ca.pyrovision.tv.Diagnostics.note(this, "stream lost (code " + errorCode + "); reconnecting ("
                + series + ", " + (now - series.since) + " ms since the loss"
                + (pyroStreamNetLost(wasStreaming, lostAt) ? ", its network was lost" : "") + ")");
        pyroRecoveryNext(series);
    }

    private boolean pyroStreamNetLost(boolean wasStreaming, long endedAt) {
        return wasStreaming && ca.pyrovision.tv.stream.StreamEnd.boundNetworkLost(
                ca.pyrovision.tv.stream.NetBinding.lostAt(pyroStreamNet), pyroConnectedAt, endedAt,
                android.os.SystemClock.elapsedRealtime());
    }

    private boolean pyroWouldRecover(int errorCode, boolean wasStreaming, long lostAt) {
        long now = android.os.SystemClock.elapsedRealtime();
        return ca.pyrovision.tv.stream.StreamRecovery.afterLoss(errorCode, pyroRecoverySituation(wasStreaming),
                ca.pyrovision.tv.stream.StreamRecovery.Series.onLoss(pyroRecoveredFrom, pyroConnectedAt, lostAt), now)
                == ca.pyrovision.tv.stream.StreamRecovery.Verdict.RECONNECT;
    }

    private ca.pyrovision.tv.stream.StreamRecovery.Situation pyroRecoverySituation(boolean streamed) {
        ca.pyrovision.tv.stream.StreamRecovery.Situation s = new ca.pyrovision.tv.stream.StreamRecovery.Situation();
        s.enabled = android.preference.PreferenceManager.getDefaultSharedPreferences(this)
                .getBoolean(ca.pyrovision.tv.stream.StreamRecovery.PREF_KEY, ca.pyrovision.tv.stream.StreamRecovery.PREF_DEFAULT);
        s.otherRestart = pyroRestartIntent != null || pyroTvLost;
        s.userEnding = isFinishing() || pyroQuitRequested || pyroEndRequested || pyroLeftShared;
        s.away = pyroStopped || isDestroyed() || pyroTvScreen == null && pyroDisplayOffNow();
        s.outOfMemory = pyroGpuMemoryFailed;
        s.streamed = streamed;
        ca.pyrovision.tv.link.LinkManager link = ca.pyrovision.tv.link.LinkManager.get(this);
        s.unpaired = getIntent().getBooleanExtra(ca.pyrovision.tv.PyroStream.EXTRA_LINKED, false) && !link.isPaired();
        s.engineDown = pyroLinkedStream() && link.state() == ca.pyrovision.tv.link.LinkManager.State.ONLINE
                && ca.pyrovision.tv.link.EngineState.of(link.lastStatus()).down();
        return s;
    }

    private boolean pyroRecoverAfterStartFailure(String stage, int portFlags, int errorCode) {
        if (displayedFailureDialog || pyroGpuMemoryFailed || pyroPcLocked || isFinishing() || isDestroyed()) {
            return false;
        }
        boolean recovery = pyroRecoveredFrom != null;
        if (!recovery && !getIntent().getBooleanExtra(ca.pyrovision.tv.PyroStream.EXTRA_RESTARTED, false)) {
            return false;
        }
        long now = android.os.SystemClock.elapsedRealtime();
        if (pyroResumeRefused) {
            displayedFailureDialog = true;
            ca.pyrovision.tv.Diagnostics.note(this, "reconnect: the PC no longer runs the stream's app; back to Home");
            if (spinner != null) {
                spinner.dismiss();
                spinner = null;
            }
            if (pyroEndedByPc()) {
                ca.pyrovision.tv.stream.StreamEnd.endedByPc(now);
            }
            finish();
            return true;
        }
        if (decoderRenderer instanceof ca.pyrovision.tv.pyrowave.PyroDecoderRenderer
                && ((ca.pyrovision.tv.pyrowave.PyroDecoderRenderer) decoderRenderer).bitstreamMismatch()) {
            return false;
        }
        ca.pyrovision.tv.stream.StreamRecovery.Series series =
                ca.pyrovision.tv.stream.StreamRecovery.Series.onLoss(pyroRecoveredFrom, -1, now);
        ca.pyrovision.tv.stream.StreamRecovery.Verdict v = ca.pyrovision.tv.stream.StreamRecovery.afterStartFailure(
                ca.pyrovision.tv.stream.StreamRecovery.transientStart(stage, portFlags, errorCode),
                pyroRecoverySituation(true), series, now);
        String what = stage + ", ports " + portFlags + ", code " + errorCode;
        if (v != ca.pyrovision.tv.stream.StreamRecovery.Verdict.RECONNECT) {
            if (recovery) {
                ca.pyrovision.tv.Diagnostics.note(this, "reconnect: the stream couldn't start (" + what + "): " + v
                        + " (" + series + ", " + (now - series.since) + " ms after the loss)");
            }
            if (recovery && v == ca.pyrovision.tv.stream.StreamRecovery.Verdict.SPENT) {
                displayedFailureDialog = true;
                pyroRecoveryFailedDialog();
                return true;
            }
            return false;
        }
        displayedFailureDialog = true;
        if (!recovery) {
            pyroRecoveryCode = errorCode != 0 ? errorCode : ca.pyrovision.tv.stream.StreamEnd.LOST_CONNECTION;
        }
        ca.pyrovision.tv.Diagnostics.note(this, "reconnect: the stream couldn't start (" + what + "); trying again ("
                + series + ", " + (now - series.since) + " ms after the loss)");
        if (spinner != null) {
            spinner.setMessage(getString(R.string.pyro_recovery_msg));
        }
        pyroRecoveryNext(series);
        return true;
    }

    private void pyroRecoveryNext(final ca.pyrovision.tv.stream.StreamRecovery.Series s) {
        long wait = s.nextWait(android.os.SystemClock.elapsedRealtime());
        if (wait < 0) {
            pyroRecovery = s;
            pyroRecoveryGiveUp("no answer in time");
            return;
        }
        pyroRecovery = s;
        pyroRecoveryCheck = () -> {
            pyroRecoveryCheck = null;
            pyroRecoveryProbe(s.tried());
        };
        pyroRecoveryHandler.postDelayed(pyroRecoveryCheck, wait);
    }

    private void pyroRecoveryProbe(final ca.pyrovision.tv.stream.StreamRecovery.Series s) {
        if (pyroRecovery == null || isFinishing() || isDestroyed()) {
            return;
        }
        pyroRecovery = s;
        final String host = getIntent().getStringExtra(EXTRA_HOST);
        final int port = getIntent().getIntExtra(EXTRA_PORT, NvHTTP.DEFAULT_HTTP_PORT);
        final int httpsPort = getIntent().getIntExtra(EXTRA_HTTPS_PORT, 0);
        final String uniqueId = getIntent().getStringExtra(EXTRA_UNIQUEID);
        final byte[] der = getIntent().getByteArrayExtra(EXTRA_SERVER_CERT);
        final int appId = getIntent().getIntExtra(EXTRA_APP_ID, StreamConfiguration.INVALID_APP_ID);
        final String appName = getIntent().getStringExtra(EXTRA_APP_NAME);
        final Context appContext = getApplicationContext();
        final long connectMs = s.checkConnectMs(android.os.SystemClock.elapsedRealtime());
        final long deadline = s.since + ca.pyrovision.tv.stream.StreamRecovery.WINDOW_MS;
        new Thread(() -> {
            ca.pyrovision.tv.stream.StreamRecovery.Probe p;
            String detail;
            try {
                X509Certificate cert = der != null ? (X509Certificate) CertificateFactory.getInstance("X.509")
                        .generateCertificate(new ByteArrayInputStream(der)) : null;
                NvHTTP h = new NvHTTP(new ComputerDetails.AddressTuple(host, port), httpsPort, uniqueId, cert,
                        PlatformBinding.getCryptoProvider(appContext));
                String info = h.getServerInfoBefore(connectMs, deadline);
                boolean paired = h.getPairState(info) == ca.pyrovision.tv.core.nvstream.http.PairingManager.PairState.PAIRED;
                int running = paired ? h.getCurrentGame(info) : 0;
                ca.pyrovision.tv.stream.StreamRecovery.Hidden hidden = paired && running <= 0
                        ? ca.pyrovision.tv.stream.StreamRecovery.hiddenRunning(h.getAppListBefore(connectMs, deadline)) : null;
                p = ca.pyrovision.tv.stream.StreamRecovery.probe(paired, running, appId, hidden, appName);
                detail = paired ? "running app " + running + (hidden != null ? ", " + hidden + " runs, started by another device" : "")
                        : "not paired";
            } catch (ca.pyrovision.tv.core.nvstream.http.HostHttpResponseException e) {
                p = ca.pyrovision.tv.stream.StreamRecovery.refused(e.getErrorCode());
                detail = "HTTP " + e.getErrorCode();
            } catch (Exception e) {
                p = ca.pyrovision.tv.stream.StreamRecovery.Probe.UNREACHABLE;
                detail = e.toString();
            }
            final ca.pyrovision.tv.stream.StreamRecovery.Probe result = p;
            final String why = detail;
            runOnUiThread(() -> pyroRecoveryChecked(s, result, why));
        }, "pyro-recovery").start();
    }

    private void pyroRecoveryChecked(ca.pyrovision.tv.stream.StreamRecovery.Series s,
                                     ca.pyrovision.tv.stream.StreamRecovery.Probe p, String detail) {
        if (pyroRecovery != s || isFinishing() || isDestroyed()) {
            return;
        }
        long now = android.os.SystemClock.elapsedRealtime();
        ca.pyrovision.tv.stream.StreamRecovery.Situation situation = pyroRecoverySituation(true);
        if (p == ca.pyrovision.tv.stream.StreamRecovery.Probe.UNREACHABLE && situation.engineDown) {
            p = ca.pyrovision.tv.stream.StreamRecovery.Probe.ENGINE_DOWN;
        } else if (situation.engineDown) {
            detail += "; Pyrovision Host says the engine is " + ca.pyrovision.tv.link.EngineState.of(
                    ca.pyrovision.tv.link.LinkManager.get(this).lastStatus()) + ", the PC's answer wins";
        }
        if (situation.unpaired) {
            p = ca.pyrovision.tv.stream.StreamRecovery.Probe.NOT_PAIRED;
        }
        ca.pyrovision.tv.stream.StreamRecovery.Next next = ca.pyrovision.tv.stream.StreamRecovery.afterProbe(p, s, now);
        ca.pyrovision.tv.Diagnostics.note(this, "reconnect " + s + ", " + (now - s.since) + " ms after the loss: "
                + p + " (" + detail + ") -> " + next);
        if (situation.away) {
            ca.pyrovision.tv.Diagnostics.note(this, "reconnect stopped: the display is off");
            pyroRecoveryEnd();
            finish();
            return;
        }
        switch (next) {
            case RESTART:
                pyroRecoveryRestart(s);
                break;
            case WAIT:
                pyroRecoveryNext(s);
                break;
            case PC_ENDED:
                pyroRecoveryEnd();
                if (pyroEndedByPc()) {
                    ca.pyrovision.tv.stream.StreamEnd.endedByPc(now);
                }
                finish();
                break;
            case UNPAIRED:
                pyroRecoveryEnd();
                if (spinner != null) {
                    spinner.dismiss();
                    spinner = null;
                }
                Dialog.displayDialog(this, getString(R.string.conn_terminated_title),
                        getString(R.string.conn_error_not_paired), true);
                break;
            default:
                pyroRecoveryGiveUp(next.toString());
                break;
        }
    }

    private void pyroRecoveryRestart(ca.pyrovision.tv.stream.StreamRecovery.Series s) {
        Intent i = pyroKeepShownSource(ca.pyrovision.tv.PyroStream.restartIntent(getIntent(),
                pyroOverlay != null ? pyroOverlay.resumeKbps() : 0, 0, 0, false, false));
        if (ca.pyrovision.tv.stream.CodecSwitch.switchedToHevc(ca.pyrovision.tv.PyroStream.extras(getIntent()))) {
            ca.pyrovision.tv.stream.CodecSwitch.switching(ca.pyrovision.tv.PyroStream.extras(i), true);
        }
        ca.pyrovision.tv.PyroStream.putRecovery(i, s.restarted(), pyroRecoveryCode);
        pyroRecoveryEnd();
        pyroRecoveryRestarting = true;
        pyroRestartIntent = i;
        finish();
    }

    private void pyroRecoveryGiveUp(String why) {
        ca.pyrovision.tv.stream.StreamRecovery.Series s = pyroRecovery;
        ca.pyrovision.tv.Diagnostics.note(this, "reconnect gave up (" + why + "): " + s + ", "
                + (s != null ? android.os.SystemClock.elapsedRealtime() - s.since : -1) + " ms after the loss");
        pyroRecoveryEnd();
        pyroRecoveryFailedDialog();
    }

    private void pyroRecoveryFailedDialog() {
        if (spinner != null) {
            spinner.dismiss();
            spinner = null;
        }
        Dialog.displayDialog(this, getString(R.string.conn_terminated_title),
                getString(R.string.pyro_recovery_gave_up, ca.pyrovision.tv.stream.StreamRecovery.codeText(pyroRecoveryCode)), true);
    }

    private void pyroRecoveryEnd() {
        if (pyroRecoveryCheck != null) {
            pyroRecoveryHandler.removeCallbacks(pyroRecoveryCheck);
            pyroRecoveryCheck = null;
        }
        pyroRecovery = null;
        ca.pyrovision.tv.stream.StreamCards cards = pyroOverlay != null ? pyroOverlay.cards() : null;
        if (cards != null) {
            cards.close("recovery");
        }
    }

    private void pyroCarryRecovery(Intent i) {
        if (pyroRecoveryRestarting) {
            return;
        }
        ca.pyrovision.tv.stream.StreamRecovery.Series s = pyroRecovery != null ? pyroRecovery
                : pyroRecoveredFrom != null && pyroConnectedAt < 0 ? pyroRecoveredFrom : null;
        if (s == null) {
            return;
        }
        ca.pyrovision.tv.PyroStream.putRecovery(i, s, pyroRecoveryCode);
        ca.pyrovision.tv.Diagnostics.note(this, "reconnect: another reconnect leaves during the recovery; it resumes only ("
                + s + ")");
        pyroRecoveryEnd();
        pyroRecoveryRestarting = true;
    }

    private void pyroRecoveryCancel(String why) {
        if (pyroRecovery == null || pyroRecoveryRestarting) {
            return;
        }
        ca.pyrovision.tv.Diagnostics.note(this, "reconnect stopped: " + why + " (" + pyroRecovery + ")");
        pyroRecoveryEnd();
    }

    @Override
    public void connectionStatusUpdate(final int connectionStatus) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (prefConfig.disableWarnings) {
                    return;
                }

                ca.pyrovision.tv.stream.StreamCards cards = pyroOverlay != null ? pyroOverlay.cards() : null;
                if (cards == null) {
                    return;
                }
                if (connectionStatus == MoonBridge.CONN_STATUS_POOR) {
                    cards.notice("connection", getString(prefConfig.bitrate > 5000
                            ? R.string.slow_connection_msg : R.string.poor_connection_msg),
                            R.color.pyro_amber, null, 0);
                }
                else if (connectionStatus == MoonBridge.CONN_STATUS_OKAY) {
                    cards.close("connection");
                }
            }
        });
    }

    @Override
    public void connectionStarted() {
        if (decoderRenderer != null) {
            LimeLog.info("Pyrovision: stream started: decoder " + decoderRenderer.getActiveDecoderName()
                    + ", low-latency try " + decoderRenderer.getAcceptedLowLatencyTry()
                    + ", display " + desiredRefreshRate + " Hz"
                    + " (mode " + pyroStreamDisplay().getMode() + (pyroTvScreen != null ? " on the TV" : "") + ")"
                    + ", pacing " + prefConfig.framePacing + ", " + prefConfig.width + "x" + prefConfig.height
                    + "@" + prefConfig.fps + ", " + prefConfig.bitrate + " kbps");
        }

        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (spinner != null) {
                    spinner.dismiss();
                    spinner = null;
                }

                if (pyroStopRequested) {
                    LimeLog.info("Pyrovision: the stream started after its stop; not using it");
                    return;
                }

                connected = true;
                connecting = false;
                updatePipAutoEnter();

                if (controllerHandler != null) {
                    controllerHandler.pyroStreamStarted();
                }

                pyroConnectedAt = android.os.SystemClock.elapsedRealtime();
                if (pyroRecoveredFrom != null) {
                    ca.pyrovision.tv.Diagnostics.note(Game.this, "reconnect: back "
                            + (pyroConnectedAt - pyroRecoveredFrom.since) + " ms after the loss (code "
                            + pyroRecoveryCode + ", " + pyroRecoveredFrom + ")");
                }

                Handler h = new Handler();
                h.postDelayed(new Runnable() {
                    @Override
                    public void run() {
                        setInputGrabState(true);
                    }
                }, 500);

                getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);

                UiHelper.notifyStreamConnected(Game.this);

                if (pyroOverlay != null && !pyroGpuMemoryFailed) {
                    pyroSession.negotiated(decoderRenderer.getActiveVideoFormat());
                    pyroOverlay.onConnected(decoderRenderer instanceof ca.pyrovision.tv.pyrowave.PyroDecoderRenderer
                            && ((ca.pyrovision.tv.pyrowave.PyroDecoderRenderer) decoderRenderer).pyroWaveActive());
                    pyroSendClientDisplay();
                    if (pyroLinkedStream()
                            && !getIntent().getBooleanExtra(ca.pyrovision.tv.PyroStream.EXTRA_RESTARTED, false)) {
                        ca.pyrovision.tv.link.LinkManager.get(Game.this).store().setLastMode(
                                new ca.pyrovision.tv.stream.StreamMode(prefConfig.width, prefConfig.height,
                                        prefConfig.fps, prefConfig.bitrate));
                    }
                }

                hideSystemUi(1000);
            }
        });
    }

    @Override
    public void displayMessage(final String message) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                Toast.makeText(Game.this, message, Toast.LENGTH_LONG).show();
            }
        });
    }

    @Override
    public void displayTransientMessage(final String message) {
        if (!prefConfig.disableWarnings) {
            runOnUiThread(() -> pyroNotice(message));
        }
    }

    @Override
    public void rumble(short controllerNumber, short lowFreqMotor, short highFreqMotor) {
        LimeLog.info(String.format((Locale)null, "Rumble on gamepad %d: %04x %04x", controllerNumber, lowFreqMotor, highFreqMotor));

        controllerHandler.handleRumble(controllerNumber, lowFreqMotor, highFreqMotor);
    }

    @Override
    public void rumbleTriggers(short controllerNumber, short leftTrigger, short rightTrigger) {
        LimeLog.info(String.format((Locale)null, "Rumble on gamepad triggers %d: %04x %04x", controllerNumber, leftTrigger, rightTrigger));

        controllerHandler.handleRumbleTriggers(controllerNumber, leftTrigger, rightTrigger);
    }

    @Override
    public void setHdrMode(boolean enabled, byte[] hdrMetadata) {
        LimeLog.info("Display HDR mode: " + (enabled ? "enabled" : "disabled"));
        decoderRenderer.setHdrMode(enabled, hdrMetadata);
    }

    @Override
    public void setMotionEventState(short controllerNumber, byte motionType, short reportRateHz) {
        controllerHandler.handleSetMotionEventState(controllerNumber, motionType, reportRateHz);
    }

    @Override
    public void setControllerLED(short controllerNumber, byte r, byte g, byte b) {
        controllerHandler.handleSetControllerLED(controllerNumber, r, g, b);
    }

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        if (!surfaceCreated) {
            throw new IllegalStateException("Surface changed before creation!");
        }

        if (!attemptedConnection) {
            attemptedConnection = true;

            UiHelper.notifyStreamConnecting(Game.this);

            decoderRenderer.setRenderTarget(holder);
            conn.start(new AndroidAudioRenderer(Game.this, prefConfig.enableAudioFx, pyroSurroundAc3),
                    decoderRenderer, Game.this);
        }
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {
        float desiredFrameRate;

        surfaceCreated = true;

        if (mayReduceRefreshRate() || desiredRefreshRate < prefConfig.fps) {
            desiredFrameRate = prefConfig.fps;
        }
        else {
            desiredFrameRate = desiredRefreshRate;
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            holder.getSurface().setFrameRate(desiredFrameRate,
                    Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE,
                    Surface.CHANGE_FRAME_RATE_ALWAYS);
        }
        else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            holder.getSurface().setFrameRate(desiredFrameRate,
                    Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE);
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.CINNAMON_BUN) {
            holder.getSurface().setProducerThrottlingEnabled(false);
        }
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        if (!surfaceCreated) {
            throw new IllegalStateException("Surface destroyed before creation!");
        }

        if (attemptedConnection) {
            decoderRenderer.prepareForStop();

            if (connected) {
                stopConnection();
            }
        }
    }

    @Override
    public void mouseMove(int deltaX, int deltaY) {
        pyroHeld.ifFree(() -> conn.sendMouseMove((short) deltaX, (short) deltaY));
    }

    @Override
    public void mouseButtonEvent(int buttonId, boolean down) {
        byte buttonIndex;

        switch (buttonId)
        {
        case EvdevListener.BUTTON_LEFT:
            buttonIndex = MouseButtonPacket.BUTTON_LEFT;
            break;
        case EvdevListener.BUTTON_MIDDLE:
            buttonIndex = MouseButtonPacket.BUTTON_MIDDLE;
            break;
        case EvdevListener.BUTTON_RIGHT:
            buttonIndex = MouseButtonPacket.BUTTON_RIGHT;
            break;
        case EvdevListener.BUTTON_X1:
            buttonIndex = MouseButtonPacket.BUTTON_X1;
            break;
        case EvdevListener.BUTTON_X2:
            buttonIndex = MouseButtonPacket.BUTTON_X2;
            break;
        default:
            LimeLog.warning("Unhandled button: "+buttonId);
            return;
        }

        final byte button = buttonIndex;
        pyroHeld.mouseIfFree(button, down, () -> {
            if (down) {
                conn.sendMouseButtonDown(button);
            }
            else {
                conn.sendMouseButtonUp(button);
            }
        });
    }

    @Override
    public void mouseVScroll(byte amount) {
        pyroHeld.ifFree(() -> conn.sendMouseScroll(amount));
    }

    @Override
    public void mouseHScroll(byte amount) {
        pyroHeld.ifFree(() -> conn.sendMouseHScroll(amount));
    }

    @Override
    public void keyboardEvent(boolean buttonDown, short keyCode) {
        if (pyroHeld.captured()) {
            return;
        }
        short keyMap = keyboardTranslator.translate(keyCode, -1);
        if (keyMap != 0) {
            if (handleSpecialKeys(keyCode, buttonDown)) {
                return;
            }

            byte modifiers = getModifierState(keyCode);
            pyroHeld.keyIfFree(keyMap, buttonDown, () -> conn.sendKeyboardInput(keyMap,
                    buttonDown ? KeyboardPacket.KEY_DOWN : KeyboardPacket.KEY_UP, modifiers, (byte) 0));
        }
    }

    @Override
    public void onSystemUiVisibilityChange(int visibility) {
        if (!connected) {
            return;
        }

        if ((visibility & View.SYSTEM_UI_FLAG_FULLSCREEN) == 0) {
            hideSystemUi(2000);
        }
        else if ((visibility & View.SYSTEM_UI_FLAG_HIDE_NAVIGATION) == 0) {
            hideSystemUi(2000);
        }
    }

    @Override
    public void onPerfUpdate(final String text) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                performanceOverlayView.setText(text);
                if (pyroOverlay != null) {
                    pyroOverlay.onPerfText(text);
                }
            }
        });
    }

    private ca.pyrovision.tv.report.ReportRecorder pyroReport;
    private boolean pyroReportDone;

    private void pyroFinishReport() {
        if (pyroReportDone || pyroReport == null || pyroRestartIntent != null) return;
        pyroReportDone = true;
        try {
            ca.pyrovision.tv.report.ReportRecorder.end(pyroReport);
            ca.pyrovision.tv.report.StreamReport report = pyroReport.finish(System.currentTimeMillis());
            if (report != null) {
                LimeLog.info("Pyrovision: stream report: " + report.cause + ", " + report.troubleSeconds
                        + " of " + report.windowSeconds + " s with trouble, " + report.stutters + " stutters");
                new ca.pyrovision.tv.report.ReportStore(getNoBackupFilesDir()).streamEnded(report);
            }
        } catch (Throwable e) {
            if (e instanceof VirtualMachineError) throw (VirtualMachineError) e;
            LimeLog.warning("Pyrovision: stream report not saved: " + e);
        }
    }

    @Override
    public void onPerfStats(ca.pyrovision.tv.stream.PerfStats stats) {
        pyroLastVideoAt = android.os.SystemClock.elapsedRealtime();
        if (pyroOverlay != null) {
            pyroOverlay.onPerfStats(stats);
        }
    }

    @Override
    public void onPyroWaveFailed(final String why) {
        if (pyroGpuMemoryFailed) return;
        runOnUiThread(() -> {
            if (displayedFailureDialog || pyroOverlay == null || isFinishing() || pyroGpuMemoryFailed) return;
            displayedFailureDialog = true;
            if (pyroSession.namedFormat() != null) {
                pyroWaveStopped(why);
            } else {
                pyroOverlay.pyroWaveFallback(why);
            }
        });
    }

    private void pyroWaveStopped(String why) {
        LimeLog.warning("Pyrovision: PyroWave is chosen in Settings and stopped, so the stream ends: " + why);
        pyroOverlay.onStreamFailure();
        if (spinner != null) {
            spinner.dismiss();
            spinner = null;
        }
        stopConnection();
        Dialog.displayDialog(this, getString(R.string.conn_terminated_title), getString(R.string.pyro_pyrowave_stopped),
                true);
    }

    @Override
    public void pcLockedRefused(String hostMessage) {
        LimeLog.warning("Pyrovision: the PC refused the stream: " + hostMessage);
        pyroPcLocked = true;
    }

    @Override
    public void gpuMemoryRefused(String hostMessage) {
        LimeLog.warning("Pyrovision: the PC refused the stream: " + hostMessage);
        pyroGpuMemoryDetail = ca.pyrovision.tv.stream.GpuMemory.hostDetail(hostMessage);
        pyroGpuMemoryFailed = true;
    }

    private final ca.pyrovision.tv.stream.HeldInput pyroHeld = new ca.pyrovision.tv.stream.HeldInput();

    private final ca.pyrovision.tv.stream.InputCapture.StickGate pyroStickGate =
            new ca.pyrovision.tv.stream.InputCapture.StickGate();

    private ca.pyrovision.tv.stream.InputCapture.Motion pyroCapturedMotion(MotionEvent event) {
        boolean captured = pyroOverlay != null && pyroOverlay.capturesInput();
        boolean joystick = (event.getSource() & InputDevice.SOURCE_CLASS_JOYSTICK) != 0;
        boolean held = false;
        if (joystick && event.getActionMasked() == MotionEvent.ACTION_MOVE) {
            float x = event.getAxisValue(MotionEvent.AXIS_X), y = event.getAxisValue(MotionEvent.AXIS_Y);
            float hx = event.getAxisValue(MotionEvent.AXIS_HAT_X), hy = event.getAxisValue(MotionEvent.AXIS_HAT_Y);
            if (captured) {
                held = pyroStickGate.swallow(event.getDeviceId(), x, y, hx, hy);
            } else {
                pyroStickGate.observe(event.getDeviceId(), x, y, hx, hy);
            }
            pyroRememberStick(event);
        }
        return ca.pyrovision.tv.stream.InputCapture.motion(captured, joystick, held);
    }

    private boolean pyroOverlayCaptured;
    private boolean pyroFocusLost;
    private boolean pyroCaptureApplied;

    private void pyroApplyCapture() {
        boolean captured = ca.pyrovision.tv.stream.InputCapture.withFocus(pyroOverlayCaptured, !pyroFocusLost);
        if (captured == pyroCaptureApplied) {
            return;
        }
        pyroCaptureApplied = captured;
        pyroInputCaptured(captured);
    }

    private void pyroInputCaptured(boolean captured) {
        if (captured) {
            pyroStickGate.begin();
        }
        if (controllerHandler != null) {
            controllerHandler.setCaptured(captured);
        }
        if (virtualController != null && !isHidingOverlays) {
            if (captured) {
                virtualController.hide();
            } else {
                virtualController.show();
            }
        }
        if (!captured) {
            pyroHeld.free();
            pyroResendSticks();
            return;
        }
        pyroHeld.capture((keys, mouse) -> {
            if (conn == null) {
                return;
            }
            for (java.util.Map.Entry<Short, Byte> k : keys.entrySet()) {
                conn.sendKeyboardInput(k.getKey(), KeyboardPacket.KEY_UP, (byte) 0, k.getValue());
            }
            for (byte b : mouse) {
                conn.sendMouseButtonUp(b);
            }
        }, lastButtonState);
        keyCombo.clear();
        lastButtonState = 0;
        if (conn == null) {
            return;
        }
        for (TouchContext t : touchContextMap) {
            if (t != null) {
                t.cancelTouch();
            }
        }
        conn.sendTouchEvent(MoonBridge.LI_TOUCH_EVENT_CANCEL_ALL, 0, 0, 0, 0, 0, 0, MoonBridge.LI_ROT_UNKNOWN);
    }

    private final android.util.SparseArray<MotionEvent> pyroLastStick = new android.util.SparseArray<>();

    private final android.hardware.input.InputManager.InputDeviceListener pyroStickDevices =
            new android.hardware.input.InputManager.InputDeviceListener() {
                @Override
                public void onInputDeviceAdded(int deviceId) {
                }

                @Override
                public void onInputDeviceRemoved(int deviceId) {
                    MotionEvent last = pyroLastStick.get(deviceId);
                    if (last != null) {
                        pyroLastStick.remove(deviceId);
                        last.recycle();
                    }
                }

                @Override
                public void onInputDeviceChanged(int deviceId) {
                }
            };

    private void pyroRememberStick(MotionEvent event) {
        MotionEvent old = pyroLastStick.get(event.getDeviceId());
        pyroLastStick.put(event.getDeviceId(), MotionEvent.obtain(event));
        if (old != null) {
            old.recycle();
        }
    }

    private void pyroResendSticks() {
        if (controllerHandler == null) {
            return;
        }
        int[] axes = {MotionEvent.AXIS_X, MotionEvent.AXIS_Y, MotionEvent.AXIS_Z, MotionEvent.AXIS_RZ,
                MotionEvent.AXIS_RX, MotionEvent.AXIS_RY, MotionEvent.AXIS_HAT_X, MotionEvent.AXIS_HAT_Y,
                MotionEvent.AXIS_LTRIGGER, MotionEvent.AXIS_RTRIGGER, MotionEvent.AXIS_BRAKE, MotionEvent.AXIS_GAS};
        for (int i = 0; i < pyroLastStick.size(); i++) {
            MotionEvent e = pyroLastStick.valueAt(i);
            boolean offRest = false;
            for (int axis : axes) {
                if (Math.abs(e.getAxisValue(axis)) > 0.1f) {
                    offRest = true;
                    break;
                }
            }
            if (offRest && !controllerHandler.isPadKeys(e)) {
                controllerHandler.handleMotionEvent(e);
            }
        }
    }

    private ca.pyrovision.tv.stream.PadKeys.Mode pyroPadKeys = ca.pyrovision.tv.stream.PadKeys.Mode.OFF;
    private String pyroPadKeysGame;

    @Override
    public short padKey(int keyCode) {
        return keyboardTranslator.translate(keyCode, -1);
    }

    @Override
    public void capturedPadKey(int keyCode, boolean down) {
        runOnUiThread(() -> {
            if (pyroOverlay == null || !pyroOverlay.capturesInput()) {
                return;
            }
            long now = android.os.SystemClock.uptimeMillis();
            dispatchKeyEvent(new KeyEvent(now, now, down ? KeyEvent.ACTION_DOWN : KeyEvent.ACTION_UP, keyCode, 0, 0,
                    KeyCharacterMap.VIRTUAL_KEYBOARD, 0, 0, InputDevice.SOURCE_GAMEPAD));
        });
    }

    private final java.util.List<CharSequence> pyroEarlyNotices = new java.util.ArrayList<>();

    private void pyroNotice(CharSequence text) {
        if (text == null) return;
        if (pyroOverlay != null) {
            pyroOverlay.cards().notice(text);
        } else {
            pyroEarlyNotices.add(text);
        }
    }

    private void pyroGpuMemoryFailure() {
        if (spinner != null) {
            spinner.dismiss();
            spinner = null;
        }
        if (pyroOverlay != null) {
            pyroOverlay.onGpuMemoryFailure();
        }
        if (pyroGpuMemoryToPyroWave()) return;
        if (pyroRestartIntent != null) {
            LimeLog.warning("Pyrovision: no reconnect, the PC is out of graphics memory");
            pyroRestartIntent = null;
            pyroFinishReport();
            Toast.makeText(getApplicationContext(), ca.pyrovision.tv.stream.GpuMemory.message(this, pyroSession.namedFormat(), null),
                    Toast.LENGTH_LONG).show();
            return;
        }
        if (displayedFailureDialog || isFinishing()) return;
        displayedFailureDialog = true;
        Dialog.displayDialog(this, getString(R.string.pyro_gpu_memory_title),
                ca.pyrovision.tv.stream.GpuMemory.message(this,
                        pyroSession != null ? pyroSession.namedFormat() : null, pyroGpuMemoryDetail), false, this::finish);
    }

    private void pyroPcLockedFailure() {
        if (pyroRestartIntent != null) {
            LimeLog.warning("Pyrovision: no reconnect, the PC is locked");
            pyroRestartIntent = null;
            pyroFinishReport();
            Toast.makeText(getApplicationContext(), R.string.pyro_pc_locked_title, Toast.LENGTH_LONG).show();
            return;
        }
        if (displayedFailureDialog || isFinishing()) return;
        displayedFailureDialog = true;
        Dialog.displayDialog(this, getString(R.string.pyro_pc_locked_title),
                getString(R.string.pyro_pc_locked_msg), false, this::finish);
    }

    private boolean pyroGpuMemoryToPyroWave() {
        if (pyroGpuMemoryToPyroWave) return true;
        if (pyroSession == null || isFinishing() && pyroRestartIntent == null) return false;
        if (!ca.pyrovision.tv.stream.CodecSwitch.pyroWaveForMemory(
                ca.pyrovision.tv.stream.CodecSwitch.switchedToHevc(ca.pyrovision.tv.PyroStream.extras(getIntent())),
                pyroSession.codecInputs, pyroSession.codecPlan, pyroRestartIntent != null)) {
            return false;
        }
        pyroGpuMemoryToPyroWave = true;
        displayedFailureDialog = true;
        Intent i = pyroKeepShownSource(ca.pyrovision.tv.PyroStream.restartIntent(getIntent(), 0, 0, 0, false, false));
        ca.pyrovision.tv.stream.CodecSwitch.keepPyroWave(ca.pyrovision.tv.PyroStream.extras(i));
        String codec = ca.pyrovision.tv.pyrowave.CodecPlanner.announced(pyroSession.codecPlan.codec);
        LimeLog.warning("Pyrovision: not enough graphics memory on the PC for " + pyroSession.codecPlan.codec
                + " after the source switch; reconnecting with PyroWave on "
                + (pyroOverlay != null ? pyroOverlay.shownSource() : null)
                + (pyroGpuMemoryDetail != null ? " (" + pyroGpuMemoryDetail + ")" : ""));
        pyroRestartIntent = i;
        Toast.makeText(getApplicationContext(), codec != null ? getString(R.string.pyro_switch_no_memory, codec)
                : getString(R.string.pyro_switch_no_memory_generic), Toast.LENGTH_LONG).show();
        finish();
        return true;
    }

    private void pyroApplyHighFrameRate(boolean pyrowave) {
        if (getIntent().hasExtra(ca.pyrovision.tv.PyroStream.EXTRA_FPS)) return;
        ca.pyrovision.tv.stream.HighFrameRate.Inputs in = pyroHighFrameRateInputs();
        if (in == null) return;
        in.pyrowave = pyrowave;
        in.decoderCan120 = decoderRenderer.canDecodeAt(prefConfig.width, prefConfig.height, 120);
        ca.pyrovision.tv.stream.HighFrameRate.Decision d = ca.pyrovision.tv.stream.HighFrameRate.decide(in);
        LimeLog.info("Pyrovision: 120 fps when possible: " + d);
        prefConfig.fps = d.fps;
        pyroSession.runsAt(prefConfig.fps);
    }

    private ca.pyrovision.tv.stream.HighFrameRate.Inputs pyroHighFrameRateInputs() {
        ca.pyrovision.tv.stream.HighFrameRate.Inputs in = new ca.pyrovision.tv.stream.HighFrameRate.Inputs();
        in.enabled = android.preference.PreferenceManager.getDefaultSharedPreferences(this)
                .getBoolean(ca.pyrovision.tv.stream.HighFrameRate.PREF_KEY, false);
        if (!in.enabled) return null;
        in.requestedFps = prefConfig.fps;
        in.latencyPacing = prefConfig.framePacing == PreferenceConfiguration.FRAME_PACING_MIN_LATENCY
                || pyroTvScreen != null && prefConfig.framePacing == PreferenceConfiguration.FRAME_PACING_BALANCED;
        in.streamWidth = prefConfig.width;
        in.streamHeight = prefConfig.height;
        Display display = pyroStreamDisplay();
        in.currentWidth = display.getMode().getPhysicalWidth();
        in.currentHeight = display.getMode().getPhysicalHeight();
        in.modes = new java.util.ArrayList<>();
        for (Display.Mode m : display.getSupportedModes()) {
            in.modes.add(new ca.pyrovision.tv.stream.DisplayModes.Mode(m.getModeId(), m.getPhysicalWidth(),
                    m.getPhysicalHeight(), m.getRefreshRate()));
        }
        in.sourceKnowable = pyroLinkedStream();
        if (in.sourceKnowable) {
            ca.pyrovision.tv.link.LinkManager link = ca.pyrovision.tv.link.LinkManager.get(this);
            ca.pyrovision.tv.link.LinkModels.Status st = link.lastStatus();
            in.sourceRefreshHz = ca.pyrovision.tv.stream.HighFrameRate.sourceRefreshHz(link.lastSources(),
                    ca.pyrovision.tv.stream.HighFrameRate.launchSource(pyroPendingSource(), st != null ? st.source : null),
                    st != null && st.streaming, pyroLaunchShowsMonitor());
        }
        return in;
    }

    private ca.pyrovision.tv.link.LinkModels.SourceRef pyroPendingSource() {
        String kind = getIntent().getStringExtra(ca.pyrovision.tv.PyroStream.EXTRA_SOURCE_KIND);
        String id = getIntent().getStringExtra(ca.pyrovision.tv.PyroStream.EXTRA_SOURCE_ID);
        return kind != null && id != null ? new ca.pyrovision.tv.link.LinkModels.SourceRef(kind, id) : null;
    }

    private void pyroSendClientDisplay() {
        if (!pyroLinkedStream()) return;
        ca.pyrovision.tv.link.LinkModels.ClientDisplay d = new ca.pyrovision.tv.link.LinkModels.ClientDisplay();
        try {
            Display display = pyroStreamDisplay();
            java.util.List<ca.pyrovision.tv.stream.DisplayModes.Mode> modes = new java.util.ArrayList<>();
            for (Display.Mode m : display.getSupportedModes()) {
                modes.add(new ca.pyrovision.tv.stream.DisplayModes.Mode(m.getModeId(), m.getPhysicalWidth(),
                        m.getPhysicalHeight(), m.getRefreshRate()));
            }
            ca.pyrovision.tv.stream.DisplayModes.Mode panel = ca.pyrovision.tv.stream.PcScreen.panel(modes);
            if (panel != null) {
                d.panelWidth = panel.width;
                d.panelHeight = panel.height;
                d.panelRefresh = panel.hz;
            }
            Display.HdrCapabilities hdrCaps = display.getHdrCapabilities();
            if (hdrCaps != null) {
                d.hdr = false;
                for (int t : hdrCaps.getSupportedHdrTypes()) {
                    if (t == Display.HdrCapabilities.HDR_TYPE_HDR10) d.hdr = true;
                }
            }
        } catch (RuntimeException e) {
            LimeLog.info("Pyrovision: display info for the Host: " + e);
        }
        d.streamWidth = prefConfig.width;
        d.streamHeight = prefConfig.height;
        d.streamFps = prefConfig.fps;
        d.pcScreen = ca.pyrovision.tv.stream.PcScreen.MONITOR;
        d.desktop = ca.pyrovision.tv.stream.PcScreen.DESKTOP_MONITORS;
        ca.pyrovision.tv.link.LinkManager.get(this).sendClientDisplay(d);
    }

    private boolean pyroDisplayHdr10() {
        Display.HdrCapabilities hdrCaps = pyroStreamDisplay().getHdrCapabilities();
        if (hdrCaps == null) return false;
        for (int hdrType : hdrCaps.getSupportedHdrTypes()) {
            if (hdrType == Display.HdrCapabilities.HDR_TYPE_HDR10) return true;
        }
        return false;
    }

    private Display pyroStreamDisplay() {
        if (pyroTvScreen != null) {
            return pyroTvScreen.getDisplay();
        }
        return getWindowManager().getDefaultDisplay();
    }

    private StreamView pyroRenderView() {
        return pyroTvScreen != null ? pyroTvScreen.streamView() : streamView;
    }

    private void pyroShowOnTv() {
        Display display = ca.pyrovision.tv.stream.TvOutput.display(this, pyroTv);
        if (display == null) {
            LimeLog.warning("Pyrovision: the TV went away before the stream started; playing here");
            return;
        }
        try {
            pyroTvScreen = new ca.pyrovision.tv.stream.TvOutput.Screen(this, display, this::pyroOnTvLost);
            pyroTvScreen.show();
            pyroTvScreen.streamView().setFocusable(false);
        } catch (RuntimeException e) {
            LimeLog.warning("Pyrovision: could not show the stream on the TV, playing here: " + e);
            pyroTvScreen = null;
            return;
        }
        View controls = getLayoutInflater().inflate(R.layout.pyro_tv_controls,
                (FrameLayout) findViewById(android.R.id.content), false);
        ((FrameLayout) findViewById(android.R.id.content)).addView(controls);
        controls.findViewById(R.id.pyroTvMenu).setOnClickListener(v -> {
            if (pyroOverlay != null) pyroOverlay.openMenu();
        });
        controls.findViewById(R.id.pyroTvQuit).setOnClickListener(v -> {
            if (pyroOverlay != null) pyroOverlay.askQuit();
        });
    }

    private void pyroAdaptPrefsForTv() {
        prefConfig.touchscreenTrackpad = true;
        prefConfig.enablePip = false;
        if (prefConfig.framePacing == PreferenceConfiguration.FRAME_PACING_BALANCED) {
            LimeLog.info("Pyrovision: Balanced pacing follows the phone's panel; using Lowest latency on the TV");
            prefConfig.framePacing = PreferenceConfiguration.FRAME_PACING_MIN_LATENCY;
        }
    }

    private float pyroPrepareTvForRendering() {
        Display display = pyroTvScreen.getDisplay();
        java.util.List<ca.pyrovision.tv.stream.DisplayModes.Mode> modes = new java.util.ArrayList<>();
        for (Display.Mode m : display.getSupportedModes()) {
            modes.add(ca.pyrovision.tv.stream.TvOutput.mode(m));
        }
        ca.pyrovision.tv.stream.DisplayModes.Mode current = ca.pyrovision.tv.stream.TvOutput.mode(display.getMode());
        ca.pyrovision.tv.stream.DisplayModes.Mode pick =
                ca.pyrovision.tv.stream.ExternalDisplay.chooseMode(modes, prefConfig.fps, !mayReduceRefreshRate());
        if (pick == null) pick = current;
        LimeLog.info("Pyrovision: TV modes " + modes + "; now " + current + "; chosen " + pick + " for a "
                + prefConfig.width + "x" + prefConfig.height + "@" + prefConfig.fps + " stream");
        WindowManager.LayoutParams lp = pyroTvScreen.getWindow().getAttributes();
        pyroOwnDisplayChangeMs = android.os.SystemClock.uptimeMillis();
        lp.preferredDisplayModeId = pick.id;
        pyroTvScreen.getWindow().setAttributes(lp);

        StreamView view = pyroTvScreen.streamView();
        view.getHolder().setFixedSize(prefConfig.width, prefConfig.height);
        if (!prefConfig.stretchVideo) {
            view.setDesiredAspectRatio((double) prefConfig.width / (double) prefConfig.height);
        }
        desiredRefreshRate = pick.hz;

        TextView mode = findViewById(R.id.pyroTvMode);
        if (mode != null) {
            mode.setText(getString(R.string.pyro_tv_mode, display.getName(), pick.width, pick.height,
                    String.format(java.util.Locale.ROOT, "%.0f", pick.hz)));
        }
        return pick.hz;
    }

    private void pyroOnTvLost(String why) {
        if (pyroTvLost || isFinishing()) return;
        pyroTvLost = true;
        LimeLog.warning("Pyrovision: TV lost (" + why + "); continuing on this screen");
        displayedFailureDialog = true;
        Toast.makeText(this, R.string.pyro_tv_lost, Toast.LENGTH_LONG).show();
        pyroRestartIntent = pyroKeepShownSource(
                ca.pyrovision.tv.PyroStream.restartIntent(getIntent(), 0, 0, 0, true, false));
        pyroRestartIntent.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_TV_LOST, true);
        finish();
    }

    private boolean pyroLinkedStream() {
        ca.pyrovision.tv.link.LinkManager link = ca.pyrovision.tv.link.LinkManager.get(this);
        if (!link.isPaired()) return false;
        if (getIntent().getBooleanExtra(ca.pyrovision.tv.PyroStream.EXTRA_LINKED, false)) return true;
        ca.pyrovision.tv.link.LinkStore store = link.store();
        return ca.pyrovision.tv.PyroStream.isLinkStream(getIntent().getStringExtra(EXTRA_PC_UUID),
                getIntent().getStringExtra(EXTRA_HOST), store.moonlightUuid(), store.hostAddress());
    }

    private Intent pyroKeepShownSource(Intent i) {
        ca.pyrovision.tv.link.LinkModels.SourceRef shown = pyroOverlay != null ? pyroOverlay.shownSource() : null;
        ca.pyrovision.tv.link.LinkModels.SourceRef keep = ca.pyrovision.tv.stream.PcScreen.reconnectSource(shown,
                ca.pyrovision.tv.link.LinkManager.get(this).lastSources());
        ca.pyrovision.tv.PyroStream.keepShownSource(i, keep);
        if (keep == null && shown != null && shown.isScreen()) {
            i.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_START_KIND, ca.pyrovision.tv.link.LinkModels.KIND_DISPLAY);
        }
        return i;
    }

    private boolean pyroLaunchShowsMonitor() {
        ca.pyrovision.tv.link.LinkModels.SourceRef p = pyroPendingSource();
        return ca.pyrovision.tv.stream.PcScreen.launchShowsMonitor(pyroLinkedStream(), p != null ? p.kind : null,
                getIntent().getStringExtra(ca.pyrovision.tv.PyroStream.EXTRA_START_KIND));
    }

    private final ca.pyrovision.tv.stream.StreamOverlay.Host pyroHost = new ca.pyrovision.tv.stream.StreamOverlay.Host() {
        @Override
        public boolean superDispatchKeyEvent(KeyEvent event) {
            return Game.super.dispatchKeyEvent(event);
        }

        @Override
        public void restartStream(int bitrateKbps, int width, int height, boolean autoStepped, boolean noLive) {
            pyroRestartIntent = pyroKeepShownSource(ca.pyrovision.tv.PyroStream.restartIntent(getIntent(),
                    bitrateKbps, width, height, autoStepped, noLive));
            finish();
        }

        @Override
        public void restartWithSavedMode(boolean noLive) {
            pyroRestartIntent = ca.pyrovision.tv.PyroStream.pickedMode(pyroKeepShownSource(
                    ca.pyrovision.tv.PyroStream.restartIntent(getIntent(), 0, 0, 0, false, noLive)));
            finish();
        }

        @Override
        public void restartWithMode(int width, int height, int fps, int hintKbps) {
            Intent i = pyroKeepShownSource(ca.pyrovision.tv.PyroStream.restartIntent(getIntent(),
                    0, width, height, false, false));
            i.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_FPS, fps);
            if (pyroSession.codecPlan.offForSize && i.hasExtra(ca.pyrovision.tv.PyroStream.EXTRA_WIDTH)) {
                i.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_SIZE_PICK,
                        ca.pyrovision.tv.pyrowave.CodecPlanner.SizePick.LOWERED.name());
            }
            if (hintKbps > 0) i.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_START_HINT_KBPS, hintKbps);
            else i.removeExtra(ca.pyrovision.tv.PyroStream.EXTRA_START_HINT_KBPS);
            pyroRestartIntent = i;
            finish();
        }

        @Override
        public void restartWithCodec(String videoFormat) {
            pyroRestartIntent = pyroKeepShownSource(
                    ca.pyrovision.tv.PyroStream.restartIntent(getIntent(), 0, 0, 0, true, false));
            pyroRestartIntent.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_CODEC, videoFormat);
            finish();
        }

        @Override
        public boolean launchedOnMonitor() {
            return pyroLaunchShowsMonitor();
        }

        @Override
        public void restartOnto(ca.pyrovision.tv.link.LinkModels.SourceRef ref, String name) {
            Intent i = ca.pyrovision.tv.PyroStream.keepShownSource(ca.pyrovision.tv.PyroStream.restartIntent(getIntent(),
                    0, 0, 0, false, false), ref);
            if (name != null) i.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_SOURCE_NAME, name);
            pyroRestartIntent = i;
            finish();
        }

        @Override
        public void restartForSourceSwitch(boolean towardHevc, boolean noLive) {
            Intent i = pyroKeepShownSource(ca.pyrovision.tv.PyroStream.restartIntent(getIntent(),
                    0, 0, 0, false, noLive));
            ca.pyrovision.tv.stream.CodecSwitch.switching(ca.pyrovision.tv.PyroStream.extras(i), towardHevc);
            pyroRestartIntent = i;
            finish();
        }

        @Override
        public void restartWithoutPyroWave(boolean keepSource) {
            pyroRestartIntent = ca.pyrovision.tv.PyroStream.restartIntent(getIntent(), 0, 0, 0, false, false);
            pyroRestartIntent.putExtra(ca.pyrovision.tv.PyroStream.EXTRA_CODEC,
                    pyroSession.codecPlan.fallbackPreference());
            if (keepSource) {
                for (String k : new String[]{ca.pyrovision.tv.PyroStream.EXTRA_SOURCE_KIND,
                        ca.pyrovision.tv.PyroStream.EXTRA_SOURCE_ID}) {
                    String v = getIntent().getStringExtra(k);
                    if (v != null) pyroRestartIntent.putExtra(k, v);
                }
            }
            pyroKeepShownSource(pyroRestartIntent);
            finish();
        }

        @Override
        public ca.pyrovision.tv.stream.LiveBitrate.Endpoint liveBitrateEndpoint() {
            try {
                final byte[] der = getIntent().getByteArrayExtra(EXTRA_SERVER_CERT);
                X509Certificate cert = der != null ? (X509Certificate) CertificateFactory.getInstance("X.509")
                        .generateCertificate(new ByteArrayInputStream(der)) : null;
                return new NvHTTP(new ComputerDetails.AddressTuple(getIntent().getStringExtra(EXTRA_HOST),
                        getIntent().getIntExtra(EXTRA_PORT, NvHTTP.DEFAULT_HTTP_PORT)),
                        getIntent().getIntExtra(EXTRA_HTTPS_PORT, 0), getIntent().getStringExtra(EXTRA_UNIQUEID),
                        cert, PlatformBinding.getCryptoProvider(Game.this)).liveBitrateEndpoint();
            } catch (Exception e) {
                LimeLog.warning("Pyrovision: no live bitrate endpoint: " + e);
                return null;
            }
        }

        @Override
        public float displayHz() {
            return desiredRefreshRate > 0 ? desiredRefreshRate : Float.NaN;
        }

        @Override
        public float panelHz() {
            Display d = pyroStreamDisplay();
            float hz = d != null ? d.getRefreshRate() : 0;
            return hz > 0 ? hz : Float.NaN;
        }

        @Override
        public void leaveSession() {
            pyroLeftShared = true;
            finish();
        }

        @Override
        public void endingStream() {
            pyroEndRequested = true;
        }

        @Override
        public void quitSession() {
            final String host = getIntent().getStringExtra(EXTRA_HOST);
            final int port = getIntent().getIntExtra(EXTRA_PORT, NvHTTP.DEFAULT_HTTP_PORT);
            final int httpsPort = getIntent().getIntExtra(EXTRA_HTTPS_PORT, 0);
            final String uniqueId = getIntent().getStringExtra(EXTRA_UNIQUEID);
            final byte[] der = getIntent().getByteArrayExtra(EXTRA_SERVER_CERT);
            final android.content.Context appContext = getApplicationContext();
            pyroQuitRequested = true;
            finish();
            new Thread(() -> {
                try {
                    X509Certificate cert = der != null ? (X509Certificate) CertificateFactory.getInstance("X.509")
                            .generateCertificate(new ByteArrayInputStream(der)) : null;
                    new NvHTTP(new ComputerDetails.AddressTuple(host, port), httpsPort, uniqueId, cert,
                            PlatformBinding.getCryptoProvider(appContext)).quitApp();
                } catch (Exception e) {
                    LimeLog.warning("Pyrovision: Moonlight quit failed: " + e);
                }
            }).start();
        }

        @Override
        public void inputCaptured(boolean captured) {
            pyroOverlayCaptured = captured;
            if (captured) {
                pyroCaptureApplied = true;
                pyroInputCaptured(true);
                return;
            }
            pyroApplyCapture();
        }

        @Override
        public void padKeys(ca.pyrovision.tv.stream.PadKeys.Mode mode, String game) {
            pyroPadKeys = mode;
            pyroPadKeysGame = game;
            if (controllerHandler != null) {
                controllerHandler.setPadKeys(mode, game);
            }
        }

        @Override
        public void focusStream() {
            streamView.requestFocus();
        }

        @Override
        public void toggleSoftKeyboard() {
            pyroToggleSoftKeyboard();
        }

        @Override
        public boolean softKeyboardShown() {
            return pyroSoftKeyboardShown();
        }

        @Override
        public void pressGuide() {
            if (controllerHandler != null) {
                controllerHandler.pressGuide();
            }
        }
    };

    private boolean pyroSoftKeyboardShown() {
        android.view.WindowInsets insets = streamView != null ? streamView.getRootWindowInsets() : null;
        return insets != null && insets.isVisible(android.view.WindowInsets.Type.ime());
    }

    private void pyroToggleSoftKeyboard() {
        final boolean shown = pyroSoftKeyboardShown();
        streamView.post(() -> {
            if (isFinishing() || isDestroyed()) {
                return;
            }
            InputMethodManager imm = (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
            if (shown) {
                boolean hidden = imm.hideSoftInputFromWindow(streamView.getWindowToken(), 0);
                if (!hidden) {
                    getWindow().getInsetsController().hide(android.view.WindowInsets.Type.ime());
                }
                LimeLog.info("Pyrovision: on-screen keyboard hide asked: hideSoftInputFromWindow=" + hidden
                        + (hidden ? "" : ", asked the insets controller"));
                return;
            }
            if (isInPictureInPictureMode() || (pyroOverlay != null && pyroOverlay.capturesInput())) {
                LimeLog.info("Pyrovision: on-screen keyboard show skipped (picture-in-picture or menu)");
                return;
            }
            if (!streamView.isFocused()) {
                streamView.requestFocus();
            }
            boolean ok = imm.showSoftInput(streamView, 0);
            if (!ok) {
                getWindow().getInsetsController().show(android.view.WindowInsets.Type.ime());
            }
            LimeLog.info("Pyrovision: on-screen keyboard show asked: showSoftInput=" + ok
                    + " (focused " + streamView.isFocused() + ", window focus " + streamView.hasWindowFocus()
                    + (ok ? ")" : "), asked the insets controller"));
        });
    }

    private final ca.pyrovision.tv.ui.DpadEcho pyroDpadEcho = new ca.pyrovision.tv.ui.DpadEcho();

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        switch (ca.pyrovision.tv.stream.StreamRecovery.key(pyroRecovery != null, event.getKeyCode(), event.getAction())) {
            case LEAVE:
                LimeLog.info("Pyrovision: " + KeyEvent.keyCodeToString(event.getKeyCode()) + " during the recovery: leaving");
                finish();
                return true;
            case CONSUME:
                return true;
            default:
                break;
        }
        if (pyroDpadEcho.drop(event)) {
            return true;
        }
        if (pyroOverlay != null && pyroOverlay.dispatchKey(event)) {
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public void openStreamMenu() {
        runOnUiThread(() -> {
            if (pyroOverlay != null) {
                pyroOverlay.openMenu();
            }
        });
    }

    @Override
    public void onUsbPermissionPromptStarting() {
        suppressPipRefCount++;
        updatePipAutoEnter();
    }

    @Override
    public void onUsbPermissionPromptCompleted() {
        suppressPipRefCount--;
        updatePipAutoEnter();
    }

    @Override
    public boolean onKey(View view, int keyCode, KeyEvent keyEvent) {
        switch (keyEvent.getAction()) {
            case KeyEvent.ACTION_DOWN:
                return handleKeyDown(keyEvent);
            case KeyEvent.ACTION_UP:
                return handleKeyUp(keyEvent);
            case KeyEvent.ACTION_MULTIPLE:
                return handleKeyMultiple(keyEvent);
            default:
                return false;
        }
    }
}
