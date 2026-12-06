package dev.arona.browser

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Bookmark
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudSync
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.filled.Dashboard
import androidx.compose.material.icons.filled.FolderOpen
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.LockOpen
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.PictureInPictureAlt
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Splitscreen
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.VolumeOff
import androidx.compose.material.icons.filled.VolumeUp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun AronaSidebarContent(
    state: AronaBrowserState,
    onEnterPip: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val theme = state.activeTheme()
    val sidebarBg = colorHex(theme.sidebarBg)
    val surfaceBg = colorHex(theme.surfaceBg)
    val borderCol = colorHex(theme.border, 0.45f)
    val accent = colorHex(theme.accent)
    val textPrimary = colorHex(theme.textPrimary)
    val textMuted = colorHex(theme.textMuted)
    val sp = state.activeSpace() ?: return
    val prof = state.activeProfile()
    val tab = state.activeTab()
    val clip = LocalClipboardManager.current

    var showNewFolderDialog by remember { mutableStateOf(false) }
    var showNewSpaceDialog by remember { mutableStateOf(false) }
    var draftName by remember { mutableStateOf("") }

    Column(
        modifier = modifier
            .fillMaxHeight()
            .orbitSpaceBackdrop(sidebarBg, accent)
            .padding(horizontal = 10.dp, vertical = 8.dp),
    ) {
        // 1. Top Nav & Profile Row (matches desktop sidebar header)
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Surface(
                modifier = Modifier.clickable { state.openInternalPage("arona://settings", SettingsTab.ProfilesSpaces) },
                color = Color.White.copy(alpha = 0.06f),
                shape = RoundedCornerShape(8.dp),
            ) {
                Row(Modifier.padding(horizontal = 8.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                    Box(Modifier.size(7.dp).clip(CircleShape).background(if (prof.incognito) Color(0xFFB17CFF) else accent))
                    Text(prof.name, color = textPrimary, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                    if (prof.incognito) {
                        Text("Private", color = Color(0xFFB17CFF), fontSize = 10.sp, fontWeight = FontWeight.SemiBold)
                    }
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                SmallSidebarIcon(Icons.AutoMirrored.Filled.ArrowBack, "Back", tab?.canGoBack == true, textPrimary, textMuted) { state.goBack() }
                SmallSidebarIcon(Icons.AutoMirrored.Filled.ArrowForward, "Forward", tab?.canGoForward == true, textPrimary, textMuted) { state.goForward() }
                SmallSidebarIcon(if (tab?.isLoading == true) Icons.Default.Close else Icons.Default.Refresh, "Reload", true, textPrimary, textMuted) { state.reloadOrStop() }
                SmallSidebarIcon(Icons.Default.Splitscreen, "Split", true, if (sp.split != null) accent else textPrimary, textMuted) { state.toggleSplitView() }
            }
        }

        Spacer(Modifier.height(8.dp))

        // 2. Arc Sidebar Address Pill (Command Bar + Site Info + Copy URL)
        val curUrl = tab?.url ?: "arona://newtab"
        val isInternal = curUrl.startsWith("arona://")
        val isHttps = curUrl.startsWith("https://", true)
        val urlLabel = if (isInternal) curUrl else RustCore.displayHost(curUrl).ifBlank { curUrl }
        val blk = tab?.id?.let { state.blockedCounts[it] } ?: 0

        Surface(
            modifier = Modifier.fillMaxWidth().height(36.dp).orbitTopRim(10.dp),
            color = OrbitGlass,
            shape = RoundedCornerShape(10.dp),
            border = BorderStroke(1.dp, OrbitStroke),
        ) {
            Row(
                Modifier.fillMaxSize().padding(horizontal = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    if (isHttps || isInternal) Icons.Default.Lock else Icons.Default.LockOpen,
                    "Site Info",
                    tint = textMuted,
                    modifier = Modifier.size(14.dp).clickable { state.siteInfoOpen = true },
                )
                Text(
                    urlLabel,
                    color = textPrimary,
                    fontSize = 12.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f).clickable {
                        state.closeDrawer()
                        state.commandBarOpen = true
                    },
                )
                if (blk > 0) {
                    Text("$blk", color = accent, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clickable { state.siteInfoOpen = true })
                }
                if (!isInternal) {
                    Icon(
                        Icons.Default.ContentCopy,
                        "Copy URL",
                        tint = textMuted,
                        modifier = Modifier.size(13.dp).clickable {
                            clip.setText(AnnotatedString(curUrl))
                            state.showToast("Copied URL")
                        },
                    )
                }
            }
        }

        Spacer(Modifier.height(10.dp))

        // 3. Scrollable Favorites + Pinned Folders + Today list (Orbit 280ms Space slide)
        AnimatedContent(
            targetState = sp.id,
            modifier = Modifier.weight(1f),
            transitionSpec = {
                (fadeIn(tween(280, easing = OrbitEaseOutCubic)) +
                    slideInHorizontally(tween(280, easing = OrbitEaseOutCubic)) { it / 6 })
                    .togetherWith(
                        fadeOut(tween(180, easing = OrbitEaseOutCubic)) +
                            slideOutHorizontally(tween(220, easing = OrbitEaseOutCubic)) { -it / 6 },
                    )
            },
            label = "space_tabs_slide",
        ) { _ ->
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            // Favorites Grid
            val profFavs = state.favorites.filter { it.profileId == sp.profileId || state.tabs.containsKey(it.tabId) }
            if (profFavs.isNotEmpty()) {
                item {
                    val cols = state.favoritesPerRow.coerceIn(2, 5)
                    val rows = profFavs.chunked(cols)
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        rows.forEach { rowFavs ->
                            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                rowFavs.forEach { fav ->
                                    val ft = state.tabs[fav.tabId]
                                    if (ft != null) {
                                        val isAct = ft.id == state.activeTabId()
                                        Surface(
                                            modifier = Modifier
                                                .weight(1f)
                                                .height(48.dp)
                                                .orbitTopRim(10.dp)
                                                .combinedClickable(
                                                    onClick = { state.activateTab(ft.id) },
                                                    onLongClick = { state.tabContextMenuTabId = ft.id },
                                                ),
                                            color = if (isAct) OrbitGlassActive else OrbitGlass,
                                            shape = RoundedCornerShape(10.dp),
                                            border = BorderStroke(1.dp, if (isAct) OrbitHighlight else OrbitStroke),
                                        ) {
                                            Column(
                                                Modifier.fillMaxSize().padding(4.dp),
                                                horizontalAlignment = Alignment.CenterHorizontally,
                                                verticalArrangement = Arrangement.Center,
                                            ) {
                                                Text(
                                                    ft.displayTitle().take(1).uppercase(),
                                                    color = accent,
                                                    fontSize = 14.sp,
                                                    fontWeight = FontWeight.Bold,
                                                )
                                                Text(
                                                    ft.displayTitle(),
                                                    color = textMuted,
                                                    fontSize = 9.sp,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            }
                                        }
                                    }
                                }
                                repeat(cols - rowFavs.size) { Spacer(Modifier.weight(1f)) }
                            }
                        }
                    }
                    Spacer(Modifier.height(8.dp))
                }
            }

            // Active Space Title + Quick Actions
            item {
                Row(
                    Modifier.fillMaxWidth().padding(vertical = 4.dp, horizontal = 2.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        "${sp.icon} ${sp.name}",
                        color = textPrimary,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(2.dp), verticalAlignment = Alignment.CenterVertically) {
                        SmallSidebarIcon(Icons.Default.CreateNewFolder, "New Folder", true, textMuted, textMuted) {
                            draftName = ""
                            showNewFolderDialog = true
                        }
                        SmallSidebarIcon(Icons.Default.Palette, "Space Theme", true, textMuted, textMuted) {
                            state.openInternalPage("arona://settings", SettingsTab.Appearance)
                        }
                    }
                }
            }

            // Pinned Section
            if (sp.pinned.isNotEmpty()) {
                items(sp.pinned, key = { node ->
                    when (node) {
                        is SidebarNode.TabLeaf -> "pin_${node.tabId}"
                        is SidebarNode.Folder -> "fld_${node.id}"
                    }
                }) { node ->
                    SidebarNodeItem(node, depth = 0, state = state, surfaceBg = surfaceBg, accent = accent, textPrimary = textPrimary, textMuted = textMuted)
                }
            } else {
                item {
                    Text(
                        "Long-press any tab or use the menu to Pin tabs & folders here.",
                        color = textMuted.copy(alpha = 0.65f),
                        fontSize = 11.sp,
                        modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp),
                    )
                }
            }

            // Today Divider + Sweep
            item {
                Spacer(Modifier.height(6.dp))
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 4.dp, vertical = 4.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Today", color = textMuted, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                        if (sp.today.isNotEmpty()) {
                            Text(
                                "↓ Clear",
                                color = accent,
                                fontSize = 11.sp,
                                modifier = Modifier.clickable { state.clearTodayTabs() },
                            )
                        }
                        Text(
                            "+ New Tab",
                            color = textPrimary,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.Medium,
                            modifier = Modifier.clickable { state.openUrlInNewTab("arona://newtab", activate = true) },
                        )
                    }
                }
                HorizontalDivider(color = borderCol)
            }

            // Today Tabs List
            items(sp.today, key = { "today_$it" }) { tid ->
                val t = state.tabs[tid]
                if (t != null) {
                    SidebarTabRow(
                        tab = t,
                        depth = 0,
                        active = tid == state.activeTabId() || (sp.split?.panes?.contains(tid) == true),
                        state = state,
                        surfaceBg = surfaceBg,
                        accent = accent,
                        textPrimary = textPrimary,
                        textMuted = textMuted,
                    )
                }
            }
        }
        }

        // 4. Collapsible Mini Playback Panel (matches Desktop docked media bar)
        val playing = state.backgroundPlayingTabs()
        if (playing.isNotEmpty()) {
            val mTab = playing.first()
            Spacer(Modifier.height(6.dp))
            if (state.mediaDockCollapsed) {
                Surface(
                    modifier = Modifier.fillMaxWidth().clickable { state.mediaDockCollapsed = false },
                    color = Color.White.copy(alpha = 0.06f),
                    shape = RoundedCornerShape(8.dp),
                ) {
                    Row(Modifier.padding(horizontal = 10.dp, vertical = 5.dp), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            Icon(Icons.Default.MusicNote, null, tint = accent, modifier = Modifier.size(14.dp))
                            Text(mTab.displayTitle(), color = textMuted, fontSize = 11.sp, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                        }
                        Text("Show", color = accent, fontSize = 11.sp)
                    }
                }
            } else {
                Surface(
                    color = surfaceBg,
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(0.8.dp, borderCol),
                ) {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Icon(Icons.Default.MusicNote, null, tint = accent, modifier = Modifier.size(16.dp))
                        Column(Modifier.weight(1f).clickable { state.activateTab(mTab.id) }) {
                            Text(mTab.displayTitle(), color = textPrimary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(RustCore.displayHost(mTab.url), color = textMuted, fontSize = 10.sp, maxLines = 1)
                        }
                        Icon(
                            if (mTab.isMuted) Icons.Default.VolumeOff else Icons.Default.VolumeUp,
                            "Mute",
                            tint = if (mTab.isMuted) accent else textPrimary,
                            modifier = Modifier.size(17.dp).clickable { state.toggleTabMute(mTab.id) },
                        )
                        Icon(
                            Icons.Default.PictureInPictureAlt,
                            "PiP",
                            tint = textPrimary,
                            modifier = Modifier.size(17.dp).clickable { onEnterPip() },
                        )
                        Icon(
                            Icons.Default.KeyboardArrowDown,
                            "Hide panel",
                            tint = textMuted,
                            modifier = Modifier.size(18.dp).clickable { state.mediaDockCollapsed = true },
                        )
                    }
                }
            }
        }

        Spacer(Modifier.height(6.dp))
        HorizontalDivider(color = borderCol)
        Spacer(Modifier.height(6.dp))

        // 5. Space Switcher Strip + Bottom Utility Dock (matches desktop bottom sidebar rail)
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            state.spaces.forEach { s ->
                val isAct = s.id == sp.id
                Box(
                    modifier = Modifier
                        .size(30.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(if (isAct) accent.copy(alpha = 0.22f) else Color.White.copy(alpha = 0.05f))
                        .combinedClickable(
                            onClick = { state.switchSpace(s.id) },
                            onLongClick = { state.spaceEditTargetId = s.id; state.openInternalPage("arona://settings", SettingsTab.ProfilesSpaces) },
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(s.icon, color = if (isAct) accent else textMuted, fontSize = 14.sp)
                }
            }
            Box(
                modifier = Modifier
                    .size(30.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(Color.White.copy(alpha = 0.05f))
                    .clickable { draftName = ""; showNewSpaceDialog = true },
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Default.Add, "New Space", tint = textMuted, modifier = Modifier.size(15.dp))
            }
        }

        Spacer(Modifier.height(6.dp))

        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            DockIconBtn(Icons.Default.History, "Library", textMuted) {
                state.libraryTab = LibraryTab.History
                state.libraryOpen = true
            }
            DockIconBtn(Icons.Default.Tune, "Boosts", textMuted) {
                state.boostStudioOpen = true
            }
            DockIconBtn(Icons.Default.Shield, "Shield", textMuted) {
                state.libraryTab = LibraryTab.Boosts
                state.libraryOpen = true
            }
            DockIconBtn(Icons.Default.Dashboard, "Easels", textMuted) {
                state.openInternalPage("arona://easels")
            }
            DockIconBtn(Icons.Default.CloudSync, "Sync", if (state.syncSettings.enabled) accent else textMuted) {
                state.openInternalPage("arona://settings", SettingsTab.Sync)
            }
            DockIconBtn(Icons.Default.Settings, "Settings", textMuted) {
                state.openInternalPage("arona://settings", SettingsTab.General)
            }
        }
    }

    if (showNewFolderDialog) {
        PromptNameDialog(
            title = "New Pinned Folder",
            placeholder = "Folder name",
            value = draftName,
            onValueChange = { draftName = it },
            onDismiss = { showNewFolderDialog = false },
            onConfirm = {
                state.createPinnedFolder(draftName)
                showNewFolderDialog = false
            },
        )
    }

    if (showNewSpaceDialog) {
        PromptNameDialog(
            title = "New Space",
            placeholder = "Space name",
            value = draftName,
            onValueChange = { draftName = it },
            onDismiss = { showNewSpaceDialog = false },
            onConfirm = {
                state.createSpace(draftName)
                showNewSpaceDialog = false
            },
        )
    }
}

