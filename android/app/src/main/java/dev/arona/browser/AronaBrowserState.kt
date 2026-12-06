package dev.arona.browser

import android.app.DownloadManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.webkit.CookieManager
import android.webkit.WebView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.lang.ref.WeakReference
import java.net.HttpURLConnection
import java.net.URL
import java.time.Instant
import java.util.UUID

enum class BrowserPageMode {
    Web,
    NewTab,
    Settings,
    Downloads,
    Easels,
}

enum class SettingsTab(val label: String, val icon: String) {
    General("General", "⚙"),
    Appearance("Appearance", "◐"),
    ProfilesSpaces("Profiles & Spaces", "◈"),
    Shortcuts("Keyboard Shortcuts", "⌨"),
    Passwords("Passwords", "🔑"),
    HistoryPrivacy("History & Privacy", "🛡"),
    Sync("Self-Hosted Sync", "☁"),
    ExtensionsUserscripts("Userscripts & Inspect", "🧩"),
}

enum class LibraryTab(val label: String) {
    History("History"),
    Downloads("Downloads"),
    Passwords("Passwords"),
    Boosts("Boosts & Shield"),
    AirTraffic("Air Traffic"),
    LiveFolders("Live Folders"),
}

data class PendingCredentialPrompt(
    val url: String,
    val host: String,
    val username: String,
    val password: String,
    val isUpdate: Boolean,
)

data class PageContextMenuRequest(
    val tabId: String,
    val url: String,
    val title: String,
    val isLink: Boolean,
    val isImage: Boolean,
)

class AronaBrowserState(context: Context) {
    private val appCtx = context.applicationContext
    private val store = EncryptedVaultStore(appCtx)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var saveJob: Job? = null
    private var zoomHideJob: Job? = null

    val profiles = mutableStateListOf<AronaProfile>()
    val spaces = mutableStateListOf<AronaSpace>()
    var activeSpaceId by mutableStateOf("")
    val favorites = mutableStateListOf<FavoriteEntry>()
    val tabs = mutableStateMapOf<String, AronaTab>()
    val archived = mutableStateListOf<ArchivedItem>()
    val history = mutableStateListOf<HistoryItem>()
    val downloads = mutableStateListOf<DownloadItem>()
    val boosts = mutableStateListOf<BoostEntry>()
    val userscripts = mutableStateListOf<UserscriptEntry>()
    val adblockRules = mutableStateListOf<String>()
    val adblockAllowlist = mutableStateListOf<String>()
    val easels = mutableStateListOf<EaselBoard>()
    val airTrafficRules = mutableStateListOf<AirTrafficEntry>()
    val liveFolders = mutableStateListOf<LiveFolderEntry>()
    val sitePermissions = mutableStateMapOf<String, MutableMap<String, String>>()
    val blockedCounts = mutableStateMapOf<String, Int>()
    val passwords = mutableStateListOf<PasswordCredential>()
    val hiddenTopBarItems = mutableStateListOf<String>()

    var sidebarExpandedOnWide by mutableStateOf(true)
    var hideTopBar by mutableStateOf(false)
    var hideFolderCounts by mutableStateOf(false)
    var favoritesPerRow by mutableIntStateOf(4)
    var syncSettings by mutableStateOf(SyncSettings())
    var syncStatus by mutableStateOf<String?>(null)
    var syncBusy by mutableStateOf(false)

    // Overlay / Modal state
    var drawerOpenRequested by mutableIntStateOf(0)
    var drawerCloseRequested by mutableIntStateOf(0)
    var commandBarOpen by mutableStateOf(false)
    var siteInfoOpen by mutableStateOf(false)
    var libraryOpen by mutableStateOf(false)
    var libraryTab by mutableStateOf(LibraryTab.History)
    var boostStudioOpen by mutableStateOf(false)
    var findInPageOpen by mutableStateOf(false)
    var settingsSection by mutableStateOf(SettingsTab.General)
    var settingsInDetail by mutableStateOf(false)
    var peekUrl by mutableStateOf<String?>(null)
    var peekTitle by mutableStateOf("Peek")
    var contextMenu by mutableStateOf<PageContextMenuRequest?>(null)
    var tabContextMenuTabId by mutableStateOf<String?>(null)
    var spaceEditTargetId by mutableStateOf<String?>(null)

    var toastMessage by mutableStateOf<String?>(null)
    var zoomPillVisible by mutableStateOf(false)
    var zoomPillText by mutableStateOf("100%")
    var mediaDockCollapsed by mutableStateOf(false)
    var findQuery by mutableStateOf("")
    var zapModeActive by mutableStateOf(false)
    var hoverExpandEnabled by mutableStateOf(true)
    var erudaActiveTabs = mutableStateMapOf<String, Boolean>()
    var pendingSavePrompt by mutableStateOf<PendingCredentialPrompt?>(null)
    var isInPictureInPicture by mutableStateOf(false)

    // Keyed WebView pool (keeps visible panes warm; hibernates old background WebViews cleanly)
    private val webViews = linkedMapOf<String, WeakReference<WebView>>()
    private val warmOrder = mutableListOf<String>()
    private var pendingPermGrant: ((Boolean) -> Unit)? = null

    init {
        loadFromDisk()
    }

    fun showToast(msg: String) {
        toastMessage = msg
        scope.launch {
            delay(2800)
            if (toastMessage == msg) toastMessage = null
        }
    }

    fun openDrawer() { drawerOpenRequested++ }
    fun closeDrawer() { drawerCloseRequested++ }

    fun registerWebView(tabId: String, wv: WebView) {
        webViews[tabId] = WeakReference(wv)
        warmOrder.remove(tabId)
        warmOrder.add(tabId)
        val visible = visibleTabIds().toSet()
        while (warmOrder.size > 6) {
            val candidate = warmOrder.firstOrNull { it !in visible } ?: break
            warmOrder.remove(candidate)
            webViews.remove(candidate)?.get()?.destroy()
        }
    }

    fun activeWebView(): WebView? = activeTabId()?.let { webViews[it]?.get() }

    fun activeSpace(): AronaSpace? = spaces.firstOrNull { it.id == activeSpaceId } ?: spaces.firstOrNull()

    fun activeProfile(): AronaProfile {
        val sp = activeSpace()
        return profiles.firstOrNull { it.id == sp?.profileId }
            ?: profiles.firstOrNull()
            ?: AronaProfile()
    }

    fun activeTabId(): String? {
        val sp = activeSpace() ?: return null
        val split = sp.split
        if (split != null && split.panes.isNotEmpty()) {
            return split.panes.getOrNull(split.focusedPane) ?: split.panes.first()
        }
        return sp.activeTab ?: sp.today.lastOrNull()
    }

    fun activeTab(): AronaTab? = activeTabId()?.let { tabs[it] }

    fun activeTheme(): SpaceTheme = activeSpace()?.theme ?: SpaceTheme.Presets[4]

    fun visibleTabIds(): List<String> = activeSpace()?.visibleTabIds().orEmpty().filter { tabs.containsKey(it) }

    fun currentPageMode(tab: AronaTab? = activeTab()): BrowserPageMode {
        val u = tab?.url ?: return BrowserPageMode.NewTab
        return when {
            u.startsWith("arona://settings", true) -> BrowserPageMode.Settings
            u.startsWith("arona://downloads", true) -> BrowserPageMode.Downloads
            u.startsWith("arona://easels", true) -> BrowserPageMode.Easels
            u.startsWith("arona://", true) -> BrowserPageMode.NewTab
            else -> BrowserPageMode.Web
        }
    }

    fun isTopBarItemVisible(item: TopBarItem): Boolean = item.name !in hiddenTopBarItems

