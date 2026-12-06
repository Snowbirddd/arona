package dev.arona.browser

import android.content.res.Configuration
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.CameraAlt
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Code
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.LockOpen
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Splitscreen
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.rememberDrawerState
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch

@Composable
fun AronaBrowserApp(
    state: AronaBrowserState,
    onRequestPerms: (Array<String>, (Boolean) -> Unit) -> Unit,
    onEnterPip: () -> Unit,
) {
    val theme = state.activeTheme()
    val frameBg = colorHex(theme.frameBg)
    val surfaceBg = colorHex(theme.surfaceBg)
    val borderCol = colorHex(theme.border, 0.55f)
    val accent = colorHex(theme.accent)
    val textPrimary = colorHex(theme.textPrimary)
    val textMuted = colorHex(theme.textMuted)
    val config = LocalConfiguration.current
    val isWideScreen = config.screenWidthDp >= 720 || config.orientation == Configuration.ORIENTATION_LANDSCAPE

    val drawerState = rememberDrawerState(DrawerValue.Closed)
    val scope = rememberCoroutineScope()

    LaunchedEffect(state.drawerOpenRequested) {
        if (state.drawerOpenRequested > 0 && !isWideScreen) drawerState.open()
    }
    LaunchedEffect(state.drawerCloseRequested) {
        if (state.drawerCloseRequested > 0 && drawerState.isOpen) drawerState.close()
    }

    val hasOverlayModal = state.peekUrl != null ||
        state.contextMenu != null ||
        state.tabContextMenuTabId != null ||
        state.commandBarOpen ||
        state.siteInfoOpen ||
        state.boostStudioOpen ||
        state.libraryOpen ||
        state.findInPageOpen
    BackHandler(enabled = !isWideScreen && drawerState.isOpen && !hasOverlayModal) {
        scope.launch { drawerState.close() }
    }

    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = accent,
            background = frameBg,
            surface = surfaceBg,
            onBackground = textPrimary,
            onSurface = textPrimary,
        ),
    ) {
        if (isWideScreen) {
            Row(Modifier.fillMaxSize().background(frameBg)) {
                AnimatedVisibility(visible = state.sidebarExpandedOnWide && !state.isInPictureInPicture) {
                    AronaSidebarContent(
                        state = state,
                        onEnterPip = onEnterPip,
                        modifier = Modifier.width(276.dp),
                    )
                }
                Box(Modifier.weight(1f).fillMaxHeight()) {
                    MainBrowserColumn(
                        state = state,
                        isWideScreen = true,
                        onToggleSidebar = { state.sidebarExpandedOnWide = !state.sidebarExpandedOnWide },
                        onRequestPerms = onRequestPerms,
                        onEnterPip = onEnterPip,
                    )
                }
            }
        } else {
            ModalNavigationDrawer(
                drawerState = drawerState,
                gesturesEnabled = !state.isInPictureInPicture && state.peekUrl == null && !state.commandBarOpen,
                drawerContent = {
                    ModalDrawerSheet(
                        drawerContainerColor = colorHex(theme.sidebarBg),
                        modifier = Modifier.width(304.dp),
                    ) {
                        AronaSidebarContent(
                            state = state,
                            onEnterPip = onEnterPip,
                            modifier = Modifier.fillMaxSize(),
                        )
                    }
                },
            ) {
                MainBrowserColumn(
                    state = state,
                    isWideScreen = false,
                    onToggleSidebar = { scope.launch { if (drawerState.isClosed) drawerState.open() else drawerState.close() } },
                    onRequestPerms = onRequestPerms,
                    onEnterPip = onEnterPip,
                )
            }
        }

        // Overlays & Menus
        if (state.commandBarOpen) CommandBarOverlay(state)
        if (state.siteInfoOpen) SiteInfoOverlay(state)
        if (state.boostStudioOpen) BoostStudioOverlay(state)
        if (state.libraryOpen) LibraryOverlay(state)

        state.peekUrl?.let { pUrl ->
            PeekOverlay(pUrl, state, onRequestPerms)
        }

        state.contextMenu?.let { menu ->
            PageLinkContextMenu(menu, state)
        }

        state.tabContextMenuTabId?.let { tid ->
            TabContextMenuDialog(tid, state)
        }
    }
}

