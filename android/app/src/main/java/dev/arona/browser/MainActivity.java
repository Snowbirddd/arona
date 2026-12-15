package dev.arona.browser;

import android.app.Activity;
import android.content.ClipData;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.database.Cursor;
import android.net.Uri;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import android.view.View;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import androidx.activity.OnBackPressedCallback;
import androidx.activity.result.ActivityResultLauncher;
import androidx.activity.result.contract.ActivityResultContracts;
import androidx.core.content.ContextCompat;
import androidx.core.graphics.Insets;
import androidx.core.view.ViewCompat;
import androidx.core.view.WindowCompat;
import androidx.core.view.WindowInsetsCompat;
import com.google.androidgamesdk.GameActivity;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.function.Consumer;

public class MainActivity extends GameActivity {
    public WebHost webHost;

    static {
        System.loadLibrary("arona");
    }

    // Registered at runtime by gpui_android (RegisterNatives) once android_main is up; until
    // then events are buffered here (see onNativeReady).
    static native void nativeInsetsChanged(int top, int left, int bottom, int right, int imeBottom);
    static native void nativeOpenUrl(String url);
    static native void nativePathResult(long reqId, String[] paths);
    static native void nativeAppearanceChanged();
    static native void nativeBackPressed();

    private boolean nativeReady;
    private final List<String> pendingUrls = new ArrayList<>();
    private int[] lastInsets;
    private boolean lastNight;

    private ActivityResultLauncher<Intent> fileChooserLauncher;
    private ActivityResultLauncher<Intent> safLauncher;
    private ActivityResultLauncher<Intent> reauthLauncher;
    private ActivityResultLauncher<String[]> permissionLauncher;
    private OnBackPressedCallback backCallback;

    private ValueCallback<Uri[]> fileChooserCallback;
    private Consumer<Boolean> permissionCallback;
    private long safReq = -1;
    private boolean safCreate;
    private long reauthReq = -1;

    private static void deleteTree(File f) {
        if (f == null || !f.exists()) return;
        File[] children = f.listFiles();
        if (children != null) {
            for (File c : children) deleteTree(c);
        }
        f.delete();
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // Edge-to-edge: GPUI draws under the system bars and applies safe-area insets itself.
        WindowCompat.setDecorFitsSystemWindows(getWindow(), false);
        super.onCreate(savedInstanceState);
        deleteTree(new File(getCacheDir(), "picked"));
        webHost = new WebHost(this);
        lastNight = isNight(getResources().getConfiguration());

        fileChooserLauncher = registerForActivityResult(new ActivityResultContracts.StartActivityForResult(), r -> {
            ValueCallback<Uri[]> cb = fileChooserCallback;
            fileChooserCallback = null;
            if (cb == null) return;
            // parseResult yields null for cancel / empty, which is what WebView expects.
            cb.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(r.getResultCode(), r.getData()));
        });
        permissionLauncher = registerForActivityResult(new ActivityResultContracts.RequestMultiplePermissions(), grants -> {
            Consumer<Boolean> cb = permissionCallback;
            permissionCallback = null;
            if (cb == null) return;
            boolean all = true;
            for (Map.Entry<String, Boolean> e : grants.entrySet()) all &= e.getValue();
            cb.accept(all);
        });
        safLauncher = registerForActivityResult(new ActivityResultContracts.StartActivityForResult(), r -> {
            final long req = safReq;
            final boolean create = safCreate;
            safReq = -1;
            if (req < 0) return;
            final Intent data = r.getData();
            if (r.getResultCode() != Activity.RESULT_OK || data == null) { nativePathResult(req, null); return; }
            // Copying out of a content provider can be slow: keep it off the UI thread.
            new Thread(() -> {
                try {
                    nativePathResult(req, create ? createdPath(data.getData()) : pickedPaths(data));
                } catch (Throwable t) {
                    nativePathResult(req, null);
                }
            }, "saf-result").start();
        });
        reauthLauncher = registerForActivityResult(new ActivityResultContracts.StartActivityForResult(), r -> {
            long req = reauthReq;
            reauthReq = -1;
            if (req >= 0) PlatformBridge.nativeReauthResult(req, r.getResultCode() == Activity.RESULT_OK);
        });

