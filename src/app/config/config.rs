//! Application configuration types and persistence — JMAP, CalDAV, CardDAV clients, content libraries, model settings.
//!
//! Requirements: see [`SPEC.md`](SPEC.md) (CONFIG-001..CONFIG-008, plus VFS-004/VFS-009 for virtual path resolution) for the full specification.
//!
//! The VFS domain types ([`VirtualPath`], [`VirtualPathError`], and the
//! behaviour on [`ContentLibrary`]) now live under
//! [`crate::workspace::vfs`] and are re-exported here for backwards
//! compatibility — prefer importing from `crate::workspace::vfs` in new
//! code. See [`workspace/vfs/SPEC.md`](../workspace/vfs/SPEC.md).
//!
//! Unit tests live in the sibling `config_tests.rs` sidecar.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub use crate::agent::config::{
    BrowserConfig, CalDavClient, ContentLibrary, ContentLibraryExt, JmapClient, LlmBackendKind,
    LlmConfig, McpOAuthConfig, McpServerConfig, McpServerEntry, ResolvedBrowserConfig,
    ToolGroupsConfig, TrelloClient, default_use_case,
};
use crate::background::logs::non_empty;
pub use crate::workspace::vfs::{VirtualPath, VirtualPathError, library_display_label};

#[path = "templates.rs"]
pub mod templates;

/// Placeholder that stands in for a credential value in every `Debug` rendering
/// of a configuration type in this module ([NFR-009]).
const REDACTED: &str = "[REDACTED]";

/// Documented default SearXNG endpoint (see `SETUP.md`). Shared by the
/// `Default` impl of `AppConfig` and `default_searxng_url` so the struct default
/// and the deserialised default can never drift apart again.
const DEFAULT_SEARXNG_URL: &str = "http://localhost:3001";

fn default_feature_flags() -> HashMap<String, bool> {
    let mut m = HashMap::new();
    // When enabled, tool call responses include full data in logs (may be verbose).
    // When disabled (default), only basic success/failure is logged for privacy.
    m.insert("toolCallDebugMode".to_string(), false);
    m
}

fn default_max_tokens() -> u32 {
    32768
}

/// Serde default for [`AppConfig::searxng_url`]: the documented endpoint, *not*
/// `Option::default()`. A bare `#[serde(default)]` would resolve to `None` and
/// silently disable the web-search integration for every config file that omits
/// the key.
fn default_searxng_url() -> Option<String> {
    Some(DEFAULT_SEARXNG_URL.to_string())
}

fn default_true() -> bool {
    true
}

fn default_table_width_strategy() -> String {
    "hybrid".to_string()
}

/// Discord bot configuration.
///
/// `Debug` is hand-written, not derived: the bot token is a credential and must
/// never reach a log line, panic payload or diagnostic dump ([NFR-009]). It is
/// rendered as the repo-wide `[REDACTED]` placeholder — the same convention the
/// other credential fields in [`crate::config`] use — while every non-secret
/// field stays readable so diagnostics remain useful.
#[derive(serde::Serialize, serde::Deserialize, Clone, Default, PartialEq, Eq)]
pub struct DiscordConfig {
    /// Bot token from the Discord Developer Portal.
    #[serde(default)]
    pub bot_token: Option<String>,
    /// Channel IDs where the bot should respond (empty = all channels where mentioned).
    #[serde(default)]
    pub allowed_channels: Vec<String>,
    /// Guild IDs where the bot is active (empty = all guilds).
    #[serde(default)]
    pub allowed_guilds: Vec<String>,
    /// Enable slash command registration.
    #[serde(default = "default_true")]
    pub register_commands: bool,
    /// Default system prompt for the LLM.
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// Maximum conversation history length (number of messages).
    #[serde(default = "default_discord_history_len")]
    pub max_history: usize,
    /// Per-user rate limit (requests per minute).
    #[serde(default = "default_discord_rate_limit")]
    pub rate_limit_per_minute: u32,
    /// Substrings blocked on both inbound (user) and outbound (LLM) content.
    /// Matching is case-insensitive. Empty by default.
    #[serde(default)]
    pub blocked_patterns: Vec<String>,
}

impl std::fmt::Debug for DiscordConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordConfig")
            // Presence is preserved, the secret is not: `Some("[REDACTED]")`
            // tells an operator the token is configured without revealing it.
            .field("bot_token", &self.bot_token.as_ref().map(|_| REDACTED))
            .field("allowed_channels", &self.allowed_channels)
            .field("allowed_guilds", &self.allowed_guilds)
            .field("register_commands", &self.register_commands)
            .field("system_prompt", &self.system_prompt)
            .field("max_history", &self.max_history)
            .field("rate_limit_per_minute", &self.rate_limit_per_minute)
            .field("blocked_patterns", &self.blocked_patterns)
            .finish()
    }
}

