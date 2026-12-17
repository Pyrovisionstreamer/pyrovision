package ca.pyrovision.tv.core.nvstream;

import android.app.ActivityManager;
import android.content.Context;
import android.net.ConnectivityManager;
import android.net.IpPrefix;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.NetworkInfo;
import android.net.RouteInfo;
import android.os.Build;

import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.nio.ByteBuffer;
import java.security.NoSuchAlgorithmException;
import java.security.SecureRandom;
import java.security.cert.X509Certificate;
import java.util.concurrent.Semaphore;

import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;

import org.xmlpull.v1.XmlPullParserException;

import ca.pyrovision.tv.R;
import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.nvstream.av.audio.AudioRenderer;
import ca.pyrovision.tv.core.nvstream.av.video.VideoDecoderRenderer;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;
import ca.pyrovision.tv.core.nvstream.http.HostHttpResponseException;
import ca.pyrovision.tv.core.nvstream.http.LimelightCryptoProvider;
import ca.pyrovision.tv.core.nvstream.http.NvApp;
import ca.pyrovision.tv.core.nvstream.http.NvHTTP;
import ca.pyrovision.tv.core.nvstream.http.PairingManager;
import ca.pyrovision.tv.core.nvstream.input.MouseButtonPacket;
import ca.pyrovision.tv.core.nvstream.jni.MoonBridge;

public class NvConnection {
    private LimelightCryptoProvider cryptoProvider;
    private String uniqueId;
    private ConnectionContext context;
    private static Semaphore connectionAllowed = new Semaphore(1);
    private final ca.pyrovision.tv.stream.ConnectionPermit permit =
            new ca.pyrovision.tv.stream.ConnectionPermit(connectionAllowed);
    private final boolean isMonkey;
    private final Context appContext;
    private volatile boolean resumeOnly;

    public NvConnection(Context appContext, ComputerDetails.AddressTuple host, int httpsPort, String uniqueId, StreamConfiguration config, LimelightCryptoProvider cryptoProvider, X509Certificate serverCert)
    {
        this.appContext = appContext;
        this.cryptoProvider = cryptoProvider;
        this.uniqueId = uniqueId;

        this.context = new ConnectionContext();
        this.context.serverAddress = host;
        this.context.httpsPort = httpsPort;
        this.context.streamConfig = config;
        this.context.serverCert = serverCert;

        this.context.riKey = generateRiAesKey();
        this.context.riKeyId = generateRiKeyId();

        this.isMonkey = ActivityManager.isUserAMonkey();
    }
    
    private static SecretKey generateRiAesKey() {
        try {
            KeyGenerator keyGen = KeyGenerator.getInstance("AES");

            keyGen.init(128);

            return keyGen.generateKey();
        } catch (NoSuchAlgorithmException e) {
            e.printStackTrace();
            throw new RuntimeException(e);
        }
    }
    
    private static int generateRiKeyId() {
        return new SecureRandom().nextInt();
    }

    public void setResumeOnly(boolean on) {
        resumeOnly = on;
        context.pyroReconnect = on;
    }


    public boolean pyroPcHasNoPadDriver() {
        return context.pyroNoPadDriver;
    }

    public void stop() {
        permit.stop(MoonBridge::interruptConnection, MoonBridge.class, () -> {
            MoonBridge.stopConnection();
            MoonBridge.cleanupBridge();
        });
    }

    private InetAddress resolveServerAddress() throws IOException {
        InetAddress[] addrs = InetAddress.getAllByName(context.serverAddress.address);
        for (InetAddress addr : addrs) {
            try (Socket s = new Socket()) {
                s.setSoLinger(true, 0);
                s.connect(new InetSocketAddress(addr, context.serverAddress.port), 1000);
                return addr;
            } catch (IOException e) {
                e.printStackTrace();
            }
        }

        if (addrs.length > 0) {
            return addrs[0];
        }
        else {
            throw new IOException("No addresses found for "+context.serverAddress);
        }
    }

