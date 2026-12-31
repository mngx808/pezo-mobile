package ai.antigem.ui.settings.pezo

import ai.antigem.data.local.LocalEnvironmentManager
import ai.antigem.data.local.LocalServerManager
import ai.antigem.data.pezo.PezoThermalPrefs
import ai.antigem.domain.model.AgentKind
import ai.antigem.data.remote.BridgeInfo
import ai.antigem.ui.chat.ChatViewModel
import ai.antigem.ui.settings.LocalToolsInstallDialog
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
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Memory
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Terminal
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/**
 * Phase 3 modular on-demand Linux / CLI Agents screen + Pezo Thermal & RAM Guard.
 * Keeps Termux (~35 MB + glibc-min-arm64) and heavy CLI agents 100% opt-in.
 */
@Composable
internal fun PezoCliAgentsScreen(vm: ChatViewModel) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val enabledAgents by vm.enabledAgents.collectAsState()
    val thermalOn by PezoThermalPrefs.enabled.collectAsState()
    val idleMins by PezoThermalPrefs.idleTimeoutMins.collectAsState()

    var termuxInstalled by remember { mutableStateOf(LocalEnvironmentManager.isTermuxInstalled(context)) }
    var showInstaller by remember { mutableStateOf(false) }
    var statusMessage by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(Unit) {
        PezoThermalPrefs.init(context)
        termuxInstalled = LocalEnvironmentManager.isTermuxInstalled(context)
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
        // Optional Termux base (~35 MB + glibc-min-arm64)
        SettingsCardRow {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Icon(Icons.Outlined.Terminal, null, tint = MaterialTheme.colorScheme.primary)
                    Text("Optional Termux Linux Base", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                }
                val bridgeStatus by LocalServerManager.status.collectAsState()
                Text(
                    if (termuxInstalled) "Installed — Local Server: ${bridgeStatus.javaClass.simpleName} (127.0.0.1:1236)"
                    else "Not installed. Install Linux Environment (~381 MB) to run Antigravity, OpenCode, Claude Code, Codex, Terminal, IDE, and Files.",
                    style = MaterialTheme.typography.bodySmall,
                    color = if (termuxInstalled) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (!termuxInstalled) {
                        Button(onClick = { showInstaller = true }) {
                            Icon(Icons.Outlined.Download, null, Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Install Linux Environment")
                        }
                    } else {
                        Button(onClick = {
                            LocalServerManager.restartServer(context)
                            statusMessage = "Starting local server on 127.0.0.1:1236..."
                        }) {
                            Icon(Icons.Outlined.Refresh, null, Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Start / Restart Server")
                        }
                        OutlinedButton(onClick = {
                            LocalEnvironmentManager.launchReset(context.applicationContext) {
                                termuxInstalled = false
                                scope.launch { vm.authPreferences.setLocalToolsInstalled(false) }
                            }
                            statusMessage = "Removing Linux environment..."
                        }) {
                            Icon(Icons.Outlined.DeleteOutline, null, Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Remove")
                        }
                    }
                    TextButton(onClick = { termuxInstalled = LocalEnvironmentManager.isTermuxInstalled(context) }) {
                        Text("Refresh")
                    }
                }
                statusMessage?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }

        // Pezo Thermal / RAM Guard
        SettingsCardRow {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Outlined.Memory, null, tint = MaterialTheme.colorScheme.primary)
                    Spacer(Modifier.width(8.dp))
                    Text("Thermal & RAM Guard", Modifier.weight(1f), style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Switch(
                        checked = thermalOn,
                        onCheckedChange = { PezoThermalPrefs.setEnabled(context, it) },
                    )
                }
                Text(
                    "Runs at most 1 active heavy CLI agent at a time and automatically stops idle CLI processes while keeping active turns alive.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    "Auto-stop idle CLI agents after: $idleMins min",
                    style = MaterialTheme.typography.labelMedium,
                )
                Slider(
                    value = idleMins.toFloat(),
                    onValueChange = { PezoThermalPrefs.setIdleTimeoutMins(context, it.roundToInt()) },
                    valueRange = PezoThermalPrefs.MIN_IDLE_MINS.toFloat()..PezoThermalPrefs.MAX_IDLE_MINS.toFloat(),
                    steps = (PezoThermalPrefs.MAX_IDLE_MINS - PezoThermalPrefs.MIN_IDLE_MINS) - 1,
                    enabled = thermalOn,
                )
                OutlinedButton(
                    enabled = termuxInstalled,
                    onClick = {
                        LocalServerManager.startServer(context, forceRestart = true)
                        statusMessage = "Restarting bridge with Thermal Guard ($idleMins min)..."
                    },
                ) {
                    Icon(Icons.Outlined.Refresh, null, Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Apply & Restart Bridge")
                }
            }
        }

        // Per-agent modular Install / Uninstall controls
        Text("Optional CLI Coding Agents", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)

        ModularAgentCard(
            title = "OpenCode",
            description = "Open-source terminal coding agent (on-demand install).",
            enabled = AgentKind.OPENCODE in enabledAgents,
            termuxInstalled = termuxInstalled,
            onToggle = { on -> vm.applyAgents(if (on) enabledAgents + AgentKind.OPENCODE else (enabledAgents - AgentKind.OPENCODE).ifEmpty { setOf(AgentKind.LOCAL) }) },
            onInstall = {
                scope.launch {
                    vm.openCodeBackend.startCliJob("install")
                    statusMessage = "Started OpenCode install job."
                }
            },
            onUninstall = {
                scope.launch {
                    vm.openCodeBackend.startCliJob("uninstall", deleteData = false)
                    statusMessage = "Started OpenCode uninstall job."
                }
            },
        )

        ModularAgentCard(
            title = "Antigravity (agy)",
            description = "Google Antigravity CLI with forced --no-telemetry.",
            enabled = AgentKind.AGY in enabledAgents,
            termuxInstalled = termuxInstalled,
            onToggle = { on -> vm.applyAgents(if (on) enabledAgents + AgentKind.AGY else (enabledAgents - AgentKind.AGY).ifEmpty { setOf(AgentKind.LOCAL) }) },
            onInstall = {
                BridgeInfo.installAgy()
                statusMessage = "Started agy install job."
            },
            onUninstall = {
                BridgeInfo.uninstallAgy(deleteData = false)
                statusMessage = "Started agy uninstall job."
            },
        )

        ModularAgentCard(
            title = "Claude Code",
            description = "Anthropic Claude Code CLI agent (on-demand install).",
            enabled = AgentKind.CLAUDE in enabledAgents,
            termuxInstalled = termuxInstalled,
            onToggle = { on -> vm.applyAgents(if (on) enabledAgents + AgentKind.CLAUDE else (enabledAgents - AgentKind.CLAUDE).ifEmpty { setOf(AgentKind.LOCAL) }) },
            onInstall = {
                vm.claudeConfig.startCliJob("install")
                statusMessage = "Started Claude Code install job."
            },
            onUninstall = {
                vm.claudeConfig.startCliJob("uninstall", deleteData = false)
                statusMessage = "Started Claude Code uninstall job."
            },
        )

        ModularAgentCard(
            title = "Codex",
            description = "OpenAI Codex CLI agent (on-demand install).",
            enabled = AgentKind.CODEX in enabledAgents,
            termuxInstalled = termuxInstalled,
            onToggle = { on -> vm.applyAgents(if (on) enabledAgents + AgentKind.CODEX else (enabledAgents - AgentKind.CODEX).ifEmpty { setOf(AgentKind.LOCAL) }) },
            onInstall = {
                scope.launch {
                    vm.codexBackend.startCliJob("install")
                    statusMessage = "Started Codex install job."
                }
            },
            onUninstall = {
                scope.launch {
                    vm.codexBackend.startCliJob("uninstall", deleteData = false)
                    statusMessage = "Started Codex uninstall job."
                }
            },
        )

        Spacer(Modifier.height(24.dp))
    }

    if (showInstaller) {
        LocalToolsInstallDialog(
            authPreferences = vm.authPreferences,
            fromSettings = true,
            onDismiss = {
                showInstaller = false
                termuxInstalled = LocalEnvironmentManager.isTermuxInstalled(context)
                if (termuxInstalled) {
                    LocalServerManager.startServer(context, forceRestart = false)
                    statusMessage = "Linux environment installed — starting local server on 127.0.0.1:1236..."
                }
            },
        )
    }
}

@Composable
private fun ModularAgentCard(
    title: String,
    description: String,
    enabled: Boolean,
    termuxInstalled: Boolean,
    onToggle: (Boolean) -> Unit,
    onInstall: () -> Unit,
    onUninstall: () -> Unit,
) {
    SettingsCardRow {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text(title, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                    Text(description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Switch(checked = enabled, onCheckedChange = onToggle)
            }
            if (!termuxInstalled) {
                Text("Install Termux base above to manage this CLI binary.", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = onInstall, enabled = termuxInstalled) { Text("Install") }
                OutlinedButton(onClick = onUninstall, enabled = termuxInstalled) { Text("Uninstall") }
            }
        }
    }
}