fn default_discord_history_len() -> usize {
    20
}

fn default_discord_rate_limit() -> u32 {
    10
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub system_prompt_extension: Option<String>,
    #[serde(default)]
    pub models: HashMap<String, LlmConfig>,
    /// User-selected active chat model name (overrides auto cost selection).
    /// In-memory runtime state only; not persisted to configuration file.
    #[serde(skip)]
    pub selected_chat_model: Option<String>,
    /// SearXNG web-search endpoint. Defaults to the documented local endpoint
    /// (`http://localhost:3001`); an explicit `searxng_url:` key set to `null`
    /// is the opt-out that disables the integration.
    #[serde(default = "default_searxng_url")]
    pub searxng_url: Option<String>,
    #[serde(default)]
    pub jmap_clients: HashMap<String, JmapClient>,
    #[serde(default)]
    pub caldav_clients: HashMap<String, CalDavClient>,
    #[serde(default)]
    pub content_libraries: Vec<ContentLibrary>,
    /// PDF converter command template (AGENT-009).
    #[serde(default)]
    pub pdf_converter_command: Option<Vec<String>>,
    /// Enable built-in inline text editor (CONFIG-001). Default: false.
    #[serde(default)]
    pub inline_editor_enabled: bool,
    /// Override default storage location for CSV databases.
    #[serde(default)]
    pub csv_db_path: Option<String>,
    /// Runtime feature flags. Map of feature name to enabled/disabled.
    #[serde(default = "default_feature_flags")]
    pub feature_flags: HashMap<String, bool>,
    /// Maximum tokens for LLM responses (AGENT-010). Default: 32768.
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
    /// Configuration for enabling/disabling tool groups.
    #[serde(default)]
    pub tool_groups: ToolGroupsConfig,
    /// Configured external MCP servers by server name. Each entry
    /// carries its own `enabled` flag (CONFIG-012) plus the
    /// transport/auth config flattened underneath.
    #[serde(default)]
    pub mcp_servers: HashMap<String, McpServerEntry>,
    /// Table width algorithm for deficit regime. Default: "hybrid".
    /// Options:
    /// * "proportional" — fast, O(|S|); FTWA v1.
    /// * "waterfill" — better G1, O(K log |S|); FTWA v2.
    /// * "ratio" — water-filling by `max_j / w_j` (doc §2.10).
    /// * "lagrange" — `Σ extraLines_j(w_j)` minimised via Lagrange bisection
    ///   on a per-column penalty (doc §2.13).
    /// * "hybrid" — min-content floor + per-column penalty + slack
    ///   water-fill (doc §2.14). Best G1/G2 trade-off on degenerate
    ///   cell distributions; recommended default.
    #[serde(default = "default_table_width_strategy")]
    pub table_width_strategy: String,
    /// Browser automation settings (BRWS-CONF-001..005). Ignored
    /// unless `tool_groups.browser == true`. Default fields are
    /// filled in by [`BrowserConfig::resolve`] at session launch.
    #[serde(default)]
    pub browser: BrowserConfig,
    /// Trello client configuration (token and secret).
    #[serde(default)]
    pub trello_client: Option<TrelloClient>,

    /// Discord bot configuration.
    #[serde(default)]
    pub discord: Option<DiscordConfig>,

    /// Optional Qdrant vector database URL (e.g. "http://localhost:6334").
    #[serde(default)]
    pub qdrant_url: Option<String>,

    /// Optional Qdrant API key for authenticated endpoints.
    #[serde(default)]
    pub qdrant_api_key: Option<String>,

    /// Optional Qdrant collection name (defaults to "fastmd_chunks").
    #[serde(default)]
    pub qdrant_collection: Option<String>,

    /// Optional user-specified display name for the default system library (VFS-102).
    /// Defaults to "System" when not set (VFS-101).
    #[serde(default)]
    pub system_library_name: Option<String>,
    /// Allow `web_fetch` to connect to private, loopback, or metadata IP ranges.
    /// Defaults to `false` (SSRF guard active).
    #[serde(default)]
    pub web_fetch_allow_private_networks: bool,
    /// Human-in-the-loop tool-call approval policy configuration.
    /// Defaults to `approve_all`.
    #[serde(default)]
    pub tool_approval: crate::agent::tools::approval::ApprovalPolicyConfig,
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppConfig")
            .field("system_prompt_extension", &self.system_prompt_extension)
            .field("models", &self.models)
            .field("selected_chat_model", &self.selected_chat_model)
            .field("searxng_url", &self.searxng_url)
            .field("jmap_clients", &self.jmap_clients)
            .field("caldav_clients", &self.caldav_clients)
            .field("content_libraries", &self.content_libraries)
            .field("system_library_name", &self.system_library_name)
            .field("pdf_converter_command", &self.pdf_converter_command)
            .field("inline_editor_enabled", &self.inline_editor_enabled)
            .field("csv_db_path", &self.csv_db_path)
            .field("feature_flags", &self.feature_flags)
            .field("max_tokens", &self.max_tokens)
            .field("tool_groups", &self.tool_groups)
            .field("mcp_servers", &self.mcp_servers)
            .field("table_width_strategy", &self.table_width_strategy)
            .field("trello_client", &self.trello_client)
            .field("discord", &self.discord)
            .field("qdrant_url", &self.qdrant_url)
            // Credential fields are listed but never printed: the operator can
            // see that a key is configured without the value leaking (NFR-009).
            .field(
                "qdrant_api_key",
                &self.qdrant_api_key.as_ref().map(|_| REDACTED),
            )
            .field("qdrant_collection", &self.qdrant_collection)
            .field(
                "web_fetch_allow_private_networks",
                &self.web_fetch_allow_private_networks,
            )
            .field("tool_approval", &self.tool_approval)
            .finish()
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            system_prompt_extension: None,
            models: HashMap::new(),
            selected_chat_model: None,
            searxng_url: default_searxng_url(),
            jmap_clients: HashMap::new(),
            caldav_clients: HashMap::new(),
            content_libraries: Vec::new(),
            system_library_name: None,
            pdf_converter_command: None,
            inline_editor_enabled: false,
            csv_db_path: None,
            feature_flags: default_feature_flags(),
            max_tokens: default_max_tokens(),
            tool_groups: ToolGroupsConfig::default(),
            mcp_servers: HashMap::new(),
            table_width_strategy: default_table_width_strategy(),
            browser: BrowserConfig::default(),
            trello_client: None,
            discord: None,
            qdrant_url: None,
            qdrant_api_key: None,
            qdrant_collection: None,
            web_fetch_allow_private_networks: false,
            tool_approval: crate::agent::tools::approval::ApprovalPolicyConfig::default(),
        }
    }
}

