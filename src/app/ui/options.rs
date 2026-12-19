//! Framework-free Options dialog domain model, validation, and list CRUD state machine.
//!
//! Holds the draft state for the seven user-editable application settings
//! (`models`, `searxng_url`, `jmap_clients`, `caldav_clients`,
//! `content_libraries`, `inline_editor_enabled`, and `table_width_strategy`),
//! along with a generic Add / Edit / Remove state machine shared across all
//! four list settings.
//!
//! Unit tests live in the sibling `options_tests.rs` sidecar.

use std::collections::HashMap;

use crate::config::{
    AppConfig, CalDavClient, ContentLibrary, JmapClient, LlmBackendKind, LlmConfig,
};
use crate::markdown::table_width::DeficitStrategy;

/// Placeholder substituted for secrets in `Debug` output ([NFR-009]).
const REDACTED: &str = "[REDACTED]";

/// Allowed plain HTTP URL scheme prefix.
const HTTP_SCHEME_PREFIX: &str = "http://";

/// Allowed HTTPS URL scheme prefix.
const HTTPS_SCHEME_PREFIX: &str = "https://";

/// Standard chat use-case tag for [`LlmConfig`].
pub const USE_CASE_CHAT: &str = "chat";

/// Standard embeddings use-case tag for [`LlmConfig`].
pub const USE_CASE_EMBEDDINGS: &str = "embeddings";

/// Standard vision use-case tag for [`LlmConfig`].
pub const USE_CASE_VISION: &str = "vision";

/// Standard text content-library kind.
pub const LIBRARY_KIND_TEXT: &str = "text";

/// Standard image content-library kind.
pub const LIBRARY_KIND_IMAGE: &str = "image";

/// Standard selectable content-library kinds in presentation order.
pub const STANDARD_LIBRARY_KINDS: [&str; 2] = [LIBRARY_KIND_TEXT, LIBRARY_KIND_IMAGE];

/// Default text value for a newly added content library's priority input.
pub const DEFAULT_LIBRARY_PRIORITY_INPUT: &str = "0";

/// Validation message emitted when a required field is empty or whitespace-only.
pub const ERR_REQUIRED: &str = "This field is required.";

/// Validation message emitted when a URL does not start with `http://` or `https://`.
pub const ERR_INVALID_URL_SCHEME: &str = "URL must start with http:// or https://.";

/// Validation message emitted when an integer input cannot be parsed as `i32`.
pub const ERR_INVALID_INTEGER: &str = "Must be a valid whole number.";

/// Validation message emitted when an entry name collides with another entry.
pub const ERR_DUPLICATE_NAME: &str = "An entry with this name already exists.";

/// Validation message emitted when a model has no use cases selected.
pub const ERR_USE_CASE_REQUIRED: &str = "Select at least one use case.";

/// Separator joined between fields in safe list-row summaries.
const SUMMARY_SEPARATOR: &str = " · ";

/// Label shown in a model summary when cost is unset or zero.
const SUMMARY_COST_FREE: &str = "free";

/// Prefix shown before a non-zero numeric model cost in summaries.
const SUMMARY_COST_PREFIX: &str = "cost ";

/// Fallback text when a model has no use cases configured.
const SUMMARY_USE_CASES_NONE: &str = "no use cases";

/// Separator between multiple use-case names in a model summary.
const SUMMARY_USE_CASE_JOIN: &str = ", ";

/// Read-only access mode label for a content-library summary.
const SUMMARY_READONLY: &str = "read-only";

/// Writable access mode label for a content-library summary.
const SUMMARY_WRITABLE: &str = "writable";

/// Prefix before a content library's priority in summaries.
const SUMMARY_PRIORITY_PREFIX: &str = "priority ";

/// Separator between username and URL in a CalDAV client summary.
const SUMMARY_AT_SEPARATOR: &str = " @ ";

// ---------------------------------------------------------------------------
// Command Payload
// ---------------------------------------------------------------------------

/// Self-contained payload carrying the seven settings edited in the Options
/// dialog ([FMD-068]).
///
/// `Debug` delegates to [`LlmConfig`], [`JmapClient`], and [`CalDavClient`],
/// each of which redacts credentials (`api_key`, `token`, `password`) as
/// `"[REDACTED]"` ([NFR-009]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionsUpdate {
    /// Configured LLM models keyed by user-facing alias.
    pub models: HashMap<String, LlmConfig>,
    /// Optional SearXNG search endpoint (`None` disables web search).
    pub searxng_url: Option<String>,
    /// Configured JMAP email clients keyed by name.
    pub jmap_clients: HashMap<String, JmapClient>,
    /// Configured CalDAV / CardDAV clients keyed by name.
    pub caldav_clients: HashMap<String, CalDavClient>,
    /// Configured content libraries in priority/display order.
    pub content_libraries: Vec<ContentLibrary>,
    /// Whether the built-in inline markdown editor is enabled.
    pub inline_editor_enabled: bool,
    /// Serialised table-width deficit strategy (see [`DeficitStrategy::to_config`]).
    pub table_width_strategy: String,
}

// ---------------------------------------------------------------------------
// Navigation Sections
// ---------------------------------------------------------------------------

/// Category tabs / sections in the Options dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OptionsSection {
    /// General application settings (`searxng_url`, `inline_editor_enabled`,
    /// `table_width_strategy`).
    #[default]
    General,
    /// LLM model catalogue (`models`).
    Models,
    /// JMAP email integrations (`jmap_clients`).
    JmapClients,
    /// CalDAV / CardDAV integrations (`caldav_clients`).
    CalDavClients,
    /// Content library folders (`content_libraries`).
    ContentLibraries,
}

impl OptionsSection {
    /// All Options dialog sections in display order.
    pub const ALL: [OptionsSection; 5] = [
        Self::General,
        Self::Models,
        Self::JmapClients,
        Self::CalDavClients,
        Self::ContentLibraries,
    ];
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Identifies a specific editable field within the Options dialog so inline
/// validation errors can be matched directly to their input control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OptionsField {
    /// General: SearXNG endpoint URL.
    SearxngUrl,
    /// Model sub-editor: map key / alias name.
    ModelName,
    /// Model sub-editor: provider model identifier.
    ModelId,
    /// Model sub-editor: API base URL.
    ModelApiUrl,
    /// Model sub-editor: optional integer cost.
    ModelCost,
    /// Model sub-editor: selected use cases.
    ModelUseCase,
    /// JMAP client sub-editor: map key / client name.
    JmapName,
    /// JMAP client sub-editor: server URL.
    JmapUrl,
    /// JMAP client sub-editor: authentication token.
    JmapToken,
    /// CalDAV client sub-editor: map key / client name.
    CalDavName,
    /// CalDAV client sub-editor: server URL.
    CalDavUrl,
    /// CalDAV client sub-editor: account username.
    CalDavUsername,
    /// CalDAV client sub-editor: account password.
    CalDavPassword,
    /// Content library sub-editor: display name.
    LibraryName,
    /// Content library sub-editor: root folder path.
    LibraryRootFolder,
    /// Content library sub-editor: library kind (`text`, `image`, or custom).
    LibraryKind,
    /// Content library sub-editor: integer priority.
    LibraryPriority,
}

