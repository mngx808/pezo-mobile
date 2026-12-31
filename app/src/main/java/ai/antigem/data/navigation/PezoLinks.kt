package ai.antigem.data.navigation

import ai.antigem.MainActivity
import ai.antigem.domain.model.AgentKind
import android.content.Context
import android.content.Intent
import android.net.Uri

/**
 * Minimal in-app deep link and agent label helpers replacing deleted homescreen/widget utilities.
 */
object PezoLinks {
    enum class Page(val slug: String) {
        CHAT("chat"),
        TERMINAL("terminal"),
        FILES("files"),
        SETTINGS("settings"),
        NEW_CHAT("new_chat")
    }

    sealed class Target {
        data class Chat(val agent: AgentKind, val conversationId: String) : Target()
        data class TeamChat(val chatId: String) : Target()
        data object TeamNeeds : Target()
        data class OpenPage(val page: Page) : Target()
        data class NewChat(val agent: AgentKind) : Target()
        data class Quick(val kind: String, val id: String) : Target()
    }

    fun agentLabel(agent: AgentKind): String = when (agent) {
        AgentKind.AGY -> "Antigravity"
        AgentKind.CLAUDE -> "Claude Code"
        AgentKind.OPENCODE -> "OpenCode"
        AgentKind.CODEX -> "Codex"
        AgentKind.DSH -> "DSH"
        else -> agent.name.lowercase().replaceFirstChar { it.uppercase() }
    }

    fun uri(target: Target): Uri = when (target) {
        is Target.Chat -> Uri.Builder().scheme("antigem").authority("chat")
            .appendQueryParameter("agent", target.agent.name)
            .appendQueryParameter("id", target.conversationId)
            .build()
        is Target.TeamChat -> Uri.Builder().scheme("antigem").authority("team")
            .appendQueryParameter("chat", target.chatId)
            .build()
        is Target.TeamNeeds -> Uri.Builder().scheme("antigem").authority("team")
            .appendQueryParameter("view", "needs")
            .build()
        is Target.OpenPage -> Uri.Builder().scheme("antigem").authority("page")
            .appendQueryParameter("name", target.page.slug)
            .build()
        is Target.NewChat -> Uri.Builder().scheme("antigem").authority("new")
            .appendQueryParameter("agent", target.agent.name)
            .build()
        is Target.Quick -> Uri.Builder().scheme("antigem").authority("quick")
            .appendQueryParameter("kind", target.kind)
            .appendQueryParameter("id", target.id)
            .build()
    }

    fun intent(context: Context, target: Target): Intent =
        Intent(context, MainActivity::class.java).apply {
            action = Intent.ACTION_VIEW
            data = uri(target)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
}
