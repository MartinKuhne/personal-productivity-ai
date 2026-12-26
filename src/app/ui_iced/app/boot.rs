//! Application boot, CLI workspace injection, window settings, and the iced launch() builder chain.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use iced::{Size, Task};

use crate::background::Task as BackgroundTask;
use crate::background::logs::BackgroundLogs;
use crate::bus::core::Bus;
use crate::bus::events::config::ConfigArrived;
use crate::config::{AppConfig, ConfigStorageHandler, ContentLibrary};
use crate::ui::agent::panel_state::AgentPanelState;
use crate::ui::agent::transcript::AgentTranscript;
use crate::ui::app::FastMdApp;
use crate::ui::{Dialogs, FileSelection, PanelLayout, PersistedUiState, Tabs, TextBuffer};
use crate::ui_iced::agent::panel_state::AgentTranscriptCache;
use crate::ui_iced::ask_questions_dialog::IcedQuestionGate;
use crate::ui_iced::fonts;
use crate::ui_iced::layout;
use crate::ui_iced::logs::BackgroundLogsCache;
use crate::ui_iced::message::{BootMessage, Message, WindowMessage};
use crate::ui_iced::os_shell::OpenerShell;
use crate::ui_iced::persisted::{self, UiStateStorage};
use crate::ui_iced::subscription::{self, BusReceivers};
use crate::ui_iced::update::update;
use crate::ui_iced::view::view;
use crate::workspace::Tags;
use crate::workspace::watcher::Workspace;
use fastmd_agent::AgentSession;

use super::overlay_state::OverlayState;
use super::skill_cache::SkillListingCache;
use super::state::{AppState, DirtyModels};
use super::view_models::ViewModels;
/// Default window width, in logical points, applied when the persisted state
/// carries no window size.
pub const WINDOW_WIDTH_POINTS: f32 = 1000.0;

/// Default window height, in logical points; see [`WINDOW_WIDTH_POINTS`].
pub const WINDOW_HEIGHT_POINTS: f32 = 700.0;

/// Name given to the CLI-injected / current-directory workspace content
/// library.
const WORKSPACE_LIBRARY_NAME: &str = "Workspace";

/// Content-library kind for a plain-text workspace ([RUST-021]).
const WORKSPACE_LIBRARY_KIND: &str = "text";

/// Environment variable that redirects the UI-state snapshot to an explicit
/// file ([`ui_state_storage_from_env`]), so cross-run restore experiments can
/// point it inside a scratch dir.
pub const UI_STATE_PATH_ENV: &str = "FASTMD_ICED_UI_STATE_PATH";

/// Name of the production boot preset produced by [`launch_presets`].
///
/// The tier-4 `.ice` harness selects a boot strategy by this string; the
/// live launch chain never reads it (see [`launch_presets`]).
pub const LAUNCH_PRESET_DEFAULT: &str = "default";

/// Everything [`launch`] / [`boot`] needs, fully injected ([RUST-024]).
///
/// The composition root (a binary) resolves the concrete handlers; the
/// library never hardcodes a platform-default location. `Clone` so the
/// iced `BootFn` closure can re-call [`boot_with_persisted`] without
/// moving the captured handlers out.
#[derive(Clone)]
pub struct LaunchInputs {
    /// The loaded application configuration (pre-CLI-injection).
    pub config: AppConfig,
    /// The `Bus<ConfigArrived>` fan-out channel.
    pub config_bus: Bus<ConfigArrived>,
    /// Injected configuration storage handler ([RUST-024]).
    pub config_storage: Arc<dyn ConfigStorageHandler>,
    /// Injected persisted-UI-state storage handler ([RUST-024]).
    pub ui_state_storage: Arc<dyn UiStateStorage>,
    /// Process arguments (`std::env::args()`), the input to the CLI
    /// workspace injection performed by [`apply_cli_workspace`].
    pub args: Vec<String>,
}

