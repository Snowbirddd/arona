package dev.arona.browser

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import org.json.JSONArray
import org.json.JSONObject
import java.time.Instant
import java.util.UUID

data class SpaceTheme(
    val name: String = "Obsidian Black",
    val frameBg: Long = 0x000000,
    val sidebarBg: Long = 0x000000,
    val surfaceBg: Long = 0x111113,
    val border: Long = 0x222226,
    val accent: Long = 0x6c8cff,
    val textPrimary: Long = 0xf4f4f5,
    val textMuted: Long = 0x8e8e93,
) {
    fun toJson(): JSONObject = JSONObject().apply {
        put("name", name)
        put("frame_bg", frameBg)
        put("sidebar_bg", sidebarBg)
        put("surface_bg", surfaceBg)
        put("border", border)
        put("accent", accent)
        put("text_primary", textPrimary)
        put("text_muted", textMuted)
    }

    companion object {
        val Presets = listOf(
            SpaceTheme("Midnight Indigo", 0x101324, 0x151930, 0x1e2444, 0x2c345c, 0x6c8cff, 0xf1f5ff, 0x94a3c8),
            SpaceTheme("Obsidian Violet", 0x161124, 0x1d1630, 0x2a2045, 0x3b2d5c, 0xb17cff, 0xf5f0ff, 0xae9cc9),
            SpaceTheme("Deep Ocean", 0x0d1b24, 0x112430, 0x183445, 0x24465c, 0x38bdf8, 0xecf8ff, 0x89aec4),
            SpaceTheme("Forest Pine", 0x0f1e19, 0x142821, 0x1c382f, 0x294f42, 0x34d399, 0xecfdf5, 0x86b5a4),
            SpaceTheme("Obsidian Black", 0x000000, 0x000000, 0x111113, 0x222226, 0x6c8cff, 0xf4f4f5, 0x8e8e93),
            SpaceTheme("Sunset Rose", 0x21121c, 0x2b1724, 0x381e2f, 0x522c44, 0xf472b6, 0xfdf2f8, 0xc795b2),
        )

        fun fromJson(obj: JSONObject?): SpaceTheme {
            if (obj == null) return Presets[4]
            return SpaceTheme(
                name = obj.optString("name", "Obsidian Black"),
                frameBg = obj.optLong("frame_bg", 0x000000),
                sidebarBg = obj.optLong("sidebar_bg", 0x000000),
                surfaceBg = obj.optLong("surface_bg", 0x111113),
                border = obj.optLong("border", 0x222226),
                accent = obj.optLong("accent", 0x6c8cff),
                textPrimary = obj.optLong("text_primary", 0xf4f4f5),
                textMuted = obj.optLong("text_muted", 0x8e8e93),
            )
        }
    }
}

enum class TopBarItem(val label: String) {
    Back("Back"),
    Forward("Forward"),
    Reload("Reload"),
    AddressBar("URL Bar"),
    SplitView("Split View"),
    Boosts("Boosts"),
    Adblock("Adblock Shield"),
    ReaderMode("Reader Mode"),
    Screenshot("Screenshot"),
    Share("Share"),
    DevTools("DevTools"),
}

data class TabHistoryEntry(val url: String, val title: String)