/// Machine-readable reason why an [`OptionsField`] failed validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ValidationError {
    /// Required text field was empty or whitespace-only.
    Required,
    /// URL lacked an `http://` or `https://` scheme (or host / contained spaces).
    InvalidUrlScheme,
    /// Numeric field could not be parsed as a signed 32-bit integer.
    InvalidInteger,
    /// Keyed entry name duplicated another entry in the same map.
    DuplicateName,
    /// Model had no use cases checked or preserved.
    UseCaseRequired,
}

impl ValidationError {
    /// Human-readable validation message for this error kind.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::Required => ERR_REQUIRED,
            Self::InvalidUrlScheme => ERR_INVALID_URL_SCHEME,
            Self::InvalidInteger => ERR_INVALID_INTEGER,
            Self::DuplicateName => ERR_DUPLICATE_NAME,
            Self::UseCaseRequired => ERR_USE_CASE_REQUIRED,
        }
    }
}

/// One inline validation error attached to a specific [`OptionsField`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldError {
    /// Field that failed validation.
    pub field: OptionsField,
    /// Reason the field failed validation.
    pub error: ValidationError,
}

impl FieldError {
    /// Construct a new [`FieldError`].
    #[must_use]
    pub const fn new(field: OptionsField, error: ValidationError) -> Self {
        Self { field, error }
    }

    /// Human-readable message for this field error.
    #[must_use]
    pub const fn message(&self) -> &'static str {
        self.error.message()
    }
}

/// Returns the first validation error message for `field`, if present in `errors`.
#[must_use]
pub fn first_error_for(errors: &[FieldError], field: OptionsField) -> Option<&'static str> {
    errors
        .iter()
        .find(|err| err.field == field)
        .map(FieldError::message)
}

/// Returns `true` when `raw` (after trimming) starts with `http://` or
/// `https://`, has non-empty host content after the scheme, and contains no
/// internal whitespace.
#[must_use]
pub fn is_valid_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix(HTTP_SCHEME_PREFIX)
        .or_else(|| trimmed.strip_prefix(HTTPS_SCHEME_PREFIX));
    match rest {
        Some(after_scheme) => {
            !after_scheme.is_empty() && !after_scheme.chars().any(char::is_whitespace)
        }
        None => false,
    }
}

/// Normalise an optional string by trimming whitespace and turning empty values
/// into `None`.
fn normalize_optional_trimmed(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Validate a required map key (`name`) against an existing map, allowing
/// `original_key` to keep its own name while editing.
fn validate_map_key<V>(
    raw_name: &str,
    field: OptionsField,
    existing: &HashMap<String, V>,
    original_key: Option<&str>,
    errors: &mut Vec<FieldError>,
) {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        errors.push(FieldError::new(field, ValidationError::Required));
    } else if existing.contains_key(trimmed) && original_key != Some(trimmed) {
        errors.push(FieldError::new(field, ValidationError::DuplicateName));
    }
}

/// Validate a required HTTP/HTTPS URL field.
fn validate_required_url(raw_url: &str, field: OptionsField, errors: &mut Vec<FieldError>) {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        errors.push(FieldError::new(field, ValidationError::Required));
    } else if !is_valid_http_url(trimmed) {
        errors.push(FieldError::new(field, ValidationError::InvalidUrlScheme));
    }
}

/// Validate an optional HTTP/HTTPS URL field (empty is allowed).
fn validate_optional_url(raw_url: &str, field: OptionsField, errors: &mut Vec<FieldError>) {
    let trimmed = raw_url.trim();
    if !trimmed.is_empty() && !is_valid_http_url(trimmed) {
        errors.push(FieldError::new(field, ValidationError::InvalidUrlScheme));
    }
}

// ---------------------------------------------------------------------------
// Generic List CRUD State Machine
// ---------------------------------------------------------------------------

/// Consistent Add / Edit / Remove state machine shared across all four list
/// settings in the Options dialog (`models`, `jmap_clients`, `caldav_clients`,
/// and `content_libraries`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ListEditorMode<K, D> {
    /// Viewing the list with no active sub-editor or removal prompt.
    #[default]
    Browsing,
    /// Adding a new item using the given draft form.
    Adding(D),
    /// Editing an existing item identified by `original`.
    Editing {
        /// Original key or index of the item being edited.
        original: K,
        /// Editable form draft for the item.
        draft: D,
    },
    /// Confirming removal of the item identified by `key`.
    ConfirmingRemove {
        /// Key or index of the item to remove upon confirmation.
        key: K,
        /// Non-secret display label shown in the confirmation prompt.
        label: String,
    },
}

impl<K, D> ListEditorMode<K, D> {
    /// Returns `true` when the list is in the default [`Self::Browsing`] state.
    #[must_use]
    pub fn is_browsing(&self) -> bool {
        matches!(self, Self::Browsing)
    }

    /// Returns `true` when an Add or Edit form is currently open.
    #[must_use]
    pub fn is_editing_form(&self) -> bool {
        matches!(self, Self::Adding(_) | Self::Editing { .. })
    }

    /// Returns `true` when a remove-confirmation prompt is currently open.
    #[must_use]
    pub fn is_confirming_remove(&self) -> bool {
        matches!(self, Self::ConfirmingRemove { .. })
    }

    /// Return the active item draft when in [`Self::Adding`] or [`Self::Editing`].
    #[must_use]
    pub fn draft(&self) -> Option<&D> {
        match self {
            Self::Adding(draft) | Self::Editing { draft, .. } => Some(draft),
            Self::Browsing | Self::ConfirmingRemove { .. } => None,
        }
    }

