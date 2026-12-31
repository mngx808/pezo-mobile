package ai.antigem.data.audio.speech

import ai.antigem.i18n.L
import android.util.Base64
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.*
import okhttp3.*
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody

internal enum class SpeechProblem { KEY, URL, VOICE, LANGUAGE, TEMPLATE, AUTH, LIMIT, AUDIO, NETWORK, DEVICE, REQUEST }
internal class SpeechFailure(val problem: SpeechProblem, val status: Int? = null) : Exception()

/** Never show server bodies or transport exception messages. Both can contain credentials or spoken text. */
internal fun Throwable.speechMessage(): String = when ((this as? SpeechFailure)?.problem) {
    SpeechProblem.KEY -> L.speech.keyError
    SpeechProblem.URL -> L.speech.urlError
    SpeechProblem.VOICE -> L.speech.voiceError
    SpeechProblem.LANGUAGE -> L.speech.languageError
    SpeechProblem.TEMPLATE -> L.speech.templateError
    SpeechProblem.AUTH -> L.speech.authError
    SpeechProblem.LIMIT -> L.speech.limitError
    SpeechProblem.AUDIO -> L.speech.audioError
    SpeechProblem.DEVICE -> L.components.readAloud.ttsUnavailable
    SpeechProblem.REQUEST -> L.speech.requestError((this as SpeechFailure).status.toString())
    else -> L.speech.networkError
}

internal data class SpeechVoice(val id: String, val name: String, val language: String = "")
internal data class VoicePage(val voices: List<SpeechVoice>, val next: String? = null)

internal object SpeechApi {
    private val http by lazy {
        OkHttpClient.Builder().followRedirects(false).followSslRedirects(false)
            .retryOnConnectionFailure(false).callTimeout(60, TimeUnit.SECONDS)
            .readTimeout(60, TimeUnit.SECONDS).build()
    }
    private const val MAX_BYTES = 12 * 1024 * 1024
    private val json = "application/json".toMediaType()

    private fun request(profile: VoiceProfile, key: String, url: HttpUrl): Request.Builder {
        val origin = profile.origin ?: throw SpeechFailure(SpeechProblem.URL)
        if (url.newBuilder().encodedPath("/").query(null).build().toString() != "$origin/")
            throw SpeechFailure(SpeechProblem.URL)
        if (profile.keyOrigin.isNotBlank() && origin != profile.keyOrigin) throw SpeechFailure(SpeechProblem.KEY)
        val builder = Request.Builder().url(url)
        if (key.isBlank() && profile.provider != VoiceProvider.CUSTOM && profile.provider != VoiceProvider.PEZO_EDGE)
            throw SpeechFailure(SpeechProblem.KEY)
        try {
            when (profile.provider) {
                VoiceProvider.PEZO_EDGE -> Unit
                VoiceProvider.CUSTOM -> if (key.isNotBlank()) {
                    val header = profile.authHeader.trim()
                    require(header.matches(Regex("[A-Za-z0-9_-]+")) &&
                        header.lowercase() !in setOf("host", "content-length", "transfer-encoding", "connection"))
                    builder.header(header, if (profile.bearer) "Bearer $key" else key)
                }
                else -> builder.header("Authorization", "Bearer $key")
            }
        } catch (_: IllegalArgumentException) {
            throw SpeechFailure(SpeechProblem.KEY)
        }
        return builder
    }

    internal fun speechRequest(p: VoiceProfile, key: String, text: String, rate: Float, pitch: Float): Request {
        if (p.origin == null) throw SpeechFailure(SpeechProblem.URL)
        val voice = p.voice.trim()
        var url = p.endpoint.toHttpUrl()
        val body = when (p.provider) {
            VoiceProvider.PEZO_EDGE -> {
                val pct = Math.round((rate.coerceIn(0.5f, 2f) - 1f) * 100f)
                val rateStr = if (pct >= 0) "+$pct%" else "$pct%"
                buildJsonObject {
                    put("text", text)
                    put("voice", voice.ifBlank { p.modelId.ifBlank { "ar-EG-SalmaNeural" } })
                    put("rate", rateStr)
                    put("pitch", "+0Hz")
                    put("return_base64", false)
                }
            }
            VoiceProvider.DEVICE -> error("Device speech has no HTTP request")
            VoiceProvider.OPENAI -> buildJsonObject {
                put("model", p.modelId)
                put("input", text)
                put("voice", voice.ifBlank { "alloy" })
                put("speed", rate.coerceIn(.25f, 4f))
                put("response_format", "mp3")
            }
            VoiceProvider.CUSTOM -> {
                if ("[[voice]]" in p.endpoint) {
                    if (!voice.matches(Regex("[A-Za-z0-9_-]+"))) throw SpeechFailure(SpeechProblem.VOICE)
                    url = p.endpoint.replace("[[voice]]", voice).toHttpUrl()
                }
                customBody(p, text, rate)
            }
        }
        val builder = request(p, key, url)
        return builder.post(body.toString().toRequestBody(json)).build()
    }