class AronaTab(
    val id: String = UUID.randomUUID().toString(),
    val profileId: String,
    initialUrl: String,
    initialTitle: String,
    initialPinnedUrl: String? = null,
    initialZoom: Double = 1.0,
    initialMuted: Boolean = false,
    initialPlayingAudio: Boolean = false,
    initialLoading: Boolean = false,
    initialCanGoBack: Boolean = false,
    initialCanGoForward: Boolean = false,
    val navHistory: MutableList<TabHistoryEntry> = mutableListOf(),
    initialNavIndex: Int = 0,
    initialLastActiveAt: String = Instant.now().toString(),
) {
    var url by mutableStateOf(initialUrl)
    var title by mutableStateOf(initialTitle)
    var pinnedUrl by mutableStateOf(initialPinnedUrl)
    var zoom by mutableStateOf(initialZoom)
    var isMuted by mutableStateOf(initialMuted)
    var isPlayingAudio by mutableStateOf(initialPlayingAudio)
    var isLoading by mutableStateOf(initialLoading)
    var canGoBack by mutableStateOf(initialCanGoBack)
    var canGoForward by mutableStateOf(initialCanGoForward)
    var navHistoryIndex by mutableIntStateOf(initialNavIndex)
    var lastActiveAt by mutableStateOf(initialLastActiveAt)
    var reloadNonce by mutableIntStateOf(0)

    fun displayTitle(): String = title.ifBlank { RustCore.displayHost(url).ifBlank { "New Tab" } }

    fun hasDriftedFromPin(): Boolean {
        val pin = pinnedUrl?.trimEnd('/') ?: return false
        return pin.isNotBlank() && url.trimEnd('/') != pin
    }

    fun syncNavFlags() {
        canGoBack = navHistoryIndex > 0
        canGoForward = navHistoryIndex + 1 < navHistory.size
    }

    fun snapshot(): AronaTab = AronaTab(
        id = id,
        profileId = profileId,
        initialUrl = url,
        initialTitle = title,
        initialPinnedUrl = pinnedUrl,
        initialZoom = zoom,
        initialMuted = isMuted,
        initialPlayingAudio = false,
        navHistory = navHistory.toMutableList(),
        initialNavIndex = navHistoryIndex,
        initialLastActiveAt = lastActiveAt,
    )

    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("profile_id", profileId)
        put("url", url)
        put("title", title)
        if (pinnedUrl != null) put("pinned_url", pinnedUrl) else put("pinned_url", JSONObject.NULL)
        put("zoom", zoom)
        put("is_muted", isMuted)
        put("is_playing_audio", false)
        put("last_active_at", lastActiveAt)
        put("nav_history", JSONArray().apply {
            navHistory.forEach { e ->
                put(JSONObject().put("url", e.url).put("title", e.title))
            }
        })
        put("nav_history_index", navHistoryIndex)
    }

    companion object {
        fun fromJson(obj: JSONObject): AronaTab {
            val histArr = obj.optJSONArray("nav_history") ?: JSONArray()
            val hist = mutableListOf<TabHistoryEntry>()
            for (i in 0 until histArr.length()) {
                val h = histArr.optJSONObject(i) ?: continue
                val u = h.optString("url")
                if (u.isNotBlank()) hist.add(TabHistoryEntry(u, h.optString("title")))
            }
            val url = obj.optString("url", "arona://newtab")
            val title = obj.optString("title", "New Tab")
            if (hist.isEmpty() && !url.startsWith("arona://")) {
                hist.add(TabHistoryEntry(url, title))
            }
            val idx = obj.optInt("nav_history_index", (hist.size - 1).coerceAtLeast(0))
                .coerceIn(0, (hist.size - 1).coerceAtLeast(0))
            return AronaTab(
                id = obj.optString("id", UUID.randomUUID().toString()),
                profileId = obj.optString("profile_id"),
                initialUrl = url,
                initialTitle = title,
                initialPinnedUrl = obj.optString("pinned_url").takeIf { it.isNotBlank() && it != "null" },
                initialZoom = obj.optDouble("zoom", 1.0).coerceIn(0.5, 2.5),
                initialMuted = obj.optBoolean("is_muted", false),
                initialCanGoBack = idx > 0,
                initialCanGoForward = idx + 1 < hist.size,
                navHistory = hist,
                initialNavIndex = idx,
                initialLastActiveAt = obj.optString("last_active_at", Instant.now().toString()),
            )
        }
    }
}

sealed class SidebarNode {
    data class TabLeaf(val tabId: String) : SidebarNode()

    class Folder(
        val id: String = UUID.randomUUID().toString(),
        initialName: String,
        initialIcon: String = "📁",
        initialCollapsed: Boolean = false,
        initialChildren: List<SidebarNode> = emptyList(),
    ) : SidebarNode() {
        var name by mutableStateOf(initialName)
        var icon by mutableStateOf(initialIcon)
        var collapsed by mutableStateOf(initialCollapsed)
        val children: SnapshotStateList<SidebarNode> = mutableStateListOf<SidebarNode>().apply {
            addAll(initialChildren)
        }
    }

    fun toJson(): JSONObject = when (this) {
        is TabLeaf -> JSONObject()
            .put("kind", "Tab")
            .put("tab_id", tabId)
        is Folder -> JSONObject().apply {
            put("kind", "Folder")
            put("id", id)
            put("name", name)
            put("icon", icon)
            put("collapsed", collapsed)
            put("children", JSONArray().apply { children.forEach { put(it.toJson()) } })
        }
    }

