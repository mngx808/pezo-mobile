package ai.antigem.ui.settings

import ai.antigem.i18n.L
import ai.antigem.ui.settings.SettingsSection.APP_RESET
import ai.antigem.ui.settings.SettingsSection.BACKUPS
import ai.antigem.ui.settings.SettingsSection.FILE_PICKER
import ai.antigem.ui.settings.SettingsSection.PROJECT_CHECKPOINTS
import ai.antigem.ui.settings.components.SettingsRowGroup
import ai.antigem.ui.settings.components.SettingsRowItem
import ai.antigem.ui.settings.connections.ConnectionCard
import ai.antigem.ui.settings.connections.ConnectionColumn
import ai.antigem.ui.settings.home.DirectoryLinks
import ai.antigem.ui.settings.navigation.SettingsAvailability
import ai.antigem.ui.settings.search.SearchableSetting
import ai.antigem.ui.settings.search.searchableSetting
import android.content.Intent
import android.widget.Toast
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.DataUsage
import androidx.compose.material.icons.outlined.DeleteOutline
import androidx.compose.material.icons.outlined.FolderShared
import androidx.compose.material.icons.outlined.History
import androidx.compose.material.icons.outlined.Inventory2
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect

@Composable
internal fun DataRecovery(access: SettingsAvailability, open: (SettingsSection) -> Unit) {
    val context = LocalContext.current
    val termux = ai.antigem.data.local.LocalEnvironmentManager.isTermuxInstalled(context)
    var analyzer by remember { mutableStateOf(false) }
    val links = buildList {
        if (access.allows(BACKUPS) && termux) add(BACKUPS to Icons.Outlined.Inventory2)
        add(PROJECT_CHECKPOINTS to Icons.Outlined.History)
        add(FILE_PICKER to Icons.Outlined.FolderShared)
    }
    ConnectionColumn {
        DirectoryLinks(*links.toTypedArray(), open = open)
        SearchableSetting(SettingsSection.DATA_RECOVERY, L.storage.title, hint = L.storage.local,
            keywords = "disk space large files videos sd card cleanup recycle bin termux") {
            SettingsRowGroup(listOf(SettingsRowItem(Icons.Outlined.DataUsage, MaterialTheme.colorScheme.onSurface,
                L.storage.title) { analyzer = true }))
        }
        StorageAction()
        if (access.allows(APP_RESET) && termux) {
            DirectoryLinks(APP_RESET to Icons.Outlined.DeleteOutline, open = open)
        }
    }
    if (analyzer) ai.antigem.ui.files.StorageAnalyzer { analyzer = false }
}

@Composable
private fun StorageAction() {
    val context = LocalContext.current
    var enabled by remember { mutableStateOf(ManageSpaceActivity.isShieldEnabled(context)) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { enabled = ManageSpaceActivity.isShieldEnabled(context) }
    ConnectionCard {
        TextButton(onClick = {
            runCatching { context.startActivity(Intent(context, ManageSpaceActivity::class.java)) }
                .onFailure { Toast.makeText(context, L.settings.dialog.couldNotOpenSpaceManagerMessage(it.message), Toast.LENGTH_LONG).show() }
        }, enabled = enabled, modifier = Modifier.searchableSetting(SettingsSection.DATA_RECOVERY,
            L.settings.systemPages.storage, keywords = "cache footprint disk space")) { Text(L.settings.systemPages.storage) }
        if (!enabled) Text(L.settings.systemPages.shieldRequired)
    }
}