    // Parse first, substitute only string values, then serialize. Quotes in a reply cannot change the JSON.
    private val variable = Regex("""\[\[(text|voice|model|language|speed|bitrate)\]\]""")
    internal fun customBody(p: VoiceProfile, text: String, rate: Float): JsonObject {
        var hasText = false
        fun fill(value: JsonElement): JsonElement = when (value) {
            is JsonObject -> JsonObject(value.mapValues { fill(it.value) })
            is JsonArray -> JsonArray(value.map { fill(it) })
            is JsonPrimitive -> when {
                !value.isString -> value
                value.content == "[[speed]]" -> JsonPrimitive(rate)
                value.content == "[[bitrate]]" -> JsonPrimitive(p.bitrate)
                else -> JsonPrimitive(variable.replace(value.content) {
                    when (it.groupValues[1]) {
                        "text" -> { hasText = true; text }
                        "voice" -> p.voice.trim()
                        "model" -> p.modelId
                        "language" -> p.language.trim()
                        "speed" -> rate.toString()
                        else -> p.bitrate.toString()
                    }
                })
            }
        }
        return try {
            fill(Json.parseToJsonElement(p.template)).jsonObject.also { require(hasText) }
        } catch (_: Exception) {
            throw SpeechFailure(SpeechProblem.TEMPLATE)
        }
    }

    suspend fun synthesize(profiles: VoiceProfiles, p: VoiceProfile, text: String, rate: Float = 1f, pitch: Float = p.pitch): ByteArray =
        withContext(Dispatchers.IO) {
            val bytes = execute(speechRequest(p, profiles.key(p), text, rate, pitch))
            val path = when (p.provider) {
                VoiceProvider.CUSTOM -> p.audioPath.trim()
                else -> ""
            }
            if (path.isEmpty()) bytes else try {
                val audio = path.split('.').fold(Json.parseToJsonElement(bytes.decodeToString())) { obj, key ->
                    if (obj is JsonArray) obj[key.toInt()] else obj.jsonObject.getValue(key)
                }
                Base64.decode(audio.jsonPrimitive.content.substringAfter("base64,"), Base64.DEFAULT)
                    .also { require(it.isNotEmpty()) }
            } catch (_: Exception) {
                throw SpeechFailure(SpeechProblem.AUDIO)
            }
        }

    suspend fun voices(profiles: VoiceProfiles, p: VoiceProfile, query: String, mine: Boolean, page: String?): VoicePage =
        error("No remote catalog")

    private suspend fun execute(request: Request): ByteArray = suspendCancellableCoroutine { cont ->
        val call = http.newCall(request)
        cont.invokeOnCancellation { call.cancel() }
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                cont.resumeWithException(SpeechFailure(SpeechProblem.NETWORK))
            }

            override fun onResponse(call: Call, response: Response) {
                val result = runCatching {
                    response.use {
                        if (!it.isSuccessful) throw SpeechFailure(when (it.code) {
                            401, 403 -> SpeechProblem.AUTH
                            402, 429 -> SpeechProblem.LIMIT
                            else -> SpeechProblem.REQUEST
                        }, it.code)
                        val body = it.body ?: throw SpeechFailure(SpeechProblem.AUDIO)
                        if (body.contentLength() > MAX_BYTES || body.source().request(MAX_BYTES + 1L))
                            throw SpeechFailure(SpeechProblem.AUDIO)
                        body.bytes().also { bytes -> if (bytes.isEmpty()) throw SpeechFailure(SpeechProblem.AUDIO) }
                    }
                }
                cont.resumeWith(result)
            }
        })
    }
}
