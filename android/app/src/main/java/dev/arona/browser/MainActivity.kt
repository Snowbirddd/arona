package dev.arona.browser

import android.app.PictureInPictureParams
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.util.Rational
import android.view.KeyEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color

class MainActivity : ComponentActivity() {
    private lateinit var browserState: AronaBrowserState

    private val permLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions(),
    ) { results ->
        browserState.resolvePendingPermission(results.values.all { it })
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        browserState = AronaBrowserState(applicationContext)
        handleIncomingIntent(intent)

        setContent {
            val state = remember { browserState }
            val inSettingsDetail = state.currentPageMode() == BrowserPageMode.Settings && state.settingsInDetail
            val hasModal = state.peekUrl != null ||
                state.contextMenu != null ||
                state.tabContextMenuTabId != null ||
                state.commandBarOpen ||
                state.siteInfoOpen ||
                state.boostStudioOpen ||
                state.libraryOpen ||
                state.findInPageOpen
            val canNavBack = state.activeWebView()?.canGoBack() == true || (state.activeTab()?.canGoBack == true)

            BackHandler(enabled = hasModal || inSettingsDetail || canNavBack) {
                when {
                    state.peekUrl != null -> state.peekUrl = null
                    state.contextMenu != null -> state.contextMenu = null
                    state.tabContextMenuTabId != null -> state.tabContextMenuTabId = null
                    state.commandBarOpen -> state.commandBarOpen = false
                    state.siteInfoOpen -> state.siteInfoOpen = false
                    state.boostStudioOpen -> state.boostStudioOpen = false
                    state.libraryOpen -> state.libraryOpen = false
                    state.findInPageOpen -> {
                        state.findQuery = ""
                        state.findInPageOpen = false
                    }
                    inSettingsDetail -> state.settingsInDetail = false
                    canNavBack -> state.goBack()
                }
            }

            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color.Black)
                    .systemBarsPadding()
                    .imePadding(),
            ) {
                AronaBrowserApp(
                    state = state,
                    onRequestPerms = { perms, cb ->
                        state.setPendingPermissionCallback(cb)
                        permLauncher.launch(perms)
                    },
                    onEnterPip = { enterAronaPip() },
                )
            }
        }
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.action == KeyEvent.ACTION_DOWN && ::browserState.isInitialized) {
            if (handleKeyboardShortcut(event)) return true
        }
        return super.dispatchKeyEvent(event)
    }

    private fun handleKeyboardShortcut(event: KeyEvent): Boolean {
        val ctrl = event.isCtrlPressed || event.isMetaPressed
        val shift = event.isShiftPressed
        val alt = event.isAltPressed
        val code = event.keyCode
        val s = browserState

        if (code == KeyEvent.KEYCODE_F12) {
            s.toggleMobileDevTools()
            return true
        }
        if (code == KeyEvent.KEYCODE_F5) {
            s.reloadOrStop()
            return true
        }
        if (code == KeyEvent.KEYCODE_ESCAPE) {
            when {
                s.peekUrl != null -> s.peekUrl = null
                s.commandBarOpen -> s.commandBarOpen = false
                s.siteInfoOpen -> s.siteInfoOpen = false
                s.boostStudioOpen -> s.boostStudioOpen = false
                s.libraryOpen -> s.libraryOpen = false
                s.findInPageOpen -> {
                    s.findQuery = ""
                    s.findInPageOpen = false
                }
                else -> return false
            }
            return true
        }

        if (alt && !ctrl && !shift) {
            return when (code) {
                KeyEvent.KEYCODE_DPAD_LEFT -> { s.goBack(); true }
                KeyEvent.KEYCODE_DPAD_RIGHT -> { s.goForward(); true }
                KeyEvent.KEYCODE_R -> { s.toggleReaderMode(); true }
                KeyEvent.KEYCODE_P -> { enterAronaPip(); true }
                else -> false
            }
        }

        if (ctrl && shift && !alt) {
            return when (code) {
                KeyEvent.KEYCODE_T -> { s.reopenLastArchived(); true }
                KeyEvent.KEYCODE_C -> { s.copyActiveUrlToClipboard(); true }
                KeyEvent.KEYCODE_B -> { s.hideTopBar = !s.hideTopBar; s.forceSaveNow(); true }
                KeyEvent.KEYCODE_S -> { s.captureScreenshot(); true }
                KeyEvent.KEYCODE_TAB -> { s.cycleTab(-1); true }
                KeyEvent.KEYCODE_DPAD_LEFT -> { s.switchSpaceRelative(-1); true }
                KeyEvent.KEYCODE_DPAD_RIGHT -> { s.switchSpaceRelative(1); true }
                else -> false
            }
        }

        if (ctrl && !alt && !shift) {
            return when (code) {
                KeyEvent.KEYCODE_T, KeyEvent.KEYCODE_L -> { s.commandBarOpen = true; true }
                KeyEvent.KEYCODE_S -> {
                    s.sidebarExpandedOnWide = !s.sidebarExpandedOnWide
                    s.openDrawer()
                    true
                }
                KeyEvent.KEYCODE_W -> { s.activeTabId()?.let { s.closeTab(it) }; true }
                KeyEvent.KEYCODE_F -> { s.findInPageOpen = true; true }
                KeyEvent.KEYCODE_B -> { s.boostStudioOpen = !s.boostStudioOpen; true }
                KeyEvent.KEYCODE_J -> { s.openInternalPage("arona://downloads"); true }
                KeyEvent.KEYCODE_COMMA -> { s.openInternalPage("arona://settings", SettingsTab.General); true }
                KeyEvent.KEYCODE_R -> { s.reloadOrStop(); true }
                KeyEvent.KEYCODE_BACKSLASH -> { s.toggleSplitView(); true }
                KeyEvent.KEYCODE_TAB -> { s.cycleTab(1); true }
                KeyEvent.KEYCODE_EQUALS, KeyEvent.KEYCODE_PLUS -> { s.adjustZoom(0.1); true }
                KeyEvent.KEYCODE_MINUS -> { s.adjustZoom(-0.1); true }
                KeyEvent.KEYCODE_0 -> { s.adjustZoom(null, reset = true); true }
                in KeyEvent.KEYCODE_1..KeyEvent.KEYCODE_9 -> {
                    s.switchFavoriteByIndex(code - KeyEvent.KEYCODE_1)
                    true
                }
                else -> false
            }
        }

        return false
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIncomingIntent(intent)
    }

    override fun onPause() {
        super.onPause()
        browserState.forceSaveNow()
    }

    override fun onPictureInPictureModeChanged(
        isInPictureInPictureMode: Boolean,
        newConfig: android.content.res.Configuration,
    ) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        browserState.isInPictureInPicture = isInPictureInPictureMode
    }

    private fun enterAronaPip() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val params = PictureInPictureParams.Builder()
                .setAspectRatio(Rational(16, 9))
                .build()
            enterPictureInPictureMode(params)
        }
    }

    private fun handleIncomingIntent(intent: Intent?) {
        if (intent == null) return
        when (intent.action) {
            Intent.ACTION_VIEW -> {
                val data = intent.dataString?.trim() ?: return
                if (data.startsWith("arona://sync", ignoreCase = true)) {
                    browserState.applyPairingInput(data)
                } else if (data.isNotBlank()) {
                    browserState.openUrlInNewTab(data, activate = true)
                }
            }
            Intent.ACTION_SEND -> {
                val shared = intent.getStringExtra(Intent.EXTRA_TEXT)?.trim() ?: return
                val url = Regex("""https?://\S+""").find(shared)?.value ?: shared
                if (url.startsWith("arona://sync", ignoreCase = true)) {
                    browserState.applyPairingInput(url)
                } else {
                    browserState.openPeek(url)
                }
            }
        }
    }
}
