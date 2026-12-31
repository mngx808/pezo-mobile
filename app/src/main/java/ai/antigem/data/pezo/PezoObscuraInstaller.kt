package ai.antigem.data.pezo

import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.BufferedInputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import java.util.zip.GZIPInputStream

/**
 * Optional on-demand installer for Obscura (Apache-2.0 headless Rust web fetcher, ARM64 no-render).
 * Verifies SHA-256 against upstream SHA256SUMS and writes an `obscura-runner` wrapper that uses
 * bundled `glibc-min-arm64` when present, falling back seamlessly to pezo-core's native Rust WebFetcher.
 */
object PezoObscuraInstaller {
    private const val RELEASE_BASE = "https://github.com/h4ckf0r0day/obscura/releases/download/v0.3.0"
    private const val ARCHIVE_NAME = "obscura-aarch64-linux-no-render.tar.gz"

    sealed interface State {
        data object NotInstalled : State
        data class Downloading(val progress: Float, val status: String) : State
        data class Installed(val runnerPath: String) : State
        data class Error(val message: String) : State
    }

    private val _state = MutableStateFlow<State>(State.NotInstalled)
    val state: StateFlow<State> = _state.asStateFlow()

    private val http: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(120, TimeUnit.SECONDS)
            .followRedirects(true)
            .build()
    }

    fun binDir(context: Context): File = File(context.filesDir, "pezo/bin").apply { mkdirs() }
    fun runnerFile(context: Context): File = File(binDir(context), "obscura-runner")
    fun binaryFile(context: Context): File = File(binDir(context), "obscura")

    fun refreshStatus(context: Context) {
        val runner = runnerFile(context)
        val bin = binaryFile(context)
        _state.value = if (runner.isFile && bin.isFile) {
            State.Installed(runner.absolutePath)
        } else {
            State.NotInstalled
        }
    }

    suspend fun install(context: Context): Result<File> = withContext(Dispatchers.IO) {
        runCatching {
            _state.value = State.Downloading(0.05f, "Fetching SHA256SUMS...")
            val expectedHash = fetchExpectedSha256()
            val dir = binDir(context)
            val tmpArchive = File(dir, "$ARCHIVE_NAME.tmp")

            _state.value = State.Downloading(0.15f, "Downloading Obscura ARM64...")
            val req = Request.Builder().url("$RELEASE_BASE/$ARCHIVE_NAME").get().build()
            http.newCall(req).execute().use { resp ->
                if (!resp.isSuccessful) error("Download failed: HTTP ${resp.code}")
                val body = resp.body ?: error("Empty response body")
                val total = body.contentLength()
                var readTotal = 0L
                val md = MessageDigest.getInstance("SHA-256")
                body.byteStream().use { input ->
                    FileOutputStream(tmpArchive).use { output ->
                        val buf = ByteArray(64 * 1024)
                        while (true) {
                            val n = input.read(buf)
                            if (n <= 0) break
                            output.write(buf, 0, n)
                            md.update(buf, 0, n)
                            readTotal += n
                            if (total > 0) {
                                val pct = 0.15f + 0.65f * (readTotal.toFloat() / total.toFloat()).coerceIn(0f, 1f)
                                _state.value = State.Downloading(pct, "Downloading Obscura ARM64...")
                            }
                        }
                    }
                }
                val actualHash = md.digest().joinToString("") { "%02x".format(it) }
                if (!actualHash.equals(expectedHash, ignoreCase = true)) {
                    tmpArchive.delete()
                    error("SHA-256 verification failed for $ARCHIVE_NAME")
                }
            }

            _state.value = State.Downloading(0.85f, "Extracting Obscura binary...")
            val outBin = binaryFile(context)
            extractObscuraFromTarGz(tmpArchive, outBin)
            tmpArchive.delete()
            outBin.setExecutable(true, true)

            val runner = writeRunnerScript(context, outBin)
            _state.value = State.Installed(runner.absolutePath)
            runner
        }.onFailure { err ->
            _state.value = State.Error(err.message ?: "Obscura install failed")
        }
    }

    fun remove(context: Context) {
        binaryFile(context).delete()
        runnerFile(context).delete()
        _state.value = State.NotInstalled
    }

    private fun fetchExpectedSha256(): String {
        val req = Request.Builder().url("$RELEASE_BASE/SHA256SUMS").get().build()
        http.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) error("Failed to fetch SHA256SUMS: HTTP ${resp.code}")
            val text = resp.body?.string().orEmpty()
            val line = text.lineSequence().firstOrNull { it.contains(ARCHIVE_NAME) }
                ?: error("Checksum for $ARCHIVE_NAME not found in SHA256SUMS")
            return line.trim().substringBefore(' ').substringBefore('\t')
        }
    }

    private fun writeRunnerScript(context: Context, binary: File): File {
        val runner = runnerFile(context)
        val termuxPrefix = File(context.filesDir, "usr")
        val glibcLd = listOf(
            File(termuxPrefix, "glibc/lib/ld-linux-aarch64.so.1"),
            File(context.applicationInfo.nativeLibraryDir, "libld_linux_aarch64.so"),
        ).firstOrNull { it.isFile }
        val script = if (glibcLd != null) {
            """#!/system/bin/sh
export LD_LIBRARY_PATH="${glibcLd.parentFile?.absolutePath}:${'$'}LD_LIBRARY_PATH"
exec "${glibcLd.absolutePath}" "${binary.absolutePath}" "${'$'}@"
"""
        } else {
            """#!/system/bin/sh
exec "${binary.absolutePath}" "${'$'}@"
"""
        }
        runner.writeText(script)
        runner.setExecutable(true, true)
        return runner
    }

    /** Minimal pure-JVM tar.gz extractor that locates and extracts the `obscura` executable. */
    private fun extractObscuraFromTarGz(archive: File, dest: File) {
        GZIPInputStream(BufferedInputStream(FileInputStream(archive))).use { gis ->
            val header = ByteArray(512)
            var found = false
            while (true) {
                val read = readFully(gis, header)
                if (read < 512) break
                if (header.all { it == 0.toByte() }) break
                val name = header.decodeToString(0, 100).trimEnd('\u0000').trim()
                val sizeStr = header.decodeToString(124, 136).trimEnd('\u0000', ' ')
                val size = sizeStr.toLongOrNull(8) ?: 0L
                val typeFlag = header[156].toInt().toChar()
                val isObscura = (typeFlag == '0' || typeFlag == '\u0000') &&
                    (name == "obscura" || name.endsWith("/obscura"))
                if (isObscura && size > 0) {
                    FileOutputStream(dest).use { out ->
                        copyExact(gis, out, size)
                    }
                    found = true
                    break
                } else {
                    skipExact(gis, size)
                }
                val rem = (512 - (size % 512)) % 512
                if (rem > 0) skipExact(gis, rem)
            }
            if (!found) error("`obscura` executable not found inside $ARCHIVE_NAME")
        }
    }

    private fun readFully(input: GZIPInputStream, buf: ByteArray): Int {
        var total = 0
        while (total < buf.size) {
            val n = input.read(buf, total, buf.size - total)
            if (n <= 0) break
            total += n
        }
        return total
    }

    private fun copyExact(input: GZIPInputStream, output: FileOutputStream, length: Long) {
        val buf = ByteArray(32 * 1024)
        var left = length
        while (left > 0) {
            val n = input.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
            if (n <= 0) error("Unexpected EOF while extracting Obscura")
            output.write(buf, 0, n)
            left -= n
        }
    }

    private fun skipExact(input: GZIPInputStream, length: Long) {
        val buf = ByteArray(16 * 1024)
        var left = length
        while (left > 0) {
            val n = input.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
            if (n <= 0) break
            left -= n
        }
    }
}
