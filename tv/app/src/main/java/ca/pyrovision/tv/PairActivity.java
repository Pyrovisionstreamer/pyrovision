package ca.pyrovision.tv;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Intent;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.provider.Settings;
import android.text.InputType;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;
import ca.pyrovision.tv.ui.PyroDialogs;

import ca.pyrovision.tv.core.computers.ComputerDatabaseManager;
import ca.pyrovision.tv.core.nvstream.http.ComputerDetails;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.Executors;

import ca.pyrovision.tv.link.LinkClient;
import ca.pyrovision.tv.link.LinkDiscovery;
import ca.pyrovision.tv.link.LinkManager;
import ca.pyrovision.tv.link.PairingSession;
import ca.pyrovision.tv.ui.Focus;
import ca.pyrovision.tv.ui.TouchUi;

public class PairActivity extends Activity {

    private final ca.pyrovision.tv.ui.DpadEcho dpadEcho = new ca.pyrovision.tv.ui.DpadEcho();

    @Override
    public boolean dispatchKeyEvent(android.view.KeyEvent event) {
        if (dpadEcho.drop(event)) {
            return true;
        }
        return super.dispatchKeyEvent(event);
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (!hasFocus) {
            dpadEcho.reset();
        }
    }
    private static final long RETRY_MS = 4000;

    private LinkManager link;
    private LinkDiscovery discovery;
    private PairingSession session;
    private ScheduledExecutorService pairExecutor;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ca.pyrovision.tv.link.PcChoices found = new ca.pyrovision.tv.link.PcChoices();

    private LinearLayout findPanel, codePanel, hostList;
    private android.view.View codeScroll;
    private TextView findStatus, codeHost, codeDigits, codeHelp, codeExpiry, codeButton, retryChip;
    private LinkDiscovery.Found pairingWith;
    private boolean resumed;
    private boolean showedUnreachable;
    private boolean showedSure;
    private boolean retried;
    private final Map<String, LinkDiscovery.Unreachable> named = new java.util.LinkedHashMap<>();

    private final Runnable autoRetry = new Runnable() {
        @Override
        public void run() {
            if (discovery == null || !discovery.hasUnreachable()) return;
            if (resumed && findPanel.getVisibility() == android.view.View.VISIBLE) {
                retried = true;
                discovery.retryUnreachable();
            }
            main.postDelayed(this, RETRY_MS);
        }
    };

    private final Runnable ticker = new Runnable() {
        @Override
        public void run() {
            if (session != null && session.state() == PairingSession.State.WAITING) {
                int left = session.secondsLeft();
                codeExpiry.setText(getString(R.string.pyro_pair_expires, left / 60, left % 60));
                main.postDelayed(this, 1000);
            }
        }
    };

    @Override
    protected void attachBaseContext(android.content.Context base) {
        ca.pyrovision.tv.core.utils.UiHelper.applyTvScale(this, base);
        super.attachBaseContext(base);
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(R.layout.pyro_activity_pair);
        TouchUi.backButton(this);
        link = LinkManager.get(this);

        findPanel = findViewById(R.id.findPanel);
        codePanel = findViewById(R.id.codePanel);
        codeScroll = findViewById(R.id.codeScroll);
        hostList = findViewById(R.id.hostList);
        findStatus = findViewById(R.id.findStatus);
        codeHost = findViewById(R.id.codeHost);
        codeDigits = findViewById(R.id.codeDigits);
        codeHelp = findViewById(R.id.codeHelp);
        codeExpiry = findViewById(R.id.codeExpiry);
        codeButton = findViewById(R.id.codeButton);

        retryChip = findViewById(R.id.retryChip);
        TextView manual = findViewById(R.id.manualChip);
        for (TextView chip : new TextView[]{retryChip, manual, codeButton}) Focus.lift(chip, 1.05f, null);
        boolean touch = TouchUi.touchOnly(this);
        TouchUi.fingerSize(retryChip, touch);
        TouchUi.fingerSize(manual, touch);
        TouchUi.fingerSize(codeButton, touch);
        retryChip.setOnClickListener(v -> {
            findStatus.setText(R.string.pyro_pair_looking);
            retried = true;
            discovery.retryUnreachable();
        });
        manual.setOnClickListener(v -> askForAddress());
        manual.requestFocus();

        startDiscovery();
        main.postDelayed(() -> {
            if (found.isEmpty() && !showedUnreachable && findPanel.getVisibility() == android.view.View.VISIBLE) {
                findStatus.setText(R.string.pyro_pair_none);
            }
        }, 8000);
    }

    @Override
    protected void onResume() {
        super.onResume();
        resumed = true;
    }

    @Override
    protected void onPause() {
        super.onPause();
        resumed = false;
    }