/// Builds the full [`AppState`] without touching the framework.
///
/// Three things the iced path needs are handled here:
///
/// 1. the persisted snapshot is supplied by the caller, loaded through the
///    injected [`UiStateStorage`];
/// 2. the loaded `config` is **direct-injected** into the orchestrator and
///    the agent — the UI does not wait on the startup broadcast;
/// 3. the real background-event `rx` is handed to the [`BusReceivers`]
///    bridge, so the orchestrator's own `rx` drain is unused and gets an
///    inert, never-fed channel. The bridge is the single inbound path.
///
/// The platform-shell seam is wired here as well: [`AppState::shell`] gets the
/// production [`OpenerShell`], so this is the one place the concrete `opener`
/// implementation is chosen. A test (or a replay harness that must not launch
/// browsers) replaces the field with
/// [`RecordingOsShell`](crate::ui_iced::os_shell::RecordingOsShell) after
/// construction.
///
/// Side effects at construction: the FastMD font collections are
/// registered synchronously into the shared iced font system (first thing,
/// so no glyph can resolve before the faces exist), then the background
/// worker thread (`BackgroundTask::new`), the MCP config-subscriber thread
/// (`spawn_config_subscription`) and the `std::sync::mpsc` → async
/// forwarding thread (inside [`BusReceivers`]) are spawned. The startup
/// `ConfigArrived` is published synchronously right before returning, after
/// every subscriber above is registered, so the `CONFIG_ARRIVAL_TIMEOUT`
/// waits never miss it. Until then, none of them touch the filesystem.
pub fn build_state(
    config: AppConfig,
    config_bus: &Bus<ConfigArrived>,
    config_storage: Arc<dyn ConfigStorageHandler>,
    ui_state_storage: Arc<dyn UiStateStorage>,
    persisted: PersistedUiState,
) -> AppState {
    // Font registration, performed **synchronously** and first: the faces
    // must be in the shared iced font system before anything resolves a
    // glyph. `iced::font::load` would defer the same work to the iced
    // scheduler (`Action::LoadFont` is only handled by the winit event loop,
    // after `boot` returns), leaving the first frames shaping against a
    // database without the FastMD collections. Same reasoning as the
    // `ConfigArrived` publish below. The outcome is not logged here — it is
    // latched, and [`fonts::font_boot_task`] replays it into
    // `BootMessage::FontLoadFinished`, where `reduce_boot` raises the ERROR
    // ([NFR-001]).
    let _ = fonts::register_fonts();

    // Background worker + event channel.
    let background_task = BackgroundTask::new(config_bus.clone());
    // The tools manager subscribes to the same bus and performs the one-time
    // MCP initialisation off the UI thread.
    let tool_context = std::sync::Arc::new(arc_swap::ArcSwap::from_pointee(
        crate::agent::AgentToolContext::new(crate::agent::tools::registry::ToolRegistry::new()),
    ));
    crate::agent::spawn_config_subscription(
        tool_context.clone(),
        config_bus.clone(),
        background_task.tx.clone(),
    );
    let finished_watcher_slot = background_task.finished_watcher.clone();
    let background_manager = Arc::new(Mutex::new(BackgroundLogs::new()));
    crate::background::logs::register_ui_logs(background_manager.clone());

    let browser_session = std::sync::Arc::new(crate::agent::BrowserSession::new(
        &crate::config::AppConfig::default(),
    ));
    let pdf_backing_tracker = crate::agent::session::PdfBackingTracker::new();

    // The agent's streaming-event bus + observer fan-out (bus observer for
    // the UI, conversation logger for disk), so the UI sees the same
    // `AgentEvent` stream the session produces. The subscription bridge owns
    // delivery, so the orchestrator's own reader stays `None` (no double
    // subscription).
    let agent_event_bus = Bus::new();
    let agent_event_bus_clone = agent_event_bus.clone();
    let observer_factory: crate::agent::events::AgentObserverFactory =
        std::sync::Arc::new(move |session_id| {
            let bus_observer =
                std::sync::Arc::new(crate::bus::events::agent::BusAgentEventObserver::new(
                    session_id,
                    agent_event_bus_clone.clone(),
                ));
            let logger_observer = std::sync::Arc::new(
                crate::ui::agent::conversation_logger::ConversationLoggerObserver::new(
                    session_id,
                    crate::config::AppConfig::get_system_library_path().join("Conversations"),
                ),
            );
            std::sync::Arc::new(crate::bus::events::agent::CompositeAgentEventObserver::new(
                vec![bus_observer, logger_observer],
            ))
        });

    let (questions_tx, questions_rx) = futures::channel::mpsc::unbounded();
    let question_gate = IcedQuestionGate::new(questions_tx, None);

    let agent_builder = AgentSession::builder()
        .with_observer_factory(observer_factory)
        .with_file_observer(std::sync::Arc::new(
            crate::agent::session::bus_observer::AppFileObserver::new(
                background_task.file_event_bus.clone(),
            ),
        ))
        .with_extension(browser_session.clone())
        .with_extension(Arc::new(crate::agent::tools::browser::BrowserExt(
            browser_session.clone(),
        )))
        .with_extension(Arc::new(
            fastmd_agent::tools::question::UserQuestionGateExt(Arc::new(question_gate)),
        ))
        .with_extension(Arc::new(pdf_backing_tracker.clone()))
        .with_tool_call_policy(Arc::new(pdf_backing_tracker.clone()))
        .with_tool_context(tool_context.clone());
    #[cfg(feature = "vector-search")]
    let agent_builder = agent_builder.with_extension(Arc::new(
        crate::agent::tools::vector_search::VectorSearchExt(
            background_task.vector_search_service.clone(),
        ),
    ));
    let agent = agent_builder.build();
    // Direct injection: the agent gets the loaded config now, so it never
    // depends on the startup broadcast for its own initialisation.
    let agent_cfg = match config_storage.config_dir() {
        Some(dir) => config.to_agent_config_with_path(dir.join("config.yaml")),
        None => config.to_agent_config(),
    };
    agent.set_agent_config(agent_cfg);

    let event_bus = background_task.file_event_bus;
    let dir_event_bus = background_task.dir_event_bus;
    // The single source of truth for file/directory state. Under the iced
    // bridge the reducer applies every event the messages carry, so the
    // projection's internal readers stay unwired (no double application).
    let workspace = Workspace::new(None, Some(dir_event_bus.subscribe()));

    // Project the persisted snapshot onto the live panel/selection/dialog
    // state.
    let mut persisted = persisted;
    let mut layout = PanelLayout::new();
    if let Some(w) = persisted.left_panel_width {
        layout.left_panel_width = Some(w);
    }
    if let Some(w) = persisted.right_panel_width {
        layout.right_panel_width = Some(w);
    }
    let mut selection = FileSelection::new();
    for dir in &persisted.expanded_dirs {
        selection.expanded_dirs.insert(dir.clone());
    }
    let mut dialogs = Dialogs::new();
    dialogs.batch_dialog_config = crate::agent::batch::types::BatchDialogConfig {
        available_dirs: config
            .content_libraries
            .iter()
            .map(|lib| PathBuf::from(&lib.root_folder))
            .collect(),
        // Virtual label per root, taken from the same iterator order so the
        // index alignment holds.
        available_dir_labels: config
            .content_libraries
            .iter()
            .map(|lib| lib.name.clone())
            .collect(),
        ..Default::default()
    };
    // First-run auto-show of the About window.
    crate::ui_iced::about::apply_first_run_auto_show(
        &mut persisted,
        &mut dialogs,
        crate::ui_iced::about::APP_VERSION,
    );

    let user_command_bus = crate::bus::core::Bus::new();
    let user_command_reader = user_command_bus.subscribe();

    // The real background-event channel goes to the [`BusReceivers`] bridge;
    // the orchestrator's own `rx` drain is unused here, so it gets an inert,
    // never-fed channel. `try_recv` on it returns immediately (no blocking) —
    // the bridge is the single inbound path.
    let (_inert_tx, inert_rx) = std::sync::mpsc::channel();
    let receivers = BusReceivers::new(
        config_bus,
        &event_bus,
        &dir_event_bus,
        &agent_event_bus,
        background_task.rx_background,
    )
    .with_questions(questions_rx);

    // Startup `ConfigArrived` publish, performed **synchronously**: the
    // subscribers it must reach — the background worker thread
    // (`BackgroundTask::new`), the MCP config subscriber
    // (`spawn_config_subscription`) and the [`BusReceivers`] bridge's config
    // lane (this publish is the third and last subscriber) — are all
    // registered above, so ordering is guaranteed without a task
    // round-trip. Deferring the send through an iced `Task` would hand it to
    // the iced scheduler, which can land seconds after `boot` (behind the
    // font-registration boot task); the waiting subscribers would then hit
    // their `CONFIG_ARRIVAL_TIMEOUT`, fall back to `AppConfig::default()`
    // and the initial library scan would discover nothing.
    let subscribers = config_bus.publish(ConfigArrived::new(config.clone()));
    tracing::info!(
        name = "ui_iced.boot.config_published",
        subscribers,
        "startup ConfigArrived published for background workers"
    );

    let user_file_operation_worker =
        crate::background::UserFileOperationWorker::spawn(background_task.tx.clone());

    // Defect #12 / F-2: a pane width remembered by a previous session has to
    // reach the pane grid, not just `PanelLayout`. Without this replay the
    // grid boots at the seeded ratios of `middle_band_configuration()` every
    // time and the restore is invisible. The replay is verbatim — the grid is
    // told exactly what `PanelLayout` remembers.
    let viewport = persisted::restore_window_size(&persisted)
        .unwrap_or(Size::new(WINDOW_WIDTH_POINTS, WINDOW_HEIGHT_POINTS));
    let (mut panes, band) = layout::middle_band_state();
    layout::apply_pane_widths(&mut panes, &band, &layout, viewport.width);

    let mut agent_panel_state = AgentPanelState::new();
    agent_panel_state.prompt_history = crate::ui::agent::panel_state::PromptHistory::from_entries(
        persisted.agent_prompt_history.clone(),
    );
    let mut app = FastMdApp::from_parts(
        crate::orchestrator::AppOrchestrator {
            content_libraries: config.content_libraries.clone(),
            rx: inert_rx,
            tx: background_task.tx,
            user_file_operation_worker,
            file_event_bus: event_bus,
            dir_event_bus,
            // Single inbound path: the [`BusReceivers`] bridge owns
            // `Bus<FileChanged>` delivery and the reducer applies each
            // `Inbound(FileChanged)` payload through
            // `AppOrchestrator::apply_file_changed`. A live reader here would
            // apply every event a second time, so it is inert — the same
            // treatment `rx` above gets.
            file_event_reader: None,
            workspace,
            pdf_backing_tracker,
            tags: Tags::new(),
            selection,
            tabs: Tabs::new(),
            _watcher: None,
            agent,
            dialogs,
            text_buffer: TextBuffer::new(),
            inline_editor_enabled: config.inline_editor_enabled,
            background_manager,
            config,
            config_storage,
            // Config arrivals reach the UI through the subscription bridge, not
            // the orchestrator's sync reader.
            config_reader: None,
            pending_file_load: None,
            pending_editor_open: None,
            finished_watcher_slot,
            tool_context,
            agent_event_bus,
            // Single inbound path: the [`BusReceivers`] bridge owns
            // `Bus<AgentEvent>` delivery and the reducer applies each
            // `Inbound(Agent | AgentBatch)` payload through
            // `AppOrchestrator::apply_agent_event(s)`.
            agent_event_reader: None,
            agent_event_lagged: false,
            agent_transcript: AgentTranscript::new(uuid::Uuid::nil()),
            agent_panel_state,
            user_command_bus,
            user_command_reader: Some(user_command_reader),
        },
        layout,
        persisted,
    );
    app.orchestrator.refresh_llm_auth_status();

    // The view-model half is seeded here so `view` is renderable from the
    // very first frame; every later frame re-snapshots it at the end of
    // `update`.
    let mut overlay = OverlayState::default();
    let mut skill_cache = SkillListingCache::default();
    let mut transcript_cache = AgentTranscriptCache::default();
    let mut logs_cache = BackgroundLogsCache::default();
    let mut find_cache = crate::ui::find_dialog::FindMatchCache::default();
    let models = ViewModels::from_app_cached_with_find(
        &app,
        &mut overlay,
        &mut skill_cache,
        &mut transcript_cache,
        &mut logs_cache,
        &mut find_cache,
    );

    AppState {
        app,
        receivers,
        storage: ui_state_storage,
        shell: Arc::new(OpenerShell),
        os_scale: None,
        viewport,
        panes,
        band,
        models,
        document_cache: crate::ui_iced::render::DocumentRenderCache::default(),
        skill_cache,
        transcript_cache,
        logs_cache,
        find_cache,
        dirty: DirtyModels::NONE,
        tag_filtered_tree_cache: None,
        last_logs_follow_rev: None,
        last_agent_follow_rev: None,
        last_debug_follow_len: None,
        overlay,
    }
}