    fun toggleTopBarItem(item: TopBarItem) {
        if (item.name in hiddenTopBarItems) hiddenTopBarItems.remove(item.name)
        else hiddenTopBarItems.add(item.name)
        scheduleSave()
    }

    fun backgroundPlayingTabs(): List<AronaTab> = tabs.values.filter { it.isPlayingAudio || it.isMuted }

    fun adblockEnabled(): Boolean = activeProfile().adblockEnabled

    fun rulesJson(): String = JSONArray(adblockRules.toList()).toString()

    fun allowlistJson(): String = JSONArray(adblockAllowlist.toList()).toString()

    fun serializeBrowserData(): String {
        val obj = JSONObject()
        obj.put("profiles", JSONArray().apply { profiles.forEach { put(it.toJson()) } })
        obj.put("spaces", JSONArray().apply { spaces.forEach { put(it.toJson()) } })
        obj.put("active_space_id", activeSpaceId)
        obj.put("favorites", JSONArray().apply { favorites.forEach { put(it.toJson()) } })
        obj.put("tabs", JSONObject().apply { tabs.forEach { (k, v) -> put(k, v.toJson()) } })
        obj.put("archived", JSONArray().apply { archived.forEach { put(it.toJson()) } })
        obj.put("history", JSONArray().apply { history.forEach { put(it.toJson()) } })
        obj.put("downloads", JSONArray().apply { downloads.forEach { put(it.toJson()) } })
        obj.put("boosts", JSONArray().apply { boosts.forEach { put(it.toJson()) } })
        obj.put("userscripts", JSONArray().apply { userscripts.forEach { put(it.toJson()) } })
        obj.put("adblock_rules", JSONArray(adblockRules.toList()))
        obj.put("adblock_allowlist", JSONArray(adblockAllowlist.toList()))
        obj.put("sidebar_width", 280.0)
        obj.put("sidebar_collapsed", !sidebarExpandedOnWide)
        obj.put("hide_top_bar", hideTopBar)
        obj.put("hide_folder_counts", hideFolderCounts)
        obj.put("favorites_per_row", favoritesPerRow)
        obj.put("hidden_top_bar_items", JSONArray(hiddenTopBarItems.toList()))
        obj.put("extensions", JSONArray())
        obj.put("easels", JSONArray().apply { easels.forEach { put(it.toJson()) } })
        obj.put("air_traffic_rules", JSONArray().apply { airTrafficRules.forEach { put(it.toJson()) } })
        obj.put("live_folders", JSONArray().apply { liveFolders.forEach { put(it.toJson()) } })
        obj.put("site_permissions", JSONObject().apply {
            sitePermissions.forEach { (host, map) ->
                put(host, JSONObject().apply { map.forEach { (k, v) -> put(k, v) } })
            }
        })
        return obj.toString()
    }

    fun loadFromDisk() {
        val raw = store.loadRawStateJson()
        applyWorkspaceJson(raw, mergeHistoryAndArchive = true)
        passwords.clear()
        passwords.addAll(store.loadPasswords())
        syncSettings = store.loadSyncSettings()
    }

    private fun scheduleSave() {
        saveJob?.cancel()
        saveJob = scope.launch {
            delay(300)
            withContext(Dispatchers.IO) {
                store.saveRawStateJson(serializeBrowserData())
            }
        }
    }

    fun forceSaveNow() {
        val snap = serializeBrowserData()
        store.saveRawStateJson(snap)
        store.savePasswords(passwords.toList())
        store.saveSyncSettings(syncSettings)
    }

    private fun applyWorkspaceJson(raw: String, mergeHistoryAndArchive: Boolean) {
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return
        profiles.clear()
        obj.optJSONArray("profiles")?.let { arr ->
            for (i in 0 until arr.length()) profiles.add(AronaProfile.fromJson(arr.getJSONObject(i)))
        }
        if (profiles.isEmpty()) profiles.add(AronaProfile())

        spaces.clear()
        obj.optJSONArray("spaces")?.let { arr ->
            for (i in 0 until arr.length()) spaces.add(AronaSpace.fromJson(arr.getJSONObject(i)))
        }
        if (spaces.isEmpty()) {
            spaces.add(AronaSpace(initialName = "Personal", initialIcon = "✦", initialProfileId = profiles.first().id, initialTheme = SpaceTheme.Presets[4]))
        }
        val actSp = obj.optString("active_space_id")
        activeSpaceId = if (spaces.any { it.id == actSp }) actSp else spaces.first().id

        favorites.clear()
        obj.optJSONArray("favorites")?.let { arr ->
            for (i in 0 until arr.length()) {
                val f = arr.getJSONObject(i)
                favorites.add(FavoriteEntry(f.optString("tab_id"), f.optString("profile_id")))
            }
        }

        tabs.clear()
        obj.optJSONObject("tabs")?.let { tabObj ->
            tabObj.keys().forEach { k ->
                tabObj.optJSONObject(k)?.let { tabs[k] = AronaTab.fromJson(it) }
            }
        }

        if (mergeHistoryAndArchive) {
            archived.clear()
            obj.optJSONArray("archived")?.let { arr ->
                for (i in 0 until arr.length()) {
                    val a = arr.getJSONObject(i)
                    val tabObj = a.optJSONObject("tab")
                    val tab = if (tabObj != null) {
                        AronaTab.fromJson(tabObj)
                    } else {
                        AronaTab(
                            id = a.optString("id", UUID.randomUUID().toString()),
                            profileId = a.optString("profile_id", profiles.first().id),
                            initialUrl = a.optString("url"),
                            initialTitle = a.optString("title"),
                        )
                    }
                    archived.add(ArchivedItem(tab, a.optString("space_id"), a.optString("archived_at", Instant.now().toString())))
                }
            }

            history.clear()
            obj.optJSONArray("history")?.let { arr ->
                for (i in 0 until arr.length()) {
                    val h = arr.getJSONObject(i)
                    history.add(HistoryItem(h.optString("url"), h.optString("title"), h.optString("visited_at", Instant.now().toString())))
                }
            }
        }

        downloads.clear()
        obj.optJSONArray("downloads")?.let { arr ->
            for (i in 0 until arr.length()) {
                val d = arr.getJSONObject(i)
                downloads.add(DownloadItem(
                    id = d.optString("id", UUID.randomUUID().toString()),
                    filename = d.optString("filename"),
                    url = d.optString("url"),
                    savePath = d.optString("save_path"),
                    state = d.optString("state", "Completed"),
                    startedAt = d.optString("started_at", Instant.now().toString()),
                ))
            }
        }

        boosts.clear()
        obj.optJSONArray("boosts")?.let { arr ->
            for (i in 0 until arr.length()) boosts.add(BoostEntry.fromJson(arr.getJSONObject(i)))
        }
        userscripts.clear()
        obj.optJSONArray("userscripts")?.let { arr ->
            for (i in 0 until arr.length()) userscripts.add(UserscriptEntry.fromJson(arr.getJSONObject(i)))
        }
        adblockRules.clear()
        obj.optJSONArray("adblock_rules")?.let { arr ->
            for (i in 0 until arr.length()) adblockRules.add(arr.optString(i))
        }
        adblockAllowlist.clear()
        obj.optJSONArray("adblock_allowlist")?.let { arr ->
            for (i in 0 until arr.length()) adblockAllowlist.add(arr.optString(i))
        }

        easels.clear()
        obj.optJSONArray("easels")?.let { arr ->
            for (i in 0 until arr.length()) {
                val eb = arr.getJSONObject(i)
                val cardsArr = eb.optJSONArray("cards") ?: JSONArray()
                val cards = MutableList(cardsArr.length()) { cIdx ->
                    val c = cardsArr.getJSONObject(cIdx)
                    EaselCard(
                        id = c.optString("id", UUID.randomUUID().toString()),
                        kind = c.optString("kind", "Text"),
                        initialTitle = c.optString("title"),
                        initialContent = c.optString("content").ifBlank { c.optString("body") },
                        sourceUrl = c.optString("url").ifBlank { c.optString("source_url") }.takeIf { it.isNotBlank() && it != "null" },
                        initialColorHex = c.optLong("color_hex", 0x15171C),
                        createdAt = c.optString("created_at", Instant.now().toString()),
                    )
                }
                easels.add(EaselBoard(eb.optString("id", UUID.randomUUID().toString()), eb.optString("title", "Board"), cards, eb.optString("updated_at")))
            }
        }
        if (easels.isEmpty()) easels.add(EaselBoard(initialTitle = "Workspace Ideas"))

        airTrafficRules.clear()
        obj.optJSONArray("air_traffic_rules")?.let { arr ->
            for (i in 0 until arr.length()) {
                val r = arr.getJSONObject(i)
                airTrafficRules.add(AirTrafficEntry(
                    r.optString("id", UUID.randomUUID().toString()),
                    r.optString("pattern"),
                    r.optString("target_space_id").ifBlank { r.optString("space_id") },
                    r.optBoolean("enabled", true),
                ))
            }
        }

        liveFolders.clear()
        obj.optJSONArray("live_folders")?.let { arr ->
            for (i in 0 until arr.length()) {
                val lf = arr.getJSONObject(i)
                liveFolders.add(LiveFolderEntry(
                    folderId = lf.optString("folder_id"),
                    feedUrl = lf.optString("feed_url"),
                    maxItems = lf.optInt("max_items", 20),
                    initialLastSynced = lf.optString("last_synced_at").takeIf { it.isNotBlank() && it != "null" },
                    initialLastError = lf.optString("last_error").takeIf { it.isNotBlank() && it != "null" },
                ))
            }
        }

        hiddenTopBarItems.clear()
        obj.optJSONArray("hidden_top_bar_items")?.let { arr ->
            for (i in 0 until arr.length()) hiddenTopBarItems.add(arr.optString(i))
        }

        sitePermissions.clear()
        obj.optJSONObject("site_permissions")?.let { spObj ->
            spObj.keys().forEach { h ->
                val map = mutableMapOf<String, String>()
                val hObj = spObj.optJSONObject(h)
                hObj?.keys()?.forEach { k -> map[k] = hObj.optString(k) }
                sitePermissions[h] = map
            }
        }

        sidebarExpandedOnWide = !obj.optBoolean("sidebar_collapsed", false)
        hideTopBar = obj.optBoolean("hide_top_bar", false)
        hideFolderCounts = obj.optBoolean("hide_folder_counts", false)
        favoritesPerRow = obj.optInt("favorites_per_row", 4).coerceIn(2, 6)
    }

