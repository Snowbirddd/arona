package dev.arona.browser

import android.content.Context
import androidx.security.crypto.EncryptedSharedPreferences
import androidx.security.crypto.MasterKey
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.time.Instant

class EncryptedVaultStore(context: Context) {
    private val appCtx = context.applicationContext
    private val stateFile = File(appCtx.filesDir, "state.json")

    private val prefs by lazy {
        val masterKey = MasterKey.Builder(appCtx)
            .setKeyScheme(MasterKey.KeyScheme.AES256_GCM)
            .build()
        EncryptedSharedPreferences.create(
            appCtx,
            "arona_keystore_vault",
            masterKey,
            EncryptedSharedPreferences.PrefKeyEncryptionScheme.AES256_SIV,
            EncryptedSharedPreferences.PrefValueEncryptionScheme.AES256_GCM,
        )
    }

    fun loadRawStateJson(): String {
        if (stateFile.isFile) {
            val txt = runCatching { stateFile.readText() }.getOrNull()
            if (!txt.isNullOrBlank()) return txt
        }
        return RustCore.defaultWorkspaceJson()
    }

    fun saveRawStateJson(json: String) {
        runCatching {
            val tmp = File(appCtx.filesDir, "state.json.tmp")
            tmp.writeText(json)
            if (stateFile.exists()) stateFile.delete()
            tmp.renameTo(stateFile)
        }
    }

    fun loadPasswords(): MutableList<PasswordCredential> {
        val raw = runCatching { prefs.getString("vault_json", null) }.getOrNull() ?: return mutableListOf()
        val arr = runCatching { JSONObject(raw).optJSONArray("entries") }.getOrNull() ?: return mutableListOf()
        return MutableList(arr.length()) { i -> PasswordCredential.fromJson(arr.getJSONObject(i)) }
    }

    fun savePasswords(entries: List<PasswordCredential>) {
        val obj = JSONObject().put("entries", JSONArray().apply { entries.forEach { put(it.toJson()) } })
        prefs.edit().putString("vault_json", obj.toString()).apply()
    }

    fun loadSyncSettings(): SyncSettings {
        val raw = runCatching { prefs.getString("sync_json", null) }.getOrNull() ?: return SyncSettings()
        return runCatching { SyncSettings.fromJson(JSONObject(raw)) }.getOrDefault(SyncSettings())
    }

    fun saveSyncSettings(cfg: SyncSettings) {
        prefs.edit().putString("sync_json", cfg.toJson().toString()).apply()
    }
}

object AronaSyncClient {
    fun testHealth(serverUrl: String, authToken: String): Result<String> = runCatching {
        val base = serverUrl.trim().trimEnd('/')
        val conn = (URL("$base/healthz").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 5000
            readTimeout = 5000
            if (authToken.isNotBlank()) setRequestProperty("Authorization", "Bearer ${authToken.trim()}")
        }
        val code = conn.responseCode
        val body = (if (code in 200..299) conn.inputStream else conn.errorStream)?.bufferedReader()?.readText().orEmpty()
        if (code !in 200..299) error("HTTP $code: $body")
        "Connected ($code)"
    }

    fun registerServerEndpoint(
        serverUrl: String,
        authToken: String,
        passphrase: String?,
        saltB64: String?,
    ): Result<JSONObject> = runCatching {
        val base = serverUrl.trim().trimEnd('/')
        val payload = JSONObject().apply {
            put("server_url", base)
            if (authToken.isNotBlank()) put("auth_token", authToken.trim())
            if (!passphrase.isNullOrBlank()) put("passphrase", passphrase.trim())
            if (!saltB64.isNullOrBlank()) put("salt_b64", saltB64.trim())
        }
        val conn = (URL("$base/v1/sync/server").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 6000
            readTimeout = 6000
            setRequestProperty("Content-Type", "application/json")
            if (authToken.isNotBlank()) setRequestProperty("Authorization", "Bearer ${authToken.trim()}")
        }
        conn.outputStream.use { it.write(payload.toString().toByteArray()) }
        val code = conn.responseCode
        val body = (if (code in 200..299) conn.inputStream else conn.errorStream)?.bufferedReader()?.readText().orEmpty()
        if (code !in 200..299) error("HTTP $code: $body")
        JSONObject(body)
    }

