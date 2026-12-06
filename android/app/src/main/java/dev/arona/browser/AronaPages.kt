package dev.arona.browser

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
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
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CameraAlt
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Code
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.LockOpen
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties

// Linear-inspired neutral dark palette matching desktop settings_page.rs
private val LinearCanvas = Color(0xFF0E0F12)
private val LinearRail = Color(0xFF111216)
private val LinearCard = Color(0xFF15171C)
private val LinearCtrl = Color(0xFF1C1E26)
private val LinearBorder = Color.White.copy(alpha = 0.07f)
private val LinearText = Color(0xFFF5F6FA)
private val LinearMuted = Color(0xFF8A8F9E)

fun colorHex(rgb: Long, alpha: Float = 1f): Color {
    val r = ((rgb shr 16) and 0xFF) / 255f
    val g = ((rgb shr 8) and 0xFF) / 255f
    val b = (rgb and 0xFF) / 255f
    return Color(r, g, b, alpha)
}

@Composable
private fun LinearInputField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    minHeight: Int = 38,
    onSubmit: (() -> Unit)? = null,
) {
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        singleLine = minHeight <= 44,
        cursorBrush = SolidColor(Color(0xFF6C8CFF)),
        textStyle = TextStyle(color = LinearText, fontSize = 13.sp),
        keyboardOptions = if (onSubmit != null) KeyboardOptions(imeAction = ImeAction.Go) else KeyboardOptions.Default,
        keyboardActions = if (onSubmit != null) KeyboardActions(onGo = { onSubmit() }) else KeyboardActions.Default,
        decorationBox = { inner ->
            Box(
                modifier
                    .fillMaxWidth()
                    .heightIn(min = minHeight.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(LinearCtrl)
                    .padding(horizontal = 12.dp, vertical = 10.dp),
            ) {
                if (value.isEmpty()) Text(placeholder, color = LinearMuted, fontSize = 12.sp)
                inner()
            }
        },
    )
}

@Composable
private fun LinearPill(
    label: String,
    selected: Boolean,
    accent: Color,
    onClick: () -> Unit,
) {
    Surface(
        modifier = Modifier.clickable { onClick() },
        color = if (selected) accent.copy(alpha = 0.2f) else LinearCtrl,
        shape = RoundedCornerShape(8.dp),
        border = BorderStroke(1.dp, if (selected) accent.copy(alpha = 0.65f) else LinearBorder),
    ) {
        Text(
            label,
            color = if (selected) LinearText else Color(0xFFC8CDD8),
            fontSize = 12.sp,
            fontWeight = if (selected) FontWeight.Medium else FontWeight.Normal,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
        )
    }
}

@Composable
private fun LinearCardBox(content: @Composable () -> Unit) {
    Surface(
        color = LinearCard,
        shape = RoundedCornerShape(10.dp),
        border = BorderStroke(1.dp, LinearBorder),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            content()
        }
    }
}

// ---- 1. New Tab Page (arona://newtab) ----

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun NewTabPageView(state: AronaBrowserState) {
    val theme = state.activeTheme()
    val accent = colorHex(theme.accent)
    val sp = state.activeSpace()
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(colorHex(theme.frameBg))
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        Spacer(Modifier.height(28.dp))
        Text("${sp?.icon ?: "✦"} ${sp?.name ?: "Arona"}", color = accent, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
        Surface(
            modifier = Modifier.fillMaxWidth().clickable { state.commandBarOpen = true },
            color = Color.White.copy(alpha = 0.08f),
            shape = RoundedCornerShape(12.dp),
        ) {
            Row(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(Icons.Default.Search, null, tint = colorHex(theme.textMuted), modifier = Modifier.size(18.dp))
                Text("Search or enter URL...", color = colorHex(theme.textMuted), fontSize = 14.sp)
            }
        }
        if (state.favorites.isNotEmpty()) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                state.favorites.forEach { fav ->
                    val t = state.tabs[fav.tabId] ?: return@forEach
                    Surface(
                        modifier = Modifier.clickable { state.activateTab(t.id) },
                        color = colorHex(theme.surfaceBg),
                        shape = RoundedCornerShape(10.dp),
                    ) {
                        Column(Modifier.padding(horizontal = 14.dp, vertical = 10.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(t.displayTitle(), color = colorHex(theme.textPrimary), fontSize = 12.sp)
                        }
                    }
                }
            }
        }
    }
}

