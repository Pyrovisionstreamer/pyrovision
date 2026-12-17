package ca.pyrovision.tv.core.binding.crypto;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.io.StringWriter;
import java.math.BigInteger;
import java.security.KeyFactory;
import java.security.KeyPair;
import java.security.KeyPairGenerator;
import java.security.NoSuchAlgorithmException;
import java.security.PrivateKey;
import java.security.Provider;
import java.security.SecureRandom;
import java.security.cert.CertificateException;
import java.security.cert.CertificateFactory;
import java.security.cert.X509Certificate;
import java.security.spec.InvalidKeySpecException;
import java.security.spec.PKCS8EncodedKeySpec;
import java.util.Calendar;
import java.util.Date;
import java.util.Locale;

import org.bouncycastle.asn1.x500.X500Name;
import org.bouncycastle.asn1.x500.X500NameBuilder;
import org.bouncycastle.asn1.x500.style.BCStyle;
import org.bouncycastle.asn1.x509.SubjectPublicKeyInfo;
import org.bouncycastle.cert.X509v3CertificateBuilder;
import org.bouncycastle.cert.jcajce.JcaX509CertificateConverter;
import org.bouncycastle.jce.provider.BouncyCastleProvider;
import org.bouncycastle.openssl.jcajce.JcaPEMWriter;
import org.bouncycastle.operator.ContentSigner;
import org.bouncycastle.operator.jcajce.JcaContentSignerBuilder;

import android.annotation.SuppressLint;
import android.content.Context;
import android.util.Base64;

import ca.pyrovision.tv.core.LimeLog;
import ca.pyrovision.tv.core.nvstream.http.LimelightCryptoProvider;

public class AndroidCryptoProvider implements LimelightCryptoProvider {

    private final File certFile;
    private final File keyFile;
    private final File asideDir;
    private static final java.util.concurrent.atomic.AtomicBoolean asideMoved =
            new java.util.concurrent.atomic.AtomicBoolean();

    private X509Certificate cert;
    private PrivateKey key;
    private byte[] pemCertBytes;

    private static final Object globalCryptoLock = new Object();

    private static final Provider bcProvider = new BouncyCastleProvider();

    static final String CERT_FILE_NAME = "client.crt";
    static final String KEY_FILE_NAME = "client.key";

    private final Context appContext;
    private static long unreadableAt = -1;
    private static final long UNREADABLE_RETRY_MS = 10_000;

    public AndroidCryptoProvider(Context c) {
        String dataPath = c.getFilesDir().getAbsolutePath();
        Context app = c.getApplicationContext();
        appContext = app != null ? app : c;

        certFile = new File(dataPath + File.separator + CERT_FILE_NAME);
        keyFile = new File(dataPath + File.separator + KEY_FILE_NAME);
        File aside = null;
        try {
            aside = c.getNoBackupFilesDir();
            if (asideMoved.compareAndSet(false, true)) {
                ca.pyrovision.tv.AtomicFiles.moveAsideCopies(c.getFilesDir(), aside,
                        java.util.Arrays.asList(CERT_FILE_NAME, KEY_FILE_NAME));
            }
        } catch (RuntimeException e) {
        }
        asideDir = aside;
    }

    enum Loaded {
        OK,
        MISSING,
        UNREADABLE,
        CORRUPT
    }

    private Loaded loadCertKeyPair() {
        ca.pyrovision.tv.AtomicFiles.Read certRead = ca.pyrovision.tv.AtomicFiles.read(certFile);
        ca.pyrovision.tv.AtomicFiles.Read keyRead = ca.pyrovision.tv.AtomicFiles.read(keyFile);

        if (certRead.status == ca.pyrovision.tv.AtomicFiles.Status.UNREADABLE
                || keyRead.status == ca.pyrovision.tv.AtomicFiles.Status.UNREADABLE) {
            IOException e = certRead.error != null ? certRead.error : keyRead.error;
            ca.pyrovision.tv.Diagnostics.note(appContext, "this device's identity (" + CERT_FILE_NAME + ", "
                    + KEY_FILE_NAME + ") couldn't be read; kept as it is: " + e.getClass().getName() + ": " + e.getMessage());
            return Loaded.UNREADABLE;
        }

        if (certRead.status == ca.pyrovision.tv.AtomicFiles.Status.MISSING
                || keyRead.status == ca.pyrovision.tv.AtomicFiles.Status.MISSING) {
            LimeLog.info("Missing cert or key; need to generate a new one");
            return Loaded.MISSING;
        }

        try {
            CertificateFactory certFactory = CertificateFactory.getInstance("X.509", bcProvider);
            X509Certificate loadedCert = (X509Certificate) certFactory.generateCertificate(new ByteArrayInputStream(certRead.bytes));
            KeyFactory keyFactory = KeyFactory.getInstance("RSA", bcProvider);
            PrivateKey loadedKey = keyFactory.generatePrivate(new PKCS8EncodedKeySpec(keyRead.bytes));
            if (!ca.pyrovision.tv.IdentityPair.matches(loadedCert.getPublicKey(), loadedKey)) {
                ca.pyrovision.tv.Diagnostics.note(appContext, "this device's key isn't its certificate's");
                return Loaded.CORRUPT;
            }
            cert = loadedCert;
            pemCertBytes = certRead.bytes;
            key = loadedKey;
        } catch (CertificateException e) {
            ca.pyrovision.tv.Diagnostics.note(appContext, "this device's certificate is corrupt: " + e);
            return Loaded.CORRUPT;
        } catch (NoSuchAlgorithmException e) {
            throw new RuntimeException(e);
        } catch (InvalidKeySpecException e) {
            ca.pyrovision.tv.Diagnostics.note(appContext, "this device's key is corrupt: " + e);
            return Loaded.CORRUPT;
        }

        return Loaded.OK;
    }

