package dev.arona.browser

import android.content.res.Configuration
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.CloudSync
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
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
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val SettingsCanvas = Color(0xFF090A0D)
private val SettingsRailBg = Color(0xFF0E1015)
private val SettingsGroupBg = Color(0xFF14161D)
private val SettingsCtrlBg = Color(0xFF1C1F29)
private val SettingsHairline = Color.White.copy(alpha = 0.06f)
private val SettingsText = Color(0xFFF5F6FA)
private val SettingsMuted = Color(0xFF8C92A4)
private val SettingsDanger = Color(0xFFFF6B6B)

@Composable
fun SettingsPageView(state: AronaBrowserState) {
    val config = LocalConfiguration.current
    val isWide = config.screenWidthDp >= 720 || config.orientation == Configuration.ORIENTATION_LANDSCAPE
    val accent = colorHex(state.activeTheme().accent)

    if (isWide) {
        // Desktop-parity two-pane Linear Settings layout on tablets/landscape
        Row(Modifier.fillMaxSize().background(SettingsCanvas)) {
            Column(
                modifier = Modifier
                    .width(224.dp)
                    .fillMaxHeight()
                    .background(SettingsRailBg)
                    .padding(horizontal = 12.dp, vertical = 16.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Column(Modifier.padding(horizontal = 8.dp)) {
                    Text("Settings", color = SettingsText, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                    Text("arona://settings", color = SettingsMuted, fontSize = 11.sp)
                }
                SettingsRailGroup(
                    "WORKSPACE",
                    listOf(SettingsTab.General, SettingsTab.Appearance, SettingsTab.ProfilesSpaces, SettingsTab.Shortcuts),
                    state.settingsSection,
                    accent,
                ) { state.settingsSection = it }
                SettingsRailGroup(
                    "PRIVACY & DATA",
                    listOf(SettingsTab.Passwords, SettingsTab.HistoryPrivacy, SettingsTab.Sync),
                    state.settingsSection,
                    accent,
                ) { state.settingsSection = it }
                SettingsRailGroup(
                    "TOOLS",
                    listOf(SettingsTab.ExtensionsUserscripts),
                    state.settingsSection,
                    accent,
                ) { state.settingsSection = it }
            }
            Box(Modifier.width(1.dp).fillMaxHeight().background(SettingsHairline))
            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 24.dp, vertical = 20.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                SettingsDetailHeader(state.settingsSection, showBack = false, accent = accent, onBack = {}, onDone = { state.openUrlInNewTab("arona://newtab") })
                SettingsSectionBody(state, accent)
            }
        }
    } else if (!state.settingsInDetail) {
        // Sleek Mobile Settings Hub (grouped iOS/Linear dark cards, live subtitles, Sync hero card)
        val prof = state.activeProfile()
        val theme = state.activeTheme()
        val syncCfg = state.syncSettings
        Column(
            modifier = Modifier
                .fillMaxSize()
                .background(SettingsCanvas)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                Column {
                    Text("Settings", color = SettingsText, fontSize = 24.sp, fontWeight = FontWeight.Bold)
                    Text("Zero AI · Local Keystore & E2EE Sync", color = SettingsMuted, fontSize = 12.sp)
                }
                SettingsActionChip("Done", false, accent) { state.openUrlInNewTab("arona://newtab") }
            }

            // Sync Status Hero Card
            Surface(
                modifier = Modifier.fillMaxWidth().clickable {
                    state.settingsSection = SettingsTab.Sync
                    state.settingsInDetail = true
                },
                color = SettingsGroupBg,
                shape = RoundedCornerShape(16.dp),
                border = BorderStroke(1.dp, if (syncCfg.enabled) accent.copy(alpha = 0.45f) else SettingsHairline),
            ) {
                Row(
                    Modifier.padding(16.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Box(
                        Modifier.size(40.dp).clip(RoundedCornerShape(12.dp)).background(accent.copy(alpha = 0.16f)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Default.CloudSync, null, tint = accent, modifier = Modifier.size(22.dp))
                    }
                    Column(Modifier.weight(1f)) {
                        Text(
                            if (syncCfg.enabled) "Self-Hosted Sync Active" else "Connect Self-Hosted Sync",
                            color = SettingsText,
                            fontSize = 14.sp,
                            fontWeight = FontWeight.SemiBold,
                        )
                        Text(
                            syncCfg.serverUrl.ifBlank { "Sync Spaces, Folders, Tabs & Vault" },
                            color = SettingsMuted,
                            fontSize = 12.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    if (syncCfg.enabled) {
                        SettingsActionChip(if (state.syncBusy) "..." else "Sync", true, accent) { state.syncNow() }
                    } else {
                        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = SettingsMuted, modifier = Modifier.size(20.dp))
                    }
                }
            }

            SettingsEyebrow("WORKSPACE")
            SettingsGroupedCard {
                SettingsHubRow("⚙", "General", "${prof.searchEngine} · ${state.favoritesPerRow}/row", accent) {
                    state.settingsSection = SettingsTab.General; state.settingsInDetail = true
                }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(start = 52.dp))
                SettingsHubRow("◐", "Appearance", "${theme.name} · Toolbar", accent) {
                    state.settingsSection = SettingsTab.Appearance; state.settingsInDetail = true
                }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(start = 52.dp))
                SettingsHubRow("◈", "Profiles & Spaces", "${state.spaces.size} spaces · ${state.profiles.size} profiles", accent) {
                    state.settingsSection = SettingsTab.ProfilesSpaces; state.settingsInDetail = true
                }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(start = 52.dp))
                SettingsHubRow("⌨", "Keyboard Shortcuts", "Hardware & tablet bindings", accent) {
                    state.settingsSection = SettingsTab.Shortcuts; state.settingsInDetail = true
                }
            }

            SettingsEyebrow("PRIVACY & DATA")
            SettingsGroupedCard {
                SettingsHubRow("🔑", "Passwords", "${state.passwords.size} saved in Keystore", accent) {
                    state.settingsSection = SettingsTab.Passwords; state.settingsInDetail = true
                }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(start = 52.dp))
                SettingsHubRow("🛡", "History & Privacy", if (prof.adblockEnabled) "Shield ON · ${state.history.size} history" else "Shield OFF", accent) {
                    state.settingsSection = SettingsTab.HistoryPrivacy; state.settingsInDetail = true
                }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(start = 52.dp))
                SettingsHubRow("☁", "Self-Hosted Sync", if (syncCfg.enabled) "Connected" else "Not configured", accent) {
                    state.settingsSection = SettingsTab.Sync; state.settingsInDetail = true
                }
            }

            SettingsEyebrow("TOOLS")
            SettingsGroupedCard {
                SettingsHubRow("🧩", "Userscripts & Inspect", "${state.userscripts.size} scripts · Eruda", accent) {
                    state.settingsSection = SettingsTab.ExtensionsUserscripts; state.settingsInDetail = true
                }
            }
            Spacer(Modifier.height(12.dp))
        }
    } else {
        // Mobile Focused Sub-Page
        Column(
            modifier = Modifier
                .fillMaxSize()
                .background(SettingsCanvas)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            SettingsDetailHeader(
                section = state.settingsSection,
                showBack = true,
                accent = accent,
                onBack = { state.settingsInDetail = false },
                onDone = { state.openUrlInNewTab("arona://newtab") },
            )
            SettingsSectionBody(state, accent)
            Spacer(Modifier.height(16.dp))
        }
    }
}