        // Back is enabled only while GPUI has an in-app back stack; otherwise the system default runs.
        backCallback = new OnBackPressedCallback(false) {
            @Override public void handleOnBackPressed() {
                if (nativeReady) nativeBackPressed();
            }
        };
        getOnBackPressedDispatcher().addCallback(this, backCallback);

        View decor = getWindow().getDecorView();
        ViewCompat.setOnApplyWindowInsetsListener(decor, (v, insets) -> {
            Insets bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() | WindowInsetsCompat.Type.displayCutout());
            Insets ime = insets.getInsets(WindowInsetsCompat.Type.ime());
            emitInsets(new int[] {bars.top, bars.left, bars.bottom, bars.right, ime.bottom});
            return ViewCompat.onApplyWindowInsets(v, insets);
        });
        ViewCompat.requestApplyInsets(decor);

        forwardIntent(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        forwardIntent(intent);
    }

    @Override
    public void onConfigurationChanged(Configuration newConfig) {
        super.onConfigurationChanged(newConfig);
        boolean night = isNight(newConfig);
        if (night != lastNight) {
            lastNight = night;
            if (nativeReady) nativeAppearanceChanged();
        }
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        View decor = getWindow().getDecorView();
        decor.setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
    }

    private static boolean isNight(Configuration c) {
        return (c.uiMode & Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES;
    }

    // ---- native handshake ---------------------------------------------------------------------

    /** Called by gpui_android right after it registers the natives above; flushes anything buffered. */
    public synchronized void onNativeReady() {
        nativeReady = true;
        for (String u : pendingUrls) nativeOpenUrl(u);
        pendingUrls.clear();
        if (lastInsets != null) {
            nativeInsetsChanged(lastInsets[0], lastInsets[1], lastInsets[2], lastInsets[3], lastInsets[4]);
        }
    }

    private synchronized void emitInsets(int[] i) {
        lastInsets = i;
        if (nativeReady) nativeInsetsChanged(i[0], i[1], i[2], i[3], i[4]);
    }

    private synchronized void forwardIntent(Intent intent) {
        Uri u = intent == null ? null : intent.getData();
        if (u == null) return;
        String s = u.getScheme();
        if (!"http".equals(s) && !"https".equals(s) && !"arona".equals(s)) return;
        if (nativeReady) nativeOpenUrl(u.toString()); else pendingUrls.add(u.toString());
    }

    // ---- called from Rust / WebHost -----------------------------------------------------------

    public void moveAppToBackground() {
        runOnUiThread(() -> moveTaskToBack(true));
    }

    public void setBackEnabled(final boolean enabled) {
        runOnUiThread(() -> { if (backCallback != null) backCallback.setEnabled(enabled); });
    }

    /** WebView {@code <input type="file">}. Cancel delivers null, as WebView requires. */
    public void requestFileChooser(final ValueCallback<Uri[]> callback, final String[] acceptTypes, final boolean allowMultiple) {
        runOnUiThread(() -> {
            if (fileChooserCallback != null) fileChooserCallback.onReceiveValue(null);
            fileChooserCallback = callback;
            Intent i = new Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE)
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, allowMultiple);
            List<String> types = new ArrayList<>();
            if (acceptTypes != null) for (String t : acceptTypes) if (t != null && t.contains("/")) types.add(t);
            if (types.size() == 1) i.setType(types.get(0));
            else {
                i.setType("*/*");
                if (!types.isEmpty()) i.putExtra(Intent.EXTRA_MIME_TYPES, types.toArray(new String[0]));
            }
            try {
                fileChooserLauncher.launch(i);
            } catch (Exception e) {
                fileChooserCallback = null;
                callback.onReceiveValue(null);
            }
        });
    }

    /** Requests only the dangerous permissions not yet granted; callback(true) iff all end up granted. */
    public void requestWebPermissions(final String[] permissions, final Consumer<Boolean> callback) {
        runOnUiThread(() -> {
            List<String> missing = new ArrayList<>();
            for (String p : permissions) {
                if (ContextCompat.checkSelfPermission(this, p) != PackageManager.PERMISSION_GRANTED) missing.add(p);
            }
            if (missing.isEmpty()) { callback.accept(true); return; }
            if (permissionCallback != null) permissionCallback.accept(false);
            permissionCallback = callback;
            permissionLauncher.launch(missing.toArray(new String[0]));
        });
    }

    /** Result -> nativePathResult(reqId, paths); paths == null means cancelled. */
    public void openSafPaths(final boolean multiple, final boolean directories, final long reqId) {
        runOnUiThread(() -> {
            Intent i;
            if (directories) {
                i = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
            } else {
                i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
                        .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple);
            }
            launchSaf(i, reqId, false);
        });
    }

    public void createSafDocument(final String suggestedName, final long reqId) {
        runOnUiThread(() -> launchSaf(new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                .setType("*/*").putExtra(Intent.EXTRA_TITLE, suggestedName == null ? "" : suggestedName), reqId, true));
    }

    /** API 26-28 device-credential fallback for PlatformBridge.promptReauth. */
    void startReauth(Intent confirm, long reqId) {
        reauthReq = reqId;
        reauthLauncher.launch(confirm);
    }

    private void launchSaf(Intent i, long reqId, boolean create) {
        if (safReq >= 0) nativePathResult(safReq, null);
        safReq = reqId;
        safCreate = create;
        try {
            safLauncher.launch(i);
        } catch (Exception e) {
            safReq = -1;
            nativePathResult(reqId, null);
        }
    }

    // ---- SAF result handling (background thread) ----------------------------------------------

    /**
     * Files are copied into the cache dir so Rust gets a plain readable path. A picked directory
     * has no path equivalent: its tree content:// URI is returned (persistable grant taken).
     */
    private String[] pickedPaths(Intent data) throws Exception {
        List<Uri> uris = new ArrayList<>();
        ClipData clip = data.getClipData();
        if (clip != null) for (int n = 0; n < clip.getItemCount(); n++) uris.add(clip.getItemAt(n).getUri());
        else if (data.getData() != null) uris.add(data.getData());
        if (uris.isEmpty()) return null;
        List<String> out = new ArrayList<>();
        for (Uri u : uris) {
            if (android.provider.DocumentsContract.isTreeUri(u)) {
                try {
                    getContentResolver().takePersistableUriPermission(u,
                            Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
                } catch (Exception ignored) {}
                out.add(u.toString());
                continue;
            }
            File dir = new File(getCacheDir(), "picked/" + System.nanoTime());
            if (!dir.mkdirs()) throw new java.io.IOException("cache dir");
            File f = new File(dir, displayName(u));
            try (InputStream in = getContentResolver().openInputStream(u); OutputStream o = new FileOutputStream(f)) {
                if (in == null) throw new java.io.IOException("open " + u);
                byte[] buf = new byte[64 * 1024];
                int n;
                while ((n = in.read(buf)) > 0) o.write(buf, 0, n);
            }
            out.add(f.getAbsolutePath());
        }
        return out.toArray(new String[0]);
    }

    /** A new document is exposed as /proc/self/fd/N (fd detached, owned by the caller). */
    private String[] createdPath(Uri u) throws Exception {
        if (u == null) return null;
        ParcelFileDescriptor pfd = getContentResolver().openFileDescriptor(u, "rwt");
        if (pfd == null) return null;
        return new String[] {"/proc/self/fd/" + pfd.detachFd()};
    }

    private String displayName(Uri u) {
        String name = null;
        try (Cursor c = getContentResolver().query(u, new String[] {OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) name = c.getString(0);
        } catch (Exception ignored) {}
        if (name == null || name.isEmpty()) name = "file";
        return new File(name).getName();
    }
}
