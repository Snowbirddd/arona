package dev.arona.browser;

import android.Manifest;
import android.app.Activity;
import android.app.AlertDialog;
import android.app.DownloadManager;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.database.Cursor;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.net.Uri;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.os.Message;
import android.os.SystemClock;
import android.view.MotionEvent;
import android.view.View;
import android.webkit.CookieManager;
import android.webkit.GeolocationPermissions;
import android.webkit.JavascriptInterface;
import android.webkit.PermissionRequest;
import android.webkit.URLUtil;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import androidx.webkit.ScriptHandler;
import androidx.webkit.WebViewCompat;
import androidx.webkit.WebViewFeature;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;
import org.json.JSONException;
import org.json.JSONObject;
import org.json.JSONTokener;

/** Hosts one System WebView per Arona tab, layered over the GPUI surface. Driven from Rust via JNI. */
public final class WebHost {
    static final int VIEW_READY = 0, NAV_START = 1, NAV_DONE = 2, URL = 3, TITLE = 4, FAVICON = 5,
            HISTORY = 6, NEW_WINDOW = 7, FOCUSED = 9, FULLSCREEN = 10, CONTEXT_MENU = 11;

    /** Download states reported through {@link #nativeDownloadEvent}. */
    static final int DL_STARTED = 0, DL_PROGRESS = 1, DL_DONE = 2, DL_CANCELED = 3, DL_FAILED = 4, DL_PAUSED = 5;

    static native void nativeEvent(int kind, String tab, String s1, String s2, int n1, int n2, byte[] bytes);

    /** Page -> Rust: the raw JSON string passed to {@code window.chrome.webview.postMessage}. */
    static native void nativeBridgeMessage(String tab, String json);

    /** True when the request must be blocked; Rust emits {@code AdBlocked} itself. */
    static native boolean nativeShouldBlockWithDetails(String tab, String url, String pageUrl, String resourceType);

    /** 0 = ask, 1 = allow, 2 = block for {@code kind} in camera|microphone|geolocation. */
    static native int nativeCheckSitePermission(String origin, String kind);

    static native void nativeDownloadEvent(String tab, int id, int state, String filename, String url, String path,
                                           long received, long total, long speed);

    /** Page probe for the long-press menu: link / image / selection / editable under (x, y) device px. */
    private static final String HIT_JS = "(function(x,y){var r=window.devicePixelRatio||1;x/=r;y/=r;"
            + "var e=document.elementFromPoint(x,y),a=e&&e.closest&&e.closest('a[href]'),"
            + "i=e&&e.closest&&e.closest('img'),ed=!!(e&&(e.isContentEditable||/^(input|textarea)$/i.test(e.tagName)));"
            + "return {link:a?a.href:'',image:i?(i.currentSrc||i.src):'',sel:String(window.getSelection()),"
            + "edit:ed,page:location.href};})(";

    private static final String COPY_JS = "(function(){var a=document.activeElement;"
            + "if(a&&a.selectionStart!=null&&a.selectionEnd>a.selectionStart)return a.value.substring(a.selectionStart,a.selectionEnd);"
            + "return String(window.getSelection());})()";

    private static final class Dl {
        long dmId;
        String tab, url, filename, path;
        long lastBytes, lastMs;
    }

    private final Activity activity;
    private final FrameLayout root;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Map<String, WebView> views = new HashMap<>();
    private final Map<String, ScriptHandler> scripts = new HashMap<>();
    // Read from WebView IO threads in shouldInterceptRequest.
    private final Map<String, String> pageUrls = new ConcurrentHashMap<>();
    private final Map<String, View> customViews = new HashMap<>();
    private final Map<String, WebChromeClient.CustomViewCallback> customCbs = new HashMap<>();
    private final Map<String, float[]> touches = new HashMap<>();
    private final Map<Integer, Dl> downloads = new HashMap<>();
    private int nextDownloadId = 1;
    private boolean polling;

    public WebHost(Activity activity) {
        this.activity = activity;
        root = new FrameLayout(activity);
        activity.addContentView(root, new FrameLayout.LayoutParams(-1, -1));
    }

    private void ui(Runnable r) {
        activity.runOnUiThread(r);
    }