    fun syncCollection(
        cfg: SyncSettings,
        collection: String,
        localPlainJson: String,
        mergeFn: (String, String) -> String,
    ): Result<Pair<Long, String>> = runCatching {
        val base = cfg.serverUrl.trim().trimEnd('/')
        val keyB64 = RustCore.deriveSyncKeyB64(cfg.passphrase, cfg.saltB64)
        require(keyB64.isNotBlank()) { "Key derivation failed" }

        var mergedPlain = localPlainJson
        var baseRev = cfg.revisions[collection] ?: 0L

        // 1. Pull remote if exists
        val getConn = (URL("$base/v1/sync/$collection").openConnection() as HttpURLConnection).apply {
            requestMethod = "GET"
            connectTimeout = 7000
            readTimeout = 7000
            if (cfg.authToken.isNotBlank()) setRequestProperty("Authorization", "Bearer ${cfg.authToken.trim()}")
        }
        val getCode = getConn.responseCode
        if (getCode in 200..299) {
            val blobJson = getConn.inputStream.bufferedReader().readText()
            val blobObj = JSONObject(blobJson)
            val remoteRev = blobObj.optLong("revision", 0L)
            val remotePlain = RustCore.decryptSyncBlob(keyB64, collection, blobJson)
            if (remotePlain.isBlank()) error("Decryption failed on remote $collection (check Sync Passphrase)")
            mergedPlain = mergeFn(localPlainJson, remotePlain)
            baseRev = remoteRev
        } else if (getCode != 404) {
            val err = getConn.errorStream?.bufferedReader()?.readText().orEmpty()
            error("GET $collection failed ($getCode): $err")
        }

        // 2. Push encrypted merged payload (retry once on 409 conflict)
        repeat(2) { attempt ->
            val blobJson = RustCore.encryptSyncBlob(keyB64, collection, baseRev, cfg.deviceId, mergedPlain)
            require(blobJson.isNotBlank()) { "Encryption failed" }
            val putConn = (URL("$base/v1/sync/$collection").openConnection() as HttpURLConnection).apply {
                requestMethod = "PUT"
                doOutput = true
                connectTimeout = 8000
                readTimeout = 8000
                setRequestProperty("Content-Type", "application/json")
                if (cfg.authToken.isNotBlank()) setRequestProperty("Authorization", "Bearer ${cfg.authToken.trim()}")
            }
            putConn.outputStream.use { it.write(blobJson.toByteArray()) }
            val putCode = putConn.responseCode
            val putBody = (if (putCode in 200..299) putConn.inputStream else putConn.errorStream)?.bufferedReader()?.readText().orEmpty()
            if (putCode in 200..299) {
                val newRev = JSONObject(putBody).optLong("revision", baseRev + 1)
                cfg.revisions[collection] = newRev
                cfg.lastSyncedAt = Instant.now().toString()
                return@runCatching newRev to mergedPlain
            } else if (putCode == 409 && attempt == 0) {
                val conflictObj = JSONObject(putBody)
                val latest = conflictObj.optJSONObject("latest") ?: error("409 without latest")
                val latestPlain = RustCore.decryptSyncBlob(keyB64, collection, latest.toString())
                if (latestPlain.isNotBlank()) {
                    mergedPlain = mergeFn(mergedPlain, latestPlain)
                    baseRev = latest.optLong("revision", conflictObj.optLong("current_revision", baseRev))
                }
            } else {
                error("PUT $collection failed ($putCode): $putBody")
            }
        }
        error("Sync conflict retry exhausted")
    }
}
