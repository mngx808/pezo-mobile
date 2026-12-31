package ai.antigem.data.pezo

/**
 * DTO models mirroring pezo-core's localhost HTTP API (127.0.0.1:7420).
 */
data class PezoModelPreset(
    val id: String,
    val label: String,
    val provider: String,
    val supportsThinking: Boolean,
    val badge: String,
)

data class PezoProviderStatus(
    val id: String,
    val configured: Boolean,
    val baseUrl: String,
    val plannerModel: String,
)

data class PezoModelsCatalog(
    val presets: List<PezoModelPreset>,
    val providers: List<PezoProviderStatus>,
    val thinkingLevels: List<String>,
)

data class PezoChatSession(
    val id: String,
    val title: String,
    val mode: String,
    val pinned: Boolean,
    val archived: Boolean,
    val createdAt: String,
    val updatedAt: String,
)

data class PezoStoredMessage(
    val id: String,
    val sessionId: String,
    val role: String,
    val content: String,
    val thinking: String?,
    val modelMeta: String?,
    val toolsUsed: List<String>,
    val createdAt: String,
)

data class PezoChatReply(
    val sessionId: String,
    val reply: String,
    val thinking: String?,
    val provider: String,
    val model: String,
    val fallbackUsed: Boolean,
    val recalledMemories: Int,
    val activeMcpTools: Int,
    val toolsUsed: List<String>,
    val learnedRule: String?,
)

data class PezoPendingApproval(
    val id: String,
    val taskId: String?,
    val toolName: String,
    val summary: String,
    val detail: String,
    val riskLevel: String,
    val createdAt: String,
)

data class PezoMemoryNode(
    val id: String,
    val kind: String,
    val title: String,
    val content: String,
    val importance: Double,
    val score: Double?,
    val updatedAt: String,
)

data class PezoMcpEntry(
    val id: String,
    val title: String,
    val description: String,
    val category: String,
    val transport: String,
    val enabled: Boolean,
    val pinned: Boolean,
    val remoteUrl: String?,
)

data class PezoKeyTestResult(
    val ok: Boolean,
    val provider: String,
    val latencyMs: Long,
    val message: String,
)

data class PezoWebStatus(
    val obscuraAvailable: Boolean,
    val obscuraBin: String?,
    val httpMarkdownEnabled: Boolean,
    val ssrfProtection: Boolean,
)

data class PezoSttResult(
    val text: String,
    val provider: String,
    val model: String,
    val fallbackUsed: Boolean,
)