    // ---- Navigation, Hibernation History & Tabs ----

    fun navigateActive(rawInput: String) {
        val trimmed = rawInput.trim()
        if (trimmed.lowercase().startsWith("arona://sync")) {
            applyPairingInput(trimmed)
            return
        }
        val resolved = resolveUrl(trimmed)
        if (!resolved.startsWith("arona://")) {
            val matchedRule = airTrafficRules.firstOrNull { rule ->
                rule.enabled && resolved.contains(rule.pattern.removePrefix("*."), ignoreCase = true)
            }
            if (matchedRule != null && matchedRule.spaceId != activeSpaceId && spaces.any { it.id == matchedRule.spaceId }) {
                switchSpace(matchedRule.spaceId)
                showToast("Air Traffic routed to ${activeSpace()?.name ?: "Space"}")
                openUrlInNewTab(resolved, activate = true)
                return
            }
        }
        val cur = activeTab()
        if (cur == null) {
            openUrlInNewTab(resolved, activate = true)
        } else {
            cur.url = resolved
            cur.title = if (resolved.startsWith("arona://")) internalTitle(resolved) else RustCore.displayHost(resolved)
            cur.lastActiveAt = Instant.now().toString()
            if (!resolved.startsWith("arona://")) {
                if (cur.navHistoryIndex + 1 < cur.navHistory.size) {
                    cur.navHistory.subList(cur.navHistoryIndex + 1, cur.navHistory.size).clear()
                }
                cur.navHistory.add(TabHistoryEntry(resolved, cur.title))
                cur.navHistoryIndex = cur.navHistory.lastIndex
                cur.syncNavFlags()
                activeWebView()?.loadUrl(resolved)
            }
            scheduleSave()
        }
    }

    fun openUrlInNewTab(rawUrl: String, activate: Boolean = true): String {
        val trimmed = rawUrl.trim()
        if (trimmed.lowercase().startsWith("arona://sync")) {
            applyPairingInput(trimmed)
            return activeTabId().orEmpty()
        }
        val resolved = resolveUrl(trimmed)
        val sp = activeSpace() ?: return ""
        val tab = AronaTab(
            profileId = sp.profileId,
            initialUrl = resolved,
            initialTitle = if (resolved.startsWith("arona://")) internalTitle(resolved) else RustCore.displayHost(resolved),
        )
        if (!resolved.startsWith("arona://")) {
            tab.navHistory.add(TabHistoryEntry(resolved, tab.title))
            tab.syncNavFlags()
        }
        tabs[tab.id] = tab
        sp.today.add(tab.id)
        if (activate) {
            sp.activeTab = tab.id
            closeDrawer()
        }
        scheduleSave()
        return tab.id
    }

    fun openUrlInSplit(rawUrl: String) {
        val tid = openUrlInNewTab(rawUrl, activate = false)
        toggleSplitView(withTabId = tid)
    }

    fun openInternalPage(url: String, settingsTab: SettingsTab? = null) {
        if (settingsTab != null) {
            settingsSection = settingsTab
            settingsInDetail = settingsTab != SettingsTab.General
        } else if (url.startsWith("arona://settings", true)) {
            settingsInDetail = false
        }
        val existing = tabs.values.firstOrNull { it.url.equals(url, true) }
        if (existing != null) {
            activateTab(existing.id)
        } else {
            openUrlInNewTab(url, activate = true)
        }
    }

    fun switchFavoriteByIndex(index: Int) {
        val sp = activeSpace() ?: return
        val profFavs = favorites.filter { it.profileId == sp.profileId || tabs.containsKey(it.tabId) }
        val fav = profFavs.getOrNull(index) ?: return
        if (tabs.containsKey(fav.tabId)) activateTab(fav.tabId)
    }

    fun cycleTab(delta: Int) {
        val sp = activeSpace() ?: return
        val ordered = mutableListOf<String>()
        sp.collectPinnedIds(ordered)
        sp.today.forEach { if (it !in ordered) ordered.add(it) }
        if (ordered.size <= 1) return
        val cur = activeTabId()
        val idx = ordered.indexOf(cur).coerceAtLeast(0)
        val next = (idx + delta + ordered.size) % ordered.size
        activateTab(ordered[next])
    }

    fun reopenLastArchived() {
        val item = archived.firstOrNull() ?: run {
            showToast("No archived tabs to reopen")
            return
        }
        reopenArchived(item)
    }

    fun copyActiveUrlToClipboard() {
        val u = activeTab()?.url ?: return
        val cm = appCtx.getSystemService(Context.CLIPBOARD_SERVICE) as? android.content.ClipboardManager
        cm?.setPrimaryClip(android.content.ClipData.newPlainText("Arona URL", u))
        showToast("Copied URL")
    }