@Composable
private fun SettingsRailGroup(
    title: String,
    items: List<SettingsTab>,
    selected: SettingsTab,
    accent: Color,
    onSelect: (SettingsTab) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(title, color = SettingsMuted.copy(alpha = 0.7f), fontSize = 10.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 1.sp, modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp))
        items.forEach { sec ->
            val act = sec == selected
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (act) Color.White.copy(alpha = 0.08f) else Color.Transparent)
                    .clickable { onSelect(sec) }
                    .padding(horizontal = 10.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(sec.icon, fontSize = 13.sp)
                Text(sec.label, color = if (act) SettingsText else SettingsMuted, fontSize = 13.sp, fontWeight = if (act) FontWeight.Medium else FontWeight.Normal)
            }
        }
    }
}

@Composable
private fun SettingsDetailHeader(
    section: SettingsTab,
    showBack: Boolean,
    accent: Color,
    onBack: () -> Unit,
    onDone: () -> Unit,
) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = if (showBack) Modifier.clickable { onBack() } else Modifier,
        ) {
            if (showBack) {
                Box(
                    Modifier.size(32.dp).clip(RoundedCornerShape(9.dp)).background(SettingsGroupBg),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back", tint = SettingsText, modifier = Modifier.size(16.dp))
                }
            }
            Column {
                Text(section.label, color = SettingsText, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
                if (showBack) Text("Settings", color = SettingsMuted, fontSize = 11.sp)
            }
        }
        SettingsActionChip("Done", false, accent, onDone)
    }
}