// SettingsPageView moved to AronaSettingsPage.kt
@Composable
private fun SettingSwitchRow(label: String, checked: Boolean, accent: Color, onChange: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
        Text(label, color = LinearText, fontSize = 13.sp, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = onChange, colors = SwitchDefaults.colors(checkedTrackColor = accent))
    }
}

// ---- 3. Full-Page Easels (arona://easels) ----

@Composable
fun EaselsPageView(state: AronaBrowserState) {
    val accent = colorHex(state.activeTheme().accent)
    var selectedIdx by remember { mutableStateOf(0) }
    val board = state.easels.getOrNull(selectedIdx) ?: state.easels.firstOrNull() ?: return
    var titleDraft by remember { mutableStateOf("") }
    var bodyDraft by remember { mutableStateOf("") }
    var newBoardName by remember { mutableStateOf("") }

    Column(
        Modifier.fillMaxSize().background(LinearCanvas).padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text("Easels Workspace", color = LinearText, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            LinearPill("Close", false, accent) { state.openUrlInNewTab("arona://newtab") }
        }
        Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            state.easels.forEachIndexed { idx, b ->
                LinearPill(b.title, idx == selectedIdx, accent) { selectedIdx = idx }
            }
            LinearInputField(newBoardName, { newBoardName = it }, "+ Board", Modifier.width(110.dp))
            LinearPill("Add", false, accent) {
                if (newBoardName.isNotBlank()) {
                    state.easels.add(EaselBoard(initialTitle = newBoardName.trim()))
                    selectedIdx = state.easels.lastIndex
                    newBoardName = ""; state.forceSaveNow()
                }
            }
        }
        LinearCardBox {
            LinearInputField(titleDraft, { titleDraft = it }, "Card title")
            LinearInputField(bodyDraft, { bodyDraft = it }, "Notes or URL...", minHeight = 52)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                LinearPill("Add Note Card", true, accent) {
                    if (titleDraft.isNotBlank() || bodyDraft.isNotBlank()) {
                        board.cards.add(0, EaselCard(initialTitle = titleDraft.ifBlank { "Note" }, initialContent = bodyDraft))
                        titleDraft = ""; bodyDraft = ""; state.forceSaveNow()
                    }
                }
            }
        }
        LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items(board.cards, key = { it.id }) { card ->
                LinearCardBox {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f).clickable { card.sourceUrl?.let { state.openUrlInNewTab(it) } }) {
                            Text(card.title, color = LinearText, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                            if (card.content.isNotBlank()) Text(card.content, color = LinearMuted, fontSize = 12.sp)
                        }
                        Icon(Icons.Default.Delete, null, tint = Color(0xFFFF7A7A), modifier = Modifier.size(18.dp).clickable { board.cards.remove(card); state.forceSaveNow() })
                    }
                }
            }
        }
    }
}

// ---- 4. Full-Page Downloads (arona://downloads) ----