    private fun resolveUrl(raw: String): String {
        val lo = raw.trim().lowercase()
        if (lo.startsWith("arona://") || lo.startsWith("view-source:")) return raw.trim()
        return RustCore.resolveInput(raw, activeProfile().searchEngine)
    }

    private fun internalTitle(url: String): String = when {
        url.startsWith("arona://settings", true) -> "Settings"
        url.startsWith("arona://downloads", true) -> "Downloads"
        url.startsWith("arona://easels", true) -> "Easels"
        else -> "New Tab"
    }

    fun goBack(tabId: String? = activeTabId()) {
        val t = tabId?.let { tabs[it] } ?: return
        val wv = webViews[t.id]?.get()
        if (wv != null && wv.canGoBack()) {
            wv.goBack()
        } else if (t.navHistoryIndex > 0) {
            t.navHistoryIndex--
            val entry = t.navHistory[t.navHistoryIndex]
            t.url = entry.url
            t.title = entry.title.ifBlank { RustCore.displayHost(entry.url) }
            t.syncNavFlags()
            wv?.loadUrl(entry.url)
            scheduleSave()
        }
    }

    fun goForward(tabId: String? = activeTabId()) {
        val t = tabId?.let { tabs[it] } ?: return
        val wv = webViews[t.id]?.get()
        if (wv != null && wv.canGoForward()) {
            wv.goForward()
        } else if (t.navHistoryIndex + 1 < t.navHistory.size) {
            t.navHistoryIndex++
            val entry = t.navHistory[t.navHistoryIndex]
            t.url = entry.url
            t.title = entry.title.ifBlank { RustCore.displayHost(entry.url) }
            t.syncNavFlags()
            wv?.loadUrl(entry.url)
            scheduleSave()
        }
    }

    fun reloadOrStop() {
        val t = activeTab() ?: return
        val wv = activeWebView()
        if (t.isLoading) wv?.stopLoading() else wv?.reload()
    }

    fun resetPinnedOrigin(tabId: String) {
        val t = tabs[tabId] ?: return
        val pin = t.pinnedUrl ?: return
        t.url = pin
        webViews[tabId]?.get()?.loadUrl(pin)
        scheduleSave()
    }

    fun activateTab(tabId: String) {
        val sp = spaces.firstOrNull { s ->
            s.containsPinnedTab(tabId) || tabId in s.today || favorites.any { it.tabId == tabId }
        } ?: activeSpace() ?: return
        activeSpaceId = sp.id
        val split = sp.split
        if (split != null && split.panes.size >= 2) {
            if (tabId !in split.panes) split.panes[split.focusedPane.coerceIn(0, split.panes.lastIndex)] = tabId
        } else {
            sp.activeTab = tabId
        }
        tabs[tabId]?.lastActiveAt = Instant.now().toString()
        closeDrawer()
        scheduleSave()
    }

    fun closeTab(tabId: String) {
        val sp = activeSpace() ?: return
        val tab = tabs[tabId] ?: return
        if (favorites.any { it.tabId == tabId } || sp.containsPinnedTab(tabId)) {
            val next = sp.today.firstOrNull { it != tabId }
            sp.activeTab = next
            showToast("Pinned tab kept in sidebar")
            scheduleSave()
            return
        }
        if (!tab.url.startsWith("arona://")) {
            archived.add(0, ArchivedItem(tab.snapshot(), sp.id, Instant.now().toString()))
            if (archived.size > 250) archived.removeAt(archived.lastIndex)
        }
        sp.today.remove(tabId)
        sp.split?.panes?.remove(tabId)
        if ((sp.split?.panes?.size ?: 0) < 2) sp.split = null
        tabs.remove(tabId)
        webViews.remove(tabId)?.get()?.destroy()
        warmOrder.remove(tabId)
        if (sp.activeTab == tabId) {
            sp.activeTab = sp.today.lastOrNull() ?: openUrlInNewTab("arona://newtab", activate = false)
        }
        scheduleSave()
    }

    fun clearTodayTabs() {
        val sp = activeSpace() ?: return
        val toRemove = sp.today.filter { tid -> sp.split?.panes?.contains(tid) != true }.toList()
        for (tid in toRemove) {
            tabs[tid]?.let { t ->
                if (!t.url.startsWith("arona://")) archived.add(0, ArchivedItem(t.snapshot(), sp.id))
            }
            sp.today.remove(tid)
            tabs.remove(tid)
            webViews.remove(tid)?.get()?.destroy()
            warmOrder.remove(tid)
        }
        if (sp.activeTab !in tabs.keys) {
            sp.activeTab = sp.today.lastOrNull() ?: openUrlInNewTab("arona://newtab", activate = false)
        }
        showToast("Cleared ${toRemove.size} Today tabs")
        scheduleSave()
    }

    private fun runAutoArchiveCheck() {
        val now = Instant.now()
        for (sp in spaces) {
            val prof = profiles.firstOrNull { it.id == sp.profileId } ?: continue
            if (prof.autoArchiveHours <= 0) continue
            val cutoff = now.minusSeconds(prof.autoArchiveHours * 3600L)
            val stale = sp.today.filter { tid ->
                val t = tabs[tid] ?: return@filter false
                tid != sp.activeTab && (sp.split?.panes?.contains(tid) != true) && !t.url.startsWith("arona://") &&
                    runCatching { Instant.parse(t.lastActiveAt).isBefore(cutoff) }.getOrDefault(false)
            }
            stale.forEach { tid ->
                tabs[tid]?.let { archived.add(0, ArchivedItem(it.snapshot(), sp.id)) }
                sp.today.remove(tid)
                tabs.remove(tid)
                webViews.remove(tid)?.get()?.destroy()
            }
        }
    }

    fun reopenArchived(item: ArchivedItem) {
        archived.remove(item)
        openUrlInNewTab(item.tab.url, activate = true)
        scheduleSave()
    }

    // ---- Spaces, Profiles, Favorites & Folders ----

    fun switchSpace(spaceId: String) {
        if (spaces.any { it.id == spaceId }) {
            activeSpaceId = spaceId
            scheduleSave()
        }
    }

    fun switchSpaceRelative(delta: Int) {
        if (spaces.size <= 1) return
        val idx = spaces.indexOfFirst { it.id == activeSpaceId }.coerceAtLeast(0)
        val next = (idx + delta + spaces.size) % spaces.size
        activeSpaceId = spaces[next].id
        showToast("${spaces[next].icon} ${spaces[next].name}")
        scheduleSave()
    }

    fun createSpace(name: String, icon: String = "◆", themeIndex: Int = 4) {
        val t = SpaceTheme.Presets.getOrElse(themeIndex) { SpaceTheme.Presets[4] }
        val sp = AronaSpace(
            initialName = name.ifBlank { "Space ${spaces.size + 1}" },
            initialIcon = icon,
            initialProfileId = activeProfile().id,
            initialTheme = t,
        )
        spaces.add(sp)
        activeSpaceId = sp.id
        openUrlInNewTab("arona://newtab", activate = true)
        scheduleSave()
    }

    fun deleteSpace(spaceId: String) {
        if (spaces.size <= 1) {
            showToast("Cannot delete the last Space")
            return
        }
        spaces.removeAll { it.id == spaceId }
        if (activeSpaceId == spaceId) activeSpaceId = spaces.first().id
        scheduleSave()
    }

    fun createProfile(name: String, incognito: Boolean) {
        val id = UUID.randomUUID().toString()
        val p = AronaProfile(
            id = id,
            initialName = name.ifBlank { if (incognito) "Private" else "Profile ${profiles.size + 1}" },
            webviewProfile = if (incognito) "Incognito_${id.take(6)}" else "Prof_${id.take(6)}",
            initialIncognito = incognito,
        )
        profiles.add(p)
        activeSpace()?.profileId = p.id
        showToast("Active Space switched to ${p.name}")
        scheduleSave()
    }