    private void loadOrGenerate() {
        long now = android.os.SystemClock.uptimeMillis();
        if (unreadableAt >= 0 && now - unreadableAt < UNREADABLE_RETRY_MS) {
            return;
        }
        Loaded l = loadCertKeyPair();
        unreadableAt = l == Loaded.UNREADABLE ? now : -1;
        switch (l) {
            case OK:
            case UNREADABLE:
                return;
            case CORRUPT:
            default:
                java.util.List<File> there = new java.util.ArrayList<>();
                for (File f : new File[]{certFile, keyFile}) {
                    if (ca.pyrovision.tv.AtomicFiles.stat(f).status == ca.pyrovision.tv.AtomicFiles.Status.OK) {
                        there.add(f);
                    }
                }
                java.util.Map<File, File> moved = ca.pyrovision.tv.AtomicFiles.setAsideEvent(there, System.currentTimeMillis(), asideDir);
                if (moved.size() != there.size()) {
                    ca.pyrovision.tv.Diagnostics.note(appContext, "this device's identity couldn't be set aside; no new identity"
                            + (moved.isEmpty() ? "" : "; still set aside: " + moved.values()));
                    return;
                }
                if (l == Loaded.CORRUPT) {
                    ca.pyrovision.tv.Diagnostics.note(appContext, "making a new identity for this device (the old one is kept as .bad)");
                }
                generateCertKeyPair();
        }
    }

    @SuppressLint("TrulyRandom")
    private boolean generateCertKeyPair() {
        byte[] snBytes = new byte[8];
        new SecureRandom().nextBytes(snBytes);

        KeyPair keyPair;
        try {
            KeyPairGenerator keyPairGenerator = KeyPairGenerator.getInstance("RSA", bcProvider);
            keyPairGenerator.initialize(2048);
            keyPair = keyPairGenerator.generateKeyPair();
        } catch (NoSuchAlgorithmException e) {
            throw new RuntimeException(e);
        }

        Date now = new Date();

        Calendar calendar = Calendar.getInstance();
        calendar.setTime(now);
        calendar.add(Calendar.YEAR, 20);
        Date expirationDate = calendar.getTime();

        BigInteger serial = new BigInteger(snBytes).abs();

        X500NameBuilder nameBuilder = new X500NameBuilder(BCStyle.INSTANCE);
        nameBuilder.addRDN(BCStyle.CN, "NVIDIA GameStream Client");
        X500Name name = nameBuilder.build();

        X509v3CertificateBuilder certBuilder = new X509v3CertificateBuilder(name, serial, now, expirationDate, Locale.ENGLISH, name,
            SubjectPublicKeyInfo.getInstance(keyPair.getPublic().getEncoded()));

        try {
            ContentSigner sigGen = new JcaContentSignerBuilder("SHA256withRSA").setProvider(bcProvider).build(keyPair.getPrivate());
            cert = new JcaX509CertificateConverter().setProvider(bcProvider).getCertificate(certBuilder.build(sigGen));
            key = keyPair.getPrivate();
        } catch (Exception e) {
            throw new RuntimeException(e);
        }

        LimeLog.info("Generated a new key pair");

        saveCertKeyPair();

        return true;
    }

    private void saveCertKeyPair() {
        try {
            StringWriter strWriter = new StringWriter();
            try (final JcaPEMWriter pemWriter = new JcaPEMWriter(strWriter)) {
                pemWriter.writeObject(cert);
            }

            StringBuilder pem = new StringBuilder();
            String pemStr = strWriter.getBuffer().toString();
            for (int i = 0; i < pemStr.length(); i++) {
                char c = pemStr.charAt(i);
                if (c != '\r')
                    pem.append(c);
            }
            pemCertBytes = pem.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8);

            ca.pyrovision.tv.AtomicFiles.write(keyFile, key.getEncoded());
            ca.pyrovision.tv.AtomicFiles.write(certFile, pemCertBytes);

            LimeLog.info("Saved generated key pair to disk");
        } catch (IOException e) {
            ca.pyrovision.tv.Diagnostics.note(appContext, "this device's new identity couldn't be written: " + e);
        }
    }

    public X509Certificate getClientCertificate() {
        synchronized (globalCryptoLock) {
            if (cert != null) {
                return cert;
            }

            loadOrGenerate();
            return cert;
        }
    }

    public PrivateKey getClientPrivateKey() {
        synchronized (globalCryptoLock) {
            if (key != null) {
                return key;
            }

            loadOrGenerate();
            return key;
        }
    }

    public byte[] getPemEncodedClientCertificate() {
        synchronized (globalCryptoLock) {
            getClientCertificate();

            return pemCertBytes;
        }
    }

    @Override
    public String encodeBase64String(byte[] data) {
        return Base64.encodeToString(data, Base64.NO_WRAP);
    }
}