    companion object {
        fun fromJson(obj: JSONObject): SidebarNode? {
            // Canonical Rust serde(tag = "kind") format
            when (obj.optString("kind")) {
                "Tab" -> {
                    val tid = obj.optString("tab_id")
                    if (tid.isNotBlank()) return TabLeaf(tid)
                }
                "Folder" -> {
                    val ch = mutableListOf<SidebarNode>()
                    val arr = obj.optJSONArray("children") ?: JSONArray()
                    for (i in 0 until arr.length()) {
                        arr.optJSONObject(i)?.let { fromJson(it)?.let(ch::add) }
                    }
                    return Folder(
                        id = obj.optString("id", UUID.randomUUID().toString()),
                        initialName = obj.optString("name", "Folder"),
                        initialIcon = obj.optString("icon", "📁"),
                        initialCollapsed = obj.optBoolean("collapsed", false),
                        initialChildren = ch,
                    )
                }
            }
            // Legacy externally-tagged fallback for previously saved local Android state
            obj.optJSONObject("Tab")?.let { t ->
                val tid = t.optString("tab_id")
                if (tid.isNotBlank()) return TabLeaf(tid)
            }
            obj.optJSONObject("Folder")?.let { f ->
                val ch = mutableListOf<SidebarNode>()
                val arr = f.optJSONArray("children") ?: JSONArray()
                for (i in 0 until arr.length()) {
                    arr.optJSONObject(i)?.let { fromJson(it)?.let(ch::add) }
                }
                return Folder(
                    id = f.optString("id", UUID.randomUUID().toString()),
                    initialName = f.optString("name", "Folder"),
                    initialIcon = f.optString("icon", "📁"),
                    initialCollapsed = f.optBoolean("collapsed", false),
                    initialChildren = ch,
                )
            }
            return null
        }
    }
}

class SplitLayout(
    initialPanes: List<String> = emptyList(),
    initialRatios: List<Float> = emptyList(),
    initialFocusedPane: Int = 0,
) {
    val panes: SnapshotStateList<String> = mutableStateListOf<String>().apply { addAll(initialPanes) }
    val ratios: SnapshotStateList<Float> = mutableStateListOf<Float>().apply { addAll(initialRatios) }
    var focusedPane by mutableIntStateOf(initialFocusedPane)

    fun toJson(): JSONObject = JSONObject().apply {
        put("panes", JSONArray(panes.toList()))
        put("ratios", JSONArray(ratios.map { it.toDouble() }))
        put("focused_pane", focusedPane)
    }

    companion object {
        fun fromJson(obj: JSONObject?): SplitLayout? {
            if (obj == null) return null
            val pArr = obj.optJSONArray("panes") ?: return null
            val panes = MutableList(pArr.length()) { pArr.optString(it) }.filter { it.isNotBlank() }
            if (panes.size < 2) return null
            val rArr = obj.optJSONArray("ratios")
            val ratios = if (rArr != null && rArr.length() == panes.size) {
                List(rArr.length()) { rArr.optDouble(it, 0.5).toFloat() }
            } else {
                List(panes.size) { 1f / panes.size }
            }
            return SplitLayout(panes, ratios, obj.optInt("focused_pane", 0).coerceIn(0, panes.lastIndex))
        }
    }
}

class AronaProfile(
    val id: String = UUID.randomUUID().toString(),
    initialName: String = "Default",
    val webviewProfile: String = "Default",
    initialIncognito: Boolean = false,
    initialSearchEngine: String = "DuckDuckGo",
    initialAdblockEnabled: Boolean = true,
    initialAutoArchiveHours: Int = 12,
) {
    var name by mutableStateOf(initialName)
    var incognito by mutableStateOf(initialIncognito)
    var searchEngine by mutableStateOf(initialSearchEngine)
    var adblockEnabled by mutableStateOf(initialAdblockEnabled)
    var autoArchiveHours by mutableIntStateOf(initialAutoArchiveHours)

    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("name", name)
        put("webview_profile", webviewProfile)
        put("incognito", incognito)
        put("search_engine", searchEngine)
        put("adblock_enabled", adblockEnabled)
        put("auto_archive_hours", autoArchiveHours)
    }

    companion object {
        fun fromJson(obj: JSONObject) = AronaProfile(
            id = obj.optString("id", UUID.randomUUID().toString()),
            initialName = obj.optString("name", "Default"),
            webviewProfile = obj.optString("webview_profile", "Default"),
            initialIncognito = obj.optBoolean("incognito", false),
            initialSearchEngine = obj.optString("search_engine", "DuckDuckGo"),
            initialAdblockEnabled = obj.optBoolean("adblock_enabled", true),
            initialAutoArchiveHours = obj.optInt("auto_archive_hours", 12),
        )
    }
}

