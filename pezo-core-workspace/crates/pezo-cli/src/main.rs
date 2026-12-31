use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use clap::{Parser, Subcommand};
use pezo_core::brain::NewNode;
use pezo_core::config::PezoConfig;
use pezo_core::mcp_catalog::CatalogSearchQuery;
use pezo_core::safety::ApprovalPolicy;
use pezo_core::voice::{SttRequest, TtsRequest};
use pezo_core::web::WebFetchRequest;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(
    name = "pezo",
    version,
    about = "Pezo v0.2 — Autonomous AI agent core (SQLite neural memory, 1000+ MCP sandboxes, bilingual voice, web reader, Telegram)"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Start the localhost HTTP REST/JSON API server
    Serve {
        /// Optional override for bind address (must be loopback, e.g. 127.0.0.1:7420)
        #[arg(long)]
        bind: Option<SocketAddr>,
    },
    /// Run a new autonomous task goal through the 3-retry execution loop
    Run {
        /// Natural-language goal to accomplish
        goal: String,
        /// Non-interactive mode: pause on approval-gated actions instead of prompting
        #[arg(long)]
        no_interactive: bool,
    },
    /// Resume a paused or interrupted task from its exact last checkpoint
    Resume {
        /// Task UUID to resume
        task_id: String,
        /// Non-interactive mode: pause on approval-gated actions instead of prompting
        #[arg(long)]
        no_interactive: bool,
    },
    /// Show brain statistics, portable state, MCP catalog/sandboxes, voice, web, Telegram, and LLM providers
    Status,
    /// Verify .env configuration, workspace path, SQLite brain, MCP isolation, voice, web, Telegram, and LLM providers
    Doctor,
    /// Manage neural memory nodes, weighted synapses, and Spreading Activation recall
    Memory {
        #[command(subcommand)]
        action: MemoryAction,
    },
    /// Inspect and resolve pending Safety Gate approvals
    Approvals {
        #[command(subcommand)]
        action: ApprovalAction,
    },
    /// Manage the 1000+ MCP catalog and isolated per-MCP sandboxes
    Mcp {
        #[command(subcommand)]
        action: McpAction,
    },
    /// Bilingual Arabic + English Voice Engine (Edge Neural TTS / Gemini / Groq Whisper)
    Voice {
        #[command(subcommand)]
        action: VoiceAction,
    },
    /// Obscura + lightweight HTML-to-Markdown web fetcher
    Web {
        #[command(subcommand)]
        action: WebAction,
    },
    /// Telegram Bot notifications, Safety Gate approvals, and next-task proposals
    Telegram {
        #[command(subcommand)]
        action: TelegramAction,
    },
}

#[derive(Subcommand)]
enum MemoryAction {
    /// Add a new node to pezo_brain.db
    Add {
        #[arg(long, default_value = "lesson")]
        kind: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        content: String,
        #[arg(long, value_delimiter = ',')]
        tags: Vec<String>,
        #[arg(long, default_value_t = 1.0)]
        importance: f64,
    },
    /// Create or update a weighted synapse between two memory nodes
    Link {
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long, default_value = "relates_to")]
        relation: String,
        #[arg(long, default_value_t = 0.6)]
        weight: f64,
    },
    /// Recall memories using Spreading Activation
    Recall {
        query: String,
        #[arg(long, default_value_t = 5)]
        limit: usize,
        #[arg(long, default_value_t = 2)]
        hops: usize,
    },
}

#[derive(Subcommand)]
enum ApprovalAction {
    /// List pending destructive/gated actions awaiting user approval
    List,
    /// Approve or reject a pending action by ID
    Decide {
        id: String,
        #[arg(long)]
        approve: bool,
        #[arg(long)]
        reject: bool,
    },
}

