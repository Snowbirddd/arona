package dev.arona.browser

object RustCore {
    init {
        System.loadLibrary("arona_ffi")
    }

    external fun defaultWorkspaceJson(): String
    external fun resolveInput(input: String, searchEngine: String): String
    external fun displayHost(url: String): String
    external fun extractHost(url: String): String
    external fun compileInitScript(
        host: String,
        boostJson: String,
        cosmeticCss: String,
        userscriptsJson: String,
    ): String
    external fun compileLiveBoostUpdate(boostJson: String, cosmeticCss: String): String
    external fun compileReaderModeToggleScript(): String
    external fun compileAutofillCandidatesScript(candidatesJson: String): String
    external fun compileAutofillApplyScript(username: String, password: String): String
    external fun shouldBlockUrl(
        enabled: Boolean,
        rulesJson: String,
        allowlistJson: String,
        requestUrl: String,
        pageUrl: String,
    ): Boolean
    external fun shouldBlockPopup(
        enabled: Boolean,
        rulesJson: String,
        allowlistJson: String,
        targetUrl: String,
        sourceUrl: String,
        userGesture: Boolean,
        isPopupWindow: Boolean,
    ): Boolean
    external fun cosmeticCss(
        enabled: Boolean,
        rulesJson: String,
        allowlistJson: String,
        host: String,
    ): String
    external fun queryCommandBarJson(dataJson: String, query: String): String
    external fun parseFeedJson(body: String, maxItems: Int): String
    external fun deriveSyncKeyB64(passphrase: String, saltB64: String): String
    external fun encryptSyncBlob(
        keyB64: String,
        collection: String,
        baseRev: Long,
        deviceId: String,
        plainJson: String,
    ): String
    external fun decryptSyncBlob(
        keyB64: String,
        collection: String,
        blobJson: String,
    ): String
    external fun mergeWorkspaceJson(localJson: String, remoteJson: String): String
    external fun mergeVaultJson(localJson: String, remoteJson: String): String
    external fun mergeHistoryJson(localJson: String, remoteJson: String): String
    external fun parseSyncPairingJson(raw: String): String
}