    public void create(String tab, String url, String script, boolean incognito, int bg) {
        ui(() -> {
            if (views.containsKey(tab)) return;
            WebView w = new WebView(activity);
            w.setBackgroundColor(Color.rgb((bg >> 16) & 255, (bg >> 8) & 255, bg & 255));
            WebSettings s = w.getSettings();
            s.setJavaScriptEnabled(true);
            s.setDomStorageEnabled(true);
            s.setSupportMultipleWindows(true);
            s.setJavaScriptCanOpenWindowsAutomatically(true);
            s.setMediaPlaybackRequiresUserGesture(false);
            s.setBuiltInZoomControls(true);
            s.setDisplayZoomControls(false);
            if (incognito) {
                s.setCacheMode(WebSettings.LOAD_NO_CACHE);
                s.setSaveFormData(false);
            }
            w.setVisibility(View.INVISIBLE);
            w.setWebViewClient(client(tab));
            w.setWebChromeClient(chrome(tab));
            installBridge(w, tab);
            w.setDownloadListener((u, ua, cd, mime, len) -> download(tab, u, ua, cd, mime));
            w.setOnFocusChangeListener((v, f) -> { if (f) nativeEvent(FOCUSED, tab, "", "", 0, 0, null); });
            w.setOnTouchListener((v, e) -> {
                if (e.getActionMasked() == MotionEvent.ACTION_DOWN) touches.put(tab, new float[]{e.getX(), e.getY()});
                return false;
            });
            w.setOnLongClickListener(v -> longPress(tab, w));
            root.addView(w, new FrameLayout.LayoutParams(1, 1));
            views.put(tab, w);
            setScript(tab, script);
            nativeEvent(VIEW_READY, tab, "", "", 0, 0, null);
            if (url != null && !url.isEmpty()) w.loadUrl(url);
        });
    }