/// CLI-argument workspace injection: a pure function of `(config, args)` so it
/// is unit-testable without a process.
///
/// Behaviour:
/// 1. if `args[1]` names an existing directory, append it as a `Workspace`
///    content library unless one with the same root is already present;
/// 2. if the config still holds only the system library, append the current
///    working directory as a `Workspace` content library.
///
/// [RUST-020]: mutates only `config`; reads the filesystem for existence /
/// canonicalisation.
pub fn apply_cli_workspace(config: &mut AppConfig, args: &[String]) {
    if let Some(arg) = args.get(1) {
        let path = PathBuf::from(arg);
        if path.exists() && path.is_dir() {
            let mut path_str = path
                .canonicalize()
                .unwrap_or(path)
                .to_string_lossy()
                .to_string();
            if path_str.starts_with(r"\\?\") {
                path_str = path_str[4..].to_string();
            }
            let found = config
                .content_libraries
                .iter()
                .any(|lib| lib.root_folder == path_str);
            if !found {
                config.content_libraries.push(ContentLibrary {
                    root_folder: path_str,
                    name: WORKSPACE_LIBRARY_NAME.to_string(),
                    kind: WORKSPACE_LIBRARY_KIND.to_string(),
                    readonly: false,
                    priority: 0,
                });
            }
        }
    }

    if config.content_libraries.len() <= 1
        && config
            .content_libraries
            .iter()
            .all(|lib| lib.name == config.system_library_display_name())
    {
        let mut current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        if let Ok(canon) = std::fs::canonicalize(&current_dir) {
            current_dir = canon;
        }
        let mut path_str = current_dir.to_string_lossy().to_string();
        if path_str.starts_with(r"\\?\") {
            path_str = path_str[4..].to_string();
        }
        config.content_libraries.push(ContentLibrary {
            root_folder: path_str,
            name: WORKSPACE_LIBRARY_NAME.to_string(),
            kind: WORKSPACE_LIBRARY_KIND.to_string(),
            readonly: false,
            priority: 0,
        });
    }
}