class AronaSpace(
    val id: String = UUID.randomUUID().toString(),
    initialName: String,
    initialIcon: String,
    initialProfileId: String,
    initialTheme: SpaceTheme,
    initialPinned: List<SidebarNode> = emptyList(),
    initialToday: List<String> = emptyList(),
    initialActiveTab: String? = null,
    initialSplit: SplitLayout? = null,
) {
    var name by mutableStateOf(initialName)
    var icon by mutableStateOf(initialIcon)
    var profileId by mutableStateOf(initialProfileId)
    var theme by mutableStateOf(initialTheme)
    val pinned: SnapshotStateList<SidebarNode> = mutableStateListOf<SidebarNode>().apply { addAll(initialPinned) }
    val today: SnapshotStateList<String> = mutableStateListOf<String>().apply { addAll(initialToday) }
    var activeTab by mutableStateOf(initialActiveTab)
    var split by mutableStateOf(initialSplit)

    fun collectPinnedIds(out: MutableList<String>) {
        fun walk(nodes: List<SidebarNode>) {
            for (n in nodes) {
                when (n) {
                    is SidebarNode.TabLeaf -> out.add(n.tabId)
                    is SidebarNode.Folder -> walk(n.children)
                }
            }
        }
        walk(pinned)
    }

    fun collectFolders(): List<SidebarNode.Folder> {
        val out = mutableListOf<SidebarNode.Folder>()
        fun walk(nodes: List<SidebarNode>) {
            for (n in nodes) {
                if (n is SidebarNode.Folder) {
                    out.add(n)
                    walk(n.children)
                }
            }
        }
        walk(pinned)
        return out
    }

    fun containsPinnedTab(tabId: String): Boolean {
        val buf = mutableListOf<String>()
        collectPinnedIds(buf)
        return tabId in buf
    }

    fun visibleTabIds(): List<String> {
        val sp = split
        if (sp != null && sp.panes.size >= 2) return sp.panes.toList()
        return activeTab?.let { listOf(it) } ?: emptyList()
    }

    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("name", name)
        put("icon", icon)
        put("profile_id", profileId)
        put("theme", theme.toJson())
        put("pinned", JSONArray().apply { pinned.forEach { put(it.toJson()) } })
        put("today", JSONArray(today.toList()))
        if (activeTab != null) put("active_tab", activeTab) else put("active_tab", JSONObject.NULL)
        if (split != null) put("split", split!!.toJson()) else put("split", JSONObject.NULL)
    }

    companion object {
        fun fromJson(obj: JSONObject): AronaSpace {
            val pArr = obj.optJSONArray("pinned") ?: JSONArray()
            val pinned = mutableListOf<SidebarNode>()
            for (i in 0 until pArr.length()) {
                pArr.optJSONObject(i)?.let { SidebarNode.fromJson(it)?.let(pinned::add) }
            }
            val tArr = obj.optJSONArray("today") ?: JSONArray()
            val today = MutableList(tArr.length()) { tArr.optString(it) }.filter { it.isNotBlank() }
            val act = obj.optString("active_tab").takeIf { it.isNotBlank() && it != "null" }
            return AronaSpace(
                id = obj.optString("id", UUID.randomUUID().toString()),
                initialName = obj.optString("name", "Personal"),
                initialIcon = obj.optString("icon", "✦"),
                initialProfileId = obj.optString("profile_id"),
                initialTheme = SpaceTheme.fromJson(obj.optJSONObject("theme")),
                initialPinned = pinned,
                initialToday = today,
                initialActiveTab = act,
                initialSplit = SplitLayout.fromJson(obj.optJSONObject("split")),
            )
        }
    }
}

data class FavoriteEntry(val tabId: String, val profileId: String) {
    fun toJson() = JSONObject().put("tab_id", tabId).put("profile_id", profileId)
}

