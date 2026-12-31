package ai.antigem.ui.settings.pezo

import ai.antigem.data.pezo.PezoApiClient
import ai.antigem.data.pezo.PezoMcpEntry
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
import androidx.compose.material.icons.outlined.Hub
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.Sync
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

@Composable
internal fun PezoMcpStoreScreen() {
    val scope = rememberCoroutineScope()
    var query by remember { mutableStateOf("") }
    var items by remember { mutableStateOf<List<PezoMcpEntry>>(emptyList()) }
    var loading by remember { mutableStateOf(true) }
    var syncing by remember { mutableStateOf(false) }
    var status by remember { mutableStateOf<String?>(null) }

    fun reload(q: String = query) {
        scope.launch {
            loading = true
            PezoApiClient.searchMcpCatalog(q, limit = 120)
                .onSuccess { items = it; status = null }
                .onFailure { status = it.message ?: "Pezo Core offline" }
            loading = false
        }
    }

    LaunchedEffect(Unit) { reload("") }

    val localBridges = items.filter { it.category == "local_bridge" }
    val storeItems = items.filter { it.category != "local_bridge" }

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
                    Icon(Icons.Outlined.Hub, null, tint = MaterialTheme.colorScheme.primary)
                    Text("Pezo MCP Hub", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                }
                Text(
                    "Browse Pezo's curated ~100 MCP catalog, sync from the public GitHub MCP registry, and manage safe loopback device MCPs (/terminal, /pet, /notes, /theme, /jarvis).",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = query,
                    onValueChange = {
                        query = it
                        reload(it)
                    },
                    modifier = Modifier.fillMaxWidth(),
                    leadingIcon = { Icon(Icons.Outlined.Search, null) },
                    label = { Text("Search MCP servers") },
                    singleLine = true,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(enabled = !syncing, onClick = {
                        syncing = true
                        scope.launch {
                            PezoApiClient.syncMcpCatalog(200)
                                .onSuccess {
                                    status = "Registry synced."
                                    reload(query)
                                }
                                .onFailure { status = "Sync failed: ${it.message}" }
                            syncing = false
                        }
                    }) {
                        if (syncing) {
                            CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp)
                            Spacer(Modifier.width(6.dp))
                        } else {
                            Icon(Icons.Outlined.Sync, null, Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                        }
                        Text("Sync Registry")
                    }
                    OutlinedButton(onClick = { reload(query) }) { Text("Refresh") }
                }
                status?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }

        if (loading) {
            Row(Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.Center) {
                CircularProgressIndicator()
            }
        }

        if (localBridges.isNotEmpty()) {
            Text("Built-in Local MCPs (127.0.0.1)", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
            localBridges.forEach { entry ->
                McpEntryCard(entry) { enabled ->
                    scope.launch {
                        PezoApiClient.toggleMcp(entry.id, enabled)
                            .onSuccess { reload(query) }
                            .onFailure { status = it.message }
                    }
                }
            }
        }

        Text(
            "Curated & Registry MCP Store (${storeItems.size})",
            style = MaterialTheme.typography.labelLarge,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        storeItems.forEach { entry ->
            McpEntryCard(entry) { enabled ->
                scope.launch {
                    PezoApiClient.toggleMcp(entry.id, enabled)
                        .onSuccess { reload(query) }
                        .onFailure { status = it.message }
                }
            }
        }
        Spacer(Modifier.height(24.dp))
    }
}

@Composable
private fun McpEntryCard(entry: PezoMcpEntry, onToggle: (Boolean) -> Unit) {
    SettingsCardRow {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(entry.title, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(
                    "${entry.category} • ${entry.transport}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.primary,
                )
                if (entry.description.isNotBlank()) {
                    Text(
                        entry.description,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Switch(checked = entry.enabled, onCheckedChange = onToggle)
        }
    }
}