    /// Return a mutable reference to the active item draft when in
    /// [`Self::Adding`] or [`Self::Editing`].
    pub fn draft_mut(&mut self) -> Option<&mut D> {
        match self {
            Self::Adding(draft) | Self::Editing { draft, .. } => Some(draft),
            Self::Browsing | Self::ConfirmingRemove { .. } => None,
        }
    }

    /// Return the original key when in [`Self::Editing`].
    #[must_use]
    pub fn original_key(&self) -> Option<&K> {
        match self {
            Self::Editing { original, .. } => Some(original),
            Self::Browsing | Self::Adding(_) | Self::ConfirmingRemove { .. } => None,
        }
    }

    /// Return the confirmation display label when in [`Self::ConfirmingRemove`].
    #[must_use]
    pub fn confirming_remove_label(&self) -> Option<&str> {
        match self {
            Self::ConfirmingRemove { label, .. } => Some(label.as_str()),
            Self::Browsing | Self::Adding(_) | Self::Editing { .. } => None,
        }
    }

    /// Cancel the active Add, Edit, or ConfirmingRemove state and return to
    /// [`Self::Browsing`].
    pub fn cancel(&mut self) {
        *self = Self::Browsing;
    }
}

// ---------------------------------------------------------------------------
// Item Drafts
// ---------------------------------------------------------------------------

/// Editable form state for one [`LlmConfig`] entry in `models`.
///
/// `Debug` redacts [`Self::api_key`] as `"[REDACTED]"` ([NFR-009]).
#[derive(Clone, PartialEq, Eq)]
pub struct ModelDraft {
    /// Map key / alias identifying this model in `AppConfig::models`.
    pub name: String,
    /// Provider model identifier sent to the LLM API.
    pub model: String,
    /// HTTP/HTTPS endpoint URL for the LLM API.
    pub api_url: String,
    /// API authentication key (optional for local endpoints).
    pub api_key: String,
    /// Optional integer cost input; blank maps to `None`.
    pub cost_input: String,
    /// Whether this model serves the standard `"chat"` use case.
    pub use_case_chat: bool,
    /// Whether this model serves the standard `"embeddings"` use case.
    pub use_case_embeddings: bool,
    /// Whether this model serves the standard `"vision"` use case.
    pub use_case_vision: bool,
    /// Custom / non-standard use cases preserved across round-trip edits.
    pub extra_use_cases: Vec<String>,
    /// Transport/auth backend preserved across round-trip edits.
    pub backend: LlmBackendKind,
    /// Optional OAuth client ID override preserved across round-trip edits.
    pub oauth_client_id: Option<String>,
}

impl std::fmt::Debug for ModelDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelDraft")
            .field("name", &self.name)
            .field("model", &self.model)
            .field("api_url", &self.api_url)
            .field("api_key", &REDACTED)
            .field("cost_input", &self.cost_input)
            .field("use_case_chat", &self.use_case_chat)
            .field("use_case_embeddings", &self.use_case_embeddings)
            .field("use_case_vision", &self.use_case_vision)
            .field("extra_use_cases", &self.extra_use_cases)
            .field("backend", &self.backend)
            .field("oauth_client_id", &self.oauth_client_id)
            .finish()
    }
}

impl Default for ModelDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            model: String::new(),
            api_url: String::new(),
            api_key: String::new(),
            cost_input: String::new(),
            use_case_chat: true,
            use_case_embeddings: false,
            use_case_vision: false,
            extra_use_cases: Vec::new(),
            backend: LlmBackendKind::default(),
            oauth_client_id: None,
        }
    }
}

impl ModelDraft {
    /// Construct a fresh draft for adding a model (`chat` selected by default).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a draft populated from an existing model map entry, preserving
    /// any custom use cases outside `chat`, `embeddings`, and `vision`.
    #[must_use]
    pub fn from_entry(name: &str, cfg: &LlmConfig) -> Self {
        let mut use_case_chat = false;
        let mut use_case_embeddings = false;
        let mut use_case_vision = false;
        let mut extra_use_cases = Vec::new();

        for uc in &cfg.use_case {
            match uc.as_str() {
                USE_CASE_CHAT => use_case_chat = true,
                USE_CASE_EMBEDDINGS => use_case_embeddings = true,
                USE_CASE_VISION => use_case_vision = true,
                _ => {
                    if !extra_use_cases.contains(uc) {
                        extra_use_cases.push(uc.clone());
                    }
                }
            }
        }

        Self {
            name: name.to_string(),
            model: cfg.model.clone(),
            api_url: cfg.api_url.clone(),
            api_key: cfg.api_key.clone(),
            cost_input: cfg.cost.map(|c| c.to_string()).unwrap_or_default(),
            use_case_chat,
            use_case_embeddings,
            use_case_vision,
            extra_use_cases,
            backend: cfg.backend,
            oauth_client_id: cfg.oauth_client_id.clone(),
        }
    }

    /// Validate this draft against `existing` models. When editing an existing
    /// entry, pass its `original_key` so keeping the same key is allowed.
    #[must_use]
    pub fn validate(
        &self,
        existing: &HashMap<String, LlmConfig>,
        original_key: Option<&str>,
    ) -> Vec<FieldError> {
        let mut errors = Vec::new();

        validate_map_key(
            &self.name,
            OptionsField::ModelName,
            existing,
            original_key,
            &mut errors,
        );

        if self.model.trim().is_empty() {
            errors.push(FieldError::new(
                OptionsField::ModelId,
                ValidationError::Required,
            ));
        }

        if self.backend == LlmBackendKind::ChatGptOAuth {
            validate_optional_url(&self.api_url, OptionsField::ModelApiUrl, &mut errors);
        } else {
            validate_required_url(&self.api_url, OptionsField::ModelApiUrl, &mut errors);
        }

        let cost_trimmed = self.cost_input.trim();
        if !cost_trimmed.is_empty() && cost_trimmed.parse::<i32>().is_err() {
            errors.push(FieldError::new(
                OptionsField::ModelCost,
                ValidationError::InvalidInteger,
            ));
        }

        if !self.has_any_use_case() {
            errors.push(FieldError::new(
                OptionsField::ModelUseCase,
                ValidationError::UseCaseRequired,
            ));
        }

        errors
    }

    /// Returns `true` when at least one standard or custom use case is active.
    #[must_use]
    pub fn has_any_use_case(&self) -> bool {
        self.use_case_chat
            || self.use_case_embeddings
            || self.use_case_vision
            || !self.extra_use_cases.is_empty()
    }