/// Representation of an executable skill file discovered in a Skills directory (VFS-120..123).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFile {
    /// Display name of the skill (file stem or filename).
    pub name: String,
    /// Absolute filesystem path to the skill file.
    pub path: PathBuf,
}

impl AppConfig {
    /// Parse `table_width_strategy` into the enum used by the FTWA algorithm.
    /// Unknown values fall back to `DeficitStrategy::HybridMinPenaltyWaterFill`
    /// (the default set by `default_table_width_strategy` in `config.rs`).
    pub fn deficit_strategy(&self) -> crate::markdown::table_width::DeficitStrategy {
        crate::markdown::table_width::DeficitStrategy::from_config(&self.table_width_strategy)
    }

    /// Project the global `AppConfig` into the agent's domain slice.
    ///
    /// Resolves the browser config (filling env-dependent defaults) and
    /// captures the config path for the "API key not set" error message.
    /// Credential/token store lookups independently shield against reading
    /// platform-default user paths under test runners ([RUST-006]).
    pub fn to_agent_config(&self) -> crate::agent::config::AgentConfig {
        self.to_agent_config_with_path(get_config_path())
    }

    /// Project the global `AppConfig` into the agent's domain slice with an
    /// explicit `config_path` (preferred when a [`ConfigStorageHandler`] or
    /// test `TempDir` owns the configuration directory).
    pub fn to_agent_config_with_path(
        &self,
        config_path: PathBuf,
    ) -> crate::agent::config::AgentConfig {
        crate::agent::config::AgentConfigBuilder::new()
            .with_models(self.models.clone())
            .with_selected_chat_model(self.selected_chat_model.clone())
            .with_max_tokens(self.max_tokens)
            .with_tool_groups(self.tool_groups.clone())
            .with_mcp_servers(self.mcp_servers.clone())
            .with_browser(self.browser.resolve(&self.content_libraries))
            .with_config_path(config_path)
            .with_jmap_clients(self.jmap_clients.clone())
            .with_caldav_clients(self.caldav_clients.clone())
            .with_trello_client(self.trello_client.clone())
            .with_searxng_url(self.searxng_url.clone())
            .with_csv_db_path(self.csv_db_path.clone())
            .with_feature_flags(self.feature_flags.clone())
            .with_content_libraries(self.content_libraries.clone())
            .with_system_library_name(self.system_library_name.clone())
            .with_web_fetch_allow_private_networks(self.web_fetch_allow_private_networks)
            .with_tool_approval(self.tool_approval.clone())
            .build()
    }

    /// Returns the display name of the system library (VFS-101, VFS-102).
    pub fn system_library_display_name(&self) -> &str {
        self.system_library_name.as_deref().unwrap_or("System")
    }

