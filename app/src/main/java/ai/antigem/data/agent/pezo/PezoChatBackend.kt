package ai.antigem.data.agent.pezo

import ai.antigem.data.agent.AgentChatBackend
import ai.antigem.data.agent.queue.PendingMessage
import ai.antigem.data.agent.queue.QueueDelivery
import ai.antigem.data.agent.queue.QueueTurn
import ai.antigem.data.attention.AttentionHub
import ai.antigem.data.pezo.PezoApiClient
import ai.antigem.data.pezo.PezoChatSession
import ai.antigem.data.pezo.PezoForegroundService
import ai.antigem.data.pezo.PezoPendingApproval
import ai.antigem.data.pezo.PezoSecureKeyStore
import ai.antigem.data.pezo.PezoStoredMessage
import ai.antigem.domain.model.AgentKind
import ai.antigem.domain.model.AiModel
import ai.antigem.domain.model.ChatMessage
import ai.antigem.domain.model.Conversation
import ai.antigem.domain.model.MessageRole
import ai.antigem.domain.model.ModelFamily
import android.app.Application
import android.content.Context
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.time.Instant
import java.util.UUID

enum class PezoRuntimeState(val label: String) {
    UNAVAILABLE("Unavailable"),
    NO_RUNTIME("Starting"),
    NO_MODEL("Add API Key"),
    OFFLINE("Offline"),
    CHECKING("Checking"),
    READY("Ready"),
}

/**
 * Default Pezo Core backend bound strictly to http://127.0.0.1:7420 (MIT Rust binary).
 * Uses the existing AgentKind.LOCAL slot to preserve clean exhaustive routing across the UI.
 */