    /// Validate and convert this draft into a `(key, LlmConfig)` entry.
    pub fn to_entry(
        &self,
        existing: &HashMap<String, LlmConfig>,
        original_key: Option<&str>,
    ) -> Result<(String, LlmConfig), Vec<FieldError>> {
        let errors = self.validate(existing, original_key);
        if !errors.is_empty() {
            return Err(errors);
        }

        let cost_trimmed = self.cost_input.trim();
        let cost = if cost_trimmed.is_empty() {
            None
        } else {
            cost_trimmed.parse::<i32>().ok()
        };

        let mut use_case = Vec::new();
        if self.use_case_chat {
            use_case.push(USE_CASE_CHAT.to_string());
        }
        if self.use_case_embeddings {
            use_case.push(USE_CASE_EMBEDDINGS.to_string());
        }
        if self.use_case_vision {
            use_case.push(USE_CASE_VISION.to_string());
        }
        for extra in &self.extra_use_cases {
            if !extra.trim().is_empty() && !use_case.contains(extra) {
                use_case.push(extra.clone());
            }
        }

        Ok((
            self.name.trim().to_string(),
            LlmConfig {
                model: self.model.trim().to_string(),
                backend: self.backend,
                api_url: self.api_url.trim().to_string(),
                api_key: self.api_key.trim().to_string(),
                oauth_client_id: self.oauth_client_id.clone(),
                cost,
                use_case,
            },
        ))
    }
}

/// Editable form state for one [`JmapClient`] entry in `jmap_clients`.
///
/// `Debug` redacts [`Self::token`] as `"[REDACTED]"` ([NFR-009]).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct JmapClientDraft {
    /// Map key / client name.
    pub name: String,
    /// JMAP session endpoint URL.
    pub url: String,
    /// JMAP bearer token.
    pub token: String,
}

impl std::fmt::Debug for JmapClientDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JmapClientDraft")
            .field("name", &self.name)
            .field("url", &self.url)
            .field("token", &REDACTED)
            .finish()
    }
}

impl JmapClientDraft {
    /// Construct a fresh, empty JMAP client draft.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a draft populated from an existing JMAP client map entry.
    #[must_use]
    pub fn from_entry(name: &str, client: &JmapClient) -> Self {
        Self {
            name: name.to_string(),
            url: client.url.clone(),
            token: client.token.clone(),
        }
    }

    /// Validate this draft against `existing` JMAP clients.
    #[must_use]
    pub fn validate(
        &self,
        existing: &HashMap<String, JmapClient>,
        original_key: Option<&str>,
    ) -> Vec<FieldError> {
        let mut errors = Vec::new();

        validate_map_key(
            &self.name,
            OptionsField::JmapName,
            existing,
            original_key,
            &mut errors,
        );
        validate_required_url(&self.url, OptionsField::JmapUrl, &mut errors);

        if self.token.trim().is_empty() {
            errors.push(FieldError::new(
                OptionsField::JmapToken,
                ValidationError::Required,
            ));
        }

        errors
    }

    /// Validate and convert this draft into a `(key, JmapClient)` entry.
    pub fn to_entry(
        &self,
        existing: &HashMap<String, JmapClient>,
        original_key: Option<&str>,
    ) -> Result<(String, JmapClient), Vec<FieldError>> {
        let errors = self.validate(existing, original_key);
        if !errors.is_empty() {
            return Err(errors);
        }

        Ok((
            self.name.trim().to_string(),
            JmapClient {
                url: self.url.trim().to_string(),
                token: self.token.trim().to_string(),
            },
        ))
    }
}

/// Editable form state for one [`CalDavClient`] entry in `caldav_clients`.
///
/// `Debug` redacts [`Self::password`] as `"[REDACTED]"` ([NFR-009]).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CalDavClientDraft {
    /// Map key / client name.
    pub name: String,
    /// CalDAV / CardDAV endpoint URL.
    pub url: String,
    /// Account username.
    pub username: String,
    /// Account password or app-specific password.
    pub password: String,
}

impl std::fmt::Debug for CalDavClientDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CalDavClientDraft")
            .field("name", &self.name)
            .field("url", &self.url)
            .field("username", &self.username)
            .field("password", &REDACTED)
            .finish()
    }
}

impl CalDavClientDraft {
    /// Construct a fresh, empty CalDAV client draft.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a draft populated from an existing CalDAV client map entry.
    #[must_use]
    pub fn from_entry(name: &str, client: &CalDavClient) -> Self {
        Self {
            name: name.to_string(),
            url: client.url.clone(),
            username: client.username.clone(),
            password: client.password.clone(),
        }
    }

    /// Validate this draft against `existing` CalDAV clients.
    #[must_use]
    pub fn validate(
        &self,
        existing: &HashMap<String, CalDavClient>,
        original_key: Option<&str>,
    ) -> Vec<FieldError> {
        let mut errors = Vec::new();

        validate_map_key(
            &self.name,
            OptionsField::CalDavName,
            existing,
            original_key,
            &mut errors,
        );
        validate_required_url(&self.url, OptionsField::CalDavUrl, &mut errors);

        if self.username.trim().is_empty() {
            errors.push(FieldError::new(
                OptionsField::CalDavUsername,
                ValidationError::Required,
            ));
        }

        if self.password.trim().is_empty() {
            errors.push(FieldError::new(
                OptionsField::CalDavPassword,
                ValidationError::Required,
            ));
        }

        errors
    }

    /// Validate and convert this draft into a `(key, CalDavClient)` entry.
    pub fn to_entry(
        &self,
        existing: &HashMap<String, CalDavClient>,
        original_key: Option<&str>,
    ) -> Result<(String, CalDavClient), Vec<FieldError>> {
        let errors = self.validate(existing, original_key);
        if !errors.is_empty() {
            return Err(errors);
        }

        Ok((
            self.name.trim().to_string(),
            CalDavClient {
                url: self.url.trim().to_string(),
                username: self.username.trim().to_string(),
                password: self.password.clone(),
            },
        ))
    }
}

/// Editable form state for one [`ContentLibrary`] entry in `content_libraries`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentLibraryDraft {
    /// User-facing library name.
    pub name: String,
    /// Root filesystem folder path for the library.
    pub root_folder: String,
    /// Library kind (defaults to `"text"`; standard choices `"text"` / `"image"`,
    /// while preserving any custom value on edit).
    pub kind: String,
    /// Whether the library is read-only (defaults to `true` matching serde).
    pub readonly: bool,
    /// Integer priority input (defaults to `"0"`).
    pub priority_input: String,
}