    /// Resolves the default storage directory for the system library (VFS-103).
    /// On Windows, resolves to `%APPDATA%/fastmd/system`.
    pub fn get_system_library_path() -> PathBuf {
        let appdata = std::env::var("APPDATA").ok();
        let userprofile = std::env::var("USERPROFILE").ok();
        Self::system_library_path_from_env(appdata.as_deref(), userprofile.as_deref())
    }

    /// Pure resolution of the system library path from injected env values.
    /// Extracted from [`get_system_library_path`] so the three branches
    /// (APPDATA, USERPROFILE fallback, relative) are testable without
    /// mutating process-global environment variables (VFS-103).
    ///
    /// An empty variable counts as *unset* — the same rule the log directory
    /// uses ([`non_empty`]) — so `APPDATA=` can neither shadow a usable
    /// `USERPROFILE` nor yield a path relative to the current directory.
    fn system_library_path_from_env(appdata: Option<&str>, userprofile: Option<&str>) -> PathBuf {
        if let Some(app_data) = non_empty(appdata) {
            PathBuf::from(app_data).join("fastmd").join("system")
        } else if let Some(user_profile) = non_empty(userprofile) {
            PathBuf::from(user_profile).join(".fastmd").join("system")
        } else {
            PathBuf::from("system")
        }
    }