    fun setActiveSpaceTheme(theme: SpaceTheme) {
        activeSpace()?.theme = theme
        scheduleSave()
    }

    fun togglePinTab(tabId: String, targetFolderId: String? = null) {
        val sp = activeSpace() ?: return
        val tab = tabs[tabId] ?: return
        fun removeFromNodes(nodes: SnapshotStateList<SidebarNode>) {
            nodes.removeAll { it is SidebarNode.TabLeaf && it.tabId == tabId }
            nodes.filterIsInstance<SidebarNode.Folder>().forEach { removeFromNodes(it.children) }
        }
        if (targetFolderId != null) {
            removeFromNodes(sp.pinned)
            sp.today.remove(tabId)
            tab.pinnedUrl = tab.url
            sp.collectFolders().firstOrNull { it.id == targetFolderId }?.let { f ->
                f.collapsed = false
                f.children.add(SidebarNode.TabLeaf(tabId))
            }
        } else if (sp.containsPinnedTab(tabId)) {
            removeFromNodes(sp.pinned)
            tab.pinnedUrl = null
            if (tabId !in sp.today) sp.today.add(tabId)
        } else {
            sp.today.remove(tabId)
            tab.pinnedUrl = tab.url
            sp.pinned.add(SidebarNode.TabLeaf(tabId))
        }
        scheduleSave()
    }

    fun toggleFavorite(tabId: String) {
        val tab = tabs[tabId] ?: return
        val existing = favorites.firstOrNull { it.tabId == tabId }
        if (existing != null) {
            favorites.remove(existing)
        } else {
            tab.pinnedUrl = tab.url
            favorites.add(FavoriteEntry(tabId, activeProfile().id))
        }
        scheduleSave()
    }

    fun createPinnedFolder(name: String, parentFolderId: String? = null) {
        val sp = activeSpace() ?: return
        val folder = SidebarNode.Folder(initialName = name.ifBlank { "Folder" })
        if (parentFolderId != null) {
            sp.collectFolders().firstOrNull { it.id == parentFolderId }?.children?.add(folder)
        } else {
            sp.pinned.add(folder)
        }
        scheduleSave()
    }

    // ---- Split View & Peek ----

    fun toggleSplitView(withTabId: String? = null) {
        val sp = activeSpace() ?: return
        if (withTabId == null && sp.split != null) {
            val focusTab = activeTabId()
            sp.split = null
            sp.activeTab = focusTab
            showToast("Closed Split View")
            scheduleSave()
            return
        }
        val first = activeTabId() ?: return
        val second = withTabId
            ?: sp.today.lastOrNull { it != first }
            ?: openUrlInNewTab("arona://newtab", activate = false)
        if (first == second) {
            val extra = openUrlInNewTab("arona://newtab", activate = false)
            sp.split = SplitLayout(listOf(first, extra), listOf(0.5f, 0.5f), 0)
        } else {
            sp.split = SplitLayout(listOf(first, second), listOf(0.5f, 0.5f), 0)
        }
        closeDrawer()
        scheduleSave()
    }

    fun swapSplitPanes() {
        val sp = activeSpace()?.split ?: return
        if (sp.panes.size >= 2) {
            val a = sp.panes[0]
            sp.panes[0] = sp.panes[1]
            sp.panes[1] = a
            scheduleSave()
        }
    }

    fun focusSplitPane(index: Int) {
        val sp = activeSpace()?.split ?: return
        sp.focusedPane = index.coerceIn(0, sp.panes.lastIndex)
    }

    fun resizeSplit(deltaFraction: Float) {
        val sp = activeSpace()?.split ?: return
        if (sp.ratios.size >= 2) {
            val top = (sp.ratios[0] + deltaFraction).coerceIn(0.22f, 0.78f)
            sp.ratios[0] = top
            sp.ratios[1] = 1f - top
        }
    }

    fun openPeek(url: String, title: String = RustCore.displayHost(url)) {
        peekUrl = url
        peekTitle = title
    }

    fun promotePeekToTab() {
        val u = peekUrl ?: return
        peekUrl = null
        openUrlInNewTab(u, activate = true)
    }

    // ---- Adblock, Site Info, Zoom, Media, Reader, DevTools, Screenshot ----

    fun recordBlocked(tabId: String) {
        blockedCounts[tabId] = (blockedCounts[tabId] ?: 0) + 1
    }

    fun toggleSiteAllowlist(host: String) {
        val clean = host.trim().lowercase()
        if (clean.isBlank()) return
        if (clean in adblockAllowlist) {
            adblockAllowlist.remove(clean)
            showToast("Adblock Shield ON for $clean")
        } else {
            adblockAllowlist.add(clean)
            showToast("Adblock Shield OFF for $clean")
        }
        activeWebView()?.reload()
        scheduleSave()
    }

    fun toggleAdblockGlobal() {
        activeProfile().adblockEnabled = !activeProfile().adblockEnabled
        activeWebView()?.reload()
        scheduleSave()
    }

    fun setPermissionDecision(host: String, perm: String, decision: String) {
        val clean = host.trim().lowercase()
        val map = sitePermissions.getOrPut(clean) { mutableMapOf() }
        if (decision == "Ask") map.remove(perm) else map[perm] = decision
        scheduleSave()
    }

    fun clearSiteCookies(url: String) {
        CookieManager.getInstance().setCookie(url, "")
        CookieManager.getInstance().flush()
        showToast("Cleared cookies for ${RustCore.displayHost(url)}")
    }

    fun adjustZoom(delta: Double?, reset: Boolean = false) {
        val tab = activeTab() ?: return
        tab.zoom = if (reset) 1.0 else (tab.zoom + (delta ?: 0.0)).coerceIn(0.5, 2.5)
        zoomPillText = "${(tab.zoom * 100).toInt()}%"
        zoomPillVisible = true
        zoomHideJob?.cancel()
        zoomHideJob = scope.launch {
            delay(2200)
            zoomPillVisible = false
        }
        activeWebView()?.settings?.textZoom = (tab.zoom * 100).toInt()
        scheduleSave()
    }

    fun toggleTabMute(tabId: String) {
        val t = tabs[tabId] ?: return
        t.isMuted = !t.isMuted
        webViews[tabId]?.get()?.evaluateJavascript(
            "document.querySelectorAll('video,audio').forEach(el=>{el.muted=${t.isMuted};});",
            null,
        )
        scheduleSave()
    }

    fun toggleMobileDevTools() {
        val t = activeTab() ?: return
        val wv = activeWebView() ?: return
        val next = !(erudaActiveTabs[t.id] ?: false)
        erudaActiveTabs[t.id] = next
        if (next) {
            wv.evaluateJavascript(
                "(()=>{if(window.eruda){eruda.show();return;}var s=document.createElement('script');s.src='https://cdn.jsdelivr.net/npm/eruda';s.onload=function(){eruda.init();eruda.show();};document.body.appendChild(s);})();",
                null,
            )
            showToast("Eruda DevTools Inspector enabled")
        } else {
            wv.evaluateJavascript("window.eruda && eruda.hide();", null)
        }
    }