impl Default for ContentLibraryDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            root_folder: String::new(),
            kind: LIBRARY_KIND_TEXT.to_string(),
            readonly: true,
            priority_input: DEFAULT_LIBRARY_PRIORITY_INPUT.to_string(),
        }
    }
}

impl ContentLibraryDraft {
    /// Construct a fresh content-library draft with default kind `"text"`,
    /// `readonly: true`, and priority `"0"`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a draft populated from an existing [`ContentLibrary`].
    #[must_use]
    pub fn from_entry(lib: &ContentLibrary) -> Self {
        Self {
            name: lib.name.clone(),
            root_folder: lib.root_folder.clone(),
            kind: lib.kind.clone(),
            readonly: lib.readonly,
            priority_input: lib.priority.to_string(),
        }
    }

    /// Validate this content-library draft.
    #[must_use]
    pub fn validate(&self) -> Vec<FieldError> {
        let mut errors = Vec::new();

        if self.name.trim().is_empty() {
            errors.push(FieldError::new(
                OptionsField::LibraryName,
                ValidationError::Required,
            ));
        }

        if self.root_folder.trim().is_empty() {
            errors.push(FieldError::new(
                OptionsField::LibraryRootFolder,
                ValidationError::Required,
            ));
        }

        if self.kind.trim().is_empty() {
            errors.push(FieldError::new(
                OptionsField::LibraryKind,
                ValidationError::Required,
            ));
        }

        let priority_trimmed = self.priority_input.trim();
        if priority_trimmed.is_empty() {
            errors.push(FieldError::new(
                OptionsField::LibraryPriority,
                ValidationError::Required,
            ));
        } else if priority_trimmed.parse::<i32>().is_err() {
            errors.push(FieldError::new(
                OptionsField::LibraryPriority,
                ValidationError::InvalidInteger,
            ));
        }

        errors
    }

    /// Validate and convert this draft into a [`ContentLibrary`].
    pub fn to_entry(&self) -> Result<ContentLibrary, Vec<FieldError>> {
        let errors = self.validate();
        if !errors.is_empty() {
            return Err(errors);
        }

        let priority = self
            .priority_input
            .trim()
            .parse::<i32>()
            .unwrap_or_default();

        Ok(ContentLibrary {
            root_folder: self.root_folder.trim().to_string(),
            name: self.name.trim().to_string(),
            kind: self.kind.trim().to_string(),
            readonly: self.readonly,
            priority,
        })
    }
}

// ---------------------------------------------------------------------------
// Dialog Draft State
// ---------------------------------------------------------------------------

/// Complete framework-free working draft for the Options dialog.
///
/// Created via [`OptionsDraft::from_config`] when the dialog opens, mutated
/// through pure methods as the user edits general fields or adds/edits/removes
/// entries in the four list sections, and converted to an [`OptionsUpdate`] via
/// [`OptionsDraft::to_options_update`] on Save.
///
/// `Debug` redacts every credential in both committed entries and active item
/// drafts ([NFR-009]).
#[derive(Clone, Debug, PartialEq)]
pub struct OptionsDraft {
    /// Currently visible category section.
    pub active_section: OptionsSection,
    /// Raw text input for `searxng_url` (blank disables SearXNG).
    pub searxng_url_input: String,
    /// Draft toggle for `inline_editor_enabled`.
    pub inline_editor_enabled: bool,
    /// Draft selection for `table_width_strategy`.
    pub table_width_strategy: DeficitStrategy,
    /// Draft `models` map.
    pub models: HashMap<String, LlmConfig>,
    /// Draft `jmap_clients` map.
    pub jmap_clients: HashMap<String, JmapClient>,
    /// Draft `caldav_clients` map.
    pub caldav_clients: HashMap<String, CalDavClient>,
    /// Draft `content_libraries` list.
    pub content_libraries: Vec<ContentLibrary>,
    /// CRUD sub-editor state for `models`.
    pub models_mode: ListEditorMode<String, ModelDraft>,
    /// CRUD sub-editor state for `jmap_clients`.
    pub jmap_mode: ListEditorMode<String, JmapClientDraft>,
    /// CRUD sub-editor state for `caldav_clients`.
    pub caldav_mode: ListEditorMode<String, CalDavClientDraft>,
    /// CRUD sub-editor state for `content_libraries`.
    pub libraries_mode: ListEditorMode<usize, ContentLibraryDraft>,
    /// Most recent validation errors from the active list item sub-editor.
    pub item_errors: Vec<FieldError>,
    /// Optional dialog-level error message (e.g. save refusal).
    pub save_error: Option<String>,
}

impl OptionsDraft {
    /// Populate a fresh [`OptionsDraft`] from the live [`AppConfig`].
    #[must_use]
    pub fn from_config(config: &AppConfig) -> Self {
        Self {
            active_section: OptionsSection::General,
            searxng_url_input: config.searxng_url.clone().unwrap_or_default(),
            inline_editor_enabled: config.inline_editor_enabled,
            table_width_strategy: DeficitStrategy::from_config(&config.table_width_strategy),
            models: config.models.clone(),
            jmap_clients: config.jmap_clients.clone(),
            caldav_clients: config.caldav_clients.clone(),
            content_libraries: config.content_libraries.clone(),
            models_mode: ListEditorMode::Browsing,
            jmap_mode: ListEditorMode::Browsing,
            caldav_mode: ListEditorMode::Browsing,
            libraries_mode: ListEditorMode::Browsing,
            item_errors: Vec::new(),
            save_error: None,
        }
    }

    /// Switch the active navigation section.
    pub fn set_active_section(&mut self, section: OptionsSection) {
        self.active_section = section;
    }

    /// Return the item count badge value for list sections, or `None` for
    /// [`OptionsSection::General`].
    #[must_use]
    pub fn section_item_count(&self, section: OptionsSection) -> Option<usize> {
        match section {
            OptionsSection::General => None,
            OptionsSection::Models => Some(self.models.len()),
            OptionsSection::JmapClients => Some(self.jmap_clients.len()),
            OptionsSection::CalDavClients => Some(self.caldav_clients.len()),
            OptionsSection::ContentLibraries => Some(self.content_libraries.len()),
        }
    }

    // ── Deterministic sorted getters ───────────────────────────────────────