@Composable
private fun SidebarNodeItem(
    node: SidebarNode,
    depth: Int,
    state: AronaBrowserState,
    surfaceBg: Color,
    accent: Color,
    textPrimary: Color,
    textMuted: Color,
) {
    when (node) {
        is SidebarNode.TabLeaf -> {
            val t = state.tabs[node.tabId] ?: return
            SidebarTabRow(
                tab = t,
                depth = depth,
                active = node.tabId == state.activeTabId() || (state.activeSpace()?.split?.panes?.contains(node.tabId) == true),
                state = state,
                surfaceBg = surfaceBg,
                accent = accent,
                textPrimary = textPrimary,
                textMuted = textMuted,
            )
        }
        is SidebarNode.Folder -> {
            val isLive = state.liveFolders.any { it.folderId == node.id }
            Column {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = (depth * 14).dp)
                        .clip(RoundedCornerShape(8.dp))
                        .clickable { node.collapsed = !node.collapsed }
                        .padding(horizontal = 8.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Icon(
                        if (node.collapsed) Icons.AutoMirrored.Filled.KeyboardArrowRight else Icons.Default.KeyboardArrowDown,
                        null,
                        tint = textMuted,
                        modifier = Modifier.size(15.dp),
                    )
                    Text(node.icon, fontSize = 13.sp)
                    Text(node.name, color = textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                    if (isLive) {
                        Icon(
                            Icons.Default.Refresh,
                            "Sync Feed",
                            tint = accent,
                            modifier = Modifier.size(14.dp).clickable { state.refreshLiveFolder(node.id) },
                        )
                    }
                    if (!state.hideFolderCounts && node.children.isNotEmpty()) {
                        Text("${node.children.size}", color = textMuted, fontSize = 11.sp)
                    }
                }
                AnimatedVisibility(visible = !node.collapsed) {
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        node.children.forEach { child ->
                            SidebarNodeItem(child, depth + 1, state, surfaceBg, accent, textPrimary, textMuted)
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun SidebarTabRow(
    tab: AronaTab,
    depth: Int,
    active: Boolean,
    state: AronaBrowserState,
    surfaceBg: Color,
    accent: Color,
    textPrimary: Color,
    textMuted: Color,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = (depth * 14).dp)
            .clip(RoundedCornerShape(10.dp))
            .background(if (active) OrbitGlassActive else Color.Transparent)
            .then(
                if (active) {
                    Modifier
                        .border(1.dp, OrbitHighlight, RoundedCornerShape(10.dp))
                        .orbitTopRim(10.dp)
                } else {
                    Modifier
                },
            )
            .combinedClickable(
                onClick = { state.activateTab(tab.id) },
                onLongClick = { state.tabContextMenuTabId = tab.id },
            )
            .padding(horizontal = 8.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (active) {
            Box(Modifier.width(3.dp).height(16.dp).clip(CircleShape).background(accent))
        } else {
            Box(
                Modifier.size(16.dp).clip(RoundedCornerShape(4.dp)).background(Color.White.copy(alpha = 0.08f)),
                contentAlignment = Alignment.Center,
            ) {
                Text(tab.displayTitle().take(1).uppercase(), color = textMuted, fontSize = 9.sp, fontWeight = FontWeight.Bold)
            }
        }
        Text(
            tab.displayTitle(),
            color = if (active) textPrimary else textPrimary.copy(alpha = 0.88f),
            fontSize = 13.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (tab.isPlayingAudio || tab.isMuted) {
            Box(
                modifier = Modifier
                    .size(32.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .clickable { state.toggleTabMute(tab.id) },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    if (tab.isMuted) Icons.Default.VolumeOff else Icons.Default.VolumeUp,
                    if (tab.isMuted) "Unmute" else "Mute",
                    tint = accent,
                    modifier = Modifier.size(15.dp),
                )
            }
        }
        AnimatedVisibility(
            visible = active,
            enter = fadeIn(tween(160)) + slideInHorizontally(tween(180, easing = OrbitEaseOutCubic)) { it / 2 },
            exit = fadeOut(tween(120)) + slideOutHorizontally(tween(140)) { it / 2 },
        ) {
            Box(
                modifier = Modifier
                    .size(34.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .clickable { state.closeTab(tab.id) },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    Icons.Default.Close,
                    "Close",
                    tint = textMuted.copy(alpha = 0.75f),
                    modifier = Modifier.size(15.dp),
                )
            }
        }
    }
}

@Composable
private fun SmallSidebarIcon(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    desc: String,
    enabled: Boolean,
    tint: Color,
    muted: Color,
    onClick: () -> Unit,
) {
    IconButton(onClick = onClick, enabled = enabled, modifier = Modifier.size(36.dp)) {
        Icon(icon, desc, tint = if (enabled) tint else muted.copy(alpha = 0.35f), modifier = Modifier.size(17.dp))
    }
}

@Composable
private fun DockIconBtn(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    desc: String,
    tint: Color,
    onClick: () -> Unit,
) {
    Box(
        modifier = Modifier
            .size(40.dp)
            .clip(RoundedCornerShape(8.dp))
            .clickable { onClick() },
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, desc, tint = tint, modifier = Modifier.size(18.dp))
    }
}

@Composable
private fun PromptNameDialog(
    title: String,
    placeholder: String,
    value: String,
    onValueChange: (String) -> Unit,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = Color(0xFF15171C),
        titleContentColor = Color(0xFFF5F6FA),
        title = { Text(title, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) },
        text = {
            BasicTextField(
                value = value,
                onValueChange = onValueChange,
                singleLine = true,
                cursorBrush = SolidColor(Color(0xFF6C8CFF)),
                textStyle = TextStyle(color = Color(0xFFF5F6FA), fontSize = 14.sp),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { onConfirm() }),
                decorationBox = { inner ->
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .background(Color(0xFF1C1E26))
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                    ) {
                        if (value.isEmpty()) Text(placeholder, color = Color(0xFF8A8F9E), fontSize = 13.sp)
                        inner()
                    }
                },
            )
        },
        confirmButton = { TextButton(onClick = onConfirm) { Text("Create", color = Color(0xFF6C8CFF)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel", color = Color(0xFF8A8F9E)) } },
    )
}