    /// Ensures that the system library directory exists on disk, creating it if missing (VFS-104).
    pub fn ensure_system_library_dir() -> std::io::Result<PathBuf> {
        let path = Self::get_system_library_path();
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    /// Ensures that the `Conversations` subdirectory inside the system library exists on disk (VFS-110).
    pub fn ensure_conversations_dir() -> std::io::Result<PathBuf> {
        let path = Self::get_system_library_path().join("Conversations");
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    /// Resolves the path to the `Skills` directory inside the system library (VFS-120).
    pub fn get_skills_dir() -> PathBuf {
        Self::get_system_library_path().join("Skills")
    }

    /// Resolves the path to the `Skills/Note` directory inside the system library (VFS-120, VFS-121).
    pub fn get_skills_note_dir() -> PathBuf {
        Self::get_skills_dir().join("Note")
    }

    /// Resolves the path to the `Skills/Folder` directory inside the system library (VFS-120, VFS-122).
    pub fn get_skills_folder_dir() -> PathBuf {
        Self::get_skills_dir().join("Folder")
    }

    /// Resolves the path to the `Skills/Batch` directory inside the system library (VFS-120, VFS-123).
    pub fn get_skills_batch_dir() -> PathBuf {
        Self::get_skills_dir().join("Batch")
    }

    /// Helper to create the Skills directories and default sample skills (VFS-125, VFS-126).
    fn create_skills_dir(skills_dir: &Path) -> std::io::Result<()> {
        let skills_note = skills_dir.join("Note");
        if !skills_note.exists() {
            std::fs::create_dir_all(&skills_note)?;
            let _ = std::fs::write(
                skills_note.join("FormatMarkdown.md"),
                "instructions to format the current note into correct markdown.",
            );
        }

        let skills_folder = skills_dir.join("Folder");
        if !skills_folder.exists() {
            std::fs::create_dir_all(&skills_folder)?;
            let _ = std::fs::write(
                skills_folder.join("CreateSummary.md"),
                "Provide a brief summary of the contents of the folder, in the format <filename>: <one sentence summary of the contents>. One line per file",
            );
        }

        let skills_batch = skills_dir.join("Batch");
        if !skills_batch.exists() {
            std::fs::create_dir_all(&skills_batch)?;
        }

        Self::seed_keep_file(&skills_note)?;
        Self::seed_keep_file(&skills_folder)?;
        Self::seed_keep_file(&skills_batch)?;
        Ok(())
    }

    /// Ensures that the `Skills` directory and its subdirectories (`Note`, `Folder`, `Batch`) exist on disk (VFS-120).
    pub fn ensure_skills_dirs() -> std::io::Result<PathBuf> {
        let skills_dir = Self::get_skills_dir();
        Self::create_skills_dir(&skills_dir)?;
        Ok(skills_dir)
    }

    /// Ensures that the `Skills` directory and its subdirectories exist at a specific root path (useful for tests).
    pub fn ensure_skills_dirs_at(root: &Path) -> std::io::Result<PathBuf> {
        let skills_dir = root.join("system").join("Skills");
        Self::create_skills_dir(&skills_dir)?;
        Ok(skills_dir)
    }

    /// Resolves the `Skills/Note` directory at a specific root path.
    pub fn get_skills_note_dir_at(root: &Path) -> PathBuf {
        root.join("system").join("Skills").join("Note")
    }

    /// Resolves the `Skills/Folder` directory at a specific root path.
    pub fn get_skills_folder_dir_at(root: &Path) -> PathBuf {
        root.join("system").join("Skills").join("Folder")
    }

    /// Resolves the `Skills/Batch` directory at a specific root path.
    pub fn get_skills_batch_dir_at(root: &Path) -> PathBuf {
        root.join("system").join("Skills").join("Batch")
    }

    /// Resolves the path to the `Templates` directory inside the system library.
    pub fn get_templates_dir() -> PathBuf {
        Self::get_system_library_path().join(templates::TEMPLATES_DIR_NAME)
    }

    /// Resolves the `Templates` directory at a specific root path.
    pub fn get_templates_dir_at(root: &Path) -> PathBuf {
        root.join("system").join(templates::TEMPLATES_DIR_NAME)
    }

    /// Ensures that the `Templates` directory exists inside the system library.
    pub fn ensure_templates_dir() -> std::io::Result<PathBuf> {
        let templates_dir = Self::get_templates_dir();
        templates::create_templates_dir(&templates_dir)?;
        Ok(templates_dir)
    }

    /// Ensures that the `Templates` directory exists at a specific root path (useful for tests).
    pub fn ensure_templates_dir_at(root: &Path) -> std::io::Result<PathBuf> {
        let templates_dir = Self::get_templates_dir_at(root);
        templates::create_templates_dir(&templates_dir)?;
        Ok(templates_dir)
    }

    /// Lists all skill files present in a specified directory, sorted alphabetically by name.
    pub fn list_skill_files_in(dir: &Path) -> Vec<SkillFile> {
        if !dir.exists() || !dir.is_dir() {
            return Vec::new();
        }
        let mut skills = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    let file_name = path
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();
                    if !file_name.starts_with('.') {
                        let name = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or(file_name);
                        skills.push(SkillFile { name, path });
                    }
                }
            }
        }
        skills.sort_by_key(|a| a.name.to_lowercase());
        skills
    }

    /// Ensures that all folders mentioned for the system library (root, Conversations, Skills, Skills/Note, Skills/Folder, Skills/Batch, Templates) exist on disk (VFS-105).
    pub fn ensure_all_system_folders() -> std::io::Result<PathBuf> {
        let root = Self::get_system_library_path();
        Self::ensure_all_system_folders_at(&root)?;
        Ok(root)
    }

    /// Ensures that all system library folders exist at a specific root path (VFS-105).
    pub fn ensure_all_system_folders_at(root: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(root)?;
        std::fs::create_dir_all(root.join("Conversations"))?;
        Self::create_skills_dir(&root.join("Skills"))?;
        templates::create_templates_dir(&root.join(templates::TEMPLATES_DIR_NAME))?;
        Ok(())
    }

    /// Writes a `.keep` sentinel file into `dir` so the folder is visible in
    /// the directory tree even when it contains no skill files (VFS-105).
    /// This is a no-op if the file already exists.
    fn seed_keep_file(dir: &Path) -> std::io::Result<()> {
        let keep = dir.join(".keep");
        if !keep.exists() {
            std::fs::write(keep, "")?;
        }
        Ok(())
    }

    /// Lists all Note skill files from the configured system library (VFS-121).
    pub fn list_note_skills(&self) -> Vec<SkillFile> {
        let note_dir = self
            .content_libraries
            .iter()
            .find(|lib| lib.name == self.system_library_display_name())
            .map(|lib| PathBuf::from(&lib.root_folder).join("Skills").join("Note"))
            .unwrap_or_else(Self::get_skills_note_dir);
        let _ = std::fs::create_dir_all(&note_dir);
        Self::list_skill_files_in(&note_dir)
    }

    /// Lists all Folder skill files from the configured system library (VFS-122).
    pub fn list_folder_skills(&self) -> Vec<SkillFile> {
        let folder_dir = self
            .content_libraries
            .iter()
            .find(|lib| lib.name == self.system_library_display_name())
            .map(|lib| {
                PathBuf::from(&lib.root_folder)
                    .join("Skills")
                    .join("Folder")
            })
            .unwrap_or_else(Self::get_skills_folder_dir);
        let _ = std::fs::create_dir_all(&folder_dir);
        Self::list_skill_files_in(&folder_dir)
    }

    /// Lists all Batch skill files from the configured system library (VFS-123).
    pub fn list_batch_skills(&self) -> Vec<SkillFile> {
        let batch_dir = self
            .content_libraries
            .iter()
            .find(|lib| lib.name == self.system_library_display_name())
            .map(|lib| PathBuf::from(&lib.root_folder).join("Skills").join("Batch"))
            .unwrap_or_else(Self::get_skills_batch_dir);
        let _ = std::fs::create_dir_all(&batch_dir);
        Self::list_skill_files_in(&batch_dir)
    }

    /// Ensures that the system library directory exists at a specific root path (useful for tests).
    pub fn ensure_system_library_dir_at(root: &Path) -> std::io::Result<PathBuf> {
        let path = root.join("system");
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    /// Ensures that the `Conversations` directory exists at a specific root path (useful for tests).
    pub fn ensure_conversations_dir_at(root: &Path) -> std::io::Result<PathBuf> {
        let path = root.join("system").join("Conversations");
        std::fs::create_dir_all(&path)?;
        Ok(path)
    }

    /// Construct a `ContentLibrary` representation for the system library (VFS-100..105, VFS-120).
    pub fn get_or_create_system_library(&self) -> ContentLibrary {
        let root =
            Self::ensure_all_system_folders().unwrap_or_else(|_| Self::get_system_library_path());
        let root_folder = root.to_string_lossy().to_string();
        ContentLibrary {
            root_folder,
            name: self.system_library_display_name().to_string(),
            kind: "text".to_string(),
            readonly: false,
            priority: 0,
        }
    }

    /// Construct a `ContentLibrary` representation for the system library rooted at a specific path.
    pub fn get_or_create_system_library_at(&self, root_system_dir: &Path) -> ContentLibrary {
        let _ = Self::ensure_all_system_folders_at(root_system_dir);
        let root_folder = root_system_dir.to_string_lossy().to_string();
        ContentLibrary {
            root_folder,
            name: self.system_library_display_name().to_string(),
            kind: "text".to_string(),
            readonly: false,
            priority: 0,
        }
    }

    /// Ensures that the system library exists on disk and is present in `content_libraries` (VFS-100..105, VFS-120).
    pub fn ensure_system_library_present(&mut self) {
        let system_path =
            Self::ensure_all_system_folders().unwrap_or_else(|_| Self::get_system_library_path());
        self.ensure_system_library_present_at(&system_path);
    }

    /// Ensures that the system library rooted at `system_path` is present in `content_libraries`.
    pub fn ensure_system_library_present_at(&mut self, system_path: &Path) {
        let _ = Self::ensure_all_system_folders_at(system_path);
        let mut path_str = system_path
            .canonicalize()
            .unwrap_or_else(|_| system_path.to_path_buf())
            .to_string_lossy()
            .to_string();
        if path_str.starts_with(r"\\?\") {
            path_str = path_str[4..].to_string();
        }
        let raw_path_str = system_path.to_string_lossy().to_string();
        let display_name = self.system_library_display_name().to_string();
        let has_custom_display_name = self.system_library_name.is_some();

        if let Some(existing) = self.content_libraries.iter_mut().find(|lib| {
            lib.root_folder == path_str
                || lib.root_folder == raw_path_str
                || (has_custom_display_name && lib.name == display_name)
        }) {
            existing.name = display_name;
            existing.root_folder = path_str;
            existing.kind = "text".to_string();
            existing.readonly = false;
            existing.priority = 0;
        } else {
            self.content_libraries.insert(
                0,
                crate::config::ContentLibrary {
                    root_folder: path_str,
                    name: display_name,
                    kind: "text".to_string(),
                    readonly: false,
                    priority: 0,
                },
            );
        }
    }

    /// Find the best model for a given use_case (lowest cost among matches).
    ///
    /// A model with no configured price counts as free: `cost` defaults to `0`
    /// ([CONFIG-006], [CONFIG-008]), and equal-cost ties resolve deterministically
    /// by model key.
    pub fn model_for_use_case(&self, use_case: impl AsRef<str>) -> Option<(&String, &LlmConfig)> {
        crate::agent::config::model_for_use_case_from_map(&self.models, use_case.as_ref())
    }

    /// Find all models tied for the minimum cost for a given use_case.
    ///
    /// An unpriced model defaults to a cost of `0` ([CONFIG-006]), so it is
    /// returned alongside any explicitly free model whenever either is the
    /// cheapest match. Returned in deterministic key order.
    pub fn models_for_use_case_min_cost(
        &self,
        use_case: impl AsRef<str>,
    ) -> Vec<(&String, &LlmConfig)> {
        let uc_ref = use_case.as_ref();
        let mut candidates: Vec<_> = self
            .models
            .iter()
            .filter(|(_, cfg)| cfg.has_use_case(uc_ref) && cfg.supports_use_case(uc_ref))
            .collect();
        if candidates.is_empty() {
            return vec![];
        }
        let min_cost = candidates
            .iter()
            .map(|(_, cfg)| cfg.get_cost())
            .min()
            .unwrap();
        candidates.retain(|(_, cfg)| cfg.get_cost() == min_cost);
        candidates.sort_by_key(|(key, _)| key.as_str());
        candidates
    }

    /// Determine the active chat model key: explicit `selected_chat_model` if valid,
    /// falling back to the lowest-cost model with "chat" use_case, then the first model
    /// lexicographically.
    pub fn current_chat_model_key(&self) -> Option<String> {
        if let Some(selected) = &self.selected_chat_model
            && self.models.contains_key(selected)
        {
            return Some(selected.clone());
        }
        self.model_for_use_case("chat")
            .map(|(key, _)| key.clone())
            .or_else(|| self.models.keys().min().cloned())
    }

    /// Select a chat model, preferring the explicitly chosen `selected_chat_model`,
    /// then the lowest-cost `"chat"` model (preferring configured credentials),
    /// falling back to the first available model, and rejecting default/empty keys.
    pub fn select_chat_model(&self) -> Result<&LlmConfig, String> {
        crate::agent::config::select_chat_model_from_map(
            &self.models,
            self.selected_chat_model.as_deref(),
        )
    }

    /// Validate configuration, returning a list of warnings.
    pub fn validate(&self) -> Vec<String> {
        let mut warnings = Vec::new();

        // Check models have valid use_case values
        let valid_use_cases = ["chat", "embeddings", "vision"];
        for (key, cfg) in &self.models {
            for uc in &cfg.use_case {
                if !valid_use_cases.contains(&uc.as_str()) {
                    warnings.push(format!("Model '{}' has unknown use_case: '{}'", key, uc));
                }
            }
        }

        // Check at least one chat model exists when models are configured
        if !self.models.is_empty() && !self.models.values().any(|m| m.has_use_case("chat")) {
            warnings.push("No model configured with 'chat' use_case".to_string());
        }

        warnings
    }
}