/// Resolves the UI-state storage from the `FASTMD_ICED_UI_STATE_PATH` override.
///
/// A non-empty override stores snapshots in that explicit file
/// ([`persisted::FileUiStateStorage`]); otherwise snapshots stay in-process
/// ([`persisted::InMemoryUiStateStorage`]). The platform-default user
/// location is deliberately NOT resolved here so nothing writes `%APPDATA%`
/// by accident ([RUST-024], [RUST-006]).
pub fn ui_state_storage_from_env(env_override: Option<String>) -> Arc<dyn UiStateStorage> {
    match env_override {
        Some(path) if !path.is_empty() => {
            Arc::new(persisted::FileUiStateStorage::new(PathBuf::from(path)))
        }
        _ => Arc::new(persisted::InMemoryUiStateStorage::new()),
    }
}

/// The iced `BootFn` body.
///
/// `impl BootFn<State, Message> for T where T: Fn() -> C, C: IntoBoot`
/// (`iced-0.14.0/src/application.rs:540-566`): this returns the
/// `(AppState, Task<Message>)` pair. The task chain is
/// [`Task::batch`] of:
///
/// * the font-registration task, mapped onto
///   [`BootMessage::FontLoadFinished`];
/// * the scale-baseline capture — `iced::window::latest()`
///   (`Task<Option<Id>>`) chained into `iced::window::scale_factor(id)`
///   (`Task<f32>`) via `Task::then`, mapped onto
///   [`WindowMessage::ScaleBaseline`].
///
/// The `ConfigArrived` publish for the background workers happens
/// synchronously inside [`build_state`] and is therefore not part of the
/// task chain (see its doc comment for why the publish is not deferred
/// through `Task::perform`).
pub fn boot(inputs: LaunchInputs) -> (AppState, Task<Message>) {
    let persisted = persisted::load_ui_state(inputs.ui_state_storage.as_ref());
    boot_with_persisted(inputs, persisted)
}

