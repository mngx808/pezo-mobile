package ai.antigem.data.pezo

import android.util.Base64

/**
 * Speech-to-text helper routing recorded audio bytes to Pezo Core (POST http://127.0.0.1:7420/voice/stt).
 * Supports bilingual Egyptian Arabic and English via Gemini STT / Groq Whisper fallback in pezo-core.
 */
object PezoVoiceStt {
    suspend fun transcribe(
        audioBytes: ByteArray,
        mimeType: String = "audio/wav",
        filename: String = "recording.wav",
        languageHint: String? = "ar",
    ): Result<String> {
        if (audioBytes.isEmpty()) return Result.failure(IllegalArgumentException("Empty audio buffer"))
        val b64 = Base64.encodeToString(audioBytes, Base64.NO_WRAP)
        return PezoApiClient.transcribeAudio(b64, mimeType, filename, languageHint).map { it.text }
    }
}