class BoostEntry(
    val id: String = UUID.randomUUID().toString(),
    host: String,
    enabled: Boolean = true,
    css: String = "",
    js: String = "",
    zapped: List<String> = emptyList(),
    tint: String = "None",
) {
    var host by mutableStateOf(host)
    var enabled by mutableStateOf(enabled)
    var css by mutableStateOf(css)
    var js by mutableStateOf(js)
    val zappedSelectors = mutableStateListOf<String>().apply { addAll(zapped) }
    var tint by mutableStateOf(tint)

    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("host", host)
        put("enabled", enabled)
        put("css", css)
        put("js", js)
        put("zapped_selectors", JSONArray(zappedSelectors.toList()))
        put("tint", tint)
    }

    companion object {
        fun fromJson(obj: JSONObject): BoostEntry {
            val zArr = obj.optJSONArray("zapped_selectors") ?: JSONArray()
            val zapped = MutableList(zArr.length()) { zArr.optString(it) }.filter { it.isNotBlank() }
            return BoostEntry(
                id = obj.optString("id", UUID.randomUUID().toString()),
                host = obj.optString("host"),
                enabled = obj.optBoolean("enabled", true),
                css = obj.optString("css"),
                js = obj.optString("js"),
                zapped = zapped,
                tint = obj.optString("tint", "None"),
            )
        }
    }
}

class UserscriptEntry(
    val id: String = UUID.randomUUID().toString(),
    name: String,
    pattern: String,
    js: String,
    enabled: Boolean = true,
) {
    var name by mutableStateOf(name)
    var pattern by mutableStateOf(pattern)
    var js by mutableStateOf(js)
    var enabled by mutableStateOf(enabled)

    fun toJson(): JSONObject = JSONObject().apply {
        put("id", id)
        put("name", name)
        put("pattern", pattern)
        put("js", js)
        put("enabled", enabled)
    }

    companion object {
        fun fromJson(obj: JSONObject) = UserscriptEntry(
            id = obj.optString("id", UUID.randomUUID().toString()),
            name = obj.optString("name", "Script"),
            pattern = obj.optString("pattern", "*"),
            js = obj.optString("js"),
            enabled = obj.optBoolean("enabled", true),
        )
    }
}

data class HistoryItem(
    val url: String,
    val title: String,
    val visitedAt: String = Instant.now().toString(),
) {
    fun toJson() = JSONObject().put("url", url).put("title", title).put("visited_at", visitedAt)
}

data class ArchivedItem(
    val tab: AronaTab,
    val spaceId: String,
    val archivedAt: String = Instant.now().toString(),
) {
    fun toJson() = JSONObject()
        .put("id", tab.id)
        .put("space_id", spaceId)
        .put("profile_id", tab.profileId)
        .put("url", tab.url)
        .put("title", tab.title)
        .put("archived_at", archivedAt)
}

data class DownloadItem(
    val id: String = UUID.randomUUID().toString(),
    val filename: String,
    val url: String,
    val savePath: String,
    val state: String = "Completed",
    val startedAt: String = Instant.now().toString(),
) {
    fun toJson() = JSONObject()
        .put("id", id).put("filename", filename).put("url", url)
        .put("save_path", savePath).put("state", state).put("started_at", startedAt)
}

data class AirTrafficEntry(
    val id: String = UUID.randomUUID().toString(),
    val pattern: String,
    val spaceId: String,
    var enabled: Boolean = true,
) {
    fun toJson() = JSONObject().put("id", id).put("pattern", pattern).put("space_id", spaceId).put("enabled", enabled)
}

class LiveFolderEntry(
    val folderId: String,
    val feedUrl: String,
    val maxItems: Int = 20,
    initialLastSynced: String? = null,
    initialLastError: String? = null,
) {
    var lastSyncedAt by mutableStateOf(initialLastSynced)
    var lastError by mutableStateOf(initialLastError)

    fun toJson() = JSONObject().apply {
        put("folder_id", folderId)
        put("feed_url", feedUrl)
        put("max_items", maxItems)
        if (lastSyncedAt != null) put("last_synced_at", lastSyncedAt) else put("last_synced_at", JSONObject.NULL)
        if (lastError != null) put("last_error", lastError) else put("last_error", JSONObject.NULL)
    }
}

class EaselCard(
    val id: String = UUID.randomUUID().toString(),
    val kind: String = "Text",
    initialTitle: String,
    initialContent: String,
    val sourceUrl: String? = null,
    initialColorHex: Long = 0x15171C,
    val createdAt: String = Instant.now().toString(),
) {
    var title by mutableStateOf(initialTitle)
    var content by mutableStateOf(initialContent)
    var colorHex by mutableStateOf(initialColorHex)

    fun toJson() = JSONObject().apply {
        put("id", id).put("kind", kind).put("title", title).put("content", content)
        put("color_hex", colorHex).put("created_at", createdAt)
        if (sourceUrl != null) put("url", sourceUrl) else put("url", JSONObject.NULL)
    }
}