class PezoChatBackend(
    private val app: Application,
    private val scope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate),
) : AgentChatBackend {
    override val kind: AgentKind = AgentKind.LOCAL

    private val prefs = app.getSharedPreferences("pezo_chat_prefs", Context.MODE_PRIVATE)

    private val _conversations = MutableStateFlow<List<Conversation>>(emptyList())
    override val conversations: StateFlow<List<Conversation>> = _conversations.asStateFlow()

    private val _currentConversation = MutableStateFlow<Conversation?>(null)
    override val currentConversation: StateFlow<Conversation?> = _currentConversation.asStateFlow()

    private val _messages = MutableStateFlow<List<ChatMessage>>(emptyList())
    override val messages: StateFlow<List<ChatMessage>> = _messages.asStateFlow()

    private val _isStreaming = MutableStateFlow(false)
    override val isStreaming: StateFlow<Boolean> = _isStreaming.asStateFlow()

    private val _queueTurn = MutableStateFlow<QueueTurn?>(null)
    override val queueTurn: StateFlow<QueueTurn?> = _queueTurn.asStateFlow()

    private val _isLoadingConversation = MutableStateFlow(false)
    override val isLoadingConversation: StateFlow<Boolean> = _isLoadingConversation.asStateFlow()

    private val _conversationError = MutableStateFlow<String?>(null)
    override val conversationError: StateFlow<String?> = _conversationError.asStateFlow()

    private val _state = MutableStateFlow(PezoRuntimeState.CHECKING)
    val state: StateFlow<PezoRuntimeState> = _state.asStateFlow()

    val engineBusy: StateFlow<Boolean> = _isStreaming.asStateFlow()

    private val _availableModels = MutableStateFlow<List<AiModel>>(emptyList())
    val availableModels: StateFlow<List<AiModel>> = _availableModels.asStateFlow()

    private val _isRefreshingModels = MutableStateFlow(false)
    val isRefreshingModels: StateFlow<Boolean> = _isRefreshingModels.asStateFlow()

    private val _selectedModelId = MutableStateFlow(prefs.getString("selected_model", "auto").orEmpty().ifBlank { "auto" })
    val selectedModelId: StateFlow<String> = _selectedModelId.asStateFlow()

    private val _thinkingEffort = MutableStateFlow(prefs.getString("thinking_effort", "medium").orEmpty().ifBlank { "medium" })
    val thinkingEffort: StateFlow<String> = _thinkingEffort.asStateFlow()

    private val _pendingApprovals = MutableStateFlow<List<PezoPendingApproval>>(emptyList())
    val pendingApprovals: StateFlow<List<PezoPendingApproval>> = _pendingApprovals.asStateFlow()

    /** Maps `modelId -> provider` for routing requests to Pezo Core. */
    private val modelProviders = mutableMapOf<String, String>()
    private val messageCache = mutableMapOf<String, List<ChatMessage>>()

    private var activeSendJob: Job? = null
    private var approvalPollJob: Job? = null
    private var healthObserverJob: Job? = null
    private var keyObserverJob: Job? = null
    private var started = false

    init {
        AttentionHub.registerPezoHandlers(
            onAnswer = { chatId, itemId, action, _ ->
                val approve = action == "approve"
                PezoApiClient.resolveApproval(itemId, approve, autoResume = true).also {
                    if (it.isSuccess) {
                        val remaining = _pendingApprovals.value.filterNot { a -> a.id == itemId }
                        _pendingApprovals.value = remaining
                        publishAttentionState(chatId, if (_isStreaming.value) AttentionHub.WORKING else AttentionHub.DONE, remaining)
                    }
                }
            },
            onReply = { chatId, text ->
                if (_currentConversation.value?.id != chatId) {
                    selectConversation(chatId)
                }
                sendMessage(text, null)
                Result.success(Unit)
            },
        )
    }

    fun start() {
        if (started) return
        started = true
        PezoForegroundService.start(app)
        healthObserverJob?.cancel()
        healthObserverJob = scope.launch {
            PezoForegroundService.isHealthy.collect { healthy ->
                if (healthy) {
                    updateRuntimeState()
                    refreshModels()
                    refreshSessions()
                    pollApprovalsOnce()
                } else {
                    _state.value = if (PezoForegroundService.lastError.value != null) {
                        PezoRuntimeState.OFFLINE
                    } else {
                        PezoRuntimeState.NO_RUNTIME
                    }
                }
            }
        }
        keyObserverJob?.cancel()
        keyObserverJob = scope.launch {
            PezoSecureKeyStore.revision.collect {
                updateRuntimeState()
                if (PezoForegroundService.isHealthy.value) {
                    refreshModels()
                }
            }
        }
    }

    fun stop() {
        started = false
        healthObserverJob?.cancel()
        keyObserverJob?.cancel()
        approvalPollJob?.cancel()
        activeSendJob?.cancel()
        _isStreaming.value = false
        _state.value = PezoRuntimeState.OFFLINE
    }

    fun detach() {
        _currentConversation.value = null
        _messages.value = emptyList()
        _conversationError.value = null
    }

    override fun onAppForegrounded() {
        if (!started) return
        scope.launch {
            if (PezoApiClient.health()) {
                updateRuntimeState()
                refreshSessions()
                pollApprovalsOnce()
            } else {
                PezoForegroundService.start(app)
            }
        }
    }

    override fun retryConnections() {
        PezoForegroundService.restart(app)
        scope.launch {
            delay(1_200)
            refreshModels()
            refreshSessions()
        }
    }

    fun selectModel(modelId: String) {
        val clean = modelId.trim().ifBlank { "auto" }
        _selectedModelId.value = clean
        prefs.edit().putString("selected_model", clean).apply()
        _currentConversation.value?.let { conv ->
            _currentConversation.value = conv.copy(modelId = clean)
        }
    }

    fun selectThinking(level: String) {
        val normalized = level.trim().lowercase().takeIf { it in THINKING_LEVELS } ?: "medium"
        _thinkingEffort.value = normalized
        prefs.edit().putString("thinking_effort", normalized).apply()
    }

    fun refreshModels() {
        scope.launch {
            _isRefreshingModels.value = true
            PezoApiClient.listModels().onSuccess { catalog ->
                val list = buildList {
                    add(
                        AiModel(
                            id = "auto",
                            displayName = "Pezo Auto Router",
                            family = ModelFamily.GEMINI,
                            supportsThinking = true,
                            description = "Selects the best configured provider automatically",
                            isDefault = true,
                        )
                    )
                    catalog.presets.forEach { p ->
                        modelProviders[p.id] = p.provider
                        add(
                            AiModel(
                                id = p.id,
                                displayName = p.label,
                                family = if (p.id.contains("claude", true)) ModelFamily.CLAUDE else ModelFamily.GEMINI,
                                supportsThinking = p.supportsThinking,
                                description = "${p.provider}${if (p.badge.isNotBlank()) " • ${p.badge}" else ""}",
                            )
                        )
                    }
                }
                _availableModels.value = list
                updateRuntimeState()
            }
            PezoApiClient.pulseModels()
            _isRefreshingModels.value = false
        }
    }

    private fun updateRuntimeState() {
        val hasKeys = PezoSecureKeyStore.configuredProviders(app).isNotEmpty()
        _state.value = when {
            !PezoForegroundService.isHealthy.value -> PezoRuntimeState.OFFLINE
            !hasKeys -> PezoRuntimeState.NO_MODEL
            else -> PezoRuntimeState.READY
        }
    }

    override fun startNewChat(draft: Conversation?) {
        val conv = draft?.copy(agent = AgentKind.LOCAL) ?: Conversation(
            id = "pezo-draft-${UUID.randomUUID()}",
            title = "New Pezo Chat",
            modelId = _selectedModelId.value,
            agent = AgentKind.LOCAL,
        )
        _currentConversation.value = conv
        _messages.value = emptyList()
        _conversationError.value = null
    }

    override fun selectConversation(id: String) {
        val existing = _conversations.value.firstOrNull { it.id == id } ?: Conversation(
            id = id,
            title = "Pezo Chat",
            modelId = _selectedModelId.value,
            agent = AgentKind.LOCAL,
        )
        _currentConversation.value = existing
        _conversationError.value = null
        val cached = messageCache[id]
        if (cached != null) _messages.value = cached
        scope.launch {
            _isLoadingConversation.value = true
            val loaded = loadMessages(id)
            if (_currentConversation.value?.id == id) {
                _messages.value = loaded
            }
            _isLoadingConversation.value = false
        }
    }

    suspend fun loadMessages(conversationId: String): List<ChatMessage> {
        if (conversationId.startsWith("pezo-draft-")) return messageCache[conversationId].orEmpty()
        return PezoApiClient.getSessionMessages(conversationId)
            .map { list -> list.map { it.toChatMessage(conversationId) } }
            .onSuccess { messageCache[conversationId] = it }
            .getOrElse { messageCache[conversationId].orEmpty() }
    }

    override fun sendMessage(content: String, delivery: QueueDelivery?) {
        val text = content.trim()
        if (text.isEmpty() || _isStreaming.value) return
        val current = _currentConversation.value ?: Conversation(
            id = "pezo-draft-${UUID.randomUUID()}",
            title = text.take(40),
            modelId = _selectedModelId.value,
            agent = AgentKind.LOCAL,
        ).also { _currentConversation.value = it }

        val userMsg = ChatMessage(
            id = UUID.randomUUID().toString(),
            conversationId = current.id,
            role = MessageRole.USER,
            content = text,
        )
        val placeholderId = UUID.randomUUID().toString()
        val thinkingPlaceholder = ChatMessage(
            id = placeholderId,
            conversationId = current.id,
            role = MessageRole.ASSISTANT,
            content = "",
            isStreaming = true,
            modelId = _selectedModelId.value,
        )

        val updatedList = _messages.value + userMsg + thinkingPlaceholder
        _messages.value = updatedList
        messageCache[current.id] = updatedList
        _isStreaming.value = true
        _conversationError.value = null
        startApprovalPolling(current.id)
        publishAttentionState(current.id, AttentionHub.WORKING, _pendingApprovals.value)

        activeSendJob = scope.launch {
            var sessionId = current.id.takeUnless { it.startsWith("pezo-draft-") }
            if (sessionId == null) {
                val created = PezoApiClient.createSession(title = text.take(48)).getOrNull()
                if (created != null) {
                    sessionId = created.id
                    val promoted = current.copy(id = created.id, title = created.title)
                    _currentConversation.value = promoted
                    _conversations.value = listOf(promoted) + _conversations.value.filterNot { it.id == current.id || it.id == created.id }
                }
            }

            val selectedModel = _selectedModelId.value
            val provider = modelProviders[selectedModel]
            val result = PezoApiClient.chat(
                message = text,
                provider = if (selectedModel == "auto") "auto" else provider,
                model = if (selectedModel == "auto") null else selectedModel,
                thinking = _thinkingEffort.value,
                sessionId = sessionId,
            )

            stopApprovalPolling()
            val targetId = _currentConversation.value?.id ?: current.id
            result.onSuccess { reply ->
                val assistantMsg = ChatMessage(
                    id = placeholderId,
                    conversationId = reply.sessionId.ifBlank { targetId },
                    role = MessageRole.ASSISTANT,
                    content = reply.reply,
                    thoughtText = reply.thinking,
                    isStreaming = false,
                    modelId = reply.model.ifBlank { selectedModel },
                )
                val finalMessages = _messages.value.map {
                    if (it.id == placeholderId) assistantMsg else it.copy(conversationId = assistantMsg.conversationId)
                }
                _messages.value = finalMessages
                messageCache[assistantMsg.conversationId] = finalMessages
                val conv = _currentConversation.value
                if (conv != null && conv.id != assistantMsg.conversationId && assistantMsg.conversationId.isNotBlank()) {
                    _currentConversation.value = conv.copy(id = assistantMsg.conversationId, updatedAt = System.currentTimeMillis())
                }
                publishAttentionState(assistantMsg.conversationId, AttentionHub.DONE, _pendingApprovals.value, reply.reply.take(120))
                refreshSessions()
            }.onFailure { err ->
                val errMsg = err.message ?: "Failed to reach Pezo Core"
                _conversationError.value = errMsg
                _messages.value = _messages.value.map {
                    if (it.id == placeholderId) it.copy(content = "⚠️ $errMsg", isStreaming = false) else it
                }
                publishAttentionState(targetId, AttentionHub.FAILED, _pendingApprovals.value, error = errMsg)
            }
            _isStreaming.value = false
            pollApprovalsOnce()
        }
    }

    override fun stopStreaming() {
        activeSendJob?.cancel()
        activeSendJob = null
        stopApprovalPolling()
        _isStreaming.value = false
        _messages.value = _messages.value.map { if (it.isStreaming) it.copy(isStreaming = false) else it }
        _currentConversation.value?.id?.let { id ->
            publishAttentionState(id, AttentionHub.STOPPED, _pendingApprovals.value)
        }
    }

    override suspend fun interruptForQueue(turn: QueueTurn, message: PendingMessage): Boolean {
        stopStreaming()
        return true
    }

    override fun deleteConversation(id: String) {
        messageCache.remove(id)
        _conversations.value = _conversations.value.filterNot { it.id == id }
        if (_currentConversation.value?.id == id) startNewChat()
        if (!id.startsWith("pezo-draft-")) {
            scope.launch { PezoApiClient.deleteSession(id) }
        }
    }

    override fun forkConversation(id: String) {
        val original = _conversations.value.firstOrNull { it.id == id } ?: return
        startNewChat(
            original.copy(
                id = "pezo-draft-${UUID.randomUUID()}",
                title = "${original.title} (fork)",
                updatedAt = System.currentTimeMillis(),
            )
        )
    }

    fun regenerate(messageId: String) {
        val list = _messages.value
        val idx = list.indexOfFirst { it.id == messageId }
        val userText = if (idx >= 0) {
            list.take(idx + 1).lastOrNull { it.role == MessageRole.USER }?.content
        } else {
            list.lastOrNull { it.role == MessageRole.USER }?.content
        }
        if (!userText.isNullOrBlank()) sendMessage(userText, null)
    }

    fun editMessage(messageId: String, onRestored: (String) -> Unit) {
        val msg = _messages.value.firstOrNull { it.id == messageId } ?: return
        onRestored(msg.content)
    }

    fun renameConversation(id: String, title: String) {
        _conversations.value = _conversations.value.map { if (it.id == id) it.copy(title = title) else it }
        if (_currentConversation.value?.id == id) {
            _currentConversation.value = _currentConversation.value?.copy(title = title)
        }
        if (!id.startsWith("pezo-draft-")) {
            scope.launch { PezoApiClient.updateSession(id, title = title) }
        }
    }

    fun setArchived(id: String, archived: Boolean) {
        if (!id.startsWith("pezo-draft-")) {
            scope.launch {
                PezoApiClient.updateSession(id, archived = archived)
                refreshSessions()
            }
        }
    }

    private fun refreshSessions() {
        scope.launch {
            PezoApiClient.listSessions(archived = false, limit = 50).onSuccess { sessions ->
                val mapped = sessions.map { it.toConversation() }
                val activeDraft = _currentConversation.value?.takeIf { it.id.startsWith("pezo-draft-") }
                _conversations.value = if (activeDraft != null) listOf(activeDraft) + mapped else mapped
            }
        }
    }

    private fun startApprovalPolling(chatId: String) {
        approvalPollJob?.cancel()
        approvalPollJob = scope.launch {
            while (isActive) {
                pollApprovalsOnce(chatId)
                delay(1_500)
            }
        }
    }

    private fun stopApprovalPolling() {
        approvalPollJob?.cancel()
        approvalPollJob = null
    }

    private suspend fun pollApprovalsOnce(fallbackChatId: String? = null) {
        PezoApiClient.listApprovals().onSuccess { approvals ->
            _pendingApprovals.value = approvals
            val chatId = fallbackChatId ?: _currentConversation.value?.id ?: "pezo-safety-gate"
            val state = when {
                _isStreaming.value -> AttentionHub.WORKING
                approvals.isNotEmpty() -> AttentionHub.WORKING
                else -> AttentionHub.DONE
            }
            if (approvals.isNotEmpty() || _pendingApprovals.value.isNotEmpty()) {
                publishAttentionState(chatId, state, approvals)
            }
        }
    }

    private fun publishAttentionState(
        chatId: String,
        state: String,
        approvals: List<PezoPendingApproval>,
        finalText: String = "",
        error: String = "",
    ) {
        val waiting = approvals.map { a ->
            AttentionHub.Item(
                id = a.id,
                kind = AttentionHub.APPROVAL,
                tool = a.toolName,
                text = a.summary.take(300),
                detail = a.detail,
                options = emptyList(),
                since = System.currentTimeMillis(),
                full = a.detail.take(8_000),
            )
        }
        AttentionHub.publishPezoState(
            AttentionHub.ChatState(
                agent = AgentKind.LOCAL,
                id = chatId,
                state = state,
                step = if (state == AttentionHub.WORKING) AttentionHub.Step("agent", "Pezo reasoning") else null,
                waiting = waiting,
                started = System.currentTimeMillis(),
                ended = if (state == AttentionHub.WORKING) 0L else System.currentTimeMillis(),
                final = finalText,
                error = error,
                seq = System.currentTimeMillis(),
            )
        )
    }

    private fun PezoChatSession.toConversation() = Conversation(
        id = id,
        title = title.ifBlank { "Pezo Chat" },
        modelId = _selectedModelId.value,
        createdAt = parseTime(createdAt),
        updatedAt = parseTime(updatedAt),
        agent = AgentKind.LOCAL,
        archived = archived,
    )

    private fun PezoStoredMessage.toChatMessage(convId: String) = ChatMessage(
        id = id.ifBlank { UUID.randomUUID().toString() },
        conversationId = convId,
        role = if (role.equals("user", true)) MessageRole.USER else MessageRole.ASSISTANT,
        content = content,
        thoughtText = thinking,
        modelId = modelMeta,
        createdAt = parseTime(createdAt),
    )

    private fun parseTime(raw: String): Long =
        runCatching { Instant.parse(raw).toEpochMilli() }.getOrElse { System.currentTimeMillis() }

    companion object {
        val THINKING_LEVELS = listOf("auto", "off", "low", "medium", "high")
    }
}