@Composable
private fun MainBrowserColumn(
    state: AronaBrowserState,
    isWideScreen: Boolean,
    onToggleSidebar: () -> Unit,
    onRequestPerms: (Array<String>, (Boolean) -> Unit) -> Unit,
    onEnterPip: () -> Unit,
) {
    val theme = state.activeTheme()
    val frameBg = colorHex(theme.frameBg)
    val surfaceBg = colorHex(theme.surfaceBg)
    val borderCol = colorHex(theme.border, 0.55f)
    val accent = colorHex(theme.accent)
    val textPrimary = colorHex(theme.textPrimary)
    val textMuted = colorHex(theme.textMuted)

    Column(
        modifier = Modifier
            .fillMaxSize()
            .orbitSpaceBackdrop(frameBg, accent)
            .padding(
                start = if (isWideScreen && state.sidebarExpandedOnWide) 0.dp else 4.dp,
                end = 4.dp,
                bottom = 4.dp,
            ),
    ) {
        // Desktop-style Auto-Hidable Top Toolbar
        if (!state.isInPictureInPicture) {
            if (state.hideTopBar) {
                Box(
                    Modifier
                        .fillMaxWidth()
                        .height(12.dp)
                        .clickable { state.hideTopBar = false },
                    contentAlignment = Alignment.Center,
                ) {
                    Box(Modifier.width(42.dp).height(3.dp).clip(CircleShape).background(Color.White.copy(alpha = 0.22f)))
                }
            } else {
                DesktopStyleTopBar(
                    state = state,
                    sidebarVisible = isWideScreen && state.sidebarExpandedOnWide,
                    onToggleSidebar = onToggleSidebar,
                    surfaceBg = surfaceBg,
                    borderCol = borderCol,
                    accent = accent,
                    textPrimary = textPrimary,
                    textMuted = textMuted,
                )
            }
        }

        if (!state.isInPictureInPicture && state.findInPageOpen) {
            FindInPageStrip(state, surfaceBg, borderCol, accent, textPrimary, textMuted)
        }

        // Rounded Arc Viewport Content Frame
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(Color.Black),
        ) {
            val space = state.activeSpace()
            val visibleIds = state.visibleTabIds()
            val profile = state.activeProfile()

            if (visibleIds.size >= 2 && space?.split != null) {
                val split = space.split!!
                val ratio = split.ratios.getOrElse(0) { 0.5f }.coerceIn(0.22f, 0.78f)
                val t0 = state.tabs[visibleIds[0]]
                val t1 = state.tabs[visibleIds[1]]
                if (isWideScreen) {
                    Row(Modifier.fillMaxSize()) {
                        if (t0 != null) {
                            Box(
                                Modifier
                                    .weight(ratio)
                                    .fillMaxHeight()
                                    .border(if (split.focusedPane == 0) 1.5.dp else 0.dp, if (split.focusedPane == 0) accent else Color.Transparent)
                                    .clickable { state.focusSplitPane(0) },
                            ) {
                                ActiveTabViewport(t0, profile, state, onRequestPerms)
                            }
                        }
                        Box(
                            Modifier
                                .width(14.dp)
                                .fillMaxHeight()
                                .background(frameBg)
                                .pointerInput(Unit) {
                                    detectHorizontalDragGestures { _, d -> state.resizeSplit(d / 1200f) }
                                },
                            contentAlignment = Alignment.Center,
                        ) {
                            Box(Modifier.width(3.dp).height(36.dp).clip(CircleShape).background(Color.White.copy(alpha = 0.25f)))
                        }
                        if (t1 != null) {
                            Box(
                                Modifier
                                    .weight(1f - ratio)
                                    .fillMaxHeight()
                                    .border(if (split.focusedPane == 1) 1.5.dp else 0.dp, if (split.focusedPane == 1) accent else Color.Transparent)
                                    .clickable { state.focusSplitPane(1) },
                            ) {
                                ActiveTabViewport(t1, profile, state, onRequestPerms)
                            }
                        }
                    }
                } else {
                    Column(Modifier.fillMaxSize()) {
                        if (t0 != null) {
                            Box(
                                Modifier
                                    .weight(ratio)
                                    .fillMaxWidth()
                                    .border(if (split.focusedPane == 0) 1.5.dp else 0.dp, if (split.focusedPane == 0) accent else Color.Transparent)
                                    .clickable { state.focusSplitPane(0) },
                            ) {
                                ActiveTabViewport(t0, profile, state, onRequestPerms)
                            }
                        }
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .height(22.dp)
                                .background(frameBg)
                                .pointerInput(Unit) {
                                    detectVerticalDragGestures { _, d -> state.resizeSplit(d / 1200f) }
                                }
                                .padding(horizontal = 12.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text("Split · Drag", color = textMuted, fontSize = 10.sp)
                            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                Text("Swap", color = accent, fontSize = 10.sp, modifier = Modifier.clickable { state.swapSplitPanes() })
                                Text("Close Split", color = textPrimary, fontSize = 10.sp, modifier = Modifier.clickable { state.toggleSplitView() })
                            }
                        }
                        if (t1 != null) {
                            Box(
                                Modifier
                                    .weight(1f - ratio)
                                    .fillMaxWidth()
                                    .border(if (split.focusedPane == 1) 1.5.dp else 0.dp, if (split.focusedPane == 1) accent else Color.Transparent)
                                    .clickable { state.focusSplitPane(1) },
                            ) {
                                ActiveTabViewport(t1, profile, state, onRequestPerms)
                            }
                        }
                    }
                }
            } else {
                val active = state.activeTab()
                if (active != null) {
                    ActiveTabViewport(active, profile, state, onRequestPerms)
                } else {
                    NewTabPageView(state)
                }
            }

            // Auto-Hiding Zoom Pill
            this@Column.AnimatedVisibility(
                visible = state.zoomPillVisible && !state.isInPictureInPicture,
                modifier = Modifier.align(Alignment.TopEnd).padding(12.dp),
            ) {
                Surface(
                    color = Color(0xE815171C),
                    shape = RoundedCornerShape(18.dp),
                    border = BorderStroke(1.dp, borderCol),
                ) {
                    Row(Modifier.padding(horizontal = 10.dp, vertical = 5.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text("-", color = textPrimary, fontWeight = FontWeight.Bold, modifier = Modifier.clickable { state.adjustZoom(-0.1) })
                        Text(state.zoomPillText, color = accent, fontSize = 12.sp, modifier = Modifier.clickable { state.adjustZoom(null, reset = true) })
                        Text("+", color = textPrimary, fontWeight = FontWeight.Bold, modifier = Modifier.clickable { state.adjustZoom(0.1) })
                    }
                }
            }

            // Save Password Prompt
            state.pendingSavePrompt?.let { prompt ->
                Surface(
                    modifier = Modifier.align(Alignment.BottomCenter).padding(12.dp).fillMaxWidth(),
                    color = Color(0xF015171C),
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(1.dp, accent.copy(alpha = 0.55f)),
                ) {
                    Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                        Column(Modifier.weight(1f)) {
                            Text(if (prompt.isUpdate) "Update saved login?" else "Save password in Keystore?", color = textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                            Text("${prompt.username} · ${prompt.host}", color = textMuted, fontSize = 11.sp)
                        }
                        TextButton(onClick = { state.confirmPendingSave(false) }) { Text("No", color = textMuted) }
                        TextButton(onClick = { state.confirmPendingSave(true) }) { Text("Save", color = accent, fontWeight = FontWeight.SemiBold) }
                    }
                }
            }

            // Toast notification
            state.toastMessage?.let { msg ->
                Surface(
                    modifier = Modifier.align(Alignment.TopCenter).padding(top = 12.dp),
                    color = Color(0xEB15171C),
                    shape = RoundedCornerShape(20.dp),
                    border = BorderStroke(1.dp, borderCol),
                ) {
                    Text(msg, color = textPrimary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 14.dp, vertical = 7.dp))
                }
            }
        }
    }
}