#[derive(Subcommand)]
enum McpAction {
    /// Sync 1000+ MCP servers from the official public MCP Registry into local SQLite cache
    Sync {
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Search the local MCP Settings Catalog
    Search {
        #[arg(default_value = "")]
        query: String,
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        enabled_only: bool,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Toggle an MCP ON or OFF inside its isolated sandbox
    Toggle {
        id: String,
        #[arg(long)]
        on: bool,
        #[arg(long)]
        off: bool,
    },
}

#[derive(Subcommand)]
enum VoiceAction {
    /// Show configured TTS/STT providers and default bilingual voices
    Status,
    /// Synthesize Arabic/English speech to an audio file (Edge Neural TTS -> Gemini TTS fallback)
    Tts {
        text: String,
        #[arg(long)]
        voice: Option<String>,
        #[arg(long, default_value = "pezo_tts_out.mp3")]
        out: PathBuf,
    },
    /// Transcribe an audio file (Arabic + English) via Gemini API -> Groq Whisper fallback
    Stt {
        file: PathBuf,
        #[arg(long, default_value = "audio/wav")]
        mime: String,
        #[arg(long)]
        language: Option<String>,
    },
}

#[derive(Subcommand)]
enum WebAction {
    /// Show Obscura and HTML-to-Markdown fetcher status
    Status,
    /// Fetch a web page and convert it to clean Markdown
    Fetch {
        url: String,
        /// Use Obscura headless Rust browser if installed
        #[arg(long)]
        render_js: bool,
        #[arg(long)]
        max_chars: Option<usize>,
    },
}

#[derive(Subcommand)]
enum TelegramAction {
    /// Show Telegram Bot configuration status
    Status,
    /// Send a test message to TELEGRAM_CHAT_ID
    Send { message: String },
    /// Poll Telegram updates once (approvals, next-task proposals, /status, /run)
    Poll {
        #[arg(long, default_value_t = 5)]
        timeout: u64,
    },
    /// Continuously listen for Telegram approvals and commands (Ctrl+C to stop)
    Listen,
}

fn interactive_policy() -> ApprovalPolicy {
    ApprovalPolicy::Interactive(Arc::new(|assessment, call| {
        println!("\n[SAFETY GATE — {}]", assessment.risk);
        println!("Tool   : {}", call.tool_name());
        println!("Args   : {}", call.args_json());
        println!("Reason : {}", assessment.reason);
        print!("Approve this action? [y/N]: ");
        let _ = io::stdout().flush();

        let mut line = String::new();
        if io::stdin().read_line(&mut line).is_ok() {
            matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
        } else {
            false
        }
    }))
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("pezo_core=info,pezo_cli=info")),
        )
        .init();

    let cli = Cli::parse();
    let config = PezoConfig::from_env()?;
    let runtime = pezo_core::build_runtime(&config)?;

