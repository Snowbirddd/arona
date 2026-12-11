package dev.arona.browser;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.net.Uri;
import android.view.View;
import android.webkit.CookieManager;
import android.webkit.DownloadListener;
import android.webkit.URLUtil;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.os.Message;
import android.widget.FrameLayout;
import androidx.webkit.ScriptHandler;
import androidx.webkit.WebViewCompat;
import androidx.webkit.WebViewFeature;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;

/** Hosts one System WebView per Arona tab, layered over the GPUI surface. Driven from Rust via JNI. */
public final class WebHost {
    static final int VIEW_READY = 0, NAV_START = 1, NAV_DONE = 2, URL = 3, TITLE = 4, FAVICON = 5,
            HISTORY = 6, NEW_WINDOW = 7, DOWNLOAD = 8, FOCUSED = 9, FULLSCREEN = 10;

    static native void nativeEvent(int kind, String tab, String s1, String s2, int n1, int n2, byte[] bytes);

    static native boolean nativeShouldBlock(String url, String pageUrl);

    private final Activity activity;
    private final FrameLayout root;
    private final Map<String, WebView> views = new HashMap<>();
    private final Map<String, ScriptHandler> scripts = new HashMap<>();
    private final Map<String, String> pageUrls = new HashMap<>();
    private final Map<String, View> customViews = new HashMap<>();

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
            w.setDownloadListener((u, ua, cd, mime, len) ->
                    nativeEvent(DOWNLOAD, tab, u, URLUtil.guessFileName(u, cd, mime), 0, 0, null));
            w.setOnFocusChangeListener((v, f) -> { if (f) nativeEvent(FOCUSED, tab, "", "", 0, 0, null); });
            root.addView(w, new FrameLayout.LayoutParams(1, 1));
            views.put(tab, w);
            setScript(tab, script);
            nativeEvent(VIEW_READY, tab, "", "", 0, 0, null);
            if (url != null && !url.isEmpty()) w.loadUrl(url);
        });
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
                if (nativeShouldBlock(r.getUrl().toString(), page == null ? "" : page)) {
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
                root.addView(view, new FrameLayout.LayoutParams(-1, -1));
                nativeEvent(FULLSCREEN, tab, "", "", 1, 0, null);
            }
            @Override public void onHideCustomView() {
                View v = customViews.remove(tab);
                if (v != null) root.removeView(v);
                nativeEvent(FULLSCREEN, tab, "", "", 0, 0, null);
            }
        };
    }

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
    public void clearCookies(String host) {
        ui(() -> CookieManager.getInstance().removeAllCookies(null));
    }
    public void close(String tab) {
        ui(() -> {
            WebView w = views.remove(tab);
            scripts.remove(tab);
            pageUrls.remove(tab);
            if (w != null) {
                root.removeView(w);
                w.destroy();
            }
        });
    }

    private void with(String tab, java.util.function.Consumer<WebView> f) {
        ui(() -> {
            WebView w = views.get(tab);
            if (w != null) f.accept(w);
        });
    }
}