    /** Exposes {@code __aronaBridge.postMessage(string)}; the init-script shim maps chrome.webview onto it. */
    private void installBridge(WebView w, String tab) {
        try {
            if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
                WebViewCompat.addWebMessageListener(w, "__aronaBridge", Set.of("*"), (v, m, origin, isMain, reply) -> {
                    String d = m.getData();
                    if (isMain && d != null) nativeBridgeMessage(tab, d);
                });
                return;
            }
        } catch (RuntimeException ignored) {
            // fall through to the JavascriptInterface path
        }
        w.addJavascriptInterface(new Object() {
            @JavascriptInterface public void postMessage(String m) { if (m != null) nativeBridgeMessage(tab, m); }
        }, "__aronaBridge");
    }

    private WebViewClient client(String tab) {
        return new WebViewClient() {
            @Override public void onPageStarted(WebView v, String url, Bitmap icon) {
                pageUrls.put(tab, url);
                nativeEvent(NAV_START, tab, url, "", 0, 0, null);
                nativeEvent(URL, tab, url, "", 0, 0, null);
            }
            @Override public void onPageFinished(WebView v, String url) {
                nativeEvent(NAV_DONE, tab, url, "", 1, 0, null);
                history(tab, v);
            }
            @Override public void doUpdateVisitedHistory(WebView v, String url, boolean reload) {
                nativeEvent(URL, tab, url, "", 0, 0, null);
                history(tab, v);
            }
            @Override public void onReceivedError(WebView v, WebResourceRequest r, android.webkit.WebResourceError e) {
                if (r.isForMainFrame()) nativeEvent(NAV_DONE, tab, r.getUrl().toString(), "", 0, 0, null);
            }
            @Override public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) {
                if (r.isForMainFrame()) return null;
                String page = pageUrls.get(tab);
                if (nativeShouldBlockWithDetails(tab, r.getUrl().toString(), page == null ? "" : page, resourceType(r))) {
                    return new WebResourceResponse("text/plain", "utf-8", new ByteArrayInputStream(new byte[0]));
                }
                return null;
            }
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) {
                String scheme = r.getUrl().getScheme();
                return scheme != null && !scheme.equals("http") && !scheme.equals("https")
                        && !scheme.equals("about") && !scheme.equals("data") && !scheme.equals("file");
            }
        };
    }

    /** Best-effort resource type (script|image|stylesheet|subdocument|xmlhttprequest|font|media|other). */
    private static String resourceType(WebResourceRequest r) {
        Map<String, String> h = r.getRequestHeaders();
        String dest = h.get("Sec-Fetch-Dest");
        if (dest != null) {
            switch (dest) {
                case "script": case "worker": case "sharedworker": case "serviceworker": return "script";
                case "image": return "image";
                case "style": return "stylesheet";
                case "iframe": case "frame": return "subdocument";
                case "font": return "font";
                case "audio": case "video": case "track": return "media";
                case "empty": return "xmlhttprequest";
                default: break;
            }
        }
        if ("XMLHttpRequest".equalsIgnoreCase(h.get("X-Requested-With"))) return "xmlhttprequest";
        String seg = r.getUrl().getLastPathSegment();
        int dot = seg == null ? -1 : seg.lastIndexOf('.');
        switch (dot < 0 ? "" : seg.substring(dot + 1).toLowerCase(java.util.Locale.ROOT)) {
            case "js": case "mjs": return "script";
            case "css": return "stylesheet";
            case "png": case "jpg": case "jpeg": case "gif": case "webp": case "svg": case "ico": case "avif": case "bmp":
                return "image";
            case "woff": case "woff2": case "ttf": case "otf": return "font";
            case "mp4": case "webm": case "mp3": case "m4a": case "ogg": case "m3u8": case "ts": case "mpd": case "m4s":
                return "media";
            case "html": case "htm": return "subdocument";
            case "json": return "xmlhttprequest";
            default: break;
        }
        String accept = h.get("Accept");
        if (accept != null) {
            if (accept.contains("text/css")) return "stylesheet";
            if (accept.startsWith("image/")) return "image";
            if (accept.startsWith("text/html")) return "subdocument";
            if (accept.contains("application/json")) return "xmlhttprequest";
        }
        return "other";
    }

    private WebChromeClient chrome(String tab) {
        return new WebChromeClient() {
            @Override public void onReceivedTitle(WebView v, String title) {
                nativeEvent(TITLE, tab, title, "", 0, 0, null);
            }
            @Override public void onReceivedIcon(WebView v, Bitmap icon) {
                if (icon == null) return;
                ByteArrayOutputStream out = new ByteArrayOutputStream();
                icon.compress(Bitmap.CompressFormat.PNG, 100, out);
                nativeEvent(FAVICON, tab, v.getUrl() == null ? "" : v.getUrl(), "", 0, 0, out.toByteArray());
            }
            @Override public boolean onCreateWindow(WebView v, boolean dialog, boolean user, Message msg) {
                WebView tmp = new WebView(activity);
                tmp.setWebViewClient(new WebViewClient() {
                    @Override public void onPageStarted(WebView t, String url, Bitmap i) {
                        nativeEvent(NEW_WINDOW, tab, url, "", user ? 1 : 0, 0, null);
                        t.stopLoading();
                        t.destroy();
                    }
                });
                ((WebView.WebViewTransport) msg.obj).setWebView(tmp);
                msg.sendToTarget();
                return true;
            }
            @Override public void onShowCustomView(View view, CustomViewCallback cb) {
                customViews.put(tab, view);
                customCbs.put(tab, cb);
                root.addView(view, new FrameLayout.LayoutParams(-1, -1));
                nativeEvent(FULLSCREEN, tab, "", "", 1, 0, null);
            }
            @Override public void onHideCustomView() {
                hideCustom(tab);
            }
            @Override public void onPermissionRequest(PermissionRequest req) {
                List<String> kinds = new ArrayList<>(), perms = new ArrayList<>(), grant = new ArrayList<>();
                for (String res : req.getResources()) {
                    switch (res) {
                        case PermissionRequest.RESOURCE_VIDEO_CAPTURE:
                            kinds.add("camera");
                            perms.add(Manifest.permission.CAMERA);
                            grant.add(res);
                            break;
                        case PermissionRequest.RESOURCE_AUDIO_CAPTURE:
                            kinds.add("microphone");
                            perms.add(Manifest.permission.RECORD_AUDIO);
                            grant.add(res);
                            break;
                        case PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID:
                            grant.add(res); // Widevine L3 DRM: no site-permission kind, always allowed.
                            break;
                        default: break;
                    }
                }
                if (grant.isEmpty()) { req.deny(); return; }
                gate(req.getOrigin().toString(), kinds, perms, ok -> {
                    if (ok) req.grant(grant.toArray(new String[0])); else req.deny();
                });
            }
            @Override public void onGeolocationPermissionsShowPrompt(String origin, GeolocationPermissions.Callback cb) {
                gate(origin, List.of("geolocation"), List.of(Manifest.permission.ACCESS_FINE_LOCATION),
                        ok -> cb.invoke(origin, ok, false));
            }
            @Override public boolean onShowFileChooser(WebView v, ValueCallback<Uri[]> cb, FileChooserParams p) {
                if (activity instanceof MainActivity) {
                    ((MainActivity) activity).requestFileChooser(cb, p.getAcceptTypes(),
                            p.getMode() == FileChooserParams.MODE_OPEN_MULTIPLE);
                } else {
                    cb.onReceiveValue(null);
                }
                return true;
            }
        };
    }

    private void hideCustom(String tab) {
        View v = customViews.remove(tab);
        WebChromeClient.CustomViewCallback cb = customCbs.remove(tab);
        if (v == null) return;
        root.removeView(v);
        if (cb != null) cb.onCustomViewHidden();
        nativeEvent(FULLSCREEN, tab, "", "", 0, 0, null);
    }

    public void exitFullscreen(String tab) { ui(() -> hideCustom(tab)); }

    // ---- site permissions -------------------------------------------------------------------------------

    /** Applies the site rule for every kind, prompting on "ask", then requests the Android runtime permissions. */
    private void gate(String origin, List<String> kinds, List<String> perms, Consumer<Boolean> done) {
        boolean ask = false;
        for (String k : kinds) {
            int d = nativeCheckSitePermission(origin, k);
            if (d == 2) { done.accept(false); return; }
            if (d == 0) ask = true;
        }
        Runnable go = () -> runtimePerms(perms, done);
        if (!ask) { go.run(); return; }
        // ponytail: prompt is per request, no "remember" tick-box; persisted rules come from site settings.
        Uri u = Uri.parse(origin);
        String who = u.getHost() == null ? origin : u.getHost();
        new AlertDialog.Builder(activity)
                .setMessage(who + " wants to use your " + String.join(" and ", kinds))
                .setPositiveButton("Allow", (d, i) -> go.run())
                .setNegativeButton("Block", (d, i) -> done.accept(false))
                .setOnCancelListener(d -> done.accept(false))
                .show();
    }

    private void runtimePerms(List<String> perms, Consumer<Boolean> done) {
        if (perms.isEmpty()) { done.accept(true); return; }
        if (activity instanceof MainActivity) {
            ((MainActivity) activity).requestWebPermissions(perms.toArray(new String[0]),
                    ok -> ui(() -> done.accept(ok)));
        } else {
            done.accept(false);
        }
    }

    // ---- downloads --------------------------------------------------------------------------------------

    private void download(String tab, String url, String ua, String cd, String mime) {
        ui(() -> {
            String scheme = Uri.parse(url).getScheme();
            if (!"http".equals(scheme) && !"https".equals(scheme)) return; // DownloadManager is http(s) only
            String name = URLUtil.guessFileName(url, cd, mime);
            DownloadManager.Request rq = new DownloadManager.Request(Uri.parse(url));
            String cookie = CookieManager.getInstance().getCookie(url);
            if (cookie != null) rq.addRequestHeader("Cookie", cookie);
            rq.addRequestHeader("User-Agent", ua == null || ua.isEmpty() ? WebSettings.getDefaultUserAgent(activity) : ua);
            String ref = pageUrls.get(tab);
            if (ref != null) rq.addRequestHeader("Referer", ref);
            if (mime != null && !mime.isEmpty()) rq.setMimeType(mime);
            rq.setTitle(name);
            rq.setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED);
            long dmId;
            try {
                rq.setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name);
                dmId = ((DownloadManager) activity.getSystemService(Context.DOWNLOAD_SERVICE)).enqueue(rq);
            } catch (RuntimeException e) {
                return;
            }
            Dl d = new Dl();
            d.dmId = dmId;
            d.tab = tab;
            d.url = url;
            d.filename = name;
            d.path = new File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), name).getPath();
            d.lastMs = SystemClock.elapsedRealtime();
            int id = nextDownloadId++;
            downloads.put(id, d);
            emit(id, d, DL_STARTED, 0, 0, 0);
            if (!polling) {
                polling = true;
                main.postDelayed(poll, 700);
            }
        });
    }

    private void emit(int id, Dl d, int state, long got, long total, long speed) {
        nativeDownloadEvent(d.tab, id, state, d.filename, d.url, d.path, got, total, speed);
    }

    private final Runnable poll = new Runnable() {
        @Override public void run() {
            DownloadManager dm = (DownloadManager) activity.getSystemService(Context.DOWNLOAD_SERVICE);
            for (Iterator<Map.Entry<Integer, Dl>> it = downloads.entrySet().iterator(); it.hasNext(); ) {
                Map.Entry<Integer, Dl> e = it.next();
                Dl d = e.getValue();
                int state = DL_PROGRESS;
                long got = d.lastBytes, total = 0;
                try (Cursor c = dm.query(new DownloadManager.Query().setFilterById(d.dmId))) {
                    if (c == null || !c.moveToFirst()) {
                        state = DL_CANCELED; // removed from the system Downloads UI
                    } else {
                        int st = c.getInt(c.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS));
                        got = c.getLong(c.getColumnIndexOrThrow(DownloadManager.COLUMN_BYTES_DOWNLOADED_SO_FAR));
                        total = Math.max(0, c.getLong(c.getColumnIndexOrThrow(DownloadManager.COLUMN_TOTAL_SIZE_BYTES)));
                        if (st == DownloadManager.STATUS_SUCCESSFUL) {
                            state = DL_DONE;
                            Uri lu = Uri.parse(String.valueOf(c.getString(c.getColumnIndexOrThrow(DownloadManager.COLUMN_LOCAL_URI))));
                            if ("file".equals(lu.getScheme()) && lu.getPath() != null) d.path = lu.getPath();
                        } else if (st == DownloadManager.STATUS_FAILED) {
                            state = DL_FAILED;
                        } else if (st == DownloadManager.STATUS_PAUSED) {
                            state = DL_PAUSED;
                        }
                    }
                } catch (RuntimeException ex) {
                    state = DL_FAILED;
                }
                long now = SystemClock.elapsedRealtime();
                long speed = state == DL_PROGRESS && now > d.lastMs ? Math.max(0, got - d.lastBytes) * 1000 / (now - d.lastMs) : 0;
                d.lastBytes = got;
                d.lastMs = now;
                emit(e.getKey(), d, state, got, total, speed);
                if (state != DL_PROGRESS && state != DL_PAUSED) it.remove();
            }
            if (downloads.isEmpty()) polling = false; else main.postDelayed(this, 700);
        }
    };

    public void cancelDownload(int id) {
        ui(() -> {
            Dl d = downloads.remove(id);
            if (d == null) return;
            ((DownloadManager) activity.getSystemService(Context.DOWNLOAD_SERVICE)).remove(d.dmId);
            emit(id, d, DL_CANCELED, d.lastBytes, 0, 0);
        });
    }

    public void startDownloadUrl(String tab, String url) {
        with(tab, w -> download(tab, url, w.getSettings().getUserAgentString(), null, null));
    }

    // ---- long-press context menu ------------------------------------------------------------------------

    private boolean longPress(String tab, WebView w) {
        WebView.HitTestResult h = w.getHitTestResult();
        int t = h.getType();
        boolean link = t == WebView.HitTestResult.SRC_ANCHOR_TYPE, img = t == WebView.HitTestResult.IMAGE_TYPE,
                both = t == WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE;
        // ponytail: only links/images get the Arona menu; plain text and inputs keep the native selection handles.
        if (!link && !img && !both) return false;
        String extra = h.getExtra() == null ? "" : h.getExtra();
        float[] p = touches.getOrDefault(tab, new float[]{0, 0});
        w.evaluateJavascript(HIT_JS + (int) p[0] + "," + (int) p[1] + ")", res -> {
            JSONObject o = new JSONObject();
            try {
                JSONObject js;
                try { js = new JSONObject(res); } catch (JSONException | NullPointerException e) { js = new JSONObject(); }
                String l = js.optString("link"), i = js.optString("image");
                o.put("cx", w.getLeft() + (int) p[0]).put("cy", w.getTop() + (int) p[1]);
                o.put("bx", (int) p[0]).put("by", (int) p[1]);
                o.put("back", w.canGoBack()).put("fwd", w.canGoForward());
                o.put("link", l.isEmpty() && link ? extra : l);
                o.put("img", i.isEmpty() && (img || both) ? extra : i);
                o.put("page", js.optString("page", w.getUrl() == null ? "" : w.getUrl()));
                o.put("sel", js.optString("sel")).put("edit", js.optBoolean("edit"));
                nativeEvent(CONTEXT_MENU, tab, o.toString(), "", 0, 0, null);
            } catch (JSONException ignored) {
                // unreachable: keys are plain strings
            }
        });
        return true;
    }

    /** Runs a CEF-numbered page menu command (see {@code page_menu_cmd}) against the tab. */
    public void menuCommand(String tab, int cmd) {
        with(tab, w -> {
            switch (cmd) {
                case 100: if (w.canGoBack()) w.goBack(); break;
                case 101: if (w.canGoForward()) w.goForward(); break;
                case 102: case 103: w.reload(); break;
                case 104: w.stopLoading(); break;
                case 110: w.evaluateJavascript("document.execCommand('undo')", null); break;
                case 111: w.evaluateJavascript("document.execCommand('redo')", null); break;
                case 112: case 113:
                    w.evaluateJavascript(COPY_JS, res -> {
                        try {
                            Object v = new JSONTokener(res).nextValue();
                            if (v instanceof String && !((String) v).isEmpty()) {
                                ((ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE))
                                        .setPrimaryClip(ClipData.newPlainText("", (String) v));
                                if (cmd == 112) w.evaluateJavascript("document.execCommand('delete')", null);
                            }
                        } catch (JSONException | NullPointerException ignored) {
                            // nothing selected
                        }
                    });
                    break;
                case 114: case 115: {
                    ClipData c = ((ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE)).getPrimaryClip();
                    if (c != null && c.getItemCount() > 0) {
                        w.evaluateJavascript("document.execCommand('insertText',false," + JSONObject.quote(
                                String.valueOf(c.getItemAt(0).coerceToText(activity))) + ")", null);
                    }
                    break;
                }
                case 116: w.evaluateJavascript("document.execCommand('delete')", null); break;
                case 117: w.evaluateJavascript("document.execCommand('selectAll')", null); break;
                default: break; // find / print / view-source: not handled by the System WebView
            }
        });
    }

    // ---- tab operations ---------------------------------------------------------------------------------

    private void history(String tab, WebView v) {
        nativeEvent(HISTORY, tab, "", "", v.canGoBack() ? 1 : 0, v.canGoForward() ? 1 : 0, null);
    }

    private void setScript(String tab, String js) {
        WebView w = views.get(tab);
        if (w == null || !WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) return;
        ScriptHandler old = scripts.remove(tab);
        if (old != null) old.remove();
        if (js != null && !js.isEmpty()) {
            scripts.put(tab, WebViewCompat.addDocumentStartJavaScript(w, js, Set.of("*")));
        }
    }

    public void setInitScript(String tab, String js) { ui(() -> setScript(tab, js)); }

    public void navigate(String tab, String url) { with(tab, w -> w.loadUrl(url)); }
    public void back(String tab) { with(tab, w -> { if (w.canGoBack()) w.goBack(); }); }
    public void forward(String tab) { with(tab, w -> { if (w.canGoForward()) w.goForward(); }); }
    public void reload(String tab) { with(tab, WebView::reload); }
    public void exec(String tab, String js) { with(tab, w -> w.evaluateJavascript(js, null)); }
    public void focus(String tab) { with(tab, View::requestFocus); }
    public void setZoom(String tab, double f) { with(tab, w -> w.getSettings().setTextZoom((int) Math.round(f * 100))); }
    public void find(String tab, String q, boolean fwd) {
        with(tab, w -> { w.findAllAsync(q); w.findNext(fwd); });
    }
    public void clearFind(String tab) { with(tab, WebView::clearMatches); }
    public void setBounds(String tab, int x, int y, int w, int h, boolean visible) {
        with(tab, v -> {
            FrameLayout.LayoutParams lp = new FrameLayout.LayoutParams(Math.max(w, 1), Math.max(h, 1));
            lp.leftMargin = x;
            lp.topMargin = y;
            v.setLayoutParams(lp);
            v.setVisibility(visible && w > 0 && h > 0 ? View.VISIBLE : View.INVISIBLE);
        });
    }

    public void setMuted(String tab, boolean muted) {
        with(tab, w -> {
            if (WebViewFeature.isFeatureSupported(WebViewFeature.MUTE_AUDIO)) WebViewCompat.setAudioMuted(w, muted);
        });
    }

    public void setDesktopMode(String tab, boolean enabled) {
        with(tab, w -> {
            WebSettings s = w.getSettings();
            // Desktop UA = stock UA with the "(Linux; Android ...; wv)" device block and Mobile token swapped out.
            s.setUserAgentString(enabled ? WebSettings.getDefaultUserAgent(activity)
                    .replaceAll("\\(Linux; Android[^)]*\\)", "(X11; Linux x86_64)")
                    .replace(" Version/4.0", "").replace(" Mobile Safari", " Safari") : null);
            s.setUseWideViewPort(enabled);
            s.setLoadWithOverviewMode(enabled);
            w.reload();
        });
    }

    public void setWebviewDebugging(boolean enabled) { ui(() -> WebView.setWebContentsDebuggingEnabled(enabled)); }

    /** PNG of the tab's current view, at most 1080px wide; null when unavailable. Safe from any thread. */
    public byte[] capturePng(String tab) {
        byte[][] out = {null};
        CountDownLatch done = new CountDownLatch(1);
        Runnable r = () -> {
            try {
                WebView w = views.get(tab);
                if (w == null || w.getWidth() <= 0 || w.getHeight() <= 0) return;
                float scale = Math.min(1f, 1080f / w.getWidth());
                Bitmap bmp = Bitmap.createBitmap(Math.max(1, (int) (w.getWidth() * scale)),
                        Math.max(1, (int) (w.getHeight() * scale)), Bitmap.Config.ARGB_8888);
                Canvas c = new Canvas(bmp);
                c.scale(scale, scale);
                w.draw(c);
                ByteArrayOutputStream bos = new ByteArrayOutputStream();
                bmp.compress(Bitmap.CompressFormat.PNG, 100, bos);
                bmp.recycle();
                out[0] = bos.toByteArray();
            } finally {
                done.countDown();
            }
        };
        if (Looper.myLooper() == Looper.getMainLooper()) {
            r.run();
        } else {
            ui(r);
            try { done.await(3, TimeUnit.SECONDS); } catch (InterruptedException ignored) { Thread.currentThread().interrupt(); }
        }
        return out[0];
    }

    /** Empty {@code host} clears every cookie; otherwise the host and its parent domains (path "/" cookies). */
    public void clearCookies(String host) {
        ui(() -> {
            CookieManager cm = CookieManager.getInstance();
            if (host == null || host.isEmpty()) {
                cm.removeAllCookies(null);
                cm.flush();
                return;
            }
            // ponytail: cookies scoped to a path other than "/" survive; Android exposes no cookie enumeration.
            for (String scheme : new String[]{"https://", "http://"}) {
                String raw = cm.getCookie(scheme + host + "/");
                if (raw == null) continue;
                for (String pair : raw.split(";")) {
                    String name = pair.split("=", 2)[0].trim();
                    if (name.isEmpty()) continue;
                    String expired = name + "=; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Path=/";
                    cm.setCookie(scheme + host + "/", expired);
                    for (String d = host; d.contains("."); d = d.substring(d.indexOf('.') + 1)) {
                        cm.setCookie(scheme + host + "/", expired + "; Domain=" + d);
                        cm.setCookie(scheme + host + "/", expired + "; Domain=." + d);
                    }
                }
            }
            cm.flush();
        });
    }

    public void close(String tab) {
        ui(() -> {
            hideCustom(tab);
            WebView w = views.remove(tab);
            scripts.remove(tab);
            pageUrls.remove(tab);
            touches.remove(tab);
            if (w != null) {
                root.removeView(w);
                w.destroy();
            }
        });
    }

    private void with(String tab, Consumer<WebView> f) {
        ui(() -> {
            WebView w = views.get(tab);
            if (w != null) f.accept(w);
        });
    }
}