/// [`boot`] with the persisted snapshot supplied up-front, so [`launch`] can
/// load it once and reuse it for both the window settings and the boot
/// closure without a second read.
pub fn boot_with_persisted(
    inputs: LaunchInputs,
    persisted: PersistedUiState,
) -> (AppState, Task<Message>) {
    let mut config = inputs.config;
    // CLI workspace injection.
    apply_cli_workspace(&mut config, &inputs.args);

    let state = build_state(
        config.clone(),
        &inputs.config_bus,
        inputs.config_storage,
        inputs.ui_state_storage,
        persisted,
    );

    let font_task = fonts::font_boot_task()
        .map(|outcome| Message::Boot(BootMessage::FontLoadFinished(outcome)));
    let scale_task = scale_baseline_task();

    // The `ConfigArrived` publish is performed synchronously inside
    // [`build_state`] (right after its last subscriber registers), not as a
    // `Task::perform` here: a boot task is executed by the iced scheduler
    // and can land seconds after `boot` returns, which would make every
    // `CONFIG_ARRIVAL_TIMEOUT` subscriber miss the arrival and scan nothing.
    (state, Task::batch([font_task, scale_task]))
}

/// Baseline capture: `window::latest()` → `window::scale_factor(id)`
/// chained with `Task::then` (`iced_runtime-0.14.0/src/task.rs:128-156`).
fn scale_baseline_task() -> Task<Message> {
    iced::window::latest().then(|latest| match latest {
        Some(id) => iced::window::scale_factor(id)
            .map(|scale| Message::Window(WindowMessage::ScaleBaseline(scale))),
        None => Task::none(),
    })
}

