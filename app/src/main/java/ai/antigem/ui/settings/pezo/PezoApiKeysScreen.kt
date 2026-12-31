package ai.antigem.ui.settings.pezo

import ai.antigem.data.pezo.PezoApiClient
import ai.antigem.data.pezo.PezoForegroundService
import ai.antigem.data.pezo.PezoObscuraInstaller
import ai.antigem.data.pezo.PezoSecureKeyStore
import ai.antigem.ui.settings.components.SettingsCardRow
import ai.antigem.ui.settings.components.SettingsGap
import ai.antigem.ui.settings.components.settingsScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Key
import androidx.compose.material.icons.outlined.Language
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

@Composable
internal fun PezoApiKeysScreen() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val healthy by PezoForegroundService.isHealthy.collectAsState()
    val coreError by PezoForegroundService.lastError.collectAsState()
    val obscuraState by PezoObscuraInstaller.state.collectAsState()

    val drafts = remember { mutableStateMapOf<String, String>() }
    val saved = remember { mutableStateMapOf<String, Boolean>() }
    val testStatus = remember { mutableStateMapOf<String, Pair<Boolean, String>>() }
    var customBaseUrl by remember { mutableStateOf(PezoSecureKeyStore.getCustomBaseUrl(context)) }
    var customModel by remember { mutableStateOf(PezoSecureKeyStore.getCustomModel(context)) }
    var statusMessage by remember { mutableStateOf<String?>(null) }
    var testingProvider by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(Unit) {
        PezoSecureKeyStore.PROVIDERS.forEach { meta ->
            saved[meta.envVar] = PezoSecureKeyStore.hasKey(context, meta.envVar)
        }
        PezoObscuraInstaller.refreshStatus(context)
    }

    Column(
        Modifier
            .fillMaxSize()
            .settingsScroll(rememberScrollState())
            .navigationBarsPadding()
            .imePadding()
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(SettingsGap),
    ) {
        SettingsCardRow {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Icon(Icons.Outlined.Key, null, tint = MaterialTheme.colorScheme.primary)
                    Text("Pezo Core Engine", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                }
                Text(
                    if (healthy) "Running locally on 127.0.0.1:7420 (MIT Rust Core)"
                    else coreError ?: "Starting or offline...",
                    style = MaterialTheme.typography.bodySmall,
                    color = if (healthy) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { PezoForegroundService.restart(context) }) {
                        Icon(Icons.Outlined.Refresh, null, Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Restart Core")
                    }
                    Button(onClick = {
                        scope.launch {
                            PezoSecureKeyStore.setCustomEndpoint(context, customBaseUrl, customModel)
                            val envMap = PezoSecureKeyStore.exportEnvMap(context)
                            PezoApiClient.syncKeysToCore(envMap)
                                .onSuccess { statusMessage = "Keys encrypted & synced to Pezo Core." }
                                .onFailure { statusMessage = "Saved locally; restart Core to apply (${it.message})." }
                        }
                    }) {
                        Text("Sync All Keys")
                    }
                }
                statusMessage?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }

        PezoSecureKeyStore.PROVIDERS.forEach { meta ->
            SettingsCardRow {
                Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Text(meta.displayName, Modifier.weight(1f), style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                        if (saved[meta.envVar] == true) {
                            Icon(Icons.Outlined.CheckCircle, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(4.dp))
                            Text("Encrypted", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
                        }
                    }
                    OutlinedTextField(
                        value = drafts[meta.envVar].orEmpty(),
                        onValueChange = { drafts[meta.envVar] = it },
                        modifier = Modifier.fillMaxWidth(),
                        label = { Text(meta.envVar) },
                        placeholder = { Text(if (saved[meta.envVar] == true) "Saved in Android Keystore (enter to replace)" else meta.hint) },
                        visualTransformation = PasswordVisualTransformation(),
                        singleLine = true,
                    )
                    if (meta.id == "custom") {
                        OutlinedTextField(
                            value = customBaseUrl,
                            onValueChange = { customBaseUrl = it },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text("CUSTOM_BASE_URL") },
                            placeholder = { Text("https://openrouter.ai/api/v1") },
                            singleLine = true,
                        )
                        OutlinedTextField(
                            value = customModel,
                            onValueChange = { customModel = it },
                            modifier = Modifier.fillMaxWidth(),
                            label = { Text("CUSTOM_MODEL") },
                            placeholder = { Text("gpt-4o-mini") },
                            singleLine = true,
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Button(onClick = {
                            val typed = drafts[meta.envVar].orEmpty().trim()
                            PezoSecureKeyStore.setKey(context, meta.envVar, typed)
                            if (meta.id == "custom") PezoSecureKeyStore.setCustomEndpoint(context, customBaseUrl, customModel)
                            saved[meta.envVar] = PezoSecureKeyStore.hasKey(context, meta.envVar)
                            drafts[meta.envVar] = ""
                            scope.launch {
                                val map = PezoSecureKeyStore.exportEnvMap(context)
                                PezoApiClient.syncKeysToCore(map)
                                    .onSuccess { statusMessage = "${meta.displayName} saved in Android Keystore & synced." }
                                    .onFailure { statusMessage = "${meta.displayName} saved locally (Core syncing)." }
                            }
                        }) {
                            Text(if (drafts[meta.envVar].isNullOrBlank() && saved[meta.envVar] == true) "Clear" else "Save")
                        }
                        OutlinedButton(
                            enabled = testingProvider == null && healthy,
                            onClick = {
                                testingProvider = meta.id
                                scope.launch {
                                    val overrideKey = drafts[meta.envVar]?.trim()?.takeIf { it.isNotEmpty() }
                                    PezoApiClient.testKeyConnection(meta.id, overrideKey)
                                        .onSuccess { res ->
                                            testStatus[meta.id] = res.ok to "${if (res.ok) "OK" else "Failed"} (${res.latencyMs}ms): ${res.message}"
                                        }
                                        .onFailure { err ->
                                            testStatus[meta.id] = false to (err.message ?: "Test failed")
                                        }
                                    testingProvider = null
                                }
                            },
                        ) {
                            if (testingProvider == meta.id) {
                                CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                                Spacer(Modifier.width(6.dp))
                            }
                            Text("Test Connection")
                        }
                    }
                    testStatus[meta.id]?.let { (ok, msg) ->
                        Text(
                            msg,
                            style = MaterialTheme.typography.bodySmall,
                            color = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
                        )
                    }
                }
            }
        }

        // Optional Obscura Web Fetcher (ARM64)
        SettingsCardRow {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Icon(Icons.Outlined.Language, null, tint = MaterialTheme.colorScheme.primary)
                    Text("Obscura Web Fetcher (Optional)", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                }
                Text(
                    "Low-RAM headless ARM64 web reader (v0.3.0, SHA-256 verified). Pezo automatically falls back to its built-in Rust HTML-to-Markdown fetcher when not installed.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                when (val s = obscuraState) {
                    is PezoObscuraInstaller.State.NotInstalled -> {
                        Button(onClick = {
                            scope.launch {
                                PezoObscuraInstaller.install(context).onSuccess {
                                    PezoForegroundService.restart(context)
                                }
                            }
                        }) {
                            Icon(Icons.Outlined.Download, null, Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Install Obscura (ARM64)")
                        }
                    }
                    is PezoObscuraInstaller.State.Downloading -> {
                        LinearProgressIndicator(progress = { s.progress.coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth())
                        Text(s.status, style = MaterialTheme.typography.bodySmall)
                    }
                    is PezoObscuraInstaller.State.Installed -> {
                        Text("Installed at ${s.runnerPath}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
                        TextButton(onClick = {
                            PezoObscuraInstaller.remove(context)
                            PezoForegroundService.restart(context)
                        }) {
                            Text("Remove Obscura", color = MaterialTheme.colorScheme.error)
                        }
                    }
                    is PezoObscuraInstaller.State.Error -> {
                        Text(s.message, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                        Button(onClick = { scope.launch { PezoObscuraInstaller.install(context) } }) {
                            Text("Retry Install")
                        }
                    }
                }
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}