@Composable
private fun ActiveTabViewport(
    tab: AronaTab,
    profile: AronaProfile,
    state: AronaBrowserState,
    onRequestPerms: (Array<String>, (Boolean) -> Unit) -> Unit,
) {
    when (state.currentPageMode(tab)) {
        BrowserPageMode.NewTab -> NewTabPageView(state)
        BrowserPageMode.Settings -> SettingsPageView(state)
        BrowserPageMode.Easels -> EaselsPageView(state)
        BrowserPageMode.Downloads -> DownloadsPageView(state)
        BrowserPageMode.Web -> AronaWebViewPane(
            tab = tab,
            profile = profile,
            state = state,
            findQuery = state.findQuery,
            modifier = Modifier.fillMaxSize(),
            onRequestAndroidPerm = onRequestPerms,
        )
    }
}

@Composable
private fun DesktopStyleTopBar(
    state: AronaBrowserState,
    sidebarVisible: Boolean,
    onToggleSidebar: () -> Unit,
    surfaceBg: Color,
    borderCol: Color,
    accent: Color,
    textPrimary: Color,
    textMuted: Color,
) {
    val tab = state.activeTab()
    val url = tab?.url ?: "arona://newtab"
    val isInternal = url.startsWith("arona://")
    val isHttps = url.startsWith("https://", true)
    val label = if (isInternal) url else RustCore.displayHost(url).ifBlank { url }
    val pageTitle = tab?.displayTitle()?.ifBlank { label } ?: "Arona"
    val blk = tab?.id?.let { state.blockedCounts[it] } ?: 0
    val ctx = LocalContext.current
    var dragDelta by remember { mutableFloatStateOf(0f) }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(48.dp)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        IconButton(onClick = onToggleSidebar, modifier = Modifier.size(40.dp)) {
            Icon(Icons.Default.Menu, "Sidebar", tint = textPrimary, modifier = Modifier.size(20.dp))
        }

        if (!sidebarVisible) {
            if (state.isTopBarItemVisible(TopBarItem.Back)) {
                IconButton(onClick = { state.goBack() }, enabled = tab?.canGoBack == true, modifier = Modifier.size(38.dp)) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back", tint = if (tab?.canGoBack == true) textPrimary else textMuted.copy(alpha = 0.35f), modifier = Modifier.size(17.dp))
                }
            }
            if (state.isTopBarItemVisible(TopBarItem.Forward)) {
                IconButton(onClick = { state.goForward() }, enabled = tab?.canGoForward == true, modifier = Modifier.size(38.dp)) {
                    Icon(Icons.AutoMirrored.Filled.ArrowForward, "Forward", tint = if (tab?.canGoForward == true) textPrimary else textMuted.copy(alpha = 0.35f), modifier = Modifier.size(17.dp))
                }
            }
            if (state.isTopBarItemVisible(TopBarItem.Reload)) {
                IconButton(onClick = { state.reloadOrStop() }, modifier = Modifier.size(38.dp)) {
                    Icon(if (tab?.isLoading == true) Icons.Default.Close else Icons.Default.Refresh, "Reload", tint = textMuted, modifier = Modifier.size(17.dp))
                }
            }
        }

        if (sidebarVisible) {
            // Keep only the small address bar on the left sidebar; show clean page title + site info here.
            Row(
                modifier = Modifier
                    .weight(1f)
                    .height(32.dp)
                    .pointerInput(Unit) {
                        detectHorizontalDragGestures(
                            onDragEnd = {
                                if (dragDelta > 65f) state.switchSpaceRelative(-1)
                                else if (dragDelta < -65f) state.switchSpaceRelative(1)
                                dragDelta = 0f
                            },
                            onHorizontalDrag = { _, d -> dragDelta += d },
                        )
                    }
                    .padding(horizontal = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Icon(
                    if (isHttps || isInternal) Icons.Default.Lock else Icons.Default.LockOpen,
                    "Site Info",
                    tint = textMuted,
                    modifier = Modifier.size(13.dp).clickable { state.siteInfoOpen = true },
                )
                Text(
                    pageTitle,
                    color = textMuted,
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (blk > 0 && state.isTopBarItemVisible(TopBarItem.Adblock)) {
                    Text("$blk", color = accent, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clickable { state.siteInfoOpen = true })
                }
            }
        } else if (state.isTopBarItemVisible(TopBarItem.AddressBar)) {
            Surface(
                modifier = Modifier
                    .weight(1f)
                    .height(32.dp)
                    .orbitTopRim(10.dp)
                    .pointerInput(Unit) {
                        detectHorizontalDragGestures(
                            onDragEnd = {
                                if (dragDelta > 65f) state.switchSpaceRelative(-1)
                                else if (dragDelta < -65f) state.switchSpaceRelative(1)
                                dragDelta = 0f
                            },
                            onHorizontalDrag = { _, d -> dragDelta += d },
                        )
                    },
                color = OrbitGlass,
                shape = RoundedCornerShape(10.dp),
                border = BorderStroke(1.dp, OrbitStroke),
            ) {
                Row(
                    Modifier.fillMaxSize().padding(horizontal = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        if (isHttps || isInternal) Icons.Default.Lock else Icons.Default.LockOpen,
                        "Site Info",
                        tint = textMuted,
                        modifier = Modifier.size(13.dp).clickable { state.siteInfoOpen = true },
                    )
                    Text(
                        label,
                        color = textPrimary,
                        fontSize = 12.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f).clickable { state.commandBarOpen = true },
                    )
                    if (blk > 0 && state.isTopBarItemVisible(TopBarItem.Adblock)) {
                        Text("$blk", color = accent, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clickable { state.siteInfoOpen = true })
                    }
                }
            }
        } else {
            Spacer(Modifier.weight(1f))
        }

        if (state.isTopBarItemVisible(TopBarItem.SplitView)) {
            IconButton(onClick = { state.toggleSplitView() }, modifier = Modifier.size(38.dp)) {
                Icon(Icons.Default.Splitscreen, "Split", tint = if (state.activeSpace()?.split != null) accent else textMuted, modifier = Modifier.size(17.dp))
            }
        }
        if (state.isTopBarItemVisible(TopBarItem.Boosts)) {
            IconButton(onClick = { state.boostStudioOpen = true }, modifier = Modifier.size(38.dp)) {
                Icon(Icons.Default.Tune, "Boosts", tint = textMuted, modifier = Modifier.size(17.dp))
            }
        }
        if (state.isTopBarItemVisible(TopBarItem.ReaderMode)) {
            Box(Modifier.size(38.dp).clip(RoundedCornerShape(8.dp)).clickable { state.toggleReaderMode() }, contentAlignment = Alignment.Center) {
                Text("Aa", color = textMuted, fontSize = 12.sp, fontWeight = FontWeight.Bold)
            }
        }
        if (state.isTopBarItemVisible(TopBarItem.Screenshot)) {
            IconButton(onClick = { state.captureScreenshot() }, modifier = Modifier.size(38.dp)) {
                Icon(Icons.Default.CameraAlt, "Screenshot", tint = textMuted, modifier = Modifier.size(16.dp))
            }
        }
        if (state.isTopBarItemVisible(TopBarItem.DevTools)) {
            IconButton(onClick = { state.toggleMobileDevTools() }, modifier = Modifier.size(38.dp)) {
                Icon(Icons.Default.Code, "DevTools", tint = if (tab?.id?.let { state.erudaActiveTabs[it] } == true) accent else textMuted, modifier = Modifier.size(16.dp))
            }
        }
        if (state.isTopBarItemVisible(TopBarItem.Share) && !isInternal) {
            IconButton(onClick = { state.shareUrl(ctx, url, tab?.displayTitle().orEmpty()) }, modifier = Modifier.size(38.dp)) {
                Icon(Icons.Default.Share, "Share", tint = textMuted, modifier = Modifier.size(16.dp))
            }
        }
    }
}

