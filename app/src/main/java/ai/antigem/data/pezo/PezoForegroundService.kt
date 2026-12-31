package ai.antigem.data.pezo

import ai.antigem.BuildConfig
import ai.antigem.data.remote.AndroidLocalBridgeServer
import ai.antigem.data.remote.LocalServerAuth
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.tukaani.xz.XZInputStream
import java.io.BufferedInputStream
import java.io.File
import java.io.FileOutputStream

/**
 * Runs the MIT-licensed Rust Pezo Core binary (`assets/bin/pezo_core.xz`, unpacked to `filesDir/pezo/bin/pezo_core`)
 * bound strictly to 127.0.0.1:7420. Requires zero Termux download so Pezo works immediately on first install.
 */
class PezoForegroundService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var supervisorJob: Job? = null
    @Volatile private var coreProcess: Process? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        ensureChannel()
        val fgsType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
        } else {
            0
        }
        runCatching {
            ServiceCompat.startForeground(this, NOTIFICATION_ID, buildNotification("Starting Pezo Core..."), fgsType)
        }.onFailure {
            Log.w(TAG, "Unable to enter foreground: ${it.message}")
            stopSelf()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopCore()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
                return START_NOT_STICKY
            }
            ACTION_RESTART -> {
                stopCore()
                startSupervisor()
            }
            else -> {
                if (supervisorJob?.isActive != true) startSupervisor()
            }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        stopCore()
        serviceScope.cancel()
        super.onDestroy()
    }

    private fun startSupervisor() {
        supervisorJob?.cancel()
        supervisorJob = serviceScope.launch {
            var backoffMs = 1_500L
            while (isActive) {
                try {
                    val dataDir = prepareDirectories()
                    val binary = resolvePezoBinary(dataDir)
                    if (binary == null || !binary.isFile) {
                        _lastError.value = "Pezo Core binary unavailable on this ABI"
                        _isHealthy.value = false
                        updateNotification("Pezo Core binary missing")
                        return@launch
                    }

                    val pb = ProcessBuilder(binary.absolutePath, "serve", "--bind", "127.0.0.1:7420")
                        .directory(dataDir)
                        .redirectErrorStream(true)

                    val env = pb.environment()
                    env["PEZO_BIND_ADDR"] = "127.0.0.1:7420"
                    env["PEZO_DATA_DIR"] = dataDir.absolutePath
                    env["PEZO_DB_PATH"] = File(dataDir, "pezo_brain.db").absolutePath
                    env["PEZO_STATE_PATH"] = File(dataDir, "state.json").absolutePath
                    env["PEZO_WORKSPACE_DIR"] = File(dataDir, "workspace").absolutePath
                    env["PEZO_MCP_SANDBOX_ROOT"] = File(dataDir, "sandboxes").absolutePath
                    env["PEZO_TTS_DEFAULT_VOICE"] = "ar-EG-SalmaNeural"
                    val obscuraRunner = PezoObscuraInstaller.runnerFile(applicationContext)
                    if (obscuraRunner.isFile) {
                        env["PEZO_OBSCURA_BIN"] = obscuraRunner.absolutePath
                    }
                    env.putAll(PezoSecureKeyStore.exportEnvMap(applicationContext))

                    val proc = pb.start()
                    coreProcess = proc
                    _lastError.value = null
                    Log.i(TAG, "Started Pezo Core on 127.0.0.1:7420")

                    serviceScope.launch {
                        runCatching {
                            proc.inputStream.bufferedReader().forEachLine { line ->
                                Log.d(TAG, line.take(300))
                            }
                        }
                    }

                    var healthy = false
                    for (attempt in 1..25) {
                        if (!isActive || !proc.isAlive) break
                        if (PezoApiClient.health()) {
                            healthy = true
                            break
                        }
                        delay(300)
                    }

                    if (healthy) {
                        _isHealthy.value = true
                        backoffMs = 1_500L
                        updateNotification("Pezo Core running locally")
                        registerSafeLocalMcps()
                    }

                    val exitCode = proc.waitFor()
                    coreProcess = null
                    _isHealthy.value = false
                    Log.w(TAG, "Pezo Core exited with code $exitCode")
                } catch (e: Exception) {
                    _isHealthy.value = false
                    _lastError.value = e.message ?: e.javaClass.simpleName
                    Log.e(TAG, "Pezo Core error", e)
                }

                if (!isActive) break
                delay(backoffMs)
                backoffMs = (backoffMs * 2).coerceAtMost(30_000L)
            }
        }
    }

    private fun resolvePezoBinary(dataDir: File): File? {
        val binDir = File(dataDir, "bin").apply { mkdirs() }
        val target = File(binDir, "pezo_core")
        val stamp = File(binDir, "pezo_core.ver")
        val expectedStamp = "${BuildConfig.VERSION_CODE}:${BuildConfig.VERSION_NAME}"

        if (target.isFile && target.length() > 100_000 && stamp.isFile && runCatching { stamp.readText().trim() }.getOrNull() == expectedStamp) {
            target.setExecutable(true, false)
            target.setReadable(true, false)
            return target
        }

        val extracted = runCatching {
            val tmp = File(binDir, "pezo_core.tmp")
            assets.open("bin/pezo_core.xz").use { raw ->
                XZInputStream(BufferedInputStream(raw, 64 * 1024)).use { xz ->
                    FileOutputStream(tmp).use { out -> xz.copyTo(out) }
                }
            }
            tmp.setExecutable(true, false)
            tmp.setReadable(true, false)
            if (target.exists()) target.delete()
            if (!tmp.renameTo(target)) {
                tmp.copyTo(target, overwrite = true)
                tmp.delete()
            }
            target.setExecutable(true, false)
            target.setReadable(true, false)
            stamp.writeText(expectedStamp)
            target
        }.onFailure {
            Log.w(TAG, "Unable to extract assets/bin/pezo_core.xz: ${it.message}")
        }.getOrNull()

        if (extracted != null && extracted.isFile) return extracted

        val legacy = File(applicationInfo.nativeLibraryDir, "libpezo_core.so")
        return legacy.takeIf { it.isFile }
    }

    private fun stopCore() {
        supervisorJob?.cancel()
        supervisorJob = null
        coreProcess?.let { proc ->
            runCatching { proc.destroy() }
            runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && proc.isAlive) {
                    proc.destroyForcibly()
                }
            }
        }
        coreProcess = null
        _isHealthy.value = false
    }

    private fun prepareDirectories(): File {
        val dataDir = File(filesDir, "pezo").apply { mkdirs() }
        File(dataDir, "workspace").mkdirs()
        File(dataDir, "sandboxes").mkdirs()
        File(dataDir, "bin").mkdirs()
        extractCatalogIfMissing(dataDir)
        PezoObscuraInstaller.refreshStatus(applicationContext)
        return dataDir
    }

    private fun extractCatalogIfMissing(dataDir: File) {
        val target = File(dataDir, "registry/mcp_catalog.json")
        if (target.isFile && target.length() > 100) return
        runCatching {
            target.parentFile?.mkdirs()
            assets.open("pezo/mcp_catalog.json").use { input ->
                FileOutputStream(target).use { output -> input.copyTo(output) }
            }
        }.onFailure {
            Log.d(TAG, "No bundled mcp_catalog.json asset extracted: ${it.message}")
        }
    }

    private suspend fun registerSafeLocalMcps() {
        runCatching { AndroidLocalBridgeServer.instance.start(applicationContext) }
        var port = AndroidLocalBridgeServer.instance.boundPort
        for (attempt in 1..10) {
            if (port > 0) break
            delay(150)
            port = AndroidLocalBridgeServer.instance.boundPort
        }
        val deviceKey = runCatching { LocalServerAuth.key(applicationContext) }.getOrNull().orEmpty()
        if (port <= 0 || deviceKey.isBlank()) return
        val headersEnv = mapOf("MCP_HEADER_X_DEVICE_ID" to deviceKey)
        val locals = listOf(
            Triple("pezo_local_terminal", "Local Terminal MCP", "/terminal"),
            Triple("pezo_local_pet", "Pezo Mascot MCP", "/pet"),
            Triple("pezo_local_notes", "Local Notes MCP", "/notes"),
            Triple("pezo_local_theme", "Local Theme MCP", "/theme"),
            Triple("pezo_local_jarvis", "Jarvis Voice MCP", "/jarvis"),
        )
        for ((id, title, path) in locals) {
            PezoApiClient.registerCustomMcp(
                id = id,
                title = title,
                description = "Built-in loopback endpoint on 127.0.0.1:$port$path",
                remoteUrl = "http://127.0.0.1:$port$path",
                headersEnv = headersEnv,
                category = "local_bridge",
            )
        }
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val mgr = getSystemService(NotificationManager::class.java) ?: return
            if (mgr.getNotificationChannel(CHANNEL_ID) == null) {
                mgr.createNotificationChannel(
                    NotificationChannel(CHANNEL_ID, "Pezo Core", NotificationManager.IMPORTANCE_LOW).apply {
                        description = "Keeps the local Pezo AI engine active on 127.0.0.1:7420"
                        setShowBadge(false)
                    }
                )
            }
        }
    }

    private fun buildNotification(text: String): Notification =
        NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_notify_sync)
            .setContentTitle("Pezo Core")
            .setContentText(text)
            .setOngoing(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .build()

    private fun updateNotification(text: String) {
        runCatching {
            val mgr = getSystemService(NotificationManager::class.java) ?: return
            mgr.notify(NOTIFICATION_ID, buildNotification(text))
        }
    }

    companion object {
        private const val TAG = "PezoForegroundService"
        private const val CHANNEL_ID = "pezo_core_channel"
        private const val NOTIFICATION_ID = 7420
        private const val ACTION_START = "ai.pezodev.action.PEZO_START"
        private const val ACTION_RESTART = "ai.pezodev.action.PEZO_RESTART"
        private const val ACTION_STOP = "ai.pezodev.action.PEZO_STOP"

        private val _isHealthy = MutableStateFlow(false)
        val isHealthy: StateFlow<Boolean> = _isHealthy.asStateFlow()

        private val _lastError = MutableStateFlow<String?>(null)
        val lastError: StateFlow<String?> = _lastError.asStateFlow()

        fun start(context: Context) = send(context, ACTION_START)
        fun restart(context: Context) = send(context, ACTION_RESTART)
        fun stop(context: Context) = send(context, ACTION_STOP)

        private fun send(context: Context, action: String) {
            val intent = Intent(context.applicationContext, PezoForegroundService::class.java).setAction(action)
            runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && action != ACTION_STOP) {
                    context.applicationContext.startForegroundService(intent)
                } else {
                    context.applicationContext.startService(intent)
                }
            }.onFailure { Log.w(TAG, "Failed to send $action to PezoForegroundService: ${it.message}") }
        }
    }
}