/// Builds the `window::Settings` for the launched window.
///
/// Size and position seed from the loaded [`PersistedUiState`], falling back to
/// the 1000×700 default ([`WINDOW_WIDTH_POINTS`] / [`WINDOW_HEIGHT_POINTS`]).
/// `exit_on_close_request` is `false` so the runtime waits for the app to
/// persist before closing (save-on-close).
pub fn window_settings(persisted_state: &PersistedUiState) -> iced::window::Settings {
    let size = persisted::restore_window_size(persisted_state)
        .unwrap_or(Size::new(WINDOW_WIDTH_POINTS, WINDOW_HEIGHT_POINTS));
    iced::window::Settings {
        size,
        position: persisted::restore_window_position(persisted_state),
        icon: window_icon(),
        exit_on_close_request: false,
        ..Default::default()
    }
}

/// Loads the application icon as an iced window icon.
///
/// Decodes the shared asset (`assets/icon-32.png`) via
/// `crate::utils::app_icon::decode_app_icon_rgba`, then wraps the RGBA
/// pixels with `iced::window::icon::from_rgba`. Falls back to `None` (iced
/// default) if decoding fails.
fn window_icon() -> Option<iced::window::Icon> {
    let (rgba, width, height) = crate::utils::app_icon::decode_app_icon_rgba()?;
    iced::window::icon::from_rgba(rgba, width, height).ok()
}

