package ai.antigem.data.agent

import ai.antigem.data.agent.queue.PendingMessage
import ai.antigem.data.agent.queue.QueueDelivery
import ai.antigem.data.agent.queue.QueueTurn
import ai.antigem.domain.model.AgentKind
import ai.antigem.domain.model.ChatMessage
import ai.antigem.domain.model.Conversation
import ai.antigem.domain.model.AiModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class RetiredLocalState(val label: String = "Unavailable") {
    UNAVAILABLE("Unavailable"),
    NO_RUNTIME("No runtime"),
    NO_MODEL("No model"),
    OFFLINE("Offline"),
    CHECKING("Checking"),
    READY("Ready")
}

/**
 * Placeholder for the removed LiteRT-LM on-device backend so existing agent-routing slots compile cleanly.
 * Replaced by the Rust Pezo Core backend in Phase 2.
 */
class RetiredLocalBackend : AgentChatBackend {
    override val kind: AgentKind = AgentKind.LOCAL
    override val conversations: StateFlow<List<Conversation>> = MutableStateFlow(emptyList<Conversation>()).asStateFlow()
    override val currentConversation: StateFlow<Conversation?> = MutableStateFlow<Conversation?>(null).asStateFlow()
    override val messages: StateFlow<List<ChatMessage>> = MutableStateFlow(emptyList<ChatMessage>()).asStateFlow()
    override val isStreaming: StateFlow<Boolean> = MutableStateFlow(false).asStateFlow()
    override val queueTurn: StateFlow<QueueTurn?> = MutableStateFlow<QueueTurn?>(null).asStateFlow()
    override val isLoadingConversation: StateFlow<Boolean> = MutableStateFlow(false).asStateFlow()
    override val conversationError: StateFlow<String?> = MutableStateFlow<String?>(null).asStateFlow()

    val state: StateFlow<RetiredLocalState> = MutableStateFlow(RetiredLocalState.UNAVAILABLE).asStateFlow()
    val engineBusy: StateFlow<Boolean> = MutableStateFlow(false).asStateFlow()
    val availableModels: StateFlow<List<AiModel>> = MutableStateFlow(emptyList<AiModel>()).asStateFlow()
    val isRefreshingModels: StateFlow<Boolean> = MutableStateFlow(false).asStateFlow()
    val selectedModelId: StateFlow<String> = MutableStateFlow("").asStateFlow()

    override suspend fun interruptForQueue(turn: QueueTurn, message: PendingMessage): Boolean = false
    override fun startNewChat(draft: Conversation?) {}
    override fun selectConversation(id: String) {}
    override fun sendMessage(content: String, delivery: QueueDelivery?) {}
    override fun stopStreaming() {}
    override fun deleteConversation(id: String) {}
    override fun forkConversation(id: String) {}
    override fun retryConnections() {}
    override fun onAppForegrounded() {}

    fun start() {}
    fun stop() {}
    fun detach() {}
    fun selectModel(modelId: String) {}
    fun refreshModels() {}
    fun regenerate(messageId: String) {}
    fun editMessage(messageId: String, onRestored: (String) -> Unit) {}
    fun renameConversation(id: String, title: String) {}
    fun setArchived(id: String, archived: Boolean) {}
    suspend fun loadMessages(conversationId: String): List<ChatMessage> = emptyList()
}