    /// Return configured model keys sorted lexicographically for stable UI rendering.
    #[must_use]
    pub fn sorted_model_names(&self) -> Vec<&str> {
        sorted_map_keys(&self.models)
    }

    /// Return configured JMAP client keys sorted lexicographically.
    #[must_use]
    pub fn sorted_jmap_names(&self) -> Vec<&str> {
        sorted_map_keys(&self.jmap_clients)
    }

    /// Return configured CalDAV client keys sorted lexicographically.
    #[must_use]
    pub fn sorted_caldav_names(&self) -> Vec<&str> {
        sorted_map_keys(&self.caldav_clients)
    }

    // ── Safe non-secret row summary formatters ─────────────────────────────

    /// Format a safe single-line summary for a model row (never includes `api_key`).
    #[must_use]
    pub fn format_model_summary(cfg: &LlmConfig) -> String {
        let cost_label = match cfg.cost {
            None | Some(0) => SUMMARY_COST_FREE.to_string(),
            Some(c) => format!("{SUMMARY_COST_PREFIX}{c}"),
        };
        let use_cases = if cfg.use_case.is_empty() {
            SUMMARY_USE_CASES_NONE.to_string()
        } else {
            cfg.use_case.join(SUMMARY_USE_CASE_JOIN)
        };
        format!(
            "{}{SUMMARY_SEPARATOR}{}{SUMMARY_SEPARATOR}{cost_label}{SUMMARY_SEPARATOR}{use_cases}",
            cfg.model, cfg.api_url
        )
    }

    /// Format a safe single-line summary for a JMAP client row (never includes `token`).
    #[must_use]
    pub fn format_jmap_summary(client: &JmapClient) -> String {
        client.url.clone()
    }

    /// Format a safe single-line summary for a CalDAV client row (never includes `password`).
    #[must_use]
    pub fn format_caldav_summary(client: &CalDavClient) -> String {
        format!("{}{SUMMARY_AT_SEPARATOR}{}", client.username, client.url)
    }

    /// Format a safe single-line summary for a content library row.
    #[must_use]
    pub fn format_library_summary(lib: &ContentLibrary) -> String {
        let access = if lib.readonly {
            SUMMARY_READONLY
        } else {
            SUMMARY_WRITABLE
        };
        format!(
            "{}{SUMMARY_SEPARATOR}{}{SUMMARY_SEPARATOR}{access}{SUMMARY_SEPARATOR}{SUMMARY_PRIORITY_PREFIX}{}",
            lib.root_folder, lib.kind, lib.priority
        )
    }

    // ── Models CRUD ────────────────────────────────────────────────────────

    /// Enter the Add form for a new LLM model.
    pub fn begin_add_model(&mut self) {
        self.models_mode = ListEditorMode::Adding(ModelDraft::new());
        self.item_errors.clear();
        self.save_error = None;
    }

    /// Enter the Edit form for an existing model by key. Returns `false` if
    /// `key` does not exist.
    pub fn begin_edit_model(&mut self, key: &str) -> bool {
        let Some(cfg) = self.models.get(key) else {
            return false;
        };
        self.models_mode = ListEditorMode::Editing {
            original: key.to_string(),
            draft: ModelDraft::from_entry(key, cfg),
        };
        self.item_errors.clear();
        self.save_error = None;
        true
    }

    /// Enter the removal-confirmation prompt for an existing model by key.
    /// Returns `false` if `key` does not exist.
    pub fn begin_remove_model(&mut self, key: &str) -> bool {
        if !self.models.contains_key(key) {
            return false;
        }
        self.models_mode = ListEditorMode::ConfirmingRemove {
            key: key.to_string(),
            label: key.to_string(),
        };
        self.item_errors.clear();
        self.save_error = None;
        true
    }

    /// Confirm removal of the pending model and return to [`ListEditorMode::Browsing`].
    /// Returns `true` if an entry was removed.
    pub fn confirm_remove_model(&mut self) -> bool {
        let removed = match std::mem::take(&mut self.models_mode) {
            ListEditorMode::ConfirmingRemove { key, .. } => self.models.remove(&key).is_some(),
            other => {
                self.models_mode = other;
                false
            }
        };
        if removed {
            self.item_errors.clear();
            self.save_error = None;
        }
        removed
    }

    /// Validate and commit the active model Add/Edit form into [`Self::models`].
    ///
    /// When editing and renaming a key, the old key is removed and the entry is
    /// inserted under the new key. On validation failure, [`Self::item_errors`]
    /// is populated and the form stays open.
    pub fn commit_model(&mut self) -> Result<(), Vec<FieldError>> {
        let result = match &self.models_mode {
            ListEditorMode::Adding(draft) => draft.to_entry(&self.models, None).map(|e| (None, e)),
            ListEditorMode::Editing { original, draft } => draft
                .to_entry(&self.models, Some(original.as_str()))
                .map(|e| (Some(original.clone()), e)),
            ListEditorMode::Browsing | ListEditorMode::ConfirmingRemove { .. } => return Ok(()),
        };

        match result {
            Ok((old_key, (new_key, cfg))) => {
                if let Some(old) = old_key
                    && old != new_key
                {
                    self.models.remove(&old);
                }
                self.models.insert(new_key, cfg);
                self.models_mode.cancel();
                self.item_errors.clear();
                self.save_error = None;
                Ok(())
            }
            Err(errors) => {
                self.item_errors = errors.clone();
                Err(errors)
            }
        }
    }

    // ── JMAP Clients CRUD ──────────────────────────────────────────────────

    /// Enter the Add form for a new JMAP client.
    pub fn begin_add_jmap_client(&mut self) {
        self.jmap_mode = ListEditorMode::Adding(JmapClientDraft::new());
        self.item_errors.clear();
        self.save_error = None;
    }

    /// Enter the Edit form for an existing JMAP client by key. Returns `false`
    /// if `key` does not exist.
    pub fn begin_edit_jmap_client(&mut self, key: &str) -> bool {
        let Some(client) = self.jmap_clients.get(key) else {
            return false;
        };
        self.jmap_mode = ListEditorMode::Editing {
            original: key.to_string(),
            draft: JmapClientDraft::from_entry(key, client),
        };
        self.item_errors.clear();
        self.save_error = None;
        true
    }

    /// Enter the removal-confirmation prompt for an existing JMAP client.
    /// Returns `false` if `key` does not exist.
    pub fn begin_remove_jmap_client(&mut self, key: &str) -> bool {
        if !self.jmap_clients.contains_key(key) {
            return false;
        }
        self.jmap_mode = ListEditorMode::ConfirmingRemove {
            key: key.to_string(),
            label: key.to_string(),
        };
        self.item_errors.clear();
        self.save_error = None;
        true
    }