/// The named boot strategies the tier-4 `.ice` test harness selects by name.
///
/// A [`iced::Preset`] is a `(name, boot)` pair: the same
/// [`boot_with_persisted`] body reached by a stable string instead of by
/// whatever the launch chain happens to close over. `iced_test::run` picks
/// one by name to build a reproducible environment for a `.ice` scenario
/// instead of inheriting whatever the developer's persisted snapshot
/// happens to hold.
///
/// (The path is `iced::Preset`, not `iced::program::Preset`: iced 0.14
/// imports `program` privately at `iced-0.14.0/src/lib.rs:481` and
/// re-exports only the struct itself at `:540`.)
///
/// # Production behaviour is unchanged
///
/// iced's `Application::boot()` calls the `boot` closure handed to
/// `iced::application(...)` and **never consults the `presets` list**
/// (`iced-0.14.0/src/application.rs:124-126`, which delegates to
/// `self.boot.boot()`; the `presets` field is only threaded through the
/// builder at `:165`, `:181` and read back by `Program::presets` at
/// `:522-524`). Adding `.presets(...)` is therefore metadata for external
/// tooling and cannot alter what the shipped app does.
///
/// # The set
///
/// * `"default"` — the production boot: the caller's `inputs` over the
///   caller's `persisted` snapshot, exactly what the live launch chain
///   runs.
///
/// Additional named fixtures (an empty-workspace preset, a
/// pre-populated-dialog preset) belong here as more `.ice` scenarios are
/// written; the signature already carries everything a preset needs.
///
/// [`boot_with_persisted`]: crate::ui_iced::app::boot_with_persisted
#[must_use]
pub fn launch_presets(
    inputs: LaunchInputs,
    persisted: PersistedUiState,
) -> Vec<iced::Preset<AppState, Message>> {
    vec![iced::Preset::new(
        LAUNCH_PRESET_DEFAULT,
        // Same re-callable, clone-per-call boot contract as the live chain: a
        // user intent carries everything needed to replay it, and the
        // captured handlers are never moved out, so the preset can be booted
        // repeatedly by the harness.
        move || boot_with_persisted(inputs.clone(), persisted.clone()),
    )]
}

/// The full iced launch builder chain.
///
/// Wires [`boot`] + [`crate::ui_iced::update::update`] +
/// [`crate::ui_iced::view::view`] through the verified
/// `iced::application(...)` chain:
///
/// * `.title(strings::WINDOW_TITLE)` — "FastMD AI";
/// * `.window(window_settings)` — persisted size/position + icon +
///   `exit_on_close_request: false` (save-on-close);
/// * `.theme(...)` — the custom FastMD dark theme ([`crate::ui_iced::theme`]);
/// * `.scale_factor(...)` — the user multiplier; iced composes it with the
///   OS DPI factor itself (see [`AppState::requested_scale_factor`]);
/// * `.subscription(...)` — the bus bridge over the live [`BusReceivers`],
///   plus the window and keyboard lanes;
/// * `.presets(...)` — the named boot strategies for the tier-4 `.ice`
///   harness ([`launch_presets`]). Metadata only: iced's
///   `Application::boot()` never reads the list, so production behaviour
///   is identical with or without it.
///
/// Fonts register through the boot task returned by [`boot`] rather than
/// `.font(bytes)`.
///
/// Not unit-testable headlessly (it calls `.run()`); the pieces it composes
/// are tested in the sidecar.
pub fn launch(inputs: LaunchInputs) -> iced::Result {
    let persisted = persisted::load_ui_state(inputs.ui_state_storage.as_ref());
    let settings = window_settings(&persisted);
    // Built before the boot closure captures `inputs`, so the preset list
    // and the live boot strategy are the same pair of injected handlers.
    let presets = launch_presets(inputs.clone(), persisted.clone());

    let result = iced::application(
        // The closure clones the captured inputs per call so the Elm boot
        // stays re-callable and deterministic; it never moves the injected
        // handlers out.
        move || boot_with_persisted(inputs.clone(), persisted.clone()),
        update,
        view,
    )
    .title(crate::ui::strings::WINDOW_TITLE)
    .window(settings)
    .theme(|_state: &AppState| crate::ui_iced::theme::fastmd_dark_theme())
    .scale_factor(|state: &AppState| state.requested_scale_factor())
    .subscription(|state: &AppState| {
        let base = subscription::subscription(&state.receivers);
        // Either framework-driven menu needs the navigation-key stream. The
        // two surfaces are mutually exclusive, so one gate covering both
        // still yields at most one menu consumer at a time.
        if state.overlay.hamburger_open || state.overlay.context_menu.is_some() {
            iced::Subscription::batch([base, subscription::menu_keyboard_events()])
        } else if state.overlay.prompt_input_focused {
            iced::Subscription::batch([base, subscription::prompt_history_keyboard_events()])
        } else {
            base
        }
    })
    .presets(presets)
    .run();

    // Shutdown: temp-file cleanup and UI-log unregistration run when the
    // iced runtime returns.
    crate::export::print::cleanup_temp_files();
    crate::background::logs::unregister_ui_logs();

    result
}
