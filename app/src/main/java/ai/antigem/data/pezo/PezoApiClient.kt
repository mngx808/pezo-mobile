package ai.antigem.data.pezo

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.TimeUnit

/**
 * HTTP client strictly bound to Pezo Core on loopback (http://127.0.0.1:7420).
 * Never sends data outside localhost.
 */
object PezoApiClient {
    const val BASE_URL = "http://127.0.0.1:7420"
    private val JSON_MEDIA = "application/json; charset=utf-8".toMediaType()

    private val http: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(4, TimeUnit.SECONDS)
            .readTimeout(90, TimeUnit.SECONDS)
            .writeTimeout(30, TimeUnit.SECONDS)
            .followRedirects(false)
            .retryOnConnectionFailure(false)
            .build()
    }

    private fun jsonBody(obj: JSONObject) = obj.toString().toRequestBody(JSON_MEDIA)

    private suspend fun execJson(req: Request): JSONObject = withContext(Dispatchers.IO) {
        http.newCall(req).execute().use { resp ->
            val raw = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) {
                val msg = runCatching { JSONObject(raw).optString("error") }
                    .getOrNull()?.takeIf { it.isNotBlank() } ?: "HTTP ${resp.code}"
                throw IllegalStateException("Pezo Core error: $msg")
            }
            if (raw.isBlank()) JSONObject() else JSONObject(raw)
        }
    }

    suspend fun health(): Boolean = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder().url("$BASE_URL/health").get().build()
            http.newCall(req).execute().use { it.isSuccessful }
        }.getOrDefault(false)
    }

    suspend fun listModels(): Result<PezoModelsCatalog> = runCatching {
        val obj = execJson(Request.Builder().url("$BASE_URL/models").get().build())
        val presetsArr = obj.optJSONArray("presets") ?: JSONArray()
        val presets = buildList {
            for (i in 0 until presetsArr.length()) {
                val p = presetsArr.optJSONObject(i) ?: continue
                add(
                    PezoModelPreset(
                        id = p.optString("id"),
                        label = p.optString("label", p.optString("id")),
                        provider = p.optString("provider", "auto"),
                        supportsThinking = p.optBoolean("supports_thinking", false),
                        badge = p.optString("badge"),
                    )
                )
            }
        }
        val provArr = obj.optJSONArray("providers") ?: JSONArray()
        val providers = buildList {
            for (i in 0 until provArr.length()) {
                val p = provArr.optJSONObject(i) ?: continue
                add(
                    PezoProviderStatus(
                        id = p.optString("provider", p.optString("id")),
                        configured = p.optBoolean("configured", false),
                        baseUrl = p.optString("base_url"),
                        plannerModel = p.optString("planner_model"),
                    )
                )
            }
        }
        val levelsArr = obj.optJSONArray("thinking_levels") ?: JSONArray()
        val levels = buildList {
            for (i in 0 until levelsArr.length()) {
                levelsArr.optString(i).takeIf { it.isNotBlank() }?.let(::add)
            }
        }.ifEmpty { listOf("auto", "off", "low", "medium", "high") }
        PezoModelsCatalog(presets, providers, levels)
    }

    suspend fun pulseModels(): Result<JSONObject> = runCatching {
        execJson(Request.Builder().url("$BASE_URL/models/pulse").post(jsonBody(JSONObject())).build())
    }

    suspend fun listSessions(archived: Boolean = false, limit: Int = 50): Result<List<PezoChatSession>> = runCatching {
        val url = "$BASE_URL/sessions".toHttpUrl().newBuilder()
            .addQueryParameter("archived", archived.toString())
            .addQueryParameter("limit", limit.toString())
            .build()
        val obj = execJson(Request.Builder().url(url).get().build())
        val arr = obj.optJSONArray("sessions") ?: JSONArray()
        buildList {
            for (i in 0 until arr.length()) {
                arr.optJSONObject(i)?.let { add(parseSession(it)) }
            }
        }
    }

    suspend fun createSession(title: String = "New Pezo Chat", mode: String = "chat"): Result<PezoChatSession> = runCatching {
        val body = JSONObject().put("title", title).put("mode", mode)
        parseSession(execJson(Request.Builder().url("$BASE_URL/sessions").post(jsonBody(body)).build()))
    }

    suspend fun updateSession(
        id: String,
        title: String? = null,
        archived: Boolean? = null,
        pinned: Boolean? = null,
    ): Result<PezoChatSession> = runCatching {
        val body = JSONObject().apply {
            title?.let { put("title", it) }
            archived?.let { put("archived", it) }
            pinned?.let { put("pinned", it) }
        }
        parseSession(execJson(Request.Builder().url("$BASE_URL/sessions/$id").patch(jsonBody(body)).build()))
    }

    suspend fun deleteSession(id: String): Result<Boolean> = runCatching {
        val obj = execJson(Request.Builder().url("$BASE_URL/sessions/$id").delete().build())
        obj.optBoolean("deleted", true)
    }

    suspend fun getSessionMessages(sessionId: String): Result<List<PezoStoredMessage>> = runCatching {
        val obj = execJson(Request.Builder().url("$BASE_URL/sessions/$sessionId/messages").get().build())
        val arr = obj.optJSONArray("messages") ?: JSONArray()
        buildList {
            for (i in 0 until arr.length()) {
                val m = arr.optJSONObject(i) ?: continue
                val toolsArr = m.optJSONArray("tools_used") ?: JSONArray()
                val tools = (0 until toolsArr.length()).mapNotNull { toolsArr.optString(it).takeIf(String::isNotBlank) }
                add(
                    PezoStoredMessage(
                        id = m.optString("id"),
                        sessionId = m.optString("session_id", sessionId),
                        role = m.optString("role", "assistant"),
                        content = m.optString("content"),
                        thinking = m.optString("thinking").takeIf { it.isNotBlank() && it != "null" },
                        modelMeta = m.optString("model_meta").takeIf { it.isNotBlank() && it != "null" },
                        toolsUsed = tools,
                        createdAt = m.optString("created_at"),
                    )
                )
            }
        }
    }

    suspend fun chat(
        message: String,
        provider: String?,
        model: String?,
        thinking: String,
        sessionId: String?,
        mode: String = "chat",
    ): Result<PezoChatReply> = runCatching {
        val body = JSONObject()
            .put("message", message)
            .put("thinking", thinking)
            .put("mode", mode)
            .apply {
                if (!provider.isNullOrBlank()) put("provider", provider)
                if (!model.isNullOrBlank()) put("model", model)
                if (!sessionId.isNullOrBlank()) put("session_id", sessionId)
            }
        val obj = execJson(Request.Builder().url("$BASE_URL/chat").post(jsonBody(body)).build())
        val toolsArr = obj.optJSONArray("tools_used") ?: JSONArray()
        val tools = (0 until toolsArr.length()).mapNotNull { toolsArr.optString(it).takeIf(String::isNotBlank) }
        PezoChatReply(
            sessionId = obj.optString("session_id", sessionId.orEmpty()),
            reply = obj.optString("reply"),
            thinking = obj.optString("thinking").takeIf { it.isNotBlank() && it != "null" },
            provider = obj.optString("provider", "auto"),
            model = obj.optString("model"),
            fallbackUsed = obj.optBoolean("fallback_used", false),
            recalledMemories = obj.optInt("recalled_memories", 0),
            activeMcpTools = obj.optInt("active_mcp_tools", 0),
            toolsUsed = tools,
            learnedRule = obj.optString("learned_rule").takeIf { it.isNotBlank() && it != "null" },
        )
    }

    suspend fun listApprovals(): Result<List<PezoPendingApproval>> = runCatching {
        val obj = execJson(Request.Builder().url("$BASE_URL/api/v1/approvals").get().build())
        val arr = obj.optJSONArray("approvals") ?: JSONArray()
        buildList {
            for (i in 0 until arr.length()) {
                val a = arr.optJSONObject(i) ?: continue
                add(
                    PezoPendingApproval(
                        id = a.optString("id"),
                        taskId = a.optString("task_id").takeIf { it.isNotBlank() && it != "null" },
                        toolName = a.optString("tool_name", a.optString("action_kind", "action")),
                        summary = a.optString("summary", a.optString("reason", "Approval required")),
                        detail = a.optString("command_or_path", a.optString("payload", "")),
                        riskLevel = a.optString("risk_level", "high"),
                        createdAt = a.optString("created_at"),
                    )
                )
            }
        }
    }

    suspend fun resolveApproval(id: String, approve: Boolean, autoResume: Boolean = true): Result<Unit> = runCatching {
        val body = JSONObject()
            .put("approve", approve)
            .put("auto_resume", autoResume)
        execJson(Request.Builder().url("$BASE_URL/api/v1/approvals/$id").post(jsonBody(body)).build())
        Unit
    }

    suspend fun listMemoryNodes(limit: Int = 50): Result<List<PezoMemoryNode>> = runCatching {
        val url = "$BASE_URL/api/v1/memory/nodes".toHttpUrl().newBuilder()
            .addQueryParameter("limit", limit.toString()).build()
        val obj = execJson(Request.Builder().url(url).get().build())
        val arr = obj.optJSONArray("nodes") ?: JSONArray()
        (0 until arr.length()).mapNotNull { arr.optJSONObject(it)?.let(::parseNode) }
    }

    suspend fun recallMemory(query: String, limit: Int = 10): Result<List<PezoMemoryNode>> = runCatching {
        val url = "$BASE_URL/api/v1/memory/recall".toHttpUrl().newBuilder()
            .addQueryParameter("q", query)
            .addQueryParameter("limit", limit.toString())
            .build()
        val obj = execJson(Request.Builder().url(url).get().build())
        val arr = obj.optJSONArray("results") ?: JSONArray()
        buildList {
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val nodeObj = item.optJSONObject("node") ?: item
                val score = if (item.has("score")) item.optDouble("score") else null
                add(parseNode(nodeObj, score))
            }
        }
    }

    suspend fun addMemoryNode(kind: String, title: String, content: String): Result<PezoMemoryNode> = runCatching {
        val body = JSONObject()
            .put("kind", kind)
            .put("title", title)
            .put("content", content)
            .put("importance", 0.8)
        parseNode(execJson(Request.Builder().url("$BASE_URL/api/v1/memory/nodes").post(jsonBody(body)).build()))
    }

    suspend fun searchMcpCatalog(query: String = "", limit: Int = 120): Result<List<PezoMcpEntry>> = runCatching {
        val url = "$BASE_URL/mcp/catalog".toHttpUrl().newBuilder()
            .addQueryParameter("q", query)
            .addQueryParameter("limit", limit.toString())
            .build()
        val obj = execJson(Request.Builder().url(url).get().build())
        val arr = obj.optJSONArray("items") ?: obj.optJSONArray("entries") ?: JSONArray()
        (0 until arr.length()).mapNotNull { arr.optJSONObject(it)?.let(::parseMcp) }
    }

    suspend fun syncMcpCatalog(limit: Int = 200): Result<JSONObject> = runCatching {
        val body = JSONObject().put("limit", limit)
        execJson(Request.Builder().url("$BASE_URL/mcp/catalog/sync").post(jsonBody(body)).build())
    }

    suspend fun registerCustomMcp(
        id: String,
        title: String,
        description: String,
        remoteUrl: String,
        headersEnv: Map<String, String>,
        category: String = "local_bridge",
    ): Result<PezoMcpEntry> = runCatching {
        val envJson = JSONObject().apply { headersEnv.forEach { (k, v) -> put(k, v) } }
        val body = JSONObject()
            .put("id", id)
            .put("title", title)
            .put("description", description)
            .put("transport", "streamable_http")
            .put("remote_url", remoteUrl)
            .put("category", category)
            .put("env", envJson)
            .put("allow_network", true)
        parseMcp(execJson(Request.Builder().url("$BASE_URL/mcp/catalog/custom").post(jsonBody(body)).build()))
    }

    suspend fun toggleMcp(id: String, enabled: Boolean): Result<JSONObject> = runCatching {
        val body = JSONObject().put("enabled", enabled)
        execJson(Request.Builder().url("$BASE_URL/mcp/$id/toggle").post(jsonBody(body)).build())
    }

    suspend fun syncKeysToCore(keys: Map<String, String>): Result<Unit> = runCatching {
        val keysObj = JSONObject().apply { keys.forEach { (k, v) -> put(k, v) } }
        val body = JSONObject().put("keys", keysObj)
        execJson(Request.Builder().url("$BASE_URL/config/keys").post(jsonBody(body)).build())
        Unit
    }

    suspend fun testKeyConnection(provider: String, apiKey: String? = null): Result<PezoKeyTestResult> = runCatching {
        val body = JSONObject().put("provider", provider).apply {
            if (!apiKey.isNullOrBlank()) put("api_key", apiKey)
        }
        val obj = execJson(Request.Builder().url("$BASE_URL/config/keys/test").post(jsonBody(body)).build())
        PezoKeyTestResult(
            ok = obj.optBoolean("ok", false),
            provider = obj.optString("provider", provider),
            latencyMs = obj.optLong("latency_ms", 0L),
            message = obj.optString("message"),
        )
    }

    suspend fun webStatus(): Result<PezoWebStatus> = runCatching {
        val obj = execJson(Request.Builder().url("$BASE_URL/web/status").get().build())
        PezoWebStatus(
            obscuraAvailable = obj.optBoolean("obscura_available", false),
            obscuraBin = obj.optString("obscura_bin").takeIf { it.isNotBlank() && it != "null" },
            httpMarkdownEnabled = obj.optBoolean("http_markdown_enabled", true),
            ssrfProtection = obj.optBoolean("ssrf_protection", true),
        )
    }

    suspend fun transcribeAudio(
        audioBase64: String,
        mimeType: String = "audio/wav",
        filename: String = "recording.wav",
        languageHint: String? = "ar",
    ): Result<PezoSttResult> = runCatching {
        val body = JSONObject()
            .put("audio_base64", audioBase64)
            .put("mime_type", mimeType)
            .put("filename", filename)
            .apply { if (!languageHint.isNullOrBlank()) put("language_hint", languageHint) }
        val obj = execJson(Request.Builder().url("$BASE_URL/voice/stt").post(jsonBody(body)).build())
        PezoSttResult(
            text = obj.optString("text"),
            provider = obj.optString("provider"),
            model = obj.optString("model"),
            fallbackUsed = obj.optBoolean("fallback_used", false),
        )
    }

    private fun parseSession(o: JSONObject) = PezoChatSession(
        id = o.optString("id"),
        title = o.optString("title", "New Pezo Chat"),
        mode = o.optString("mode", "chat"),
        pinned = o.optBoolean("pinned", false),
        archived = o.optBoolean("archived", false),
        createdAt = o.optString("created_at"),
        updatedAt = o.optString("updated_at"),
    )

    private fun parseNode(o: JSONObject, score: Double? = null) = PezoMemoryNode(
        id = o.optString("id"),
        kind = o.optString("kind", "lesson"),
        title = o.optString("title"),
        content = o.optString("content"),
        importance = o.optDouble("importance", 0.5),
        score = score,
        updatedAt = o.optString("updated_at"),
    )

    private fun parseMcp(o: JSONObject) = PezoMcpEntry(
        id = o.optString("id"),
        title = o.optString("title", o.optString("id")),
        description = o.optString("description"),
        category = o.optString("category", "general"),
        transport = o.optString("transport", "stdio"),
        enabled = o.optBoolean("enabled", false),
        pinned = o.optBoolean("pinned", false),
        remoteUrl = o.optString("remote_url").takeIf { it.isNotBlank() && it != "null" },
    )
}