/// Resolve the configuration file path. Respects `FASTMD_CONFIG_PATH` if set,
/// falling back to `%APPDATA%\fastmd\config.yaml` on Windows or `~/.fastmd.yaml`.
pub fn get_config_path() -> PathBuf {
    if let Ok(override_path) = std::env::var("FASTMD_CONFIG_PATH")
        && !override_path.is_empty()
    {
        return PathBuf::from(override_path);
    }
    if let Ok(app_data) = std::env::var("APPDATA") {
        PathBuf::from(app_data).join("fastmd").join("config.yaml")
    } else if let Ok(user_profile) = std::env::var("USERPROFILE") {
        PathBuf::from(user_profile).join(".fastmd.yaml")
    } else {
        PathBuf::from(".fastmd.yaml")
    }
}

/// Handler for persisting application configuration.
///
/// Implementations decouple configuration serialization and persistence from
/// application and command logic, allowing tests to run with mock or noop
/// storage without touching production configuration files.
pub trait ConfigStorageHandler: Send + Sync {
    /// Persist the application configuration.
    fn save_config(&self, config: &AppConfig) -> Result<PathBuf, String>;

    /// Return the directory backing this configuration handler when file-backed
    /// (for example to locate sibling credential/token stores per [RUST-024]).
    /// In-memory and noop handlers return `None`.
    fn config_dir(&self) -> Option<&Path> {
        None
    }
}

