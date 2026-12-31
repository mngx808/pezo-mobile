package ai.antigem.data.pezo

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Pezo Thermal / RAM Guard preferences passed to agy_ide_bridge on launch:
 *   - PEZO_THERMAL_GUARD=1|0
 *   - PEZO_IDLE_AGENT_TIMEOUT_MINS=3..30 (default 7)
 */
object PezoThermalPrefs {
    private const val PREFS = "pezo_thermal_guard"
    private const val KEY_ENABLED = "enabled"
    private const val KEY_IDLE_MINS = "idle_timeout_mins"
    const val DEFAULT_IDLE_MINS = 7
    const val MIN_IDLE_MINS = 3
    const val MAX_IDLE_MINS = 30

    private var initialized = false
    private val _enabled = MutableStateFlow(true)
    val enabled: StateFlow<Boolean> = _enabled.asStateFlow()

    private val _idleTimeoutMins = MutableStateFlow(DEFAULT_IDLE_MINS)
    val idleTimeoutMins: StateFlow<Int> = _idleTimeoutMins.asStateFlow()

    fun init(context: Context) {
        if (initialized) return
        val p = context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        _enabled.value = p.getBoolean(KEY_ENABLED, true)
        _idleTimeoutMins.value = p.getInt(KEY_IDLE_MINS, DEFAULT_IDLE_MINS).coerceIn(MIN_IDLE_MINS, MAX_IDLE_MINS)
        initialized = true
    }

    fun setEnabled(context: Context, on: Boolean) {
        init(context)
        _enabled.value = on
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putBoolean(KEY_ENABLED, on).apply()
    }

    fun setIdleTimeoutMins(context: Context, minutes: Int) {
        init(context)
        val clamped = minutes.coerceIn(MIN_IDLE_MINS, MAX_IDLE_MINS)
        _idleTimeoutMins.value = clamped
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putInt(KEY_IDLE_MINS, clamped).apply()
    }

    fun envPrefix(context: Context): String {
        init(context)
        val flag = if (_enabled.value) "1" else "0"
        return "PEZO_THERMAL_GUARD=$flag PEZO_IDLE_AGENT_TIMEOUT_MINS=${_idleTimeoutMins.value} "
    }
}