    private int detectServerConnectionType() {
        ConnectivityManager connMgr = (ConnectivityManager) appContext.getSystemService(Context.CONNECTIVITY_SERVICE);
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            Network activeNetwork = ca.pyrovision.tv.stream.NetBinding.inUse(connMgr);
            if (activeNetwork != null) {
                NetworkCapabilities netCaps = connMgr.getNetworkCapabilities(activeNetwork);
                if (netCaps != null) {
                    if (netCaps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) ||
                            !netCaps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) {
                        return StreamConfiguration.STREAM_CFG_REMOTE;
                    }
                    else if (netCaps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) {
                        return StreamConfiguration.STREAM_CFG_REMOTE;
                    }
                }

                LinkProperties linkProperties = connMgr.getLinkProperties(activeNetwork);
                if (linkProperties != null) {
                    InetAddress serverAddress;
                    try {
                        serverAddress = resolveServerAddress();
                    } catch (IOException e) {
                        e.printStackTrace();

                        return StreamConfiguration.STREAM_CFG_AUTO;
                    }

                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        IpPrefix nat64Prefix = linkProperties.getNat64Prefix();
                        if (nat64Prefix != null && nat64Prefix.contains(serverAddress)) {
                            return StreamConfiguration.STREAM_CFG_REMOTE;
                        }
                    }

                    for (RouteInfo route : linkProperties.getRoutes()) {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && route.getType() != RouteInfo.RTN_UNICAST) {
                            continue;
                        }

                        if (route.matches(serverAddress)) {
                            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                                if (!route.hasGateway()) {
                                    return StreamConfiguration.STREAM_CFG_LOCAL;
                                }
                            }
                            else {
                                InetAddress gateway = route.getGateway();
                                if (gateway == null || gateway.isAnyLocalAddress()) {
                                    return StreamConfiguration.STREAM_CFG_LOCAL;
                                }
                            }
                        }
                    }
                }
            }
        }
        else {
            NetworkInfo activeNetworkInfo = connMgr.getActiveNetworkInfo();
            if (activeNetworkInfo != null) {
                switch (activeNetworkInfo.getType()) {
                    case ConnectivityManager.TYPE_VPN:
                    case ConnectivityManager.TYPE_MOBILE:
                    case ConnectivityManager.TYPE_MOBILE_DUN:
                    case ConnectivityManager.TYPE_MOBILE_HIPRI:
                    case ConnectivityManager.TYPE_MOBILE_MMS:
                    case ConnectivityManager.TYPE_MOBILE_SUPL:
                    case ConnectivityManager.TYPE_WIMAX:
                        return StreamConfiguration.STREAM_CFG_REMOTE;
                }
            }
        }

        return StreamConfiguration.STREAM_CFG_AUTO;
    }
    
    private boolean startApp() throws XmlPullParserException, IOException
    {
        NvHTTP h = new NvHTTP(context.serverAddress, context.httpsPort, uniqueId, context.serverCert, cryptoProvider);

        String serverInfo = h.getServerInfo(true);
        
        context.serverAppVersion = h.getServerVersion(serverInfo);
        if (context.serverAppVersion == null) {
            context.connListener.displayMessage(appContext.getString(R.string.conn_error_server_version));
            return false;
        }

        ComputerDetails details = h.getComputerDetails(serverInfo);
        context.isNvidiaServerSoftware = details.nvidiaServer;

        context.serverGfeVersion = h.getGfeVersion(serverInfo);
                
        if (h.getPairState(serverInfo) != PairingManager.PairState.PAIRED) {
            context.connListener.displayMessage(appContext.getString(R.string.conn_error_not_paired));
            return false;
        }

        context.serverCodecModeSupport = (int)h.getServerCodecModeSupport(serverInfo);
        context.pyroNoPadDriver = h.pyroPcHasNoPadDriver(serverInfo);

        context.negotiatedHdr = (context.streamConfig.getSupportedVideoFormats() & MoonBridge.VIDEO_FORMAT_MASK_10BIT) != 0;
        if ((context.serverCodecModeSupport & 0x20200) == 0 && context.negotiatedHdr) {
            context.connListener.displayTransientMessage(appContext.getString(R.string.stream_pc_no_hdr));
            context.negotiatedHdr = false;
        }
        
        if ((context.streamConfig.getWidth() > 4096 || context.streamConfig.getHeight() > 4096) &&
                (h.getServerCodecModeSupport(serverInfo) & 0x200) == 0 && context.isNvidiaServerSoftware) {
            context.connListener.displayMessage(appContext.getString(R.string.conn_error_pc_over_4k));
            return false;
        }
        else if ((context.streamConfig.getWidth() > 4096 || context.streamConfig.getHeight() > 4096) &&
                (context.streamConfig.getSupportedVideoFormats() & ~MoonBridge.VIDEO_FORMAT_MASK_H264) == 0) {
            context.connListener.displayMessage(appContext.getString(R.string.conn_error_device_over_4k));
            return false;
        }
        else if (context.streamConfig.getHeight() >= 2160 && !h.supports4K(serverInfo)) {
            context.connListener.displayTransientMessage(appContext.getString(R.string.stream_pc_no_4k));
            
            context.negotiatedWidth = 1920;
            context.negotiatedHeight = 1080;
        }
        else {
            context.negotiatedWidth = context.streamConfig.getWidth();
            context.negotiatedHeight = context.streamConfig.getHeight();
        }

        if (context.streamConfig.getRemote() == StreamConfiguration.STREAM_CFG_AUTO) {
            context.negotiatedRemoteStreaming = detectServerConnectionType();
            context.negotiatedPacketSize =
                    context.negotiatedRemoteStreaming == StreamConfiguration.STREAM_CFG_REMOTE ?
                            1024 : context.streamConfig.getMaxPacketSize();
        }
        else {
            context.negotiatedRemoteStreaming = context.streamConfig.getRemote();
            context.negotiatedPacketSize = context.streamConfig.getMaxPacketSize();
        }
        
        NvApp app = context.streamConfig.getApp();
        
        if (!context.streamConfig.getApp().isInitialized()) {
            LimeLog.info("Using deprecated app lookup method - Please specify an app ID in your StreamConfiguration instead");
            app = h.getAppByName(context.streamConfig.getApp().getAppName());
            if (app == null) {
                context.connListener.displayMessage(appContext.getString(R.string.conn_error_app_missing,
                        context.streamConfig.getApp().getAppName()));
                return false;
            }
        }
        
        ca.pyrovision.tv.stream.StreamRecovery.Hidden hidden = resumeOnly && h.getCurrentGame(serverInfo) <= 0
                ? ca.pyrovision.tv.stream.StreamRecovery.hiddenRunning(h.getAppList()) : null;
        if (resumeOnly && !ca.pyrovision.tv.stream.StreamRecovery.recoveryStart(
                h.getCurrentGame(serverInfo), app.getAppId(), hidden, app.getAppName())) {
            int running = h.getCurrentGame(serverInfo);
            ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: resume only: the PC runs app " + running
                    + ", not " + app.getAppId() + "; not starting it");
            context.connListener.resumeOnlyRefused(running <= 0 ? "no app runs" : "app " + running + " runs");
            return false;
        }

        if (resumeOnly && h.getCurrentGame(serverInfo) <= 0) {
            ca.pyrovision.tv.core.LimeLog.info("Pyrovision: recovery: " + hidden + " runs, started by another device; resuming it");
            if (!h.launchApp(context, "resume", app.getAppId(), context.negotiatedHdr)) {
                context.connListener.displayMessage(appContext.getString(R.string.conn_error_resume));
                return false;
            }
            LimeLog.info("Resumed existing game session");
            return true;
        }

        if (h.getCurrentGame(serverInfo) != 0) {
            try {
                if (h.getCurrentGame(serverInfo) == app.getAppId()) {
                    if (!h.launchApp(context, "resume", app.getAppId(), context.negotiatedHdr)) {
                        context.connListener.displayMessage(appContext.getString(R.string.conn_error_resume));
                        return false;
                    }
                } else {
                    return quitAndLaunch(h, context);
                }
            } catch (HostHttpResponseException e) {
                if (e.getErrorCode() == 470) {
                    context.connListener.displayMessage(appContext.getString(R.string.conn_error_not_yours_resume,
                            e.getErrorCode()));
                    return false;
                }
                else if (e.getErrorCode() == 525) {
                    context.connListener.displayMessage(appContext.getString(R.string.conn_error_minimized));
                    return false;
                } else {
                    throw e;
                }
            }
            
            LimeLog.info("Resumed existing game session");
            return true;
        }
        else {
            return launchNotRunningApp(h, context);
        }
    }

    protected boolean quitAndLaunch(NvHTTP h, ConnectionContext context) throws IOException,
            XmlPullParserException {
        try {
            if (!h.quitApp()) {
                context.connListener.displayMessage(appContext.getString(R.string.conn_error_still_running));
                return false;
            } 
        } catch (HostHttpResponseException e) {
            if (e.getErrorCode() == 599) {
                context.connListener.displayMessage(appContext.getString(R.string.conn_error_not_yours_quit,
                        e.getErrorCode()));
                return false;
            }
            else {
                throw e;
            }
        }

        return launchNotRunningApp(h, context);
    }
    
    private boolean launchNotRunningApp(NvHTTP h, ConnectionContext context)
            throws IOException, XmlPullParserException {
        if (!h.launchApp(context, "launch", context.streamConfig.getApp().getAppId(), context.negotiatedHdr)) {
            context.connListener.displayMessage(appContext.getString(R.string.conn_error_launch));
            return false;
        }
        
        LimeLog.info("Launched new game session");
        
        return true;
    }

    static void startRefused(String appName, boolean resumeOnly, HostHttpResponseException e,
            NvConnectionListener listener) {
        ca.pyrovision.tv.stream.StreamRecovery.ResumeRefusal refusal = resumeOnly
                ? ca.pyrovision.tv.stream.StreamRecovery.resumeRefusal(e.getErrorCode(), e.getErrorMessage())
                : ca.pyrovision.tv.stream.StreamRecovery.ResumeRefusal.OTHER;
        if (refusal != ca.pyrovision.tv.stream.StreamRecovery.ResumeRefusal.OTHER) {
            ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: resume only: the PC refused the resume ("
                    + e.getErrorCode() + " " + e.getErrorMessage() + "): " + refusal);
            listener.resumeOnlyRefused(refusal + " (" + e.getErrorCode() + ")");
        } else if (ca.pyrovision.tv.stream.GpuMemory.launchRefused(e.getErrorCode())) {
            listener.gpuMemoryRefused(e.getErrorMessage());
        } else if (ca.pyrovision.tv.stream.PcLocked.launchRefused(e.getErrorCode())) {
            listener.pcLockedRefused(e.getErrorMessage());
        } else {
            listener.displayMessage(e.getMessage());
        }
        listener.stageFailed(appName, 0, e.getErrorCode());
    }

    public void start(final AudioRenderer audioRenderer, final VideoDecoderRenderer videoDecoderRenderer, final NvConnectionListener connectionListener)
    {
        new Thread(new Runnable() {
            public void run() {
                context.connListener = connectionListener;
                context.videoCapabilities = videoDecoderRenderer.getCapabilities();

                String appName = context.streamConfig.getApp().getAppName();

                context.connListener.stageStarting(appName);

                try {
                    if (!startApp()) {
                        context.connListener.stageFailed(appName, 0, 0);
                        return;
                    }
                    context.connListener.stageComplete(appName);
                    videoDecoderRenderer.onServerCodecModeSupport(context.serverCodecModeSupport & 0xFFFFFFFFL);
                    context.videoCapabilities = videoDecoderRenderer.getCapabilities();
                } catch (HostHttpResponseException e) {
                    e.printStackTrace();
                    startRefused(appName, resumeOnly, e, context.connListener);
                    return;
                } catch (XmlPullParserException | IOException e) {
                    e.printStackTrace();
                    ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: start failed: " + e);
                    context.connListener.stageFailed(appName, MoonBridge.ML_PORT_FLAG_TCP_47984 | MoonBridge.ML_PORT_FLAG_TCP_47989, 0);
                    return;
                }

                ByteBuffer ib = ByteBuffer.allocate(16);
                ib.putInt(context.riKeyId);

                try {
                    permit.acquire();
                } catch (InterruptedException e) {
                    ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: start interrupted: " + e);
                    context.connListener.stageFailed(appName, 0, 0);
                    return;
                }

                synchronized (MoonBridge.class) {
                    if (!permit.mayStart()) {
                        LimeLog.info("Connection stopped before it started");
                        return;
                    }
                    MoonBridge.setupBridge(videoDecoderRenderer, audioRenderer, connectionListener);
                    int ret = MoonBridge.startConnection(context.serverAddress.address,
                            context.serverAppVersion, context.serverGfeVersion, context.rtspSessionUrl,
                            context.serverCodecModeSupport,
                            context.negotiatedWidth, context.negotiatedHeight,
                            context.streamConfig.getRefreshRate(), context.streamConfig.getBitrate(),
                            context.negotiatedPacketSize, context.negotiatedRemoteStreaming,
                            context.streamConfig.getAudioConfiguration().toInt(),
                            context.streamConfig.getSupportedVideoFormats(),
                            context.streamConfig.getClientRefreshRateX100(),
                            context.riKey.getEncoded(), ib.array(),
                            context.videoCapabilities,
                            context.streamConfig.getColorSpace(),
                            context.streamConfig.getColorRange(),
                            context.streamConfig.getPyroWaveLinkMbps(),
                            context.streamConfig.getPyroWavePaceMbps(),
                            context.streamConfig.getDecoderNudge(),
                            context.streamConfig.getLinkAnnouncementMbps(),
                            context.streamConfig.getRouteMedium(),
                            context.streamConfig.getRouteEstimateMbps(),
                            context.streamConfig.getRouteRadioMbps(),
                            context.streamConfig.getRouteLostAtMbps());
                    if (ret != 0) {
                        MoonBridge.cleanupBridge();
                        permit.giveBack();
                        return;
                    }
                }
            }
        }).start();
    }
    
    public void sendMouseMove(final short deltaX, final short deltaY)
    {
        if (!isMonkey) {
            MoonBridge.sendMouseMove(deltaX, deltaY);
        }
    }

    public void sendMousePosition(short x, short y, short referenceWidth, short referenceHeight)
    {
        if (!isMonkey) {
            MoonBridge.sendMousePosition(x, y, referenceWidth, referenceHeight);
        }
    }

    public void sendMouseMoveAsMousePosition(short deltaX, short deltaY, short referenceWidth, short referenceHeight)
    {
        if (!isMonkey) {
            MoonBridge.sendMouseMoveAsMousePosition(deltaX, deltaY, referenceWidth, referenceHeight);
        }
    }

    public void sendMouseButtonDown(final byte mouseButton)
    {
        if (!isMonkey) {
            MoonBridge.sendMouseButton(MouseButtonPacket.PRESS_EVENT, mouseButton);
        }
    }
    
    public void sendMouseButtonUp(final byte mouseButton)
    {
        if (!isMonkey) {
            MoonBridge.sendMouseButton(MouseButtonPacket.RELEASE_EVENT, mouseButton);
        }
    }
    
    public void sendControllerInput(final short controllerNumber,
            final short activeGamepadMask, final int buttonFlags,
            final byte leftTrigger, final byte rightTrigger,
            final short leftStickX, final short leftStickY,
            final short rightStickX, final short rightStickY)
    {
        if (!isMonkey) {
            MoonBridge.sendMultiControllerInput(controllerNumber, activeGamepadMask, buttonFlags,
                    leftTrigger, rightTrigger, leftStickX, leftStickY, rightStickX, rightStickY);
        }
    }

    public void sendKeyboardInput(final short keyMap, final byte keyDirection, final byte modifier, final byte flags) {
        if (!isMonkey) {
            MoonBridge.sendKeyboardInput(keyMap, keyDirection, modifier, flags);
        }
    }
    
    public void sendMouseScroll(final byte scrollClicks) {
        if (!isMonkey) {
            MoonBridge.sendMouseHighResScroll((short)(scrollClicks * 120));
        }
    }

    public void sendMouseHScroll(final byte scrollClicks) {
        if (!isMonkey) {
            MoonBridge.sendMouseHighResHScroll((short)(scrollClicks * 120));
        }
    }

    public void sendMouseHighResScroll(final short scrollAmount) {
        if (!isMonkey) {
            MoonBridge.sendMouseHighResScroll(scrollAmount);
        }
    }

    public void sendMouseHighResHScroll(final short scrollAmount) {
        if (!isMonkey) {
            MoonBridge.sendMouseHighResHScroll(scrollAmount);
        }
    }

    public int sendTouchEvent(byte eventType, int pointerId, float x, float y, float pressureOrDistance,
                              float contactAreaMajor, float contactAreaMinor, short rotation) {
        if (!isMonkey) {
            return MoonBridge.sendTouchEvent(eventType, pointerId, x, y, pressureOrDistance,
                    contactAreaMajor, contactAreaMinor, rotation);
        }
        else {
            return MoonBridge.LI_ERR_UNSUPPORTED;
        }
    }

    public int sendPenEvent(byte eventType, byte toolType, byte penButtons, float x, float y,
                            float pressureOrDistance, float contactAreaMajor, float contactAreaMinor,
                            short rotation, byte tilt) {
        if (!isMonkey) {
            return MoonBridge.sendPenEvent(eventType, toolType, penButtons, x, y, pressureOrDistance,
                    contactAreaMajor, contactAreaMinor, rotation, tilt);
        }
        else {
            return MoonBridge.LI_ERR_UNSUPPORTED;
        }
    }

    public int sendControllerArrivalEvent(byte controllerNumber, short activeGamepadMask, byte type,
                                          int supportedButtonFlags, short capabilities) {
        return MoonBridge.sendControllerArrivalEvent(controllerNumber, activeGamepadMask, type, supportedButtonFlags, capabilities);
    }

    public int sendControllerTouchEvent(byte controllerNumber, byte eventType, int pointerId,
                                        float x, float y, float pressure) {
        if (!isMonkey) {
            return MoonBridge.sendControllerTouchEvent(controllerNumber, eventType, pointerId, x, y, pressure);
        }
        else {
            return MoonBridge.LI_ERR_UNSUPPORTED;
        }
    }

    public int sendControllerMotionEvent(byte controllerNumber, byte motionType,
                                         float x, float y, float z) {
        if (!isMonkey) {
            return MoonBridge.sendControllerMotionEvent(controllerNumber, motionType, x, y, z);
        }
        else {
            return MoonBridge.LI_ERR_UNSUPPORTED;
        }
    }

    public void sendControllerBatteryEvent(byte controllerNumber, byte batteryState, byte batteryPercentage) {
        MoonBridge.sendControllerBatteryEvent(controllerNumber, batteryState, batteryPercentage);
    }

    public void sendUtf8Text(final String text) {
        if (!isMonkey) {
            MoonBridge.sendUtf8Text(text);
        }
    }
}
