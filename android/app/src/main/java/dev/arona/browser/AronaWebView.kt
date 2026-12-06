package dev.arona.browser

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.JavascriptInterface
import android.webkit.PermissionRequest
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.viewinterop.AndroidView
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.ByteArrayInputStream

private class AronaJsBridge(
    private val tabId: String,
    private val state: AronaBrowserState,
) {
    @JavascriptInterface
    fun postMessage(rawJson: String) {
        android.os.Handler(android.os.Looper.getMainLooper()).post {
            state.handleWebBridgeMessage(tabId, rawJson)
        }
    }
}

private const val BRIDGE_SHIM_JS = """
(() => {
  if (!window.chrome) window.chrome = {};
  if (!window.chrome.webview) {
    window.chrome.webview = {
      postMessage: (msg) => {
        try {
          const raw = typeof msg === 'string' ? msg : JSON.stringify(msg);
          window.__aronaAndroidBridge && window.__aronaAndroidBridge.postMessage(raw);
        } catch (_) {}
      }
    };
  }
})();
"""

@SuppressLint("SetJavaScriptEnabled")
@Composable
fun AronaWebViewPane(
    tab: AronaTab,
    profile: AronaProfile,
    state: AronaBrowserState,
    findQuery: String,
    modifier: Modifier = Modifier,
    onRequestAndroidPerm: (Array<String>, (Boolean) -> Unit) -> Unit,
) {
    key(tab.id, profile.webviewProfile) {
        val lastLoadedUrl = remember(tab.id) { mutableStateOf("") }

        AndroidView(
            modifier = modifier,
            factory = { context ->
                WebView(context).apply {
                    layoutParams = ViewGroup.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.MATCH_PARENT,
                    )
                    setBackgroundColor(android.graphics.Color.BLACK)

                    if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
                        runCatching {
                            WebViewCompat.setProfile(this, profile.webviewProfile)
                        }
                    }

                    settings.apply {
                        javaScriptEnabled = true
                        domStorageEnabled = true
                        useWideViewPort = true
                        loadWithOverviewMode = true
                        builtInZoomControls = true
                        displayZoomControls = false
                        mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
                        mediaPlaybackRequiresUserGesture = false
                        javaScriptCanOpenWindowsAutomatically = false
                        setSupportMultipleWindows(true)
                        textZoom = (tab.zoom * 100).toInt()
                        setGeolocationEnabled(true)
                    }

                    CookieManager.getInstance().setAcceptThirdPartyCookies(this, !profile.incognito)
                    addJavascriptInterface(AronaJsBridge(tab.id, state), "__aronaAndroidBridge")

                    setOnLongClickListener {
                        val res = hitTestResult
                        val extra = res.extra
                        when (res.type) {
                            WebView.HitTestResult.SRC_ANCHOR_TYPE,
                            WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE -> {
                                if (!extra.isNullOrBlank() && extra.startsWith("http")) {
                                    state.contextMenu = PageContextMenuRequest(
                                        tabId = tab.id,
                                        url = extra,
                                        title = RustCore.displayHost(extra),
                                        isLink = true,
                                        isImage = res.type == WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE,
                                    )
                                    return@setOnLongClickListener true
                                }
                            }
                            WebView.HitTestResult.IMAGE_TYPE -> {
                                // Image hover expand handles short long-press via HOVER_ZOOM_JS; fallback if link context desired.
                                if (!extra.isNullOrBlank() && extra.startsWith("http") && !state.hoverExpandEnabled) {
                                    state.contextMenu = PageContextMenuRequest(
                                        tabId = tab.id,
                                        url = extra,
                                        title = "Image",
                                        isLink = false,
                                        isImage = true,
                                    )
                                    return@setOnLongClickListener true
                                }
                            }
                        }
                        false
                    }

                    setDownloadListener { url, _, contentDisposition, mimetype, _ ->
                        val guess = android.webkit.URLUtil.guessFileName(url, contentDisposition, mimetype)
                        state.enqueueDownload(url, mimetype ?: "*/*", guess)
                    }

                    webViewClient = object : WebViewClient() {
                        override fun shouldInterceptRequest(
                            view: WebView?,
                            request: WebResourceRequest?,
                        ): WebResourceResponse? {
                            val reqUrl = request?.url?.toString() ?: return null
                            if (request.isForMainFrame) return null
                            val blocked = RustCore.shouldBlockUrl(
                                profile.adblockEnabled,
                                state.rulesJson(),
                                state.allowlistJson(),
                                reqUrl,
                                tab.url,
                            )
                            if (blocked) {
                                view?.post { state.recordBlocked(tab.id) }
                                return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
                            }
                            return super.shouldInterceptRequest(view, request)
                        }

                        override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean {
                            val url = request?.url?.toString() ?: return false
                            if (url.startsWith("arona://")) {
                                view?.post { state.navigateActive(url) }
                                return true
                            }
                            if (!url.startsWith("http://") && !url.startsWith("https://") && !url.startsWith("about:")) {
                                runCatching {
                                    context.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, request.url))
                                }
                                return true
                            }
                            val hasGesture = request.hasGesture()
                            if (profile.adblockEnabled && (!hasGesture || request.isRedirect) &&
                                RustCore.shouldBlockPopup(
                                    true,
                                    state.rulesJson(),
                                    state.allowlistJson(),
                                    url,
                                    tab.url,
                                    hasGesture,
                                    false,
                                )
                            ) {
                                view?.post { state.recordBlocked(tab.id) }
                                return true
                            }
                            return false
                        }

                        override fun onPageStarted(view: WebView?, url: String?, favicon: Bitmap?) {
                            if (!url.isNullOrBlank()) {
                                tab.url = url
                                tab.isLoading = true
                                lastLoadedUrl.value = url
                                view?.evaluateJavascript(BRIDGE_SHIM_JS, null)
                            }
                        }

                        override fun onPageFinished(view: WebView?, url: String?) {
                            tab.isLoading = false
                            if (!url.isNullOrBlank() && !url.startsWith("arona://")) {
                                tab.url = url
                                val t = view?.title?.takeIf { it.isNotBlank() } ?: RustCore.displayHost(url)
                                tab.title = t
                                syncHistory(view, tab)
                                state.recordHistory(url, t)
                                val script = BRIDGE_SHIM_JS + "\n" + state.initScriptForUrl(url)
                                view?.evaluateJavascript(script, null)
                                view?.evaluateJavascript(
                                    "setTimeout(()=>window.chrome?.webview?.postMessage({type:'arona_autofill_request'}),150);",
                                    null,
                                )
                                if (state.erudaActiveTabs[tab.id] == true) {
                                    view?.evaluateJavascript(
                                        "(()=>{if(!window.eruda){var s=document.createElement('script');s.src='https://cdn.jsdelivr.net/npm/eruda';s.onload=function(){eruda.init();eruda.show();};document.body.appendChild(s);}})();",
                                        null,
                                    )
                                }
                            }
                        }
                    }

                    webChromeClient = object : WebChromeClient() {
                        override fun onCreateWindow(
                            view: WebView?,
                            isDialog: Boolean,
                            isUserGesture: Boolean,
                            resultMsg: android.os.Message?,
                        ): Boolean {
                            // Block script-triggered popunders immediately when Adblock Shield is active.
                            if (profile.adblockEnabled && !isUserGesture) {
                                view?.post {
                                    state.recordBlocked(tab.id)
                                    state.showToast("Blocked popup ad")
                                }
                                return false
                            }
                            val transport = resultMsg?.obj as? WebView.WebViewTransport ?: return false
                            val ctx = view?.context ?: return false
                            val sourceUrl = tab.url
                            val probe = WebView(ctx).apply {
                                webViewClient = object : WebViewClient() {
                                    private var handled = false
                                    private fun handleTarget(targetUrl: String) {
                                        if (handled) return
                                        handled = true
                                        val blocked = RustCore.shouldBlockPopup(
                                            profile.adblockEnabled,
                                            state.rulesJson(),
                                            state.allowlistJson(),
                                            targetUrl,
                                            sourceUrl,
                                            isUserGesture,
                                            isDialog,
                                        )
                                        post {
                                            if (blocked) {
                                                state.recordBlocked(tab.id)
                                                state.showToast("Blocked popup ad")
                                            } else if (targetUrl.startsWith("http://") || targetUrl.startsWith("https://")) {
                                                state.openUrlInNewTab(targetUrl, activate = true)
                                            }
                                            stopLoading()
                                            destroy()
                                        }
                                    }

                                    override fun shouldOverrideUrlLoading(v: WebView?, req: WebResourceRequest?): Boolean {
                                        val u = req?.url?.toString() ?: return true
                                        handleTarget(u)
                                        return true
                                    }

                                    override fun onPageStarted(v: WebView?, u: String?, f: Bitmap?) {
                                        if (!u.isNullOrBlank() && u != "about:blank") {
                                            handleTarget(u)
                                        }
                                    }
                                }
                            }
                            transport.webView = probe
                            resultMsg.sendToTarget()
                            return true
                        }

                        override fun onReceivedTitle(view: WebView?, title: String?) {
                            if (!title.isNullOrBlank()) tab.title = title
                        }

                        override fun onPermissionRequest(request: PermissionRequest?) {
                            if (request == null) return
                            val host = RustCore.extractHost(tab.url).lowercase()
                            val perms = mutableListOf<String>()
                            val needsCam = PermissionRequest.RESOURCE_VIDEO_CAPTURE in request.resources
                            val needsMic = PermissionRequest.RESOURCE_AUDIO_CAPTURE in request.resources
                            if (needsCam && state.sitePermissions[host]?.get("Camera") == "Block") {
                                request.deny(); return
                            }
                            if (needsMic && state.sitePermissions[host]?.get("Microphone") == "Block") {
                                request.deny(); return
                            }
                            if (needsCam) perms.add(android.Manifest.permission.CAMERA)
                            if (needsMic) perms.add(android.Manifest.permission.RECORD_AUDIO)
                            if (perms.isEmpty()) {
                                request.grant(request.resources)
                            } else {
                                onRequestAndroidPerm(perms.toTypedArray()) { ok ->
                                    if (ok) request.grant(request.resources) else request.deny()
                                }
                            }
                        }

                        override fun onGeolocationPermissionsShowPrompt(
                            origin: String?,
                            callback: GeolocationPermissions.Callback?,
                        ) {
                            val host = origin?.let { RustCore.extractHost(it) }?.lowercase().orEmpty()
                            if (state.sitePermissions[host]?.get("Location") == "Block") {
                                callback?.invoke(origin, false, false)
                                return
                            }
                            onRequestAndroidPerm(arrayOf(android.Manifest.permission.ACCESS_FINE_LOCATION)) { ok ->
                                callback?.invoke(origin, ok, true)
                            }
                        }
                    }

                    state.registerWebView(tab.id, this)
                    if (!tab.url.startsWith("arona://")) {
                        lastLoadedUrl.value = tab.url
                        loadUrl(tab.url)
                    }
                }
            },
            update = { wv ->
                state.registerWebView(tab.id, wv)
                wv.settings.textZoom = (tab.zoom * 100).toInt()
                if (!tab.url.startsWith("arona://") && lastLoadedUrl.value != tab.url) {
                    lastLoadedUrl.value = tab.url
                    wv.loadUrl(tab.url)
                }
                if (findQuery.isNotBlank()) wv.findAllAsync(findQuery) else wv.clearMatches()
            },
        )
    }
}

private fun syncHistory(wv: WebView?, tab: AronaTab) {
    val list = wv?.copyBackForwardList() ?: return
    val size = list.size
    if (size > 0) {
        tab.navHistory.clear()
        for (i in 0 until size) {
            val item = list.getItemAtIndex(i)
            tab.navHistory.add(TabHistoryEntry(item.url.orEmpty(), item.title.orEmpty()))
        }
        tab.navHistoryIndex = list.currentIndex.coerceIn(0, size - 1)
    }
    tab.canGoBack = wv.canGoBack() || tab.navHistoryIndex > 0
    tab.canGoForward = wv.canGoForward() || (tab.navHistoryIndex + 1 < tab.navHistory.size)
}