@Composable
private fun SettingsHubRow(icon: String, title: String, subtitle: String, accent: Color, onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onClick() }
            .padding(horizontal = 14.dp, vertical = 13.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            Modifier.size(30.dp).clip(RoundedCornerShape(8.dp)).background(SettingsCtrlBg),
            contentAlignment = Alignment.Center,
        ) {
            Text(icon, fontSize = 14.sp)
        }
        Column(Modifier.weight(1f)) {
            Text(title, color = SettingsText, fontSize = 14.sp, fontWeight = FontWeight.Medium)
            Text(subtitle, color = SettingsMuted, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, tint = SettingsMuted.copy(alpha = 0.7f), modifier = Modifier.size(18.dp))
    }
}

@Composable
private fun SettingsEyebrow(text: String) {
    Text(
        text,
        color = SettingsMuted.copy(alpha = 0.8f),
        fontSize = 11.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = 1.sp,
        modifier = Modifier.padding(start = 4.dp),
    )
}

@Composable
private fun SettingsGroupedCard(content: @Composable () -> Unit) {
    Surface(
        color = SettingsGroupBg,
        shape = RoundedCornerShape(14.dp),
        border = BorderStroke(0.8.dp, SettingsHairline),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column { content() }
    }
}

@Composable
private fun SettingsPadCard(content: @Composable () -> Unit) {
    Surface(
        color = SettingsGroupBg,
        shape = RoundedCornerShape(14.dp),
        border = BorderStroke(0.8.dp, SettingsHairline),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) { content() }
    }
}

@Composable
private fun SettingsToggleRow(title: String, subtitle: String? = null, checked: Boolean, accent: Color, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f).padding(end = 10.dp)) {
            Text(title, color = SettingsText, fontSize = 14.sp)
            if (subtitle != null) Text(subtitle, color = SettingsMuted, fontSize = 11.sp)
        }
        Switch(
            checked = checked,
            onCheckedChange = onChange,
            colors = SwitchDefaults.colors(
                checkedThumbColor = Color.White,
                checkedTrackColor = accent,
                uncheckedThumbColor = SettingsMuted,
                uncheckedTrackColor = SettingsCtrlBg,
            ),
        )
    }
}

@Composable
private fun SettingsActionChip(label: String, primary: Boolean, accent: Color, onClick: () -> Unit) {
    Surface(
        modifier = Modifier.clickable { onClick() },
        color = if (primary) accent.copy(alpha = 0.22f) else SettingsCtrlBg,
        shape = RoundedCornerShape(9.dp),
        border = BorderStroke(1.dp, if (primary) accent.copy(alpha = 0.65f) else SettingsHairline),
    ) {
        Text(
            label,
            color = if (primary) SettingsText else Color(0xFFD0D5E2),
            fontSize = 12.sp,
            fontWeight = FontWeight.Medium,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
        )
    }
}

@Composable
private fun SettingsField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    minHeight: Int = 42,
) {
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        singleLine = minHeight <= 46,
        cursorBrush = SolidColor(Color(0xFF6C8CFF)),
        textStyle = TextStyle(color = SettingsText, fontSize = 13.sp),
        decorationBox = { inner ->
            Box(
                modifier
                    .fillMaxWidth()
                    .heightIn(min = minHeight.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(SettingsCtrlBg)
                    .padding(horizontal = 12.dp, vertical = 11.dp),
            ) {
                if (value.isEmpty()) Text(placeholder, color = SettingsMuted, fontSize = 12.sp)
                inner()
            }
        },
    )
}