/// A [`ConfigStorageHandler`] implementation that saves to a filesystem path.
#[derive(Debug, Clone)]
pub struct FileConfigStorage {
    path: PathBuf,
}

impl FileConfigStorage {
    /// Create a new [`FileConfigStorage`] pointing to `path`.
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Returns the path where configuration is saved.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl ConfigStorageHandler for FileConfigStorage {
    fn save_config(&self, config: &AppConfig) -> Result<PathBuf, String> {
        save_config_to_path(config, &self.path)
    }

    fn config_dir(&self) -> Option<&Path> {
        self.path.parent().filter(|p| !p.as_os_str().is_empty())
    }
}

/// A [`ConfigStorageHandler`] implementation that discards writes.
/// Used in test harnesses and empty app states to guarantee no files on disk are touched.
#[derive(Debug, Clone, Default)]
pub struct NoopConfigStorage;

impl ConfigStorageHandler for NoopConfigStorage {
    fn save_config(&self, _config: &AppConfig) -> Result<PathBuf, String> {
        Ok(PathBuf::new())
    }
}

/// A [`ConfigStorageHandler`] implementation that records saved configurations in memory.
/// Useful for unit testing configuration updates without performing disk I/O.
#[derive(Debug, Default)]
pub struct InMemoryConfigStorage {
    saved: std::sync::Mutex<Vec<AppConfig>>,
}

impl InMemoryConfigStorage {
    /// Create a new empty in-memory config storage.
    pub fn new() -> Self {
        Self::default()
    }

    /// Retrieve clones of all configurations saved so far.
    pub fn saved_configs(&self) -> Vec<AppConfig> {
        self.saved.lock().unwrap().clone()
    }