@Composable
private fun FindInPageStrip(
    state: AronaBrowserState,
    surfaceBg: Color,
    borderCol: Color,
    accent: Color,
    textPrimary: Color,
    textMuted: Color,
) {
    Row(
        Modifier
            .fillMaxWidth()
            .background(surfaceBg)
            .padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        BasicTextField(
            value = state.findQuery,
            onValueChange = { state.findQuery = it },
            singleLine = true,
            cursorBrush = SolidColor(accent),
            textStyle = TextStyle(color = textPrimary, fontSize = 13.sp),
            decorationBox = { inner ->
                Box(
                    Modifier
                        .weight(1f)
                        .clip(RoundedCornerShape(8.dp))
                        .background(Color.White.copy(alpha = 0.08f))
                        .padding(horizontal = 10.dp, vertical = 7.dp),
                ) {
                    if (state.findQuery.isEmpty()) Text("Find in page...", color = textMuted, fontSize = 12.sp)
                    inner()
                }
            },
            modifier = Modifier.weight(1f),
        )
        Text("Prev", color = accent, fontSize = 12.sp, modifier = Modifier.clickable { state.activeWebView()?.findNext(false) })
        Text("Next", color = accent, fontSize = 12.sp, modifier = Modifier.clickable { state.activeWebView()?.findNext(true) })
        Icon(Icons.Default.Close, "Close", tint = textMuted, modifier = Modifier.size(18.dp).clickable { state.findQuery = ""; state.findInPageOpen = false })
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun PageLinkContextMenu(menu: PageContextMenuRequest, state: AronaBrowserState) {
    val clip = LocalClipboardManager.current
    val ctx = LocalContext.current
    val accent = colorHex(state.activeTheme().accent)
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = { state.contextMenu = null },
        sheetState = sheetState,
        containerColor = OrbitFloatingBg,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(menu.title, color = Color(0xFFF5F6FA), fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(menu.url, color = Color(0xFF8A8F9E), fontSize = 11.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            Spacer(Modifier.height(4.dp))
            ContextActionItem("Open in New Tab", accent) { state.contextMenu = null; state.openUrlInNewTab(menu.url, true) }
            ContextActionItem("Open in Arona Peek", accent) { state.contextMenu = null; state.openPeek(menu.url, menu.title) }
            ContextActionItem("Open in Split View", accent) { state.contextMenu = null; state.openUrlInSplit(menu.url) }
            ContextActionItem("Copy Link Address", Color(0xFFF5F6FA)) { state.contextMenu = null; clip.setText(AnnotatedString(menu.url)); state.showToast("Copied link") }
            ContextActionItem("Share Link", Color(0xFFF5F6FA)) { state.contextMenu = null; state.shareUrl(ctx, menu.url, menu.title) }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TabContextMenuDialog(tabId: String, state: AronaBrowserState) {
    val tab = state.tabs[tabId] ?: return
    val sp = state.activeSpace() ?: return
    val isPinned = sp.containsPinnedTab(tabId)
    val isFav = state.favorites.any { it.tabId == tabId }
    val folders = sp.collectFolders()
    val clip = LocalClipboardManager.current
    val accent = colorHex(state.activeTheme().accent)
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = { state.tabContextMenuTabId = null },
        sheetState = sheetState,
        containerColor = OrbitFloatingBg,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(tab.displayTitle(), color = Color(0xFFF5F6FA), fontSize = 15.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Spacer(Modifier.height(4.dp))
            if (tab.hasDriftedFromPin()) {
                ContextActionItem("↺ Reset to Pinned URL", accent) { state.tabContextMenuTabId = null; state.resetPinnedOrigin(tabId) }
            }
            ContextActionItem(if (isPinned) "Unpin Tab" else "Pin Tab", accent) { state.tabContextMenuTabId = null; state.togglePinTab(tabId) }
            folders.forEach { f ->
                ContextActionItem("Pin to \"${f.name}\"", Color(0xFFF5F6FA)) { state.tabContextMenuTabId = null; state.togglePinTab(tabId, f.id) }
            }
            ContextActionItem(if (isFav) "Remove from Favorites" else "Add to Favorites", Color(0xFFF5F6FA)) { state.tabContextMenuTabId = null; state.toggleFavorite(tabId) }
            ContextActionItem("Open in Split View", accent) { state.tabContextMenuTabId = null; state.toggleSplitView(tabId) }
            ContextActionItem(if (tab.isMuted) "Unmute Audio" else "Mute Audio", Color(0xFFF5F6FA)) { state.tabContextMenuTabId = null; state.toggleTabMute(tabId) }
            ContextActionItem("Copy URL", Color(0xFFF5F6FA)) { state.tabContextMenuTabId = null; clip.setText(AnnotatedString(tab.url)); state.showToast("Copied URL") }
            ContextActionItem("Close Tab", Color(0xFFFF7A7A)) { state.tabContextMenuTabId = null; state.closeTab(tabId) }
        }
    }
}

@Composable
private fun ContextActionItem(label: String, color: Color, onClick: () -> Unit) {
    Surface(
        modifier = Modifier.fillMaxWidth().clickable { onClick() },
        color = OrbitGlass,
        shape = RoundedCornerShape(10.dp),
        border = BorderStroke(1.dp, OrbitStroke),
    ) {
        Text(label, color = color, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp))
    }
}
