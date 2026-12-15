package dev.arona.browser;

import android.app.Activity;
import android.app.DownloadManager;
import android.app.KeyguardManager;
import android.content.Context;
import android.content.Intent;
import android.content.res.Configuration;
import android.hardware.biometrics.BiometricManager;
import android.hardware.biometrics.BiometricPrompt;
import android.os.Build;
import android.os.CancellationSignal;
import android.security.keystore.KeyGenParameterSpec;
import android.security.keystore.KeyProperties;

import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.security.KeyStore;
import javax.crypto.Cipher;
import javax.crypto.KeyGenerator;
import javax.crypto.SecretKey;
import javax.crypto.spec.GCMParameterSpec;

/** Static helpers called over JNI from gpui_android / arona_android. */
public final class PlatformBridge {
    private PlatformBridge() {}

    /** Registered at runtime by gpui_android (RegisterNatives). */
    static native void nativeReauthResult(long reqId, boolean success);

    // ---- HTTP -------------------------------------------------------------------------------

    public static final class HttpResult {
        public int status;
        public byte[] body;
        public String etag;
        public String lastModified;
        public String location;
        public String error;
    }

    /**
     * One HTTP exchange. Redirects are NOT followed: Rust re-validates every hop (SSRF checks).
     * {@code headers} is "Name: value" lines separated by '\n'. Bodies over {@code maxBytes} are an error.
     */
    public static HttpResult httpRequest(String method, String url, String agent, String headers,
                                         byte[] body, int timeoutMs, int maxBytes) {
        HttpResult r = new HttpResult();
        HttpURLConnection c = null;
        try {
            c = (HttpURLConnection) new URL(url).openConnection();
            c.setInstanceFollowRedirects(false);
            c.setConnectTimeout(timeoutMs);
            c.setReadTimeout(timeoutMs);
            c.setRequestMethod(method == null || method.isEmpty() ? "GET" : method);
            if (agent != null && !agent.isEmpty()) c.setRequestProperty("User-Agent", agent);
            if (headers != null) {
                for (String line : headers.split("\n")) {
                    int i = line.indexOf(':');
                    if (i > 0) c.setRequestProperty(line.substring(0, i).trim(), line.substring(i + 1).trim());
                }
            }
            if (body != null && body.length > 0) {
                c.setDoOutput(true);
                c.setFixedLengthStreamingMode(body.length);
                try (OutputStream o = c.getOutputStream()) { o.write(body); }
            }
            r.status = c.getResponseCode();
            r.etag = c.getHeaderField("ETag");
            r.lastModified = c.getHeaderField("Last-Modified");
            r.location = c.getHeaderField("Location");
            InputStream in = r.status >= 400 ? c.getErrorStream() : c.getInputStream();
            ByteArrayOutputStream out = new ByteArrayOutputStream();
            if (in != null) {
                try (InputStream is = in) {
                    byte[] buf = new byte[16 * 1024];
                    int n;
                    while ((n = is.read(buf)) > 0) {
                        out.write(buf, 0, n);
                        if (out.size() > maxBytes) { r.error = "response exceeds " + maxBytes + " bytes"; break; }
                    }
                }
            }
            r.body = out.toByteArray();
        } catch (Exception e) {
            r.error = e.toString();
            if (r.body == null) r.body = new byte[0];
        } finally {
            if (c != null) c.disconnect();
        }
        return r;
    }

    // ---- Keystore AES-GCM wrap --------------------------------------------------------------

    private static final String KEY_ALIAS = "dev.arona.browser.vault";
    private static final int IV_LEN = 12;

    private static SecretKey vaultKey() throws Exception {
        KeyStore ks = KeyStore.getInstance("AndroidKeyStore");
        ks.load(null);
        SecretKey k = (SecretKey) ks.getKey(KEY_ALIAS, null);
        if (k != null) return k;
        KeyGenerator g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
        g.init(new KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT | KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build());
        return g.generateKey();
    }

    /** Returns iv(12) || ciphertext+tag. */
    public static byte[] keystoreProtect(byte[] plain) throws Exception {
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.ENCRYPT_MODE, vaultKey());
        byte[] iv = c.getIV();
        byte[] ct = c.doFinal(plain);
        byte[] out = new byte[iv.length + ct.length];
        System.arraycopy(iv, 0, out, 0, iv.length);
        System.arraycopy(ct, 0, out, iv.length, ct.length);
        return out;
    }

    public static byte[] keystoreUnprotect(byte[] blob) throws Exception {
        if (blob == null || blob.length <= IV_LEN) throw new IllegalArgumentException("blob too short");
        Cipher c = Cipher.getInstance("AES/GCM/NoPadding");
        c.init(Cipher.DECRYPT_MODE, vaultKey(), new GCMParameterSpec(128, blob, 0, IV_LEN));
        return c.doFinal(blob, IV_LEN, blob.length - IV_LEN);
    }

    // ---- Biometric / device-credential reauth -----------------------------------------------

    /**
     * Result arrives via nativeReauthResult. A device with no lock screen has nothing to
     * authenticate against, so it succeeds immediately (same as the system's own behaviour).
     */
    public static void promptReauth(final Activity activity, final String title, final String subtitle, final long reqId) {
        activity.runOnUiThread(() -> {
            try {
                KeyguardManager km = (KeyguardManager) activity.getSystemService(Context.KEYGUARD_SERVICE);
                if (km == null || !km.isDeviceSecure()) { nativeReauthResult(reqId, true); return; }
                if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
                    // API 26-28: no framework BiometricPrompt with credential fallback; use the confirm-credential screen.
                    Intent i = km.createConfirmDeviceCredentialIntent(title, subtitle);
                    if (i == null || !(activity instanceof MainActivity)) { nativeReauthResult(reqId, false); return; }
                    ((MainActivity) activity).startReauth(i, reqId);
                    return;
                }
                BiometricPrompt.Builder b = new BiometricPrompt.Builder(activity).setTitle(title);
                if (subtitle != null && !subtitle.isEmpty()) b.setSubtitle(subtitle);
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    b.setAllowedAuthenticators(BiometricManager.Authenticators.DEVICE_CREDENTIAL
                            | BiometricManager.Authenticators.BIOMETRIC_WEAK);
                } else {
                    b.setDeviceCredentialAllowed(true);
                }
                b.build().authenticate(new CancellationSignal(), activity.getMainExecutor(),
                        new BiometricPrompt.AuthenticationCallback() {
                            @Override public void onAuthenticationSucceeded(BiometricPrompt.AuthenticationResult result) {
                                nativeReauthResult(reqId, true);
                            }
                            @Override public void onAuthenticationError(int code, CharSequence msg) {
                                nativeReauthResult(reqId, false);
                            }
                        });
            } catch (Throwable t) {
                nativeReauthResult(reqId, false);
            }
        });
    }

    // ---- Share / downloads / appearance -----------------------------------------------------

    public static void shareText(final Activity activity, final String title, final String text) {
        activity.runOnUiThread(() -> {
            Intent send = new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text);
            if (title != null && !title.isEmpty()) send.putExtra(Intent.EXTRA_SUBJECT, title);
            activity.startActivity(Intent.createChooser(send, title));
        });
    }

    public static void openAndroidDownloads(final Activity activity) {
        activity.runOnUiThread(() ->
                activity.startActivity(new Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)));
    }

    public static boolean isNightMode(Activity activity) {
        int ui = activity.getResources().getConfiguration().uiMode & Configuration.UI_MODE_NIGHT_MASK;
        return ui == Configuration.UI_MODE_NIGHT_YES;
    }
}