    private void startDiscovery() {
        List<String> extra = getIntent().getStringArrayListExtra(PyroStream.EXTRA_FALLBACK_ADDRESSES);
        discovery = new LinkDiscovery(this, link.http(), new LinkDiscovery.Listener() {
            @Override
            public void onFound(LinkDiscovery.Found host) {
                addHost(host);
            }

            @Override
            public void onUnreachable(LinkDiscovery.Unreachable u) {
                showUnreachable(u);
            }
        });
        new Thread(() -> {
            Set<String> addresses = new LinkedHashSet<>();
            if (extra != null) addresses.addAll(extra);
            Map<String, String> names = new HashMap<>();
            try {
                ComputerDatabaseManager db = new ComputerDatabaseManager(this);
                try {
                    for (ComputerDetails d : db.getAllComputers()) {
                        for (String a : PyroStream.addressesOf(d)) {
                            addresses.add(a);
                            if (d.name != null) names.put(a, d.name);
                        }
                    }
                } finally {
                    db.close();
                }
            } catch (RuntimeException e) {
                ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: couldn't read Moonlight's PCs: " + e);
            }
            main.post(() -> {
                if (isFinishing() || isDestroyed()) return;
                discovery.setKnownNames(names);
                discovery.start(new ArrayList<>(addresses));
            });
        }, "pyro-pair-pcs").start();
    }

    private void showUnreachable(LinkDiscovery.Unreachable u) {
        if (u.id != null) {
            for (LinkDiscovery.Found f : found.rows()) {
                if (f.id.equals(u.id)) return;
            }
        }
        boolean fromMoonlight = "moonlight".equals(u.via);
        if (fromMoonlight && (!found.isEmpty() || showedSure)) return;
        showedUnreachable = true;
        showedSure |= !fromMoonlight;
        named.put(u.address + ":" + u.port, u);
        findStatus.setText(getString(R.string.pyro_pair_unreachable, u.name != null ? u.name : u.address, u.port));
        if (retryChip.getVisibility() != android.view.View.VISIBLE) {
            retryChip.setVisibility(android.view.View.VISIBLE);
            if (found.isEmpty()) retryChip.requestFocus();
        }
        main.removeCallbacks(autoRetry);
        main.postDelayed(autoRetry, RETRY_MS);
    }

    private void addHost(LinkDiscovery.Found host) {
        int before = found.size();
        if (!found.add(host)) return;
        findStatus.setText(R.string.pyro_pair_found);
        retryChip.setVisibility(android.view.View.GONE);
        main.removeCallbacks(autoRetry);

        android.view.View focused = getCurrentFocus();
        int focusAt = focused != null && focused.getParent() == hostList ? hostList.indexOfChild(focused) : -1;
        hostList.removeAllViews();
        for (LinkDiscovery.Found f : found.rows()) hostList.addView(row(f), rowParams());
        if (focusAt >= 0 && hostList.getChildCount() > 0) {
            hostList.getChildAt(Math.min(focusAt, hostList.getChildCount() - 1)).requestFocus();
        } else if (before == 0 && found.size() == 1) {
            hostList.getChildAt(0).requestFocus();
        }

        if (showedUnreachable && retried && before == 0 && found.size() == 1
                && ca.pyrovision.tv.link.PcChoices.answersForAny(host, named.values())
                && findPanel.getVisibility() == android.view.View.VISIBLE) {
            showedUnreachable = false;
            beginPairing(host);
        }
    }

    private LinearLayout.LayoutParams rowParams() {
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        lp.bottomMargin = dp(6);
        return lp;
    }

    private TextView row(LinkDiscovery.Found host) {
        TextView row = new TextView(this);
        row.setBackgroundResource(R.drawable.pyro_row_bg);
        row.setFocusable(true);
        row.setClickable(true);
        row.setTextSize(16);
        row.setTextColor(getColor(R.color.pyro_text));
        row.setTypeface(getResources().getFont(R.font.outfit));
        int pad = dp(11);
        row.setPadding(dp(14), pad, dp(14), pad);
        row.setText(host.name + "   ·   " + host.address);
        row.setOnClickListener(v -> beginPairing(host));
        Focus.lift(row, 1.03f, null);
        return row;
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private void askForAddress() {
        final EditText input = new EditText(this);
        input.setHint(R.string.pyro_pair_manual_hint);
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_URI);
        input.setSingleLine(true);
        android.widget.FrameLayout field = new android.widget.FrameLayout(this);
        field.setPadding(dp(20), dp(4), dp(20), 0);
        field.addView(input);
        PyroDialogs.show(new AlertDialog.Builder(this)
                .setTitle(R.string.pyro_pair_manual)
                .setView(field)
                .setPositiveButton(R.string.pyro_ok, (d, w) -> {
                    ca.pyrovision.tv.link.HostAddress addr = ca.pyrovision.tv.link.HostAddress.parse(
                            input.getText().toString(), LinkClient.DEFAULT_PORT);
                    if (addr != null) {
                        findStatus.setText(R.string.pyro_pair_looking);
                        discovery.probeManual(addr.host, addr.port);
                    } else if (!input.getText().toString().trim().isEmpty()) {
                        findStatus.setText(R.string.pyro_bad_address);
                    }
                })
                .setNegativeButton(R.string.pyro_pair_cancel, null));
    }

    private String deviceName() {
        String name = Settings.Global.getString(getContentResolver(), Settings.Global.DEVICE_NAME);
        if (name == null || name.isEmpty()) {
            name = Build.MODEL != null ? Build.MODEL : getString(R.string.pyro_device_name_default);
        }
        return name;
    }

