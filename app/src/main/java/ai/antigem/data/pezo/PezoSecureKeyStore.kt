package ai.antigem.data.pezo

import ai.antigem.data.security.BoundSecrets
import android.content.Context
import android.content.SharedPreferences
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Android Keystore (AES-256-GCM) encrypted storage for Pezo Core LLM provider keys.
 * Keys are never written to plaintext preferences or logged.
 */
object PezoSecureKeyStore {
    private const val PREFS = "pezo_secure_keys"
    private const val KEY_CUSTOM_BASE_URL = "custom_base_url"
    private const val KEY_CUSTOM_MODEL = "custom_model"
    private val secrets = BoundSecrets("pezo.api_keys")

    private val _revision = MutableStateFlow(0)
    val revision: StateFlow<Int> = _revision.asStateFlow()

    val PROVIDER_KEYS: List<String> = listOf(
        "GEMINI_API_KEY",
        "NVIDIA_API_KEY",
        "GROQ_API_KEY",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
        "OPENROUTER_API_KEY",
        "XAI_API_KEY",
        "CUSTOM_API_KEY",
        "TELEGRAM_BOT_TOKEN",
    )

    data class ProviderMeta(
        val id: String,
        val envVar: String,
        val displayName: String,
        val hint: String,
    )

    val PROVIDERS: List<ProviderMeta> = listOf(
        ProviderMeta("gemini", "GEMINI_API_KEY", "Google Gemini", "AIza..."),
        ProviderMeta("nvidia_nim", "NVIDIA_API_KEY", "NVIDIA NIM", "nvapi-..."),
        ProviderMeta("groq", "GROQ_API_KEY", "Groq", "gsk_..."),
        ProviderMeta("openai", "OPENAI_API_KEY", "OpenAI", "sk-..."),
        ProviderMeta("anthropic", "ANTHROPIC_API_KEY", "Anthropic", "sk-ant-..."),
        ProviderMeta("openrouter", "OPENROUTER_API_KEY", "OpenRouter", "sk-or-..."),
        ProviderMeta("xai", "XAI_API_KEY", "xAI (Grok)", "xai-..."),
        ProviderMeta("custom", "CUSTOM_API_KEY", "Custom OpenAI-Compatible", "sk-..."),
    )

    private fun prefs(context: Context): SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    @Synchronized
    fun setKey(context: Context, envVar: String, rawValue: String) {
        val clean = rawValue.trim()
        val editor = prefs(context).edit()
        if (clean.isEmpty()) {
            editor.remove(slot(envVar))
        } else {
            editor.putString(slot(envVar), secrets.encrypt(clean, binding(envVar)))
        }
        editor.apply()
        _revision.value += 1
    }

    @Synchronized
    fun getKey(context: Context, envVar: String): String? {
        val enc = prefs(context).getString(slot(envVar), null) ?: return null
        return runCatching { secrets.decrypt(enc, binding(envVar)) }
            .getOrNull()
            ?.takeIf { it.isNotBlank() }
    }

    fun hasKey(context: Context, envVar: String): Boolean =
        prefs(context).contains(slot(envVar)) && getKey(context, envVar) != null

    fun setCustomEndpoint(context: Context, baseUrl: String, model: String) {
        prefs(context).edit()
            .putString(KEY_CUSTOM_BASE_URL, baseUrl.trim())
            .putString(KEY_CUSTOM_MODEL, model.trim())
            .apply()
        _revision.value += 1
    }

    fun getCustomBaseUrl(context: Context): String =
        prefs(context).getString(KEY_CUSTOM_BASE_URL, null).orEmpty()

    fun getCustomModel(context: Context): String =
        prefs(context).getString(KEY_CUSTOM_MODEL, null).orEmpty()

    fun configuredProviders(context: Context): Set<String> =
        PROVIDERS.filter { hasKey(context, it.envVar) }.map { it.id }.toSet()

    fun exportEnvMap(context: Context): Map<String, String> = buildMap {
        for (envVar in PROVIDER_KEYS) {
            getKey(context, envVar)?.let { put(envVar, it) }
        }
        getCustomBaseUrl(context).takeIf { it.isNotBlank() }?.let { put("CUSTOM_BASE_URL", it) }
        getCustomModel(context).takeIf { it.isNotBlank() }?.let { put("CUSTOM_MODEL", it) }
    }

    private fun slot(envVar: String) = "enc_$envVar"
    private fun binding(envVar: String) = "pezo.provider/$envVar"
}
