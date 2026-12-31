package ai.antigem.ui.settings

import ai.antigem.data.power.BatteryAccess
import ai.antigem.i18n.L
import ai.antigem.ui.settings.connections.ConnectionCard
import ai.antigem.ui.settings.search.SearchableSetting
import ai.antigem.ui.settings.search.searchDependency
import android.os.Build
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext

@Composable
internal fun ChildProcessHelp(open: (SettingsSection) -> Unit, x11: Boolean = false, enabled: Boolean = true) {
    val context = LocalContext.current
    val supported = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
    val t = L.settings.power
    val title = if (x11) L.settings.x11Desktop.ifTheDesktopClosesByItself else t.children
    val key = if (x11) "settings.x11Desktop.ifTheDesktopClosesByItself" else "settings.power.children"
    searchDependency(!supported, key, title) { it == "settings.power.openDeveloper" }
    ConnectionCard {
        SearchableSetting(
            SettingsSection.BATTERY,
            L.settings.power.children,
            hint = L.settings.power.childGuide,
            keywords = "phantom processes killed signal 9 terminal"
        ) {
            Text(title, style = MaterialTheme.typography.titleMedium)
        }
        if (!supported) {
            Hint(t.older)
            return@ConnectionCard
        }
        Hint(t.childGuide)
        SearchableSetting(
            SettingsSection.BATTERY,
            L.settings.power.openDeveloper,
            keywords = "disable child process restrictions developer options"
        ) {
            TextButton({ BatteryAccess.openDeveloperOptions(context) }, enabled = enabled) {
                Text(t.openDeveloper)
            }
        }
        Hint("Tip: From a computer run `adb shell device_config put activity_manager max_phantom_processes 2147483647` or enable \"Disable child process restrictions\" in Developer Options.")
    }
}