    /// Retrieve the most recently saved configuration, if any.
    pub fn latest_config(&self) -> Option<AppConfig> {
        self.saved.lock().unwrap().last().cloned()
    }
}

impl ConfigStorageHandler for InMemoryConfigStorage {
    fn save_config(&self, config: &AppConfig) -> Result<PathBuf, String> {
        self.saved.lock().unwrap().push(config.clone());
        Ok(PathBuf::from("in-memory"))
    }
}

/// Load the application configuration from the platform-default location
/// (resolved via [`get_config_path`]). Thin wrapper around the path-based
/// loader for production callers.
pub fn load_config() -> AppConfig {
    load_config_from_path(&get_config_path(), None)
}

/// Persist the supplied configuration to the platform-default
/// location. Returns the path written on success. The parent
/// directory is created if it does not exist.
///
/// # Safety Guard
/// In test environments (under `cargo test` or `cargo nextest`), this function
/// panics to prevent accidental overwriting of live user configurations.
/// Production code running inside the orchestrator MUST use the injected
/// [`ConfigStorageHandler`] instead.
pub fn save_config(config: &AppConfig) -> Result<PathBuf, String> {
    #[cfg(test)]
    {
        let _ = config;
        panic!(
            "FATAL: save_config() was called in a test context. Production config must never be mutated during tests; use an injected ConfigStorageHandler or save_config_to_path with a temporary file."
        );
    }
    #[allow(unreachable_code)]
    {
        if std::env::var("NEXTEST").is_ok() || std::env::var("FASTMD_IS_TESTING").is_ok() {
            panic!(
                "FATAL: save_config() was called under a test runner. Production config must never be mutated during tests; use an injected ConfigStorageHandler or save_config_to_path with a temporary file."
            );
        }
        save_config_to_path(config, &get_config_path())
    }
}

/// Persist the supplied configuration to an explicit path. See
/// [`save_config`] for the platform-default wrapper.
pub fn save_config_to_path(config: &AppConfig, path: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "failed to create config parent dir {}: {e}",
                parent.display()
            )
        })?;
    }
    let yaml = serde_norway::to_string(config)
        .map_err(|e| format!("failed to serialise AppConfig to YAML: {e}"))?;
    std::fs::write(path, yaml)
        .map_err(|e| format!("failed to write config to {}: {e}", path.display()))?;
    Ok(path.to_path_buf())
}

/// Load the application configuration from an explicit file path.
///
/// Behaviour:
/// - If the file exists and parses cleanly, return the parsed config.
/// - If the file exists but is unreadable or unparseable, log a `tracing`
///   error and fall back to [`AppConfig::default`].
/// - If the file does not exist, create the parent directory and write a
///   default-config YAML so subsequent loads succeed, then return the
///   default.
///
/// Taking an explicit path (rather than reading `APPDATA` from the
/// environment) makes the function deterministic for tests and prevents
/// parallel tests from racing on the process-wide environment.
pub(crate) fn load_config_from_path(config_path: &Path, system_path: Option<&Path>) -> AppConfig {
    if config_path.exists() {
        match std::fs::read_to_string(config_path) {
            Ok(content) => match serde_norway::from_str::<AppConfig>(&content) {
                Ok(mut config) => {
                    if let Some(sys_path) = system_path {
                        config.ensure_system_library_present_at(sys_path);
                    } else {
                        config.ensure_system_library_present();
                    }
                    return config;
                }
                Err(err) => {
                    tracing::error!(
                        name = "config.parse.failed",
                        error_code = crate::error_codes::config::LOAD_FAILED,
                        path = %config_path.display(),
                        error = %err,
                        "Failed to parse config file. Using default configuration."
                    );
                }
            },
            Err(err) => {
                tracing::error!(
                    name = "config.read.failed",
                    error_code = crate::error_codes::config::LOAD_FAILED,
                    path = %config_path.display(),
                    error = %err,
                    "Failed to read config file from disk. Using default configuration. Likely cause: missing file, incorrect permissions, or disk error. Operator should ensure the file exists and is readable."
                );
            }
        }
    } else {
        if let Some(parent) = config_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut default_config = AppConfig::default();
        if let Some(sys_path) = system_path {
            default_config.ensure_system_library_present_at(sys_path);
        } else {
            default_config.ensure_system_library_present();
        }
        if let Ok(yaml_str) = serde_norway::to_string(&default_config) {
            let _ = std::fs::write(config_path, yaml_str);
        }
        return default_config;
    }
    let mut fallback = AppConfig::default();
    if let Some(sys_path) = system_path {
        fallback.ensure_system_library_present_at(sys_path);
    } else {
        fallback.ensure_system_library_present();
    }
    fallback
}

// ---------------------------------------------------------------------------
// Tests live in the sibling `config_tests.rs` sidecar.
// ---------------------------------------------------------------------------

#[cfg(test)]
#[path = "config_tests.rs"]
mod tests;