    fun handleWebBridgeMessage(tabId: String, rawJson: String) {
        val obj = runCatching { JSONObject(rawJson) }.getOrNull() ?: return
        when (obj.optString("type")) {
            "arona_peek" -> {
                val url = obj.optString("url")
                if (url.startsWith("http")) openPeek(url)
            }
            "arona_zapped" -> {
                val host = obj.optString("host").ifBlank { tabs[tabId]?.url?.let { RustCore.extractHost(it) }.orEmpty() }
                val sel = obj.optString("selector")
                if (host.isNotBlank() && sel.isNotBlank()) {
                    val b = boostForHost(host) ?: BoostEntry(host = host).also { boosts.add(it) }
                    if (sel !in b.zappedSelectors) b.zappedSelectors.add(sel)
                    applyLiveBoost(tabId, host)
                    zapModeActive = false
                    showToast("Zapped $sel")
                    scheduleSave()
                }
            }
            "arona_media" -> {
                val playing = obj.optBoolean("playing", false)
                tabs[tabId]?.isPlayingAudio = playing
            }
            "arona_save_password" -> {
                val url = obj.optString("url")
                val user = obj.optString("username")
                val pass = obj.optString("password")
                val host = RustCore.extractHost(url)
                if (user.isNotBlank() && pass.isNotBlank() && host.isNotBlank()) {
                    val alreadyExact = passwords.any { it.host.equals(host, true) && it.username == user && it.password == pass }
                    if (!alreadyExact) {
                        val isUpdate = passwords.any { it.host.equals(host, true) && it.username == user }
                        pendingSavePrompt = PendingCredentialPrompt(url, host, user, pass, isUpdate)
                    }
                }
            }
            "arona_autofill_request" -> {
                val host = tabs[tabId]?.url?.let { RustCore.extractHost(it) }.orEmpty()
                val matches = passwords.filter { it.host.equals(host, true) || host.endsWith(".${it.host}", true) }
                if (matches.isNotEmpty()) {
                    val candArr = JSONArray().apply {
                        matches.forEach { m ->
                            put(JSONObject().put("id", m.id).put("username", m.username).put("title", m.title).put("host", m.host))
                        }
                    }
                    val script = RustCore.compileAutofillCandidatesScript(candArr.toString())
                    webViews[tabId]?.get()?.evaluateJavascript(script, null)
                }
            }
            "arona_autofill_fill" -> {
                val id = obj.optString("id")
                val cred = passwords.firstOrNull { it.id == id } ?: return
                val script = RustCore.compileAutofillApplyScript(cred.username, cred.password)
                webViews[tabId]?.get()?.evaluateJavascript(script, null)
            }
        }
    }

    fun confirmPendingSave(save: Boolean) {
        val p = pendingSavePrompt ?: return
        pendingSavePrompt = null
        if (!save) return
        val existing = passwords.firstOrNull { it.host.equals(p.host, true) && it.username == p.username }
        if (existing != null) {
            passwords[passwords.indexOf(existing)] = existing.copy(password = p.password, updatedAt = Instant.now().toString())
        } else {
            passwords.add(0, PasswordCredential(url = p.url, host = p.host, title = p.host, username = p.username, password = p.password))
        }
        store.savePasswords(passwords.toList())
        showToast("Saved password to Keystore Vault")
    }

    fun addOrUpdatePassword(url: String, username: String, password: String) {
        val cleanUrl = if (url.startsWith("http")) url.trim() else "https://${url.trim()}"
        val host = RustCore.extractHost(cleanUrl).ifBlank { url.trim() }
        passwords.add(0, PasswordCredential(url = cleanUrl, host = host, title = host, username = username.trim(), password = password))
        store.savePasswords(passwords.toList())
        showToast("Added login for $host")
    }

    fun deletePassword(id: String) {
        passwords.removeAll { it.id == id }
        store.savePasswords(passwords.toList())
    }