@Composable
private fun SettingsSectionBody(state: AronaBrowserState, accent: Color) {
    val sp = state.activeSpace()
    val prof = state.activeProfile()
    val theme = state.activeTheme()
    val clip = LocalClipboardManager.current

    when (state.settingsSection) {
        SettingsTab.General -> {
            SettingsEyebrow("SEARCH ENGINE")
            SettingsPadCard {
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf("DuckDuckGo", "Brave Search", "Kagi", "Google", "Startpage").forEach { eng ->
                        SettingsActionChip(eng, prof.searchEngine == eng, accent) {
                            prof.searchEngine = eng
                            state.forceSaveNow()
                        }
                    }
                }
            }
            SettingsEyebrow("BEHAVIOR & LAYOUT")
            SettingsGroupedCard {
                SettingsToggleRow("Imagus Long-Press Image Expand", "Preview full-res images on press & hold", state.hoverExpandEnabled, accent) { state.hoverExpandEnabled = it }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                SettingsToggleRow("Hide Top Toolbar", "Use swipe edge & sidebar for navigation", state.hideTopBar, accent) { state.hideTopBar = it; state.forceSaveNow() }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                SettingsToggleRow("Hide Folder Tab Counts", "Cleaner sidebar folder rows", state.hideFolderCounts, accent) { state.hideFolderCounts = it; state.forceSaveNow() }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                SettingsToggleRow("Persistent Sidebar on Wide Screens", "Keep sidebar docked in landscape/tablet", state.sidebarExpandedOnWide, accent) { state.sidebarExpandedOnWide = it; state.forceSaveNow() }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("Favorites per Row", color = SettingsText, fontSize = 14.sp)
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        (2..5).forEach { n ->
                            SettingsActionChip("$n", state.favoritesPerRow == n, accent) { state.favoritesPerRow = n; state.forceSaveNow() }
                        }
                    }
                }
            }
        }

        SettingsTab.Appearance -> {
            SettingsEyebrow("SPACE THEME (${sp?.name.orEmpty()})")
            SettingsPadCard {
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    SpaceTheme.Presets.forEach { preset ->
                        val selected = theme.name == preset.name
                        Surface(
                            modifier = Modifier.clickable { state.setActiveSpaceTheme(preset) },
                            color = colorHex(preset.surfaceBg),
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(if (selected) 1.5.dp else 1.dp, if (selected) colorHex(preset.accent) else SettingsHairline),
                        ) {
                            Row(
                                Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Box(
                                    Modifier.size(16.dp).clip(CircleShape).background(colorHex(preset.frameBg)).border(2.dp, colorHex(preset.accent), CircleShape),
                                )
                                Text(preset.name, color = colorHex(preset.textPrimary), fontSize = 12.sp, fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal)
                            }
                        }
                    }
                }
            }
            SettingsEyebrow("CUSTOM ACCENT COLOR")
            SettingsPadCard {
                var r by remember(theme.accent) { mutableFloatStateOf(((theme.accent shr 16) and 0xFF).toFloat()) }
                var g by remember(theme.accent) { mutableFloatStateOf(((theme.accent shr 8) and 0xFF).toFloat()) }
                var b by remember(theme.accent) { mutableFloatStateOf((theme.accent and 0xFF).toFloat()) }
                val live = Color(r.toInt(), g.toInt(), b.toInt())
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.size(22.dp).clip(CircleShape).background(live))
                    Text("RGB (${r.toInt()}, ${g.toInt()}, ${b.toInt()})", color = SettingsMuted, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
                }
                Slider(value = r, onValueChange = { r = it; val hex = ((r.toLong() shl 16) or (g.toLong() shl 8) or b.toLong()); state.setActiveSpaceTheme(theme.copy(name = "Custom", accent = hex)) }, valueRange = 0f..255f, colors = SliderDefaults.colors(thumbColor = live, activeTrackColor = live))
                Slider(value = g, onValueChange = { g = it; val hex = ((r.toLong() shl 16) or (g.toLong() shl 8) or b.toLong()); state.setActiveSpaceTheme(theme.copy(name = "Custom", accent = hex)) }, valueRange = 0f..255f, colors = SliderDefaults.colors(thumbColor = live, activeTrackColor = live))
                Slider(value = b, onValueChange = { b = it; val hex = ((r.toLong() shl 16) or (g.toLong() shl 8) or b.toLong()); state.setActiveSpaceTheme(theme.copy(name = "Custom", accent = hex)) }, valueRange = 0f..255f, colors = SliderDefaults.colors(thumbColor = live, activeTrackColor = live))
            }
            SettingsEyebrow("TOP TOOLBAR ITEMS")
            SettingsGroupedCard {
                TopBarItem.entries.forEachIndexed { idx, item ->
                    SettingsToggleRow(item.label, null, state.isTopBarItemVisible(item), accent) { state.toggleTopBarItem(item) }
                    if (idx < TopBarItem.entries.lastIndex) HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                }
            }
        }

        SettingsTab.ProfilesSpaces -> {
            var newProfName by remember { mutableStateOf("") }
            var newSpaceName by remember { mutableStateOf("") }
            SettingsEyebrow("ISOLATED PROFILES")
            SettingsPadCard {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    SettingsField(newProfName, { newProfName = it }, "Profile name...", Modifier.weight(1f))
                    SettingsActionChip("+ Profile", false, accent) { state.createProfile(newProfName, false); newProfName = "" }
                    SettingsActionChip("+ Private", false, Color(0xFFB17CFF)) { state.createProfile(newProfName, true); newProfName = "" }
                }
                state.profiles.forEach { p ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Text("${p.name}${if (p.incognito) " (Incognito)" else ""}", color = SettingsText, fontSize = 13.sp)
                        SettingsActionChip(if (sp?.profileId == p.id) "Active" else "Use", sp?.profileId == p.id, accent) {
                            sp?.profileId = p.id; state.forceSaveNow()
                        }
                    }
                }
            }
            SettingsEyebrow("SPACES")
            SettingsPadCard {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    SettingsField(newSpaceName, { newSpaceName = it }, "New space name...", Modifier.weight(1f))
                    SettingsActionChip("+ Space", true, accent) { state.createSpace(newSpaceName); newSpaceName = "" }
                }
                state.spaces.forEach { s ->
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                        Text("${s.icon} ${s.name}", color = SettingsText, fontSize = 13.sp)
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                            SettingsActionChip(if (s.id == state.activeSpaceId) "Active" else "Switch", s.id == state.activeSpaceId, accent) { state.switchSpace(s.id) }
                            if (state.spaces.size > 1) {
                                Icon(Icons.Default.Delete, null, tint = SettingsDanger, modifier = Modifier.size(18.dp).clickable { state.deleteSpace(s.id) })
                            }
                        }
                    }
                }
            }
        }

        SettingsTab.Shortcuts -> {
            val groups = listOf(
                "NAVIGATION & TABS" to listOf(
                    "Command Bar / Edit URL" to "Ctrl + T / Ctrl + L",
                    "Close Active Tab" to "Ctrl + W",
                    "Reopen Closed Tab" to "Ctrl + Shift + T",
                    "Next / Previous Tab" to "Ctrl + Tab / Shift + Tab",
                    "Switch Favorite 1–9" to "Ctrl + 1 … 9",
                    "Back / Forward" to "Alt + ← / Alt + →",
                    "Reload Page" to "Ctrl + R / F5",
                    "Copy Active URL" to "Ctrl + Shift + C",
                ),
                "SPACES, SIDEBAR & LAYOUT" to listOf(
                    "Toggle Arc Sidebar" to "Ctrl + S",
                    "Toggle Top Toolbar" to "Ctrl + Shift + B",
                    "Toggle Split View" to "Ctrl + \\",
                    "Previous / Next Space" to "Ctrl + Shift + ← / →",
                    "Open Settings" to "Ctrl + ,",
                    "Open Downloads" to "Ctrl + J",
                ),
                "PAGE TOOLS & MEDIA" to listOf(
                    "Find in Page" to "Ctrl + F",
                    "Boost Studio" to "Ctrl + B",
                    "Toggle Reader Mode" to "Alt + R",
                    "Picture-in-Picture" to "Alt + P",
                    "Capture Screenshot" to "Ctrl + Shift + S",
                    "Zoom In / Out / Reset" to "Ctrl + + / - / 0",
                    "Mobile DevTools (Eruda)" to "F12",
                    "Dismiss Overlay / Bar" to "Esc",
                ),
            )
            groups.forEach { (eyebrow, items) ->
                SettingsEyebrow(eyebrow)
                SettingsGroupedCard {
                    items.forEachIndexed { idx, (label, keys) ->
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 11.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(label, color = SettingsText, fontSize = 13.sp, modifier = Modifier.weight(1f))
                            Surface(
                                color = SettingsCtrlBg,
                                shape = RoundedCornerShape(7.dp),
                                border = BorderStroke(0.8.dp, SettingsHairline),
                            ) {
                                Text(
                                    keys,
                                    color = SettingsMuted,
                                    fontSize = 11.sp,
                                    fontFamily = FontFamily.Monospace,
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                                )
                            }
                        }
                        if (idx < items.lastIndex) HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                    }
                }
            }
        }

        SettingsTab.Passwords -> {
            var pwSearch by remember { mutableStateOf("") }
            var newUrl by remember { mutableStateOf("") }
            var newUser by remember { mutableStateOf("") }
            var newPass by remember { mutableStateOf("") }
            var csvInput by remember { mutableStateOf("") }
            SettingsEyebrow("ADD OR IMPORT LOGINS")
            SettingsPadCard {
                SettingsField(newUrl, { newUrl = it }, "Site URL (https://example.com)")
                SettingsField(newUser, { newUser = it }, "Username or email")
                SettingsField(newPass, { newPass = it }, "Password")
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SettingsActionChip("Save Login", true, accent) {
                        if (newUrl.isNotBlank() && newUser.isNotBlank()) {
                            state.addOrUpdatePassword(newUrl, newUser, newPass)
                            newUrl = ""; newUser = ""; newPass = ""
                        }
                    }
                    SettingsActionChip("Export CSV", false, accent) {
                        clip.setText(AnnotatedString(state.exportPasswordsCsv()))
                        state.showToast("Copied CSV to clipboard")
                    }
                }
                SettingsField(csvInput, { csvInput = it }, "Paste Chrome/Bitwarden CSV to import...", minHeight = 56)
                if (csvInput.isNotBlank()) {
                    SettingsActionChip("Import CSV", true, accent) { state.importPasswordsCsv(csvInput); csvInput = "" }
                }
            }
            SettingsEyebrow("SAVED CREDENTIALS (${state.passwords.size})")
            SettingsField(pwSearch, { pwSearch = it }, "Filter saved logins...")
            val filtered = state.passwords.filter { pwSearch.isBlank() || it.host.contains(pwSearch, true) || it.username.contains(pwSearch, true) }
            if (filtered.isNotEmpty()) {
                SettingsGroupedCard {
                    filtered.forEachIndexed { idx, p ->
                        var revealed by remember(p.id) { mutableStateOf(false) }
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 12.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(p.host, color = SettingsText, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                Text(p.username, color = SettingsMuted, fontSize = 12.sp)
                                if (revealed) Text(p.password, color = accent, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
                            }
                            Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                                Icon(if (revealed) Icons.Default.VisibilityOff else Icons.Default.Visibility, null, tint = SettingsMuted, modifier = Modifier.size(18.dp).clickable { revealed = !revealed })
                                Icon(Icons.Default.ContentCopy, null, tint = accent, modifier = Modifier.size(18.dp).clickable { clip.setText(AnnotatedString(p.password)); state.showToast("Copied password") })
                                Icon(Icons.Default.Delete, null, tint = SettingsDanger, modifier = Modifier.size(18.dp).clickable { state.deletePassword(p.id) })
                            }
                        }
                        if (idx < filtered.lastIndex) HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                    }
                }
            }
        }

        SettingsTab.HistoryPrivacy -> {
            var ruleDraft by remember { mutableStateOf("") }
            SettingsEyebrow("ADBLOCK SHIELD")
            SettingsGroupedCard {
                SettingsToggleRow("Adblock Shield Enabled", "Network blocking & cosmetic CSS hiding", prof.adblockEnabled, accent) { state.toggleAdblockGlobal() }
            }
            SettingsPadCard {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    SettingsField(ruleDraft, { ruleDraft = it }, "||ads.example.com^ or ##.banner", Modifier.weight(1f))
                    SettingsActionChip("+ Rule", true, accent) {
                        if (ruleDraft.isNotBlank()) { state.adblockRules.add(ruleDraft.trim()); ruleDraft = ""; state.forceSaveNow() }
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SettingsActionChip("Clear History (${state.history.size})", false, SettingsDanger) {
                        state.history.clear(); state.forceSaveNow(); state.showToast("History cleared")
                    }
                }
            }
        }

        SettingsTab.Sync -> {
            val cfg = state.syncSettings
            var serverUrl by remember(cfg.serverUrl) { mutableStateOf(cfg.serverUrl) }
            var authToken by remember(cfg.authToken) { mutableStateOf(cfg.authToken) }
            var passphrase by remember(cfg.passphrase) { mutableStateOf(cfg.passphrase) }
            var pairingUri by remember { mutableStateOf("") }

            SettingsEyebrow("SERVER ENDPOINT")
            SettingsPadCard {
                Text("Zero-knowledge PBKDF2 + AES-256-GCM sync via POST /v1/sync/server.", color = SettingsMuted, fontSize = 12.sp)
                SettingsField(serverUrl, { serverUrl = it }, "https://arona.snowbird.moe or http://10.0.0.20:8484")
                SettingsField(authToken, { authToken = it }, "Bearer Auth Token")
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    SettingsField(passphrase, { passphrase = it }, "E2EE Recovery Passphrase", Modifier.weight(1f))
                    SettingsActionChip("Generate", false, accent) { passphrase = state.generateRecoveryKey() }
                }
                Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SettingsActionChip("Add / Save Server", true, accent) { state.saveAndRegisterSyncServer(serverUrl, authToken, passphrase) }
                    SettingsActionChip("Test /healthz", false, accent) { state.testSyncConnection() }
                    SettingsActionChip("Sync Now", false, accent) { state.syncNow() }
                }
                state.syncStatus?.let { st -> Text(st, color = accent, fontSize = 12.sp) }
            }

            SettingsEyebrow("PAIR FROM DESKTOP LINK")
            SettingsPadCard {
                SettingsField(pairingUri, { pairingUri = it }, "Paste arona://sync?... URI from Desktop")
                SettingsActionChip("Pair URI", true, accent) { state.applyPairingInput(pairingUri); pairingUri = "" }
            }

            SettingsEyebrow("SYNCED COLLECTIONS")
            SettingsGroupedCard {
                SettingsToggleRow("Spaces, Folders & Tabs", null, cfg.syncWorkspace, accent) { state.syncSettings = cfg.copy(syncWorkspace = it) }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                SettingsToggleRow("Keystore Password Vault", null, cfg.syncVault, accent) { state.syncSettings = cfg.copy(syncVault = it) }
                HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                SettingsToggleRow("History", null, cfg.syncHistory, accent) { state.syncSettings = cfg.copy(syncHistory = it) }
            }
            Text("Device: ${cfg.deviceId} · Revisions: ${cfg.revisions}", color = SettingsMuted, fontSize = 11.sp, fontFamily = FontFamily.Monospace)
        }

        SettingsTab.ExtensionsUserscripts -> {
            var usName by remember { mutableStateOf("") }
            var usPattern by remember { mutableStateOf("*") }
            var usJs by remember { mutableStateOf("") }
            SettingsEyebrow("ADD USERSCRIPT")
            SettingsPadCard {
                Text("Userscripts, Boosts, Adblock Shield, and Eruda DevTools run natively on Android WebView.", color = SettingsMuted, fontSize = 12.sp)
                SettingsField(usName, { usName = it }, "Script name")
                SettingsField(usPattern, { usPattern = it }, "Host pattern (* or *.example.com)")
                SettingsField(usJs, { usJs = it }, "JavaScript code", minHeight = 76)
                SettingsActionChip("Add Userscript", true, accent) {
                    if (usName.isNotBlank() && usJs.isNotBlank()) {
                        state.userscripts.add(UserscriptEntry(name = usName, pattern = usPattern.ifBlank { "*" }, js = usJs))
                        usName = ""; usJs = ""; state.forceSaveNow()
                    }
                }
            }
            if (state.userscripts.isNotEmpty()) {
                SettingsEyebrow("INSTALLED USERSCRIPTS")
                SettingsGroupedCard {
                    state.userscripts.forEachIndexed { idx, u ->
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f)) {
                                Text(u.name, color = SettingsText, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                                Text(u.pattern, color = SettingsMuted, fontSize = 11.sp)
                            }
                            Switch(checked = u.enabled, onCheckedChange = { u.enabled = it; state.forceSaveNow() }, colors = SwitchDefaults.colors(checkedTrackColor = accent))
                            Icon(Icons.Default.Delete, null, tint = SettingsDanger, modifier = Modifier.padding(start = 8.dp).size(18.dp).clickable { state.userscripts.remove(u); state.forceSaveNow() })
                        }
                        if (idx < state.userscripts.lastIndex) HorizontalDivider(color = SettingsHairline, modifier = Modifier.padding(horizontal = 14.dp))
                    }
                }
            }
        }
    }
}