    /// Confirm removal of the pending JMAP client and return to browsing.
    pub fn confirm_remove_jmap_client(&mut self) -> bool {
        let removed = match std::mem::take(&mut self.jmap_mode) {
            ListEditorMode::ConfirmingRemove { key, .. } => {
                self.jmap_clients.remove(&key).is_some()
            }
            other => {
                self.jmap_mode = other;
                false
            }
        };
        if removed {
            self.item_errors.clear();
            self.save_error = None;
        }
        removed
    }

    /// Validate and commit the active JMAP client Add/Edit form into
    /// [`Self::jmap_clients`].
    pub fn commit_jmap_client(&mut self) -> Result<(), Vec<FieldError>> {
        let result = match &self.jmap_mode {
            ListEditorMode::Adding(draft) => {
                draft.to_entry(&self.jmap_clients, None).map(|e| (None, e))
            }
            ListEditorMode::Editing { original, draft } => draft
                .to_entry(&self.jmap_clients, Some(original.as_str()))
                .map(|e| (Some(original.clone()), e)),
            ListEditorMode::Browsing | ListEditorMode::ConfirmingRemove { .. } => return Ok(()),
        };

        match result {
            Ok((old_key, (new_key, client))) => {
                if let Some(old) = old_key
                    && old != new_key
                {
                    self.jmap_clients.remove(&old);
                }
                self.jmap_clients.insert(new_key, client);
                self.jmap_mode.cancel();
                self.item_errors.clear();
                self.save_error = None;
                Ok(())
            }
            Err(errors) => {
                self.item_errors = errors.clone();
                Err(errors)
            }
        }
    }

    // ── CalDAV Clients CRUD ────────────────────────────────────────────────

    /// Enter the Add form for a new CalDAV client.
    pub fn begin_add_caldav_client(&mut self) {
        self.caldav_mode = ListEditorMode::Adding(CalDavClientDraft::new());
        self.item_errors.clear();
        self.save_error = None;
    }

    /// Enter the Edit form for an existing CalDAV client by key. Returns
    /// `false` if `key` does not exist.
    pub fn begin_edit_caldav_client(&mut self, key: &str) -> bool {
        let Some(client) = self.caldav_clients.get(key) else {
            return false;
        };
        self.caldav_mode = ListEditorMode::Editing {
            original: key.to_string(),
            draft: CalDavClientDraft::from_entry(key, client),
        };
        self.item_errors.clear();
        self.save_error = None;
        true
    }

    /// Enter the removal-confirmation prompt for an existing CalDAV client.
    /// Returns `false` if `key` does not exist.
    pub fn begin_remove_caldav_client(&mut self, key: &str) -> bool {
        if !self.caldav_clients.contains_key(key) {
            return false;
        }
        self.caldav_mode = ListEditorMode::ConfirmingRemove {
            key: key.to_string(),
            label: key.to_string(),
        };
        self.item_errors.clear();
        self.save_error = None;
        true
    }

    /// Confirm removal of the pending CalDAV client and return to browsing.
    pub fn confirm_remove_caldav_client(&mut self) -> bool {
        let removed = match std::mem::take(&mut self.caldav_mode) {
            ListEditorMode::ConfirmingRemove { key, .. } => {
                self.caldav_clients.remove(&key).is_some()
            }
            other => {
                self.caldav_mode = other;
                false
            }
        };
        if removed {
            self.item_errors.clear();
            self.save_error = None;
        }
        removed
    }

    /// Validate and commit the active CalDAV client Add/Edit form into
    /// [`Self::caldav_clients`].
    pub fn commit_caldav_client(&mut self) -> Result<(), Vec<FieldError>> {
        let result = match &self.caldav_mode {
            ListEditorMode::Adding(draft) => draft
                .to_entry(&self.caldav_clients, None)
                .map(|e| (None, e)),
            ListEditorMode::Editing { original, draft } => draft
                .to_entry(&self.caldav_clients, Some(original.as_str()))
                .map(|e| (Some(original.clone()), e)),
            ListEditorMode::Browsing | ListEditorMode::ConfirmingRemove { .. } => return Ok(()),
        };

        match result {
            Ok((old_key, (new_key, client))) => {
                if let Some(old) = old_key
                    && old != new_key
                {
                    self.caldav_clients.remove(&old);
                }
                self.caldav_clients.insert(new_key, client);
                self.caldav_mode.cancel();
                self.item_errors.clear();
                self.save_error = None;
                Ok(())
            }
            Err(errors) => {
                self.item_errors = errors.clone();
                Err(errors)
            }
        }
    }

    // ── Content Libraries CRUD ─────────────────────────────────────────────

    /// Enter the Add form for a new content library.
    pub fn begin_add_library(&mut self) {
        self.libraries_mode = ListEditorMode::Adding(ContentLibraryDraft::new());
        self.item_errors.clear();
        self.save_error = None;
    }

    /// Enter the Edit form for an existing content library by index. Returns
    /// `false` if `index` is out of bounds.
    pub fn begin_edit_library(&mut self, index: usize) -> bool {
        let Some(lib) = self.content_libraries.get(index) else {
            return false;
        };
        self.libraries_mode = ListEditorMode::Editing {
            original: index,
            draft: ContentLibraryDraft::from_entry(lib),
        };
        self.item_errors.clear();
        self.save_error = None;
        true
    }

    /// Enter the removal-confirmation prompt for an existing content library by
    /// index. Returns `false` if `index` is out of bounds.
    pub fn begin_remove_library(&mut self, index: usize) -> bool {
        let Some(lib) = self.content_libraries.get(index) else {
            return false;
        };
        self.libraries_mode = ListEditorMode::ConfirmingRemove {
            key: index,
            label: lib.name.clone(),
        };
        self.item_errors.clear();
        self.save_error = None;
        true
    }

    /// Confirm removal of the pending content library and return to browsing.
    pub fn confirm_remove_library(&mut self) -> bool {
        let removed = match std::mem::take(&mut self.libraries_mode) {
            ListEditorMode::ConfirmingRemove { key, .. } => {
                if key < self.content_libraries.len() {
                    self.content_libraries.remove(key);
                    true
                } else {
                    false
                }
            }
            other => {
                self.libraries_mode = other;
                false
            }
        };
        if removed {
            self.item_errors.clear();
            self.save_error = None;
        }
        removed
    }

