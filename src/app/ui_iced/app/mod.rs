//! Iced application root — the framework-free state construction, the `boot`
//! entry and the `launch()` builder chain.
//!
//! # What lives here
//!
//! * [`AppState`] (`state`) — the iced runtime state: a **thin wrapper**
//!   around the framework-free [`FastMdApp`](crate::ui::app::FastMdApp) domain
//!   state plus the iced-specific runtime bits (`os_scale`, `pane_grid`, live
//!   [`BusReceivers`](crate::ui_iced::subscription::BusReceivers), injected
//!   [`UiStateStorage`](crate::ui_iced::persisted::UiStateStorage), caches, and
//!   [`DirtyModels`]).
//! * [`build_state`] / [`boot`] / [`boot_with_persisted`] / [`launch`]
//!   ([`boot`]) — the framework-free constructor, the iced `BootFn` body, and
//!   the full verified builder chain.
//! * [`OverlayState`] (`overlay_state`) — reducer-owned floating-window
//!   state, context menu, tooltip tracking, Band-1 z-order sync, and `Escape`
//!   unwinding.
//! * [`ViewModels`] (`view_models`) — snapshot view-models borrowed by
//!   `view()`.
//! * [`SkillListingCache`] (`skill_cache`) — cached read-only listings of
//!   `Skills/Folder` and `Skills/Note`.
//!
//! # Why the orchestrator's `rx` is inert
//!
//! The background-event channel `rx: std::sync::mpsc::Receiver<BackgroundEvent>`
//! is **single-owner**. [`build_state`] moves the real receiver into the
//! [`BusReceivers`](crate::ui_iced::subscription::BusReceivers) bridge so
//! background notifications arrive as `Message::Inbound`; the orchestrator's
//! own drain is therefore never used and is handed an inert, never-fed channel
//! instead. `try_recv` on that channel returns immediately, so the unused drain
//! cannot stall the update loop — background work reaches the UI through
//! exactly one inbound path.
//!
//! # Verified iced 0.14 builder chain
//!
//! Read from `iced-0.14.0/src/application.rs` (local registry source):
//!
//! | Builder method | Line |
//! | --- | --- |
//! | `iced::application(boot, update, view)` | `application.rs` (helper) |
//! | `.font(bytes)` | `:245` |
//! | `.window(window::Settings)` | `:253` |
//! | `.exit_on_close_request(bool)` | `:269` |
//! | `.window_size(Size)` | `:280` |
//! | `.position(window::Position)` | `:324` |
//! | `.title(...)` | `:346` |
//! | `.subscription(...)` | `:363` |
//! | `.theme(...)` | `:378` |
//! | `.scale_factor(...)` | `:410` |
//! | `.presets(...)` | `:448` |
//! | `.run() -> Result` | `:186` |
//!
//! The `(State, Task)` boot contract is `BootFn`/`IntoBoot`
//! (`application.rs:535-566`); `UpdateFn` is `:609-617`; `ViewFn` is
//! `:628-638`.
//!
//! Unit tests live in the sibling `app_tests.rs` sidecar.

mod boot;
mod overlay_state;
mod skill_cache;
mod state;
mod view_models;

pub use boot::{
    LAUNCH_PRESET_DEFAULT, LaunchInputs, UI_STATE_PATH_ENV, WINDOW_HEIGHT_POINTS,
    WINDOW_WIDTH_POINTS, apply_cli_workspace, boot, boot_with_persisted, build_state, launch,
    launch_presets, ui_state_storage_from_env, window_settings,
};
pub(crate) use overlay_state::guard_editor_leave;
pub use overlay_state::{
    CLOSED_LAYER_ABOUT, CLOSED_LAYER_AGENT_DEBUG, CLOSED_LAYER_ASK_QUESTIONS, CLOSED_LAYER_BATCH,
    CLOSED_LAYER_CONTEXT_MENU, CLOSED_LAYER_DIALOG, CLOSED_LAYER_EDITOR, CLOSED_LAYER_FIND_DIALOG,
    CLOSED_LAYER_HAMBURGER, CLOSED_LAYER_OPTIONS, CLOSED_LAYER_TOOLS, ContextMenu, OverlayLayer,
    OverlayState, SURFACE_ID_ABOUT, SURFACE_ID_AGENT_DEBUG, SURFACE_ID_ASK_QUESTIONS,
    SURFACE_ID_BATCH, SURFACE_ID_CONTEXT_MENU, SURFACE_ID_DIALOG, SURFACE_ID_EDITOR,
    SURFACE_ID_FIND_DIALOG, SURFACE_ID_HAMBURGER, SURFACE_ID_LOGS, SURFACE_ID_OPTIONS,
    SURFACE_ID_TOOLS, TooltipId, TooltipState, band1_order, mounted_layers,
};
pub use skill_cache::SkillListingCache;
pub use state::{AppState, DirtyModels, TagFilteredTreeCache};
pub use view_models::ViewModels;

#[cfg(test)]
use overlay_state::context_target_kind;
#[cfg(test)]
use view_models::batch_run_status;

#[cfg(test)]
use {
    crate::bus::core::Bus,
    crate::bus::events::config::ConfigArrived,
    crate::config::{AppConfig, ContentLibrary},
    crate::ui::PersistedUiState,
    crate::ui_iced::batch_dialog::{BatchDialogViewModel, BatchRunStatus},
    crate::ui_iced::editor::EditorViewModel,
    crate::ui_iced::message::Message,
    crate::ui_iced::persisted,
    hoarfrost::surface::menu::cascade::MenuTreeKind,
    hoarfrost::surface::movable::{MovableHost, MovableSpec},
    iced::{Point, Rectangle, Size},
    std::path::PathBuf,
    std::sync::Arc,
};

#[cfg(test)]
#[path = "../app_tests.rs"]
mod tests;