@Composable
fun DownloadsPageView(state: AronaBrowserState) {
    val accent = colorHex(state.activeTheme().accent)
    val pageBg = if (colorHex(state.activeTheme().frameBg) == Color.Black) Color.Black else LinearCanvas
    Column(Modifier.fillMaxSize().background(pageBg).padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text("Downloads (${state.downloads.size})", color = LinearText, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            LinearPill("Clear List", false, Color(0xFFFF7A7A)) { state.downloads.clear(); state.forceSaveNow() }
        }
        LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items(state.downloads, key = { it.id }) { d ->
                LinearCardBox {
                    Text(d.filename, color = LinearText, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                    Text("${d.state} · ${d.url}", color = LinearMuted, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

// ---- 5. Command Bar Spotlight Overlay ----

@Composable
fun CommandBarOverlay(state: AronaBrowserState) {
    val accent = colorHex(state.activeTheme().accent)
    var query by remember { mutableStateOf(state.activeTab()?.url?.takeUnless { it.startsWith("arona://") }.orEmpty()) }
    val results = remember(query) { state.queryCommandBar(query) }

    Dialog(onDismissRequest = { state.commandBarOpen = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Box(
            Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.72f)).clickable { state.commandBarOpen = false },
            contentAlignment = Alignment.TopCenter,
        ) {
            Surface(
                modifier = Modifier
                    .padding(top = 36.dp, start = 14.dp, end = 14.dp)
                    .fillMaxWidth()
                    .heightIn(max = 520.dp)
                    .orbitPouredEntrance()
                    .orbitTopRim(14.dp)
                    .clickable(enabled = false) {},
                color = OrbitFloatingBg,
                shape = RoundedCornerShape(14.dp),
                border = BorderStroke(1.dp, OrbitStroke),
            ) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        LinearInputField(
                            value = query,
                            onValueChange = { query = it },
                            placeholder = "Search tabs, history, commands, or URL...",
                            modifier = Modifier.weight(1f),
                            onSubmit = {
                                state.commandBarOpen = false
                                state.navigateActive(query)
                            },
                        )
                        IconButton(onClick = { state.commandBarOpen = false }, modifier = Modifier.size(30.dp)) {
                            Icon(Icons.Default.Close, null, tint = LinearMuted, modifier = Modifier.size(17.dp))
                        }
                    }
                    LazyColumn(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        items(results) { item ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(9.dp))
                                    .background(LinearCtrl)
                                    .clickable { state.executeCommandCandidate(item) }
                                    .padding(horizontal = 10.dp, vertical = 9.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Column(Modifier.weight(1f)) {
                                    Text(item.title, color = LinearText, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text(item.subtitle, color = LinearMuted, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                                if (item.kind in listOf("switch_tab", "navigate", "search", "history")) {
                                    Text("Split", color = LinearMuted, fontSize = 11.sp, modifier = Modifier.clickable { state.executeCommandCandidate(item, openSplit = true) }.padding(4.dp))
                                    Text("Peek", color = accent, fontSize = 11.sp, modifier = Modifier.clickable { state.executeCommandCandidate(item, openPeekMode = true) }.padding(4.dp))
                                }
                                Surface(color = accent.copy(alpha = 0.18f), shape = RoundedCornerShape(6.dp)) {
                                    Text(item.badge, color = accent, fontSize = 10.sp, modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---- 6. Site Info Sheet (Monochrome HTTPS, Adblock, Zoom, Permissions, Cookies) ----

@Composable
fun SiteInfoOverlay(state: AronaBrowserState) {
    val tab = state.activeTab() ?: return
    val host = RustCore.extractHost(tab.url).lowercase()
    val isHttps = tab.url.startsWith("https://", true)
    val allowed = host in state.adblockAllowlist
    val blocked = state.blockedCounts[tab.id] ?: 0
    val accent = colorHex(state.activeTheme().accent)
    val ctx = LocalContext.current

    Dialog(onDismissRequest = { state.siteInfoOpen = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(
            modifier = Modifier
                .fillMaxWidth()
                .padding(16.dp)
                .orbitPouredEntrance()
                .orbitTopRim(14.dp),
            color = OrbitFloatingBg,
            shape = RoundedCornerShape(14.dp),
            border = BorderStroke(1.dp, OrbitStroke),
        ) {
            Column(Modifier.padding(16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Icon(if (isHttps) Icons.Default.Lock else Icons.Default.LockOpen, null, tint = LinearMuted, modifier = Modifier.size(16.dp))
                        Text(host.ifBlank { "Arona Internal Page" }, color = LinearText, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                    }
                    Text(if (isHttps) "HTTPS" else "HTTP", color = LinearMuted, fontSize = 11.sp)
                }

                SettingSwitchRow("Adblock Shield ($blocked blocked)", state.adblockEnabled() && !allowed, accent) { state.toggleSiteAllowlist(host) }

                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                    Text("Page Zoom (${(tab.zoom * 100).toInt()}%)", color = LinearText, fontSize = 13.sp)
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        LinearPill("-", false, accent) { state.adjustZoom(-0.1) }
                        LinearPill("100%", false, accent) { state.adjustZoom(null, reset = true) }
                        LinearPill("+", false, accent) { state.adjustZoom(0.1) }
                    }
                }

                listOf("Camera", "Microphone", "Location").forEach { perm ->
                    val cur = state.sitePermissions[host]?.get(perm) ?: "Ask"
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Text(perm, color = LinearMuted, fontSize = 13.sp)
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            listOf("Ask", "Allow", "Block").forEach { choice ->
                                LinearPill(choice, cur == choice, accent) { state.setPermissionDecision(host, perm, choice) }
                            }
                        }
                    }
                }

                HorizontalDivider(color = LinearBorder)
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    LinearPill("Boosts", false, accent) { state.siteInfoOpen = false; state.boostStudioOpen = true }
                    LinearPill("Zap Element", false, accent) { state.siteInfoOpen = false; state.toggleZapMode() }
                    LinearPill("Find in Page", false, accent) { state.siteInfoOpen = false; state.findInPageOpen = true }
                    LinearPill("DevTools", state.erudaActiveTabs[tab.id] == true, accent) { state.siteInfoOpen = false; state.toggleMobileDevTools() }
                    LinearPill("Screenshot", false, accent) { state.siteInfoOpen = false; state.captureScreenshot() }
                    LinearPill("Share", false, accent) { state.shareUrl(ctx, tab.url, tab.displayTitle()) }
                }

                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    LinearPill("Clear Site Cookies", false, Color(0xFFFF7A7A)) { state.clearSiteCookies(tab.url) }
                    LinearPill("Close", false, accent) { state.siteInfoOpen = false }
                }
            }
        }
    }
}

// ---- 7. Boost Studio Overlay ----

@Composable
fun BoostStudioOverlay(state: AronaBrowserState) {
    val tab = state.activeTab() ?: return
    val host = RustCore.extractHost(tab.url)
    val existing = state.boostForHost(host)
    val accent = colorHex(state.activeTheme().accent)
    var css by remember(host) { mutableStateOf(existing?.css.orEmpty()) }
    var js by remember(host) { mutableStateOf(existing?.js.orEmpty()) }
    var tint by remember(host) { mutableStateOf(existing?.tint ?: "None") }

    Dialog(onDismissRequest = { state.boostStudioOpen = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(
            Modifier
                .fillMaxWidth()
                .padding(14.dp)
                .orbitPouredEntrance()
                .orbitTopRim(14.dp),
            color = OrbitFloatingBg,
            shape = RoundedCornerShape(14.dp),
            border = BorderStroke(1.dp, OrbitStroke),
        ) {
            Column(Modifier.padding(16.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Boost Studio · ${host.ifBlank { "page" }}", color = LinearText, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("None", "DarkInvert", "Warm", "Sepia", "HighContrast").forEach { t ->
                        LinearPill(t, tint == t, accent) { tint = t }
                    }
                }
                LinearInputField(css, { css = it }, "Custom CSS...", minHeight = 80)
                LinearInputField(js, { js = it }, "Custom JS...", minHeight = 80)
                if (existing != null && existing.zappedSelectors.isNotEmpty()) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Text("${existing.zappedSelectors.size} zapped selectors", color = LinearMuted, fontSize = 12.sp)
                        LinearPill("Reset Zaps", false, Color(0xFFFF7A7A)) { existing.zappedSelectors.clear(); state.applyLiveBoost(tab.id, host) }
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
                    LinearPill("Zap Mode", false, accent) { state.boostStudioOpen = false; state.toggleZapMode() }
                    LinearPill("Cancel", false, LinearMuted) { state.boostStudioOpen = false }
                    LinearPill("Apply Boost", true, accent) {
                        val b = state.boostForHost(host) ?: BoostEntry(host = host).also { state.boosts.add(it) }
                        b.css = css; b.js = js; b.tint = tint; b.enabled = true
                        state.applyLiveBoost(tab.id, host)
                        state.boostStudioOpen = false
                        state.showToast("Boost injected into $host")
                    }
                }
            }
        }
    }
}

// ---- 8. Library Sheet (History, Downloads, Passwords, Boosts, Air Traffic, Live Folders) ----

@Composable
fun LibraryOverlay(state: AronaBrowserState) {
    val accent = colorHex(state.activeTheme().accent)
    val sheetBg = if (colorHex(state.activeTheme().frameBg) == Color.Black) Color.Black else LinearCanvas
    val clip = LocalClipboardManager.current
    var newRulePat by remember { mutableStateOf("") }
    var newFeedUrl by remember { mutableStateOf("") }

    Dialog(onDismissRequest = { state.libraryOpen = false }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize().padding(10.dp), color = sheetBg, shape = RoundedCornerShape(16.dp), border = BorderStroke(1.dp, LinearBorder)) {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                    Text("Arona Library", color = LinearText, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                    LinearPill("Close", false, accent) { state.libraryOpen = false }
                }
                Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    LibraryTab.entries.forEach { t ->
                        LinearPill(t.label, state.libraryTab == t, accent) { state.libraryTab = t }
                    }
                }
                LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    when (state.libraryTab) {
                        LibraryTab.History -> items(state.history.take(150)) { h ->
                            LinearCardBox {
                                Column(Modifier.clickable { state.libraryOpen = false; state.openUrlInNewTab(h.url) }) {
                                    Text(h.title, color = LinearText, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text(h.url, color = LinearMuted, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                            }
                        }
                        LibraryTab.Downloads -> items(state.downloads) { d ->
                            LinearCardBox {
                                Text(d.filename, color = LinearText, fontSize = 13.sp)
                                Text("${d.state} · ${d.url}", color = LinearMuted, fontSize = 11.sp, maxLines = 1)
                            }
                        }
                        LibraryTab.Passwords -> items(state.passwords) { p ->
                            LinearCardBox {
                                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                                    Column(Modifier.weight(1f)) {
                                        Text(p.host, color = LinearText, fontSize = 13.sp)
                                        Text(p.username, color = LinearMuted, fontSize = 11.sp)
                                    }
                                    LinearPill("Copy Pass", false, accent) { clip.setText(AnnotatedString(p.password)); state.showToast("Copied password") }
                                }
                            }
                        }
                        LibraryTab.Boosts -> {
                            item {
                                LinearCardBox {
                                    SettingSwitchRow("Adblock Shield", state.adblockEnabled(), accent) { state.toggleAdblockGlobal() }
                                    LinearPill("Open Boost Studio", true, accent) { state.libraryOpen = false; state.boostStudioOpen = true }
                                }
                            }
                            items(state.boosts) { b ->
                                LinearCardBox {
                                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                                        Text("${b.host} (${b.tint})", color = LinearText, fontSize = 13.sp)
                                        Switch(checked = b.enabled, onCheckedChange = { b.enabled = it; state.forceSaveNow() }, colors = SwitchDefaults.colors(checkedTrackColor = accent))
                                    }
                                }
                            }
                        }
                        LibraryTab.AirTraffic -> {
                            item {
                                LinearCardBox {
                                    LinearInputField(newRulePat, { newRulePat = it }, "*.github.com -> ${state.activeSpace()?.name ?: "Space"}")
                                    LinearPill("Add Routing Rule", true, accent) {
                                        if (newRulePat.isNotBlank()) {
                                            state.airTrafficRules.add(AirTrafficEntry(pattern = newRulePat.trim(), spaceId = state.activeSpaceId))
                                            newRulePat = ""; state.forceSaveNow()
                                        }
                                    }
                                }
                            }
                            items(state.airTrafficRules) { r ->
                                val sName = state.spaces.firstOrNull { it.id == r.spaceId }?.name ?: "Space"
                                LinearCardBox {
                                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                                        Text("${r.pattern} → $sName", color = LinearText, fontSize = 13.sp)
                                        Icon(Icons.Default.Delete, null, tint = Color(0xFFFF7A7A), modifier = Modifier.size(18.dp).clickable { state.airTrafficRules.remove(r); state.forceSaveNow() })
                                    }
                                }
                            }
                        }
                        LibraryTab.LiveFolders -> {
                            val sp = state.activeSpace()
                            item {
                                LinearCardBox {
                                    LinearInputField(newFeedUrl, { newFeedUrl = it }, "RSS / Atom / GitHub JSON feed URL")
                                    LinearPill("Attach to Pinned Folder", true, accent) {
                                        if (newFeedUrl.isNotBlank() && sp != null) {
                                            val f = sp.collectFolders().firstOrNull() ?: SidebarNode.Folder(initialName = "Live Feed").also { sp.pinned.add(it) }
                                            state.liveFolders.add(LiveFolderEntry(f.id, newFeedUrl.trim()))
                                            state.refreshLiveFolder(f.id)
                                            newFeedUrl = ""
                                        }
                                    }
                                }
                            }
                            items(state.liveFolders) { lf ->
                                LinearCardBox {
                                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                                        Column(Modifier.weight(1f)) {
                                            Text(lf.feedUrl, color = LinearText, fontSize = 12.sp, maxLines = 1)
                                            Text(lf.lastError ?: (lf.lastSyncedAt ?: "Pending sync"), color = LinearMuted, fontSize = 11.sp)
                                        }
                                        IconButton(onClick = { state.refreshLiveFolder(lf.folderId) }) {
                                            Icon(Icons.Default.Refresh, null, tint = accent)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---- 9. Arona Peek Interactive Overlay ----

@Composable
fun PeekOverlay(
    url: String,
    state: AronaBrowserState,
    onRequestPerms: (Array<String>, (Boolean) -> Unit) -> Unit,
) {
    val accent = colorHex(state.activeTheme().accent)
    val ctx = LocalContext.current
    val peekTab = remember(url) { AronaTab(profileId = state.activeProfile().id, initialUrl = url, initialTitle = RustCore.displayHost(url)) }
    Dialog(onDismissRequest = { state.peekUrl = null }, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize().padding(14.dp), color = Color.Black, shape = RoundedCornerShape(16.dp), border = BorderStroke(1.dp, accent.copy(alpha = 0.7f))) {
            Column(Modifier.fillMaxSize()) {
                Row(
                    Modifier.fillMaxWidth().background(LinearCard).padding(horizontal = 10.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(RustCore.displayHost(peekTab.url), color = LinearText, fontSize = 13.sp, maxLines = 1, modifier = Modifier.weight(1f))
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                        LinearPill("Split", false, accent) { state.peekUrl = null; state.openUrlInSplit(url) }
                        LinearPill("Share", false, LinearMuted) { state.shareUrl(ctx, url, state.peekTitle) }
                        LinearPill("External", false, LinearMuted) {
                            runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                        }
                        LinearPill("Expand Tab", true, accent) { state.promotePeekToTab() }
                        Icon(Icons.Default.Close, null, tint = LinearMuted, modifier = Modifier.size(18.dp).clickable { state.peekUrl = null })
                    }
                }
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    AronaWebViewPane(peekTab, state.activeProfile(), state, "", Modifier.fillMaxSize(), onRequestPerms)
                }
            }
        }
    }
}
