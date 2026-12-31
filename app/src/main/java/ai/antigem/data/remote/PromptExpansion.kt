package ai.antigem.data.remote

/**
 * Turns custom slash commands into instructions for the model when a message is sent.
 * Each expansion is wrapped in an `<antigem-expansion command="…">` block; [collapse] puts the command back for
 * display, so the chat shows what the user typed even after the history is reloaded from the backend.
 */
object PromptExpansion {
    private const val TAG = "antigem-expansion"
    private val TOKEN = Regex("(?<=^|\\s)/([A-Za-z0-9][A-Za-z0-9_-]{0,47})(?=\\s|$)")
    private val BLOCK = Regex("<$TAG command=\"([^\"]*)\">[\\s\\S]*?</$TAG>")

    /** The rest is the user's question, including any examples of other slash commands. */
    internal fun withGuide(text: String, guide: String): String {
        val start = text.indexOf('/')
        val end = start + 1 + AntiGemGuide.COMMAND.length
        return text.substring(0, start) + labeled(text.substring(start, end), guide) + text.substring(end)
    }

    /** Preview only the text portion of a draft. */
    internal fun commandPreview(template: String, args: String): String =
        if ("\$ARGUMENTS" in template) template.replace("\$ARGUMENTS", args)
        else listOf(template, args).filter { it.isNotBlank() }.joinToString(" ")

    fun expand(text: String, jarvis: Boolean = false): String {
        if (!text.contains('/')) return text
        val out = StringBuilder()
        var last = 0
        for (match in TOKEN.findAll(text)) {
            if (match.range.first < last) continue
            val token = match.groupValues[1]
            val command = CustomSlashCommands.find(token) ?: continue
            out.append(text, last, match.range.first)
            if (command.expansion.contains("\$ARGUMENTS")) {
                val args = text.substring(match.range.last + 1).trim()
                val body = commandPreview(command.expansion, args)
                out.append(block(if (args.isEmpty()) match.value else "${match.value} $args", body))
                return out.toString()
            }
            out.append(block(match.value, command.expansion))
            last = match.range.last + 1
        }
        if (last == 0) return text
        return out.append(text, last, text.length).toString()
    }

    /** Where [text] (as the user typed it) has a command that expands. For highlighting. */
    fun commandRanges(text: String): List<IntRange> {
        if (!text.contains('/')) return emptyList()
        if (AntiGemGuide.question(text) != null) {
            val start = text.indexOf('/')
            return listOf(start..start + AntiGemGuide.COMMAND.length)
        }
        return TOKEN.findAll(text).filter { match ->
            CustomSlashCommands.find(match.groupValues[1]) != null
        }.map { it.range }.toList()
    }

    fun collapse(text: String): String = ai.antigem.data.agent.PromptText.collapse(text)

    fun cleanTitle(title: String): String = ai.antigem.data.agent.PromptText.cleanTitle(title)

    private fun block(command: String, body: String) = "<$TAG command=\"${escape(command)}\">\n$body\n</$TAG>"

    /** Instructions for the model that the chat never shows. */
    fun hidden(body: String) = block("", body)

    internal fun replaceInHiddenPrefix(text: String, from: String, to: String): String {
        if (!text.startsWith("<$TAG command=\"\">")) return text
        val end = text.indexOf("</$TAG>")
        if (end < 0) return text
        return text.substring(0, end).replace(from, to) + text.substring(end)
    }

    fun labeled(label: String, body: String) = block(label, body.replace("</$TAG>", "</$TAG\u2060>"))

    fun pluginSuggestions(afterExt: String): List<SlashCommandItem> = emptyList()

    /** The user's custom commands, shown in the normal `/` list. */
    fun baseSlashItems(atStart: Boolean = true): List<SlashCommandItem> = buildList {
        if (atStart && CustomSlashCommands.find(AntiGemGuide.COMMAND) == null) {
            add(SlashCommandItem(AntiGemGuide.COMMAND, "/antigem", ai.antigem.i18n.L.chat.appGuide.description,
                "skill", argumentHint = ai.antigem.i18n.L.chat.appGuide.question, pinned = true))
        }
        addAll(CustomSlashCommands.slashItems())
    }

    private fun escape(value: String) = ai.antigem.data.agent.PromptText.escape(value)
}