class EaselBoard(
    val id: String = UUID.randomUUID().toString(),
    initialTitle: String,
    initialCards: List<EaselCard> = emptyList(),
    initialUpdatedAt: String = Instant.now().toString(),
) {
    var title by mutableStateOf(initialTitle)
    val cards = mutableStateListOf<EaselCard>().apply { addAll(initialCards) }
    var updatedAt by mutableStateOf(initialUpdatedAt)

    fun toJson() = JSONObject().apply {
        put("id", id).put("title", title).put("updated_at", updatedAt)
        put("cards", JSONArray().apply { cards.forEach { put(it.toJson()) } })
    }
}

data class PasswordCredential(
    val id: String = UUID.randomUUID().toString(),
    val url: String,
    val host: String,
    val title: String,
    val username: String,
    val password: String,
    val note: String = "",
    val source: String = "Arona",
    val createdAt: String = Instant.now().toString(),
    var updatedAt: String = Instant.now().toString(),
) {
    fun toJson() = JSONObject()
        .put("id", id).put("url", url).put("host", host).put("title", title)
        .put("username", username).put("password", password).put("note", note)
        .put("source", source).put("created_at", createdAt).put("updated_at", updatedAt)

    companion object {
        fun fromJson(obj: JSONObject) = PasswordCredential(
            id = obj.optString("id", UUID.randomUUID().toString()),
            url = obj.optString("url"),
            host = obj.optString("host"),
            title = obj.optString("title"),
            username = obj.optString("username"),
            password = obj.optString("password"),
            note = obj.optString("note"),
            source = obj.optString("source", "Arona"),
            createdAt = obj.optString("created_at", Instant.now().toString()),
            updatedAt = obj.optString("updated_at", Instant.now().toString()),
        )
    }
}

data class SyncSettings(
    var enabled: Boolean = false,
    var serverUrl: String = "",
    var authToken: String = "",
    var passphrase: String = "",
    var saltB64: String = java.util.Base64.getEncoder().encodeToString(UUID.randomUUID().toString().toByteArray()),
    var deviceId: String = UUID.randomUUID().toString(),
    var syncWorkspace: Boolean = true,
    var syncVault: Boolean = true,
    var syncHistory: Boolean = true,
    val revisions: MutableMap<String, Long> = mutableMapOf(),
    var lastSyncedAt: String? = null,
) {
    fun toJson() = JSONObject().apply {
        put("enabled", enabled)
        put("server_url", serverUrl)
        put("auth_token", authToken)
        put("passphrase", passphrase)
        put("salt_b64", saltB64)
        put("device_id", deviceId)
        put("sync_workspace", syncWorkspace)
        put("sync_vault", syncVault)
        put("sync_history", syncHistory)
        put("revisions", JSONObject().apply { revisions.forEach { (k, v) -> put(k, v) } })
        if (lastSyncedAt != null) put("last_synced_at", lastSyncedAt)
    }

    companion object {
        fun fromJson(obj: JSONObject?): SyncSettings {
            if (obj == null) return SyncSettings()
            val revMap = mutableMapOf<String, Long>()
            obj.optJSONObject("revisions")?.let { r ->
                r.keys().forEach { k -> revMap[k] = r.optLong(k, 0L) }
            }
            return SyncSettings(
                enabled = obj.optBoolean("enabled", false),
                serverUrl = obj.optString("server_url"),
                authToken = obj.optString("auth_token"),
                passphrase = obj.optString("passphrase"),
                saltB64 = obj.optString("salt_b64").ifBlank {
                    java.util.Base64.getEncoder().encodeToString(UUID.randomUUID().toString().toByteArray())
                },
                deviceId = obj.optString("device_id").ifBlank { UUID.randomUUID().toString() },
                syncWorkspace = obj.optBoolean("sync_workspace", true),
                syncVault = obj.optBoolean("sync_vault", true),
                syncHistory = obj.optBoolean("sync_history", true),
                revisions = revMap,
                lastSyncedAt = obj.optString("last_synced_at").takeIf { it.isNotBlank() && it != "null" },
            )
        }
    }
}

data class CommandCandidate(
    val title: String,
    val subtitle: String,
    val badge: String,
    val shortcut: String,
    val kind: String,
    val value: String,
)
