package ai.antigem.data.remote

import android.content.Context
import androidx.compose.runtime.mutableStateListOf
import org.json.JSONArray
import org.json.JSONObject

/**
 * A slash command the user defines in Settings → Slash Commands. Sending `/name args` sends [expansion]
 * instead, with `$ARGUMENTS` replaced by what follows the command; the chat still shows `/name args`.
 * [pluginId]/[skill] optionally attach a custom AntiGem plugin (and one of its skills) like `/plu:` does.
 */
data class CustomSlashCommand(
    val name: String,
    val description: String = "",
    val expansion: String = "",
    val pluginId: String = "",
    val skill: String = ""
)

object CustomSlashCommands {
    private const val PREFS = "custom_slash_commands"
    private const val KEY = "commands"
    /** Names of built-in commands already offered once, so a deleted one doesn't come back; new built-ins still do. */
    private const val SEEDED = "seeded_defaults"
    val NAME = Regex("[A-Za-z0-9][A-Za-z0-9_-]{0,47}")

    /** Built-in commands, added once and then edited or deleted like the user's own. */
    val DEFAULTS = listOf(
        CustomSlashCommand(
            name = "mini_app",
            description = "Build a mini app (an app inside Pezo) with the Mini App Developer MCP",
            expansion = """
                The user wants a mini app: a small app that runs inside Pezo (HTML/CSS/JS with the local native SDK for storage, files, network, notifications and more). What it should do: ${'$'}ARGUMENTS
                If that is empty or unclear, first ask what the app should do, then continue.

                1. Check that you have the Mini App Developer MCP: its tools start with miniapp_ (server mini_app_developer_mcp). If you don't have them, stop and tell the user to open this agent's MCP settings, add the "Mini App Developer" preset, then reload tools or start a new chat and send this command again.
                2. Read the guide first with miniapp_guide: README, getting-started, manifest, permissions, and the API pages for what the app uses (api-reference lists everything). Use only documented APIs; ask for the fewest permissions.
                3. Create it with miniapp_create, write the files with miniapp_write_files (a real square icon.png too), and run miniapp_validate until it has no errors.
                4. Run it with miniapp_open. Check it with miniapp_screenshot, miniapp_console and miniapp_eval; fix and repeat. If a permission prompt is on screen, ask the user to answer it.
                5. Finish with what the app does, its permissions, what you tested, and where it is (Mini Apps in the chat drawer).
            """.trimIndent()
        ),
        CustomSlashCommand(
            name = "playground",
            description = "Build a live, interactive web page (HTML/CSS/JS) that runs right in the chat",
            expansion = """
                Build a live, interactive web page that runs right here in the chat: ${'$'}ARGUMENTS
                If that is empty or unclear, first ask what it should be (a game, a visual demo, a tool, a UI mock-up …), then continue.

                How the chat runs it:
                - One small page: a single ```html_app block with the whole document (CSS in <style>, JS in <script>).
                - Bigger: split it into files. Name each block after its language: ```html_app:index.html first, then ```css:css/style.css, ```js:js/main.js, ```json:data/levels.json … (more pages: ```html_app:about.html).
                - A real project on disk: write them into a folder of its own, then show a ```html_app block that holds only the absolute path of its .html file.
                - Make it mobile-first, responsive, touch-friendly (tap targets >= 40 px), dark/light readable, complete with no TODOs.
            """.trimIndent()
        )
    )

    val commands = mutableStateListOf<CustomSlashCommand>()
    private var appContext: Context? = null

    fun init(context: Context) {
        if (appContext != null) return
        appContext = context.applicationContext
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        prefs.getString(KEY, null)?.let { stored ->
            runCatching {
                val array = JSONArray(stored)
                commands.addAll((0 until array.length()).map { i ->
                    array.getJSONObject(i).let {
                        CustomSlashCommand(it.getString("name"), it.optString("description"), it.optString("expansion"), it.optString("pluginId"), it.optString("skill"))
                    }
                })
            }
        }
        val seeded = prefs.getStringSet(SEEDED, emptySet()).orEmpty()
        val fresh = DEFAULTS.filter { it.name !in seeded }
        if (fresh.isEmpty()) return
        fresh.filter { d -> commands.none { it.name.equals(d.name, ignoreCase = true) } }.forEach { commands.add(it) }
        prefs.edit().putStringSet(SEEDED, seeded + fresh.map { it.name }).apply()
        persist()
    }

    fun isDefault(name: String) = DEFAULTS.any { it.name.equals(name, ignoreCase = true) }

    /** Brings back deleted built-in commands and resets edited ones; the user's own commands are untouched. */
    fun restoreDefaults() {
        for (d in DEFAULTS) {
            val index = commands.indexOfFirst { it.name.equals(d.name, ignoreCase = true) }
            if (index >= 0) commands[index] = d else commands.add(d)
        }
        persist()
    }

    /** Adds [command], or replaces the one named [previousName]. Throws with a readable message if invalid. */
    fun save(command: CustomSlashCommand, previousName: String? = null) {
        require(NAME.matches(command.name)) { ai.antigem.i18n.L.settings.alpha.badCommand }
        require(!command.name.equals("plu", ignoreCase = true)) { ai.antigem.i18n.L.settings.alpha.reserved }
        require(!command.name.equals(AntiGemGuide.COMMAND, ignoreCase = true) || command.name.equals(previousName, ignoreCase = true)) {
            ai.antigem.i18n.L.chat.appGuide.reserved
        }
        require(commands.none { it.name.equals(command.name, ignoreCase = true) && !it.name.equals(previousName, ignoreCase = true) }) { ai.antigem.i18n.L.settings.alpha.exists(command.name) }
        require(command.expansion.isNotBlank() || command.pluginId.isNotBlank()) { ai.antigem.i18n.L.settings.alpha.emptyCommand }
        val index = commands.indexOfFirst { it.name.equals(previousName, ignoreCase = true) }
        if (index >= 0) commands[index] = command else commands.add(command)
        persist()
    }

    fun delete(name: String) {
        commands.removeAll { it.name == name }
        persist()
    }

    fun find(name: String): CustomSlashCommand? = commands.firstOrNull { it.name.equals(name, ignoreCase = true) }

    fun slashItems(): List<SlashCommandItem> = commands.map {
        SlashCommandItem(it.name, "/${it.name}", it.description.ifBlank { it.expansion.lineSequence().firstOrNull().orEmpty().take(80) }, "custom",
            argumentHint = if (it.expansion.contains("\$ARGUMENTS")) "arguments" else "")
    }

    private fun persist() {
        val context = appContext ?: return
        val array = JSONArray(commands.map {
            JSONObject().put("name", it.name).put("description", it.description).put("expansion", it.expansion).put("pluginId", it.pluginId).put("skill", it.skill)
        })
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY, array.toString()).apply()
    }
}