    fun exportPasswordsCsv(): String {
        val sb = StringBuilder("name,url,username,password,note\n")
        passwords.forEach { p ->
            fun esc(v: String) = if (v.contains(',') || v.contains('"') || v.contains('\n')) "\"${v.replace("\"", "\"\"")}\"" else v
            sb.append("${esc(p.title)},${esc(p.url)},${esc(p.username)},${esc(p.password)},${esc(p.note)}\n")
        }
        return sb.toString()
    }

    fun importPasswordsCsv(raw: String): Int {
        var added = 0
        raw.lines().drop(1).forEach { line ->
            if (line.isBlank()) return@forEach
            val cols = parseCsvLine(line)
            if (cols.size >= 4) {
                val title = cols[0]
                val url = cols[1]
                val user = cols[2]
                val pass = cols[3]
                val host = RustCore.extractHost(url).ifBlank { url }
                if (url.isNotBlank() && user.isNotBlank()) {
                    passwords.add(0, PasswordCredential(url = url, host = host, title = title.ifBlank { host }, username = user, password = pass))
                    added++
                }
            }
        }
        if (added > 0) store.savePasswords(passwords.toList())
        showToast("Imported $added passwords")
        return added
    }

    private fun parseCsvLine(line: String): List<String> {
        val out = mutableListOf<String>()
        val cur = StringBuilder()
        var inQ = false
        var i = 0
        while (i < line.length) {
            val c = line[i]
            if (inQ) {
                if (c == '"' && i + 1 < line.length && line[i + 1] == '"') { cur.append('"'); i++ }
                else if (c == '"') inQ = false
                else cur.append(c)
            } else {
                if (c == '"') inQ = true
                else if (c == ',') { out.add(cur.toString()); cur.clear() }
                else cur.append(c)
            }
            i++
        }
        out.add(cur.toString())
        return out
    }

    // ---- Boosts & Userscripts ----

    fun boostForHost(host: String): BoostEntry? = boosts.firstOrNull { it.host.equals(host, true) }

    fun initScriptForUrl(url: String): String {
        val host = RustCore.extractHost(url)
        val b = boostForHost(host)
        val boostJson = b?.toJson()?.toString() ?: ""
        val cosmetic = RustCore.cosmeticCss(adblockEnabled(), rulesJson(), allowlistJson(), host)
        val usJson = JSONArray().apply { userscripts.forEach { put(it.toJson()) } }.toString()
        val hoverDisable = if (!hoverExpandEnabled) "window.__aronaDisableHoverZoom = true;" else ""
        return hoverDisable + "\n" + RustCore.compileInitScript(host, boostJson, cosmetic, usJson)
    }

    fun applyLiveBoost(tabId: String, host: String) {
        val b = boostForHost(host)
        val boostJson = b?.toJson()?.toString() ?: ""
        val cosmetic = RustCore.cosmeticCss(adblockEnabled(), rulesJson(), allowlistJson(), host)
        val script = RustCore.compileLiveBoostUpdate(boostJson, cosmetic)
        webViews[tabId]?.get()?.evaluateJavascript(script, null)
    }

    fun toggleZapMode() {
        zapModeActive = !zapModeActive
        val wv = activeWebView() ?: return
        if (zapModeActive) {
            wv.evaluateJavascript(
                "(() => { const onClk = (e) => { e.preventDefault(); e.stopPropagation(); window.removeEventListener('click', onClk, true); const el = e.target; const sel = el.id ? ('#' + el.id) : (el.tagName.toLowerCase() + (el.className && typeof el.className==='string' ? '.'+el.className.trim().split(/\\s+/).slice(0,2).join('.') : '')); window.chrome?.webview?.postMessage({type:'arona_zapped', host:location.hostname, selector:sel}); }; window.addEventListener('click', onClk, true); })();",
                null,
            )
            showToast("Tap any page element to zap it")
        }
    }

    fun toggleReaderMode() {
        val script = RustCore.compileReaderModeToggleScript()
        activeWebView()?.evaluateJavascript(script, null)
    }

    fun captureScreenshot() {
        val wv = activeWebView() ?: return
        if (wv.width <= 0 || wv.height <= 0) return
        val bmp = Bitmap.createBitmap(wv.width, wv.height, Bitmap.Config.ARGB_8888)
        val canvas = android.graphics.Canvas(bmp)
        wv.draw(canvas)
        scope.launch(Dispatchers.IO) {
            val filename = "arona-${System.currentTimeMillis()}.png"
            val values = ContentValues().apply {
                put(MediaStore.Images.Media.DISPLAY_NAME, filename)
                put(MediaStore.Images.Media.MIME_TYPE, "image/png")
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    put(MediaStore.Images.Media.RELATIVE_PATH, "${Environment.DIRECTORY_PICTURES}/Arona")
                }
            }
            val uri = appCtx.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values)
            if (uri != null) {
                appCtx.contentResolver.openOutputStream(uri)?.use { out ->
                    bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
                }
                withContext(Dispatchers.Main) { showToast("Saved $filename to Pictures/Arona") }
            } else {
                val fallback = File(appCtx.filesDir, filename)
                fallback.outputStream().use { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
                withContext(Dispatchers.Main) { showToast("Saved screenshot $filename") }
            }
        }
    }

    fun enqueueDownload(url: String, mimeType: String, filename: String) {
        runCatching {
            val req = DownloadManager.Request(Uri.parse(url)).apply {
                setTitle(filename)
                setDescription("Arona Download")
                setMimeType(mimeType)
                setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, filename)
            }
            val dm = appCtx.getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
            dm.enqueue(req)
        }
        downloads.add(0, DownloadItem(filename = filename, url = url, savePath = "Downloads/$filename"))
        showToast("Downloading $filename")
        scheduleSave()
    }

    fun shareUrl(context: Context, url: String, title: String) {
        val intent = Intent(Intent.ACTION_SEND).apply {
            type = "text/plain"
            putExtra(Intent.EXTRA_TEXT, url)
            putExtra(Intent.EXTRA_SUBJECT, title)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        context.startActivity(Intent.createChooser(intent, "Share link"))
    }

    // ---- Live Folders & Command Bar ----

    fun refreshLiveFolder(folderId: String) {
        val lf = liveFolders.firstOrNull { it.folderId == folderId } ?: return
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching {
                    val conn = (URL(lf.feedUrl).openConnection() as HttpURLConnection).apply {
                        connectTimeout = 6000
                        readTimeout = 6000
                    }
                    val body = conn.inputStream.bufferedReader().readText()
                    RustCore.parseFeedJson(body, lf.maxItems)
                }
            }
            res.onSuccess { json ->
                val arr = JSONArray(json)
                val sp = activeSpace() ?: return@onSuccess
                val folder = sp.collectFolders().firstOrNull { it.id == folderId } ?: return@onSuccess
                folder.children.clear()
                for (i in 0 until arr.length()) {
                    val item = arr.getJSONObject(i)
                    val t = AronaTab(
                        profileId = sp.profileId,
                        initialUrl = item.optString("url"),
                        initialTitle = item.optString("title"),
                        initialPinnedUrl = item.optString("url"),
                    )
                    tabs[t.id] = t
                    folder.children.add(SidebarNode.TabLeaf(t.id))
                }
                lf.lastSyncedAt = Instant.now().toString()
                lf.lastError = null
                showToast("Synced feed (${arr.length()} items)")
                scheduleSave()
            }.onFailure { err ->
                lf.lastError = err.message
                showToast("Feed error: ${err.message}")
            }
        }
    }

    fun queryCommandBar(query: String): List<CommandCandidate> {
        val raw = RustCore.queryCommandBarJson(serializeBrowserData(), query)
        val arr = runCatching { JSONArray(raw) }.getOrNull() ?: return emptyList()
        return List(arr.length()) { i ->
            val o = arr.getJSONObject(i)
            CommandCandidate(
                title = o.optString("title"),
                subtitle = o.optString("subtitle"),
                badge = o.optString("badge"),
                shortcut = o.optString("shortcut"),
                kind = o.optString("kind"),
                value = o.optString("value"),
            )
        }
    }

    fun executeCommandCandidate(item: CommandCandidate, openSplit: Boolean = false, openPeekMode: Boolean = false) {
        commandBarOpen = false
        when (item.kind) {
            "switch_tab" -> {
                if (openSplit) toggleSplitView(item.value)
                else if (openPeekMode) tabs[item.value]?.url?.let { if (it.startsWith("http")) openPeek(it) }
                else activateTab(item.value)
            }
            "switch_space" -> switchSpace(item.value)
            "action" -> when (item.value) {
                "NewWindow", "NewTab" -> openUrlInNewTab("arona://newtab")
                "NewSpace" -> createSpace("Space ${spaces.size + 1}")
                "NewProfile" -> createProfile("Profile ${profiles.size + 1}", false)
                "ToggleSidebar" -> {
                    sidebarExpandedOnWide = !sidebarExpandedOnWide
                    openDrawer()
                }
                "ToggleTopBar" -> { hideTopBar = !hideTopBar; scheduleSave() }
                "ToggleFolderCounts" -> { hideFolderCounts = !hideFolderCounts; scheduleSave() }
                "ToggleSplitView" -> toggleSplitView()
                "SwapSplitPanes" -> swapSplitPanes()
                "OpenBoostStudio" -> boostStudioOpen = true
                "OpenAdblockPanel" -> { libraryTab = LibraryTab.Boosts; libraryOpen = true }
                "OpenSettings" -> openInternalPage("arona://settings", SettingsTab.General)
                "OpenDownloads" -> openInternalPage("arona://downloads")
                "OpenPasswords" -> openInternalPage("arona://settings", SettingsTab.Passwords)
                "OpenHistory" -> { libraryTab = LibraryTab.History; libraryOpen = true }
                "OpenEasels" -> openInternalPage("arona://easels")
                "OpenAirTraffic" -> { libraryTab = LibraryTab.AirTraffic; libraryOpen = true }
                "ToggleReaderMode" -> toggleReaderMode()
                "FindInPage" -> findInPageOpen = true
                "CaptureScreenshot" -> captureScreenshot()
                "OpenDevTools" -> toggleMobileDevTools()
                "ClearToday" -> clearTodayTabs()
                "PinActiveTab" -> activeTabId()?.let { togglePinTab(it) }
                "CloseActiveTab" -> activeTabId()?.let { closeTab(it) }
                "Reload" -> reloadOrStop()
                "ZoomIn" -> adjustZoom(0.1)
                "ZoomOut" -> adjustZoom(-0.1)
                "ZoomReset" -> adjustZoom(null, reset = true)
                else -> showToast(item.title)
            }
            else -> {
                if (openPeekMode && item.value.startsWith("http")) openPeek(item.value)
                else if (openSplit) openUrlInSplit(item.value)
                else openUrlInNewTab(item.value, activate = true)
            }
        }
    }

    fun recordHistory(url: String, title: String) {
        if (url.startsWith("arona://") || activeProfile().incognito) return
        history.add(0, HistoryItem(url, title.ifBlank { RustCore.displayHost(url) }))
        if (history.size > 5000) history.removeAt(history.lastIndex)
        scheduleSave()
    }

    // ---- Self-Hosted Sync Client & Add Sync Server Endpoint ----

    fun applyPairingInput(raw: String) {
        val parsed = runCatching { JSONObject(RustCore.parseSyncPairingJson(raw)) }.getOrNull()
        val url = parsed?.optString("server_url")?.trim().orEmpty()
        if (url.isBlank()) {
            showToast("Invalid sync pairing URI or URL")
            return
        }
        val tok = parsed?.optString("auth_token")?.trim().orEmpty()
        val pass = parsed?.optString("passphrase")?.takeIf { it.isNotBlank() && it != "null" }
        val salt = parsed?.optString("salt_b64")?.takeIf { it.isNotBlank() && it != "null" }
        saveAndRegisterSyncServer(url, tok, pass ?: syncSettings.passphrase, salt)
        openInternalPage("arona://settings", SettingsTab.Sync)
    }

    fun generateRecoveryKey(): String {
        val a = UUID.randomUUID().toString().replace("-", "")
        val b = UUID.randomUUID().toString().replace("-", "")
        val key = "${a.substring(0, 6)}-${a.substring(6, 12)}-${b.substring(0, 6)}-${b.substring(6, 12)}"
        syncSettings = syncSettings.copy(passphrase = key)
        store.saveSyncSettings(syncSettings)
        showToast("Generated E2EE recovery key")
        return key
    }

    fun saveAndRegisterSyncServer(serverUrl: String, authToken: String, passphrase: String, saltB64: String? = null) {
        val cleanUrl = serverUrl.trim().trimEnd('/')
        if (cleanUrl.isBlank()) {
            syncStatus = "Enter a sync server URL first"
            return
        }
        syncSettings = syncSettings.copy(
            enabled = passphrase.isNotBlank(),
            serverUrl = cleanUrl,
            authToken = authToken.trim(),
            passphrase = passphrase.trim(),
            saltB64 = saltB64 ?: syncSettings.saltB64,
        )
        store.saveSyncSettings(syncSettings)
        syncBusy = true
        syncStatus = "Registering via POST /v1/sync/server..."
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                AronaSyncClient.registerServerEndpoint(
                    cleanUrl,
                    syncSettings.authToken,
                    syncSettings.passphrase.takeIf { it.isNotBlank() },
                    syncSettings.saltB64,
                )
            }
            syncBusy = false
            res.onSuccess {
                syncStatus = "Endpoint added: $cleanUrl"
                showToast("Sync server endpoint added")
                if (syncSettings.passphrase.isNotBlank()) syncNow()
            }.onFailure { err ->
                syncStatus = "Saved locally (${err.message})"
                showToast("Saved sync config locally")
            }
        }
    }

    fun testSyncConnection() {
        syncBusy = true
        syncStatus = "Checking /healthz..."
        scope.launch {
            val res = withContext(Dispatchers.IO) {
                AronaSyncClient.testHealth(syncSettings.serverUrl, syncSettings.authToken)
            }
            syncBusy = false
            syncStatus = res.getOrElse { "Error: ${it.message}" }
        }
    }

    fun syncNow() {
        val cfg = syncSettings
        if (cfg.serverUrl.isBlank() || cfg.passphrase.isBlank()) {
            syncStatus = "Set Server URL and E2EE Passphrase first"
            return
        }
        if (syncBusy) return
        syncBusy = true
        syncStatus = "Encrypting & syncing collections..."
        scope.launch {
            val outcome = withContext(Dispatchers.IO) {
                var newWorkspaceJson: String? = null
                var newVaultJson: String? = null
                var newHistoryJson: String? = null

                if (cfg.syncWorkspace) {
                    val wsLocal = serializeWorkspacePayloadJson()
                    val r = AronaSyncClient.syncCollection(cfg, "workspace", wsLocal) { l, rem ->
                        RustCore.mergeWorkspaceJson(l, rem).ifBlank { l }
                    }.getOrElse { return@withContext Result.failure<Triple<String?, String?, String?>>(it) }
                    newWorkspaceJson = r.second
                }
                if (cfg.syncVault) {
                    val vLocal = JSONObject().put("entries", JSONArray().apply { passwords.forEach { put(it.toJson()) } }).toString()
                    val r = AronaSyncClient.syncCollection(cfg, "vault", vLocal) { l, rem ->
                        RustCore.mergeVaultJson(l, rem).ifBlank { l }
                    }.getOrElse { return@withContext Result.failure<Triple<String?, String?, String?>>(it) }
                    newVaultJson = r.second
                }
                if (cfg.syncHistory) {
                    val hLocal = JSONObject()
                        .put("history", JSONArray().apply { history.forEach { put(it.toJson()) } })
                        .put("archived", JSONArray().apply { archived.forEach { put(it.toJson()) } })
                        .toString()
                    val r = AronaSyncClient.syncCollection(cfg, "history", hLocal) { l, rem ->
                        RustCore.mergeHistoryJson(l, rem).ifBlank { l }
                    }.getOrElse { return@withContext Result.failure<Triple<String?, String?, String?>>(it) }
                    newHistoryJson = r.second
                }
                Result.success(Triple(newWorkspaceJson, newVaultJson, newHistoryJson))
            }
            syncBusy = false
            outcome.onSuccess { (ws, v, h) ->
                if (!ws.isNullOrBlank()) applyWorkspaceJson(ws, mergeHistoryAndArchive = false)
                if (!v.isNullOrBlank()) {
                    runCatching {
                        val arr = JSONObject(v).optJSONArray("entries") ?: JSONArray()
                        passwords.clear()
                        for (i in 0 until arr.length()) passwords.add(PasswordCredential.fromJson(arr.getJSONObject(i)))
                        store.savePasswords(passwords.toList())
                    }
                }
                if (!h.isNullOrBlank()) {
                    runCatching {
                        val o = JSONObject(h)
                        o.optJSONArray("history")?.let { arr ->
                            history.clear()
                            for (i in 0 until arr.length()) {
                                val hi = arr.getJSONObject(i)
                                history.add(HistoryItem(hi.optString("url"), hi.optString("title"), hi.optString("visited_at")))
                            }
                        }
                    }
                }
                syncSettings = cfg.copy(enabled = true)
                store.saveSyncSettings(syncSettings)
                scheduleSave()
                syncStatus = "Synced cleanly"
                showToast("Synced across devices")
            }.onFailure { err ->
                syncStatus = "Sync error: ${err.message}"
                showToast("Sync error: ${err.message}")
            }
        }
    }

    private fun serializeWorkspacePayloadJson(): String = JSONObject().apply {
        put("updated_at", Instant.now().toString())
        put("profiles", JSONArray().apply { profiles.forEach { put(it.toJson()) } })
        put("spaces", JSONArray().apply { spaces.forEach { put(it.toJson()) } })
        put("favorites", JSONArray().apply { favorites.forEach { put(it.toJson()) } })
        put("tabs", JSONObject().apply { tabs.forEach { (k, v) -> put(k, v.toJson()) } })
        put("boosts", JSONArray().apply { boosts.forEach { put(it.toJson()) } })
        put("userscripts", JSONArray().apply { userscripts.forEach { put(it.toJson()) } })
        put("adblock_rules", JSONArray(adblockRules.toList()))
        put("adblock_allowlist", JSONArray(adblockAllowlist.toList()))
        put("easels", JSONArray().apply { easels.forEach { put(it.toJson()) } })
        put("air_traffic_rules", JSONArray().apply { airTrafficRules.forEach { put(it.toJson()) } })
        put("live_folders", JSONArray().apply { liveFolders.forEach { put(it.toJson()) } })
        put("extensions", JSONArray())
        put("hide_top_bar", hideTopBar)
        put("hide_folder_counts", hideFolderCounts)
        put("favorites_per_row", favoritesPerRow)
        put("hidden_top_bar_items", JSONArray(hiddenTopBarItems.toList()))
    }.toString()

    fun setPendingPermissionCallback(cb: (Boolean) -> Unit) {
        pendingPermGrant = cb
    }

    fun resolvePendingPermission(granted: Boolean) {
        pendingPermGrant?.invoke(granted)
        pendingPermGrant = null
    }
}