    /// Validate and commit the active content-library Add/Edit form into
    /// [`Self::content_libraries`].
    pub fn commit_library(&mut self) -> Result<(), Vec<FieldError>> {
        let result = match &self.libraries_mode {
            ListEditorMode::Adding(draft) => draft.to_entry().map(|lib| (None, lib)),
            ListEditorMode::Editing { original, draft } => {
                draft.to_entry().map(|lib| (Some(*original), lib))
            }
            ListEditorMode::Browsing | ListEditorMode::ConfirmingRemove { .. } => return Ok(()),
        };

        match result {
            Ok((Some(index), lib)) => {
                if let Some(slot) = self.content_libraries.get_mut(index) {
                    *slot = lib;
                }
                self.libraries_mode.cancel();
                self.item_errors.clear();
                self.save_error = None;
                Ok(())
            }
            Ok((None, lib)) => {
                self.content_libraries.push(lib);
                self.libraries_mode.cancel();
                self.item_errors.clear();
                self.save_error = None;
                Ok(())
            }
            Err(errors) => {
                self.item_errors = errors.clone();
                Err(errors)
            }
        }
    }

    // ── Shared sub-editor & dialog lifecycle helpers ───────────────────────

    /// Cancel the active list sub-editor or removal prompt in the currently
    /// active section. Returns `true` if a sub-editor/prompt was cancelled.
    pub fn cancel_list_action(&mut self) -> bool {
        let cancelled = match self.active_section {
            OptionsSection::General => false,
            OptionsSection::Models => cancel_mode_if_active(&mut self.models_mode),
            OptionsSection::JmapClients => cancel_mode_if_active(&mut self.jmap_mode),
            OptionsSection::CalDavClients => cancel_mode_if_active(&mut self.caldav_mode),
            OptionsSection::ContentLibraries => cancel_mode_if_active(&mut self.libraries_mode),
        };
        if cancelled {
            self.item_errors.clear();
        }
        cancelled
    }

    /// Cancel any active list sub-editor or removal prompt across all sections.
    /// Returns `true` if at least one sub-editor/prompt was cancelled.
    pub fn cancel_any_list_action(&mut self) -> bool {
        let mut cancelled = false;
        cancelled |= cancel_mode_if_active(&mut self.models_mode);
        cancelled |= cancel_mode_if_active(&mut self.jmap_mode);
        cancelled |= cancel_mode_if_active(&mut self.caldav_mode);
        cancelled |= cancel_mode_if_active(&mut self.libraries_mode);
        if cancelled {
            self.item_errors.clear();
        }
        cancelled
    }

    /// Returns `true` if any list section currently has an open Add/Edit form
    /// or ConfirmingRemove banner.
    #[must_use]
    pub fn has_active_item_editor(&self) -> bool {
        !self.models_mode.is_browsing()
            || !self.jmap_mode.is_browsing()
            || !self.caldav_mode.is_browsing()
            || !self.libraries_mode.is_browsing()
    }

    /// Returns `true` if the currently active section has an open Add/Edit form
    /// or ConfirmingRemove banner.
    #[must_use]
    pub fn active_section_has_item_editor(&self) -> bool {
        match self.active_section {
            OptionsSection::General => false,
            OptionsSection::Models => !self.models_mode.is_browsing(),
            OptionsSection::JmapClients => !self.jmap_mode.is_browsing(),
            OptionsSection::CalDavClients => !self.caldav_mode.is_browsing(),
            OptionsSection::ContentLibraries => !self.libraries_mode.is_browsing(),
        }
    }

    /// Validate the General section fields.
    #[must_use]
    pub fn validate_general(&self) -> Vec<FieldError> {
        let mut errors = Vec::new();
        if let Some(url) = normalize_optional_trimmed(&self.searxng_url_input)
            && !is_valid_http_url(url)
        {
            errors.push(FieldError::new(
                OptionsField::SearxngUrl,
                ValidationError::InvalidUrlScheme,
            ));
        }
        errors
    }

    /// Returns `true` when General fields are valid and no list sub-editor or
    /// removal confirmation is pending.
    #[must_use]
    pub fn can_save(&self) -> bool {
        self.validate_general().is_empty() && !self.has_active_item_editor()
    }

    /// Validate General fields and produce an [`OptionsUpdate`] ready for
    /// [`crate::bus::events::user_command::UserCommand::SaveOptions`].
    pub fn to_options_update(&self) -> Result<OptionsUpdate, Vec<FieldError>> {
        let errors = self.validate_general();
        if !errors.is_empty() {
            return Err(errors);
        }

        let searxng_url =
            normalize_optional_trimmed(&self.searxng_url_input).map(ToString::to_string);

        Ok(OptionsUpdate {
            models: self.models.clone(),
            searxng_url,
            jmap_clients: self.jmap_clients.clone(),
            caldav_clients: self.caldav_clients.clone(),
            content_libraries: self.content_libraries.clone(),
            inline_editor_enabled: self.inline_editor_enabled,
            table_width_strategy: self.table_width_strategy.to_config().to_string(),
        })
    }

    /// Returns `true` if any of the seven editable settings differs from `original`.
    #[must_use]
    pub fn is_dirty(&self, original: &AppConfig) -> bool {
        let draft_searxng = normalize_optional_trimmed(&self.searxng_url_input);
        let original_searxng = original
            .searxng_url
            .as_deref()
            .and_then(normalize_optional_trimmed);

        draft_searxng != original_searxng
            || self.inline_editor_enabled != original.inline_editor_enabled
            || self.table_width_strategy
                != DeficitStrategy::from_config(&original.table_width_strategy)
            || self.models != original.models
            || self.jmap_clients != original.jmap_clients
            || self.caldav_clients != original.caldav_clients
            || self.content_libraries != original.content_libraries
    }
}

/// Collect and lexicographically sort keys from a `HashMap`.
fn sorted_map_keys<V>(map: &HashMap<String, V>) -> Vec<&str> {
    let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

/// Reset a [`ListEditorMode`] to [`ListEditorMode::Browsing`] if active,
/// returning `true` when state changed.
fn cancel_mode_if_active<K, D>(mode: &mut ListEditorMode<K, D>) -> bool {
    if mode.is_browsing() {
        false
    } else {
        mode.cancel();
        true
    }
}

#[cfg(test)]
#[path = "options_tests.rs"]
mod tests;