    match cli.command {
        Commands::Serve { bind } => {
            let addr = bind.unwrap_or(config.bind_addr);
            pezo_core::api::serve_runtime(&runtime, addr).await?;
        }
        Commands::Run {
            goal,
            no_interactive,
        } => {
            let policy = if no_interactive {
                ApprovalPolicy::PersistAndPause
            } else {
                interactive_policy()
            };
            let result = runtime.engine.run_goal(&goal, &policy).await?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Commands::Resume {
            task_id,
            no_interactive,
        } => {
            let policy = if no_interactive {
                ApprovalPolicy::PersistAndPause
            } else {
                interactive_policy()
            };
            let result = runtime.engine.resume_task(&task_id, &policy).await?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Commands::Status => {
            let stats = runtime.engine.brain().stats()?;
            let state = runtime.engine.state_store().load()?;
            let providers = runtime.engine.llm().provider_statuses();
            let mcp_total = runtime.mcp.catalog().total_count()?;
            let mcp_enabled = runtime.mcp.catalog().enabled_count()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "bind_addr": config.bind_addr.to_string(),
                    "db_path": config.db_path,
                    "state_path": config.state_path,
                    "workspace_dir": config.workspace_dir,
                    "brain": stats,
                    "state": state,
                    "providers": providers,
                    "mcp": {
                        "total_catalog": mcp_total,
                        "enabled_count": mcp_enabled,
                        "bwrap_available": runtime.mcp.bwrap_available(),
                    },
                    "voice": runtime.voice.status(),
                    "web": runtime.web.status(),
                    "telegram": runtime.telegram.status(),
                }))?
            );
        }
        Commands::Doctor => {
            let stats = runtime.engine.brain().stats()?;
            let providers = runtime.engine.llm().provider_statuses();
            let configured_count = providers.iter().filter(|p| p.configured).count();
            let mcp_total = runtime.mcp.catalog().total_count()?;
            let mcp_enabled = runtime.mcp.catalog().enabled_count()?;
            let voice = runtime.voice.status();
            let web = runtime.web.status();
            let tg = runtime.telegram.status();
            let sandbox_mode = if runtime.mcp.bwrap_available() {
                "bubblewrap (Linux namespaces + scrubbed env)"
            } else {
                "POSIX rlimit + isolated cwd + scrubbed env (install bubblewrap for full namespaces)"
            };

            println!("Pezo Core Doctor (v{})", env!("CARGO_PKG_VERSION"));
            println!(
                "  SQLite Brain : OK ({} — {} nodes, {} synapses, {} checkpoints)",
                config.db_path.display(),
                stats.nodes,
                stats.synapses,
                stats.checkpoints
            );
            println!("  Workspace    : {}", config.workspace_dir.display());
            println!("  Bind Address : {} (localhost enforced)", config.bind_addr);
            println!("  Safety Gate  : ACTIVE (3-retry hard cap enforced)");
            println!(
                "  MCP Catalog  : {} cached servers ({} enabled) | Sandbox: {}",
                mcp_total, mcp_enabled, sandbox_mode
            );
            println!(
                "  Web Fetcher  : HTML-to-Markdown READY (SSRF guard ON) | Obscura: {}",
                if web.obscura_available {
                    web.obscura_bin.as_deref().unwrap_or("READY")
                } else {
                    "not installed (native HTTP-to-Markdown fallback active)"
                }
            );
            println!(
                "  Telegram Bot : {}",
                if tg.configured {
                    "CONFIGURED (notifications, approvals & next-task proposals READY)"
                } else {
                    "not configured (set TELEGRAM_BOT_TOKEN and TELEGRAM_CHAT_ID in .env)"
                }
            );
            println!(
                "  Voice TTS    : Edge Neural ({}) -> Gemini TTS ({})",
                voice.default_tts_voice,
                if voice.gemini_voice_configured {
                    "fallback READY"
                } else {
                    "missing GEMINI_API_KEY"
                }
            );
            println!(
                "  Voice STT    : Gemini STT ({}) -> Groq Whisper ({})",
                if voice.gemini_voice_configured {
                    "READY"
                } else {
                    "missing GEMINI_API_KEY"
                },
                if voice.groq_whisper_configured {
                    "fallback READY"
                } else {
                    "optional GROQ_API_KEY not set"
                }
            );
            for p in &providers {
                println!(
                    "  LLM {:<10}: {} (planner={}, coder={})",
                    p.provider.to_string(),
                    if p.configured {
                        "CONFIGURED"
                    } else {
                        "missing key in .env"
                    },
                    p.planner_model,
                    p.coder_model
                );
            }
            if configured_count == 0 {
                println!("\nHint: Copy .env.example to .env and set GEMINI_API_KEY and/or NVIDIA_API_KEY.");
            }
        }
        Commands::Memory { action } => match action {
            MemoryAction::Add {
                kind,
                title,
                content,
                tags,
                importance,
            } => {
                let node = runtime.engine.brain().add_node(NewNode {
                    kind,
                    title,
                    content,
                    tags,
                    importance,
                })?;
                println!("{}", serde_json::to_string_pretty(&node)?);
            }
            MemoryAction::Link {
                from,
                to,
                relation,
                weight,
            } => {
                let syn = runtime
                    .engine
                    .brain()
                    .upsert_synapse(&from, &to, &relation, weight)?;
                println!("{}", serde_json::to_string_pretty(&syn)?);
            }
            MemoryAction::Recall { query, limit, hops } => {
                let results = runtime
                    .engine
                    .brain()
                    .recall_spreading_activation(&query, limit, hops)?;
                println!("{}", serde_json::to_string_pretty(&results)?);
            }
        },
        Commands::Approvals { action } => match action {
            ApprovalAction::List => {
                let approvals = runtime.engine.brain().list_pending_approvals()?;
                println!("{}", serde_json::to_string_pretty(&approvals)?);
            }
            ApprovalAction::Decide {
                id,
                approve,
                reject,
            } => {
                if approve == reject {
                    anyhow::bail!("specify exactly one of --approve or --reject");
                }
                let record = runtime.engine.brain().resolve_approval(&id, approve)?;
                println!("{}", serde_json::to_string_pretty(&record)?);
            }
        },
        Commands::Mcp { action } => match action {
            McpAction::Sync { limit } => {
                let report = runtime
                    .mcp
                    .catalog()
                    .sync_from_registry(limit.unwrap_or(config.mcp.sync_limit))
                    .await?;
                println!("{}", serde_json::to_string_pretty(&report)?);
            }
            McpAction::Search {
                query,
                category,
                enabled_only,
                limit,
            } => {
                let res = runtime.mcp.catalog().search(&CatalogSearchQuery {
                    q: if query.trim().is_empty() {
                        None
                    } else {
                        Some(query)
                    },
                    category,
                    enabled_only,
                    limit,
                    ..Default::default()
                })?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
            McpAction::Toggle { id, on, off } => {
                if on == off {
                    anyhow::bail!("specify exactly one of --on or --off");
                }
                let res = runtime.mcp.toggle(&id, on).await?;
                println!("{}", serde_json::to_string_pretty(&res)?);
                runtime.mcp.shutdown_all().await;
            }
        },
        Commands::Voice { action } => match action {
            VoiceAction::Status => {
                println!("{}", serde_json::to_string_pretty(&runtime.voice.status())?);
            }
            VoiceAction::Tts { text, voice, out } => {
                let audio = runtime
                    .voice
                    .synthesize(&TtsRequest {
                        text,
                        voice,
                        rate: "+0%".into(),
                        pitch: "+0Hz".into(),
                    })
                    .await?;
                std::fs::write(&out, &audio.audio_bytes)?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "file": out,
                        "provider": audio.provider,
                        "voice": audio.voice,
                        "content_type": audio.content_type,
                        "bytes": audio.audio_bytes.len(),
                        "fallback_used": audio.fallback_used,
                    }))?
                );
            }
            VoiceAction::Stt {
                file,
                mime,
                language,
            } => {
                let bytes = std::fs::read(&file)?;
                let filename = file
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("audio.wav")
                    .to_string();
                let res = runtime
                    .voice
                    .transcribe(&SttRequest {
                        audio_bytes: bytes,
                        mime_type: mime,
                        filename,
                        language_hint: language,
                    })
                    .await?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
        },
        Commands::Web { action } => match action {
            WebAction::Status => {
                println!("{}", serde_json::to_string_pretty(&runtime.web.status())?);
            }
            WebAction::Fetch {
                url,
                render_js,
                max_chars,
            } => {
                let res = runtime
                    .web
                    .fetch(&WebFetchRequest {
                        url,
                        render_js,
                        max_chars,
                    })
                    .await?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
        },
        Commands::Telegram { action } => match action {
            TelegramAction::Status => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&runtime.telegram.status())?
                );
            }
            TelegramAction::Send { message } => {
                let res = runtime.telegram.send_message(&message, None).await?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
            TelegramAction::Poll { timeout } => {
                let res = runtime
                    .telegram
                    .poll_updates(&runtime.engine, None, timeout)
                    .await?;
                println!("{}", serde_json::to_string_pretty(&res)?);
            }
            TelegramAction::Listen => {
                println!("Listening for Telegram approvals & commands (Ctrl+C to stop)...");
                let mut offset = None;
                loop {
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {
                            println!("Stopping Telegram listener.");
                            break;
                        }
                        res = runtime.telegram.poll_updates(&runtime.engine, offset, 25) => {
                            match res {
                                Ok(summary) => {
                                    offset = summary.next_offset;
                                    if !summary.actions.is_empty() {
                                        println!("{}", serde_json::to_string(&summary)?);
                                    }
                                }
                                Err(err) => {
                                    eprintln!("Telegram poll error: {err}");
                                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                                }
                            }
                        }
                    }
                }
            }
        },
    }

    Ok(())
}