    private void beginPairing(LinkDiscovery.Found host) {
        pairingWith = host;
        findPanel.setVisibility(android.view.View.GONE);
        codePanel.setVisibility(android.view.View.VISIBLE);
        codeHost.setText(getString(R.string.pyro_pair_requesting, host.name));
        codeDigits.setText("····");
        codeHelp.setText(R.string.pyro_pair_code_help);
        codeExpiry.setText("");
        codeButton.setText(R.string.pyro_pair_cancel);
        codeButton.setOnClickListener(v -> cancelPairing());
        codeButton.requestFocus();
        // After layout, which scrolls to the focused button and can hide the code
        codeScroll.post(() -> codeScroll.scrollTo(0, 0));

        if (pairExecutor == null) {
            pairExecutor = Executors.newSingleThreadScheduledExecutor();
        }
        LinkClient anon = link.anonymousClient(host.address, host.port);
        final android.content.Context app = getApplicationContext();
        session = new PairingSession(anon, link.firstContact(host.address, host.port), link.store().isPinned(),
                link.store().deviceId(), deviceName(),
                () -> OnePairing.clientCertificatePem(ca.pyrovision.tv.core.binding.PlatformBinding
                        .getCryptoProvider(app).getPemEncodedClientCertificate()),
                pairExecutor, s -> main.post(() -> render(s)));
        session.start();
    }

    private void render(PairingSession s) {
        if (s != session) return;
        switch (s.state()) {
            case WAITING:
                codeHost.setText(pairingWith.name);
                codeDigits.setText(s.code());
                main.removeCallbacks(ticker);
                main.post(ticker);
                break;
            case APPROVED:
                try {
                    if (s.hostSpki() != null) {
                        link.completePairing(pairingWith, s.token(), s.engine(), s.hostSpki());
                    } else {
                        link.completePairing(pairingWith, s.token(), s.engine());
                    }
                } catch (ca.pyrovision.tv.link.LinkException e) {
                    showRetry(e.getMessage());
                    break;
                }
                android.widget.Toast.makeText(this, getString(R.string.pyro_pair_approved, pairingWith.name),
                        android.widget.Toast.LENGTH_LONG).show();
                Intent home = new Intent(this, HomeActivity.class);
                home.putExtra(HomeActivity.EXTRA_STAY, true);
                home.putExtra(HomeActivity.EXTRA_PAIR_STREAM, true);
                AppIntents.mark(home);
                home.addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP | Intent.FLAG_ACTIVITY_NEW_TASK);
                startActivity(home);
                finish();
                break;
            case DENIED:
                showRetry(getString(R.string.pyro_pair_denied));
                break;
            case EXPIRED:
                showRetry(getString(R.string.pyro_pair_expired));
                break;
            case REPLACED:
                showRetry(getString(R.string.pyro_pair_error_replaced));
                break;
            case FAILED:
                ca.pyrovision.tv.core.LimeLog.warning("Pyrovision: pairing failed (" + s.failure() + "): " + s.error());
                showRetry(failureText(s.failure(), s.failureCode()));
                break;
            default:
                break;
        }
    }

    private String failureText(PairingSession.Failure why, String code) {
        if (why == null) return getString(R.string.pyro_pair_error_lost);
        switch (why) {
            case BUSY:
                return getString(R.string.pyro_pair_error_busy);
            case REFUSED:
                return getString(R.string.pyro_pair_error_refused, code);
            case UNREACHABLE:
                return getString(R.string.pyro_pair_error_unreachable);
            case PC_ERROR:
                return getString(R.string.pyro_pair_error_pc, code);
            case INTERFERED:
                return getString(R.string.pyro_pair_error_interfered);
            case ENCRYPTED_ONLY:
                return getString(R.string.pyro_pair_error_encrypted_only);
            case LOST:
            default:
                return getString(R.string.pyro_pair_error_lost);
        }
    }

    private void showRetry(String message) {
        main.removeCallbacks(ticker);
        codeDigits.setText("····");
        codeHelp.setText(message);
        codeExpiry.setText("");
        codeButton.setText(R.string.pyro_pair_try_again);
        codeButton.setOnClickListener(v -> beginPairing(pairingWith));
        codeButton.requestFocus();
    }

    private void cancelPairing() {
        if (session != null) session.cancel();
        session = null;
        main.removeCallbacks(ticker);
        codePanel.setVisibility(android.view.View.GONE);
        findPanel.setVisibility(android.view.View.VISIBLE);
        if (hostList.getChildCount() > 0) hostList.getChildAt(0).requestFocus();
    }

    @Override
    public void onBackPressed() {
        if (codePanel.getVisibility() == android.view.View.VISIBLE) {
            cancelPairing();
            return;
        }
        super.onBackPressed();
    }

    @Override
    protected void onDestroy() {
        super.onDestroy();
        main.removeCallbacksAndMessages(null);
        if (session != null) session.cancel();
        if (discovery != null) discovery.stop();
        if (pairExecutor != null) pairExecutor.shutdownNow();
    }
}
