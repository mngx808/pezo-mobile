package ai.antigem.data.audio.speech

import kotlinx.serialization.json.*
import okhttp3.Request
import okio.Buffer
import org.junit.Assert.*
import org.junit.Test

/** Builds requests locally. No network, secrets, speech engine or provider account required. */
class SpeechApiTest {
    private fun request(profile: VoiceProfile, text: String = "Hello", speed: Float = 1f, key: String = "example") =
        SpeechApi.speechRequest(profile, key, text, speed, 1f)

    private fun Request.payload(): JsonObject {
        val buffer = Buffer()
        body!!.writeTo(buffer)
        return Json.parseToJsonElement(buffer.readUtf8()).jsonObject
    }

    @Test fun existingEngineDefaultsArePreserved() {
        val openai = request(VoiceProfile(VoiceProvider.OPENAI))
        assertEquals("https://api.openai.com/v1/audio/speech", openai.url.toString())
        assertEquals(JsonPrimitive("tts-1"), openai.payload()["model"])
        assertEquals(JsonPrimitive("alloy"), openai.payload()["voice"])

        val pezo = request(VoiceProfile(VoiceProvider.PEZO_EDGE), text = "أهلاً بيك", speed = 1.25f, key = "")
        assertEquals("http://127.0.0.1:7420/voice/tts", pezo.url.toString())
        assertNull(pezo.header("Authorization"))
        assertEquals(JsonPrimitive("ar-EG-SalmaNeural"), pezo.payload()["voice"])
        assertEquals(JsonPrimitive("+25%"), pezo.payload()["rate"])
        assertEquals(JsonPrimitive(false), pezo.payload()["return_base64"])
    }

    @Test fun customSubstitutionsAreTypedEscapedAndNeverRecursive() {
        val text = "a \"quote\"\n[[voice]] \\ \$1"
        val p = VoiceProfile(VoiceProvider.CUSTOM, voice = "sample", model = "myModel",
            url = "https://voice.example/speech/[[voice]]", authHeader = "X-Api-Key", bearer = false,
            template = """{"input":[{"say":"[[text]]","speed":"[[speed]]"}],"rate":"[[bitrate]]","model":"[[model]]"}""")
        val req = request(p, text, 1.5f)
        assertEquals("https://voice.example/speech/sample", req.url.toString())
        assertEquals("example", req.header("X-Api-Key"))
        assertNull(req.header("Authorization"))
        val body = req.payload()
        val input = body.getValue("input").jsonArray.first().jsonObject
        assertEquals(JsonPrimitive(text), input["say"])
        assertEquals(JsonPrimitive(1.5f), input["speed"])
        assertEquals(JsonPrimitive(128), body["rate"])
        assertEquals(JsonPrimitive("myModel"), body["model"])
    }

    @Test fun rejectsMissingVoiceInvalidTemplateAndChangedOrigins() {
        val p = VoiceProfile(VoiceProvider.CUSTOM, url = "https://voice.example/say")
        assertNull(request(p, key = "").header("Authorization"))
        assertNull(p.copy(url = "http://voice.example/say").origin)
        assertNull(p.copy(url = "https://me:secret@voice.example/say").origin)
        assertEquals("http://127.0.0.1:8000", p.copy(url = "http://127.0.0.1:8000/say").origin)
        fun rejected(profile: VoiceProfile, problem: SpeechProblem) {
            val failure = runCatching { request(profile) }.exceptionOrNull()
            assertEquals(problem, (failure as? SpeechFailure)?.problem)
        }
        rejected(p.copy(keyOrigin = "https://another.example"), SpeechProblem.KEY)
        rejected(p.copy(template = """{"voice":"[[voice]]"}"""), SpeechProblem.TEMPLATE)
    }
}
