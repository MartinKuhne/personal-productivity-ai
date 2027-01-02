//! Hamburger and context-menu cascade reductions, submenu aiming, and menu logging.

use hoarfrost::focus::FocusState;
use hoarfrost::surface::menu::cascade::{
    CascadeOutcome, IgnoredReason, MenuCascade, MenuKey, MenuTreeKind,
};
use hoarfrost::surface::menu::model::{Menu, MenuId};
use hoarfrost::surface::tooltip::TimeMs;
use iced::{Point, Size, Task};

use crate::bus::events::user_command::UserCommand;
use crate::error_codes::menu as menu_codes;
use crate::ui_iced::app::AppState;
use crate::ui_iced::hamburger::{command_for_activation, hamburger_menu};
use crate::ui_iced::menu_aim;
use crate::ui_iced::menu_surface::{refusal_label, refusal_row, safe_menu_id};
use crate::ui_iced::message::{MenuMessage, Message};

use super::command_router::route_command;
use super::panels::{reduce_agent, reduce_selection, reduce_tab, reduce_tree};
// Log `trigger` labels for the menu routes ([RUST-021]). These name *who asked*
// for the menu operation, so one log line identifies the caller as well as the
// failure — the two menus share codes and helpers, and without the label a
// `MENU-4001` would not say whether the tree, the tab strip or the ☰ card
// produced it.

/// Trigger: the ☰ card reported a row pick.
pub(super) const TRIGGER_ROW_PICKED: &str = "menu.row_picked";
/// Trigger: a menu card received a keyboard event.
pub(super) const TRIGGER_KEY: &str = "menu.key";
/// Trigger: the pointer entered a menu row.
pub(super) const TRIGGER_ROW_ENTERED: &str = "menu.row_entered";
/// Trigger: the file tree asked for a row's context menu.
pub(super) const TRIGGER_TREE_CONTEXT_MENU: &str = "tree.context_menu_opened";
/// Trigger: the tab strip asked for a tab's context menu.
pub(super) const TRIGGER_TAB_CONTEXT_MENU: &str = "tab.context_menu_opened";
/// Trigger: a read-only text-selection surface asked for its context menu.
pub(super) const TRIGGER_SELECTION_CONTEXT_MENU: &str = "selection.context_menu_opened";
/// Trigger: the agent prompt input asked for its context menu.
pub(super) const TRIGGER_PROMPT_CONTEXT_MENU: &str = "agent_prompt.context_menu_opened";
/// Trigger: the top bar asked for the hamburger menu.
pub(super) const TRIGGER_HAMBURGER_OPEN: &str = "menu.opened";

/// The last reported cursor position, or the window origin when none exists.
///
/// The fallback itself is the pre-existing behaviour, unchanged. What is new is
/// that *taking* it is now visible: a pointer-anchored menu that lands at
/// `(0,0)` is a menu in the wrong place, and silently substituting the origin
/// is how that became invisible in the log.
///
/// `WARN` rather than `ERROR`: the menu still opens and is still usable, so the
/// request was served — just not where the user pointed. [NFR-001] reserves
/// `ERROR` for failures, and a menu that opens in the wrong corner is a
/// degradation, not a refusal.
pub(super) fn anchored_cursor_or_origin(state: &AppState, trigger: &'static str) -> Point {
    if let Some(cursor) = state.overlay.live_cursor() {
        return cursor;
    }
    let viewport = state.viewport;
    tracing::warn!(
        error_code = menu_codes::CONTEXT_ANCHOR_MISSING,
        surface = "context_menu",
        trigger,
        anchor_x = 0.0f32,
        anchor_y = 0.0f32,
        viewport_w = viewport.width,
        viewport_h = viewport.height,
        "No cursor position reported; anchoring the pointer-menu at the window origin"
    );
    Point::default()
}

/// Takes the hamburger tree down completely: cascade, focus trap, bool and
/// the registered card geometry.
///
/// Every path that hands the menu slot to another surface goes through here so
/// the cascade's trap cannot outlive the card it was pushed for.
pub(super) fn close_hamburger_tree(state: &mut AppState) {
    state
        .overlay
        .hamburger_cascade
        .close_tree(&mut state.overlay.menu_focus);
    state.overlay.hamburger_open = false;
    state.overlay.hamburger_rects.clear();
}

/// Takes the context-menu surface down: cascade, focus trap and routing table
/// all live inside [`ContextMenu`], so dropping the slot drops them together.
pub(super) fn close_context_menu(state: &mut AppState) {
    state.overlay.context_menu = None;
}

/// Menu reductions for **both** framework-driven menu surfaces.
///
/// Openness lives in the surface's own
/// [`MenuCascade`](MenuCascade), not in a bool the view reads:
/// [`MenuMessage::Opened`] hands the built
/// `hoarfrost::surface::menu::model::Menu` to
/// [`MenuCascade::open`](MenuCascade::open), a row pick runs
/// [`MenuCascade::activate_row`](MenuCascade::activate_row), and the row's
/// own `hoarfrost::surface::menu::model::ClosePolicy` decides
/// whether the tree survives — which is why a checkbox keeps the card open
/// and an action closes it without either behaviour being spelled out here.
///
/// [`hamburger_open`](OverlayState::hamburger_open) is written back from
/// `cascade.is_open()` after every hamburger transition rather than being set
/// independently, so the bool and the cascade cannot disagree about what is
/// mounted.
///
/// # Which surface a message belongs to
///
/// The two surfaces share one message channel because the keyboard lane that
/// produces [`MenuMessage::Key`] is mounted for whichever menu is open, and
/// [`MenuMessage::RowPicked`] carries a card path that only the owning cascade
/// can resolve. The app keeps them mutually exclusive — opening one closes the
/// other — so `hamburger_open` is a complete discriminator: true routes to the
/// hamburger cascade, false routes to the context surface if it exists.
///
/// `Escape` is **not** handled here. It arrives as
/// [`OverlayMessage::EscapePressed`](MenuMessage::Closed)
/// → `close_topmost`, so the `UIF-WIN-003` band walk stays the app's only
/// Escape path.
pub(super) fn reduce_menu(state: &mut AppState, message: MenuMessage) -> Vec<Task<Message>> {
    match message {
        MenuMessage::Opened => {
            // The two menus never share the screen: opening the hamburger
            // dismisses any live tree/tab context menu.
            close_context_menu(state);
            let menu = hamburger_menu(&state.models.top);
            let outcome = state.overlay.hamburger_cascade.open(
                &menu,
                MenuTreeKind::Fixed,
                &mut state.overlay.menu_focus,
            );
            log_hamburger_open(&menu, &outcome, state.viewport);
            // A fresh tree starts with a fresh corridor. Its trigger
            // indices described whatever cards were up last, and a stale
            // one landing on the same row of the new tree would answer
            // `Preserve` and stop the branch opening on hover at all.
            state.overlay.hamburger_aim.reset();
            settle(state, Vec::new())
        }
        MenuMessage::Closed => {
            state
                .overlay
                .hamburger_cascade
                .close_tree(&mut state.overlay.menu_focus);
            settle(state, Vec::new())
        }
        MenuMessage::RowPicked { card, row } => {
            if state.overlay.hamburger_open {
                // Snapshot the card **before** the cascade runs: a row whose
                // `ClosePolicy` closes the tree takes its own card — and with
                // it the key lookup — away, so resolving the key afterwards
                // would find nothing and silently drop the command.
                let snapshot = state.overlay.hamburger_cascade.card_menu(&card).cloned();
                let outcome = state.overlay.hamburger_cascade.activate_row(
                    &card,
                    row,
                    &mut state.overlay.menu_focus,
                );
                let tasks = dispatch_activation(state, &snapshot, &outcome, TRIGGER_ROW_PICKED);
                settle(state, tasks)
            } else {
                route_context_row(state, &card, row)
            }
        }
        MenuMessage::Key(key) => {
            if state.overlay.hamburger_open {
                // The card the key acts on is the active one *before* the
                // transition: `Enter` on a submenu parent activates that row
                // and then changes which card is active, so reading the active
                // card afterwards would name the wrong one.
                let active = state
                    .overlay
                    .hamburger_cascade
                    .active_card()
                    .map(|card| card.id().clone());
                let snapshot = active
                    .as_ref()
                    .and_then(|card| state.overlay.hamburger_cascade.card_menu(card))
                    .cloned();
                let outcome = state
                    .overlay
                    .hamburger_cascade
                    .on_key(key, &mut state.overlay.menu_focus);
                let tasks = dispatch_activation(state, &snapshot, &outcome, TRIGGER_KEY);
                settle(state, tasks)
            } else {
                route_context_key(state, key)
            }
        }
        MenuMessage::RowEntered { card, row } => {
            if state.overlay.hamburger_open {
                // The clock is read once, here, in the reducer, and handed
                // down as a value. Nothing the corridor calls reads a
                // clock itself, which is what makes the whole path
                // testable at a timestamp of the test's choosing
                // (§2.6's injection rule).
                let now = TimeMs::now();
                let step = menu_aim::on_row_entered(
                    &mut state.overlay.hamburger_cascade,
                    &mut state.overlay.hamburger_aim,
                    &card,
                    row,
                    now,
                    &mut state.overlay.menu_focus,
                );
                log_submenu_hover(
                    &state.overlay.hamburger_cascade,
                    &card,
                    row,
                    step.switched,
                    TRIGGER_ROW_ENTERED,
                );
                settle(
                    state,
                    menu_aim::wake_task(&card, step.wake_after_ms)
                        .into_iter()
                        .collect(),
                )
            } else {
                tracing::debug!(
                    error_code = menu_codes::HOVER_WHEN_MENU_CLOSED,
                    menu = %safe_menu_id(&card),
                    trigger = TRIGGER_ROW_ENTERED,
                    row,
                    "Row hover report arrived while no hamburger menu is open; ignored"
                );
                Vec::new()
            }
        }
        MenuMessage::RowLeft { .. } => {
            if state.overlay.hamburger_open {
                // The corridor's "this branch would close" answer is
                // dropped on purpose. Dismissal belongs to the click-away
                // blocker `menu_surface::overlay` mounts; a hover path
                // that also closed menus would give one surface two owners,
                // and every menu in the app would shut when the mouse
                // swept past it.
                let _advisory_collapse =
                    menu_aim::on_pointer_left(&mut state.overlay.hamburger_aim, TimeMs::now());
                // Deliberately not `settle`: the cascade was not touched,
                // so openness, card geometry and the focus projection are
                // all exactly as they were.
                Vec::new()
            } else {
                Vec::new()
            }
        }
        MenuMessage::AimExpired { card } => {
            if state.overlay.hamburger_open {
                let step = menu_aim::on_deadline(
                    &mut state.overlay.hamburger_cascade,
                    &mut state.overlay.hamburger_aim,
                    &card,
                    TimeMs::now(),
                    &mut state.overlay.menu_focus,
                );
                // A hold that has still not elapsed re-arms rather than
                // being dropped, so a switch is never lost to a wake that
                // landed early.
                settle(
                    state,
                    menu_aim::wake_task(&card, step.wake_after_ms)
                        .into_iter()
                        .collect(),
                )
            } else {
                Vec::new()
            }
        }
        MenuMessage::InteractionIgnored => Vec::new(),
    }
}

/// Runs a context-menu row pick: read the row's intent, drive the cascade,
/// then dispatch the intent.
///
/// The intent is read **before** the cascade runs, because a row whose
/// `hoarfrost::surface::menu::model::ClosePolicy` closes the
/// tree takes its card — and therefore the key lookup — with it.
///
/// The surface is dropped when the cascade says the tree closed rather than
/// when the message is known, so a row that merely absorbs a click leaves the
/// card mounted (`UIF-CMENU-002`).
pub(super) fn route_context_row(
    state: &mut AppState,
    card: &MenuId,
    row: usize,
) -> Vec<Task<Message>> {
    if state.overlay.context_menu.is_none() {
        tracing::warn!(
            error_code = menu_codes::ROW_PICK_NO_SURFACE,
            surface = "context_menu",
            trigger = TRIGGER_ROW_PICKED,
            row,
            "Context-menu row pick arrived with no context menu mounted; the intent was dropped"
        );
        return Vec::new();
    }

    let message = state
        .overlay
        .context_menu
        .as_ref()
        .and_then(|menu| menu.row_message(card, row));
    let closes_tree = {
        let Some(menu) = state.overlay.context_menu.as_mut() else {
            return Vec::new();
        };
        let outcome = menu.cascade.activate_row(card, row, &mut menu.focus);
        outcome.activation().is_some_and(|a| a.closes_menu)
    };

    if closes_tree {
        close_context_menu(state);
    }

    match message {
        Some(message) => route_row_message(state, message),
        None => {
            tracing::error!(
                error_code = menu_codes::ROW_INTENT_MISSING,
                surface = "context_menu",
                trigger = TRIGGER_ROW_PICKED,
                row,
                "Context-menu row is live but carries no entry in the routing table: the click resolves to nothing"
            );
            Vec::new()
        }
    }
}

/// Runs a context-menu keyboard navigation step (`UIF-CMENU-003`).
///
/// Mirrors the hamburger's arrow-key lane: the active card is read before the
/// transition so an `Enter` on a row resolves against the card the user was
/// actually in.
pub(super) fn route_context_key(state: &mut AppState, key: MenuKey) -> Vec<Task<Message>> {
    if state.overlay.context_menu.is_none() {
        tracing::warn!(
            error_code = menu_codes::KEY_NAV_NO_SURFACE,
            surface = "context_menu",
            trigger = TRIGGER_KEY,
            key = ?key,
            "Context-menu key navigation arrived with no context menu mounted; the key was dropped"
        );
        return Vec::new();
    }

    let message = state.overlay.context_menu.as_mut().and_then(|menu| {
        let active = menu.cascade.active_card().map(|card| card.id().clone())?;
        let outcome = menu.cascade.on_key(key, &mut menu.focus);
        let activation = outcome.activation()?;
        let message = menu.row_message(&active, activation.row);
        if message.is_none() {
            tracing::error!(
                error_code = menu_codes::ROW_INTENT_MISSING,
                surface = "context_menu",
                trigger = TRIGGER_KEY,
                row = activation.row,
                "Context-menu row activated by keyboard but carries no entry in the routing table"
            );
        }
        message
    });

    if state
        .overlay
        .context_menu
        .as_ref()
        .is_some_and(|menu| !menu.cascade.is_open())
    {
        close_context_menu(state);
    }
    message.map_or_else(Vec::new, |message| route_row_message(state, message))
}

/// Routes a context-menu row's intent message to the reducer that owns it.
///
/// Context rows emit [`Message::Command`], [`Message::Tree`], [`Message::Tab`],
/// [`Message::Selection`], and [`Message::Agent`]. Anything else is a builder
/// bug and is dropped rather than recursing into the top-level reducer.
fn route_row_message(state: &mut AppState, message: Message) -> Vec<Task<Message>> {
    match message {
        Message::Command(command) => route_command(state, command),
        Message::Tree(tree_message) => reduce_tree(state, tree_message),
        Message::Tab(tab_message) => {
            reduce_tab(state, tab_message);
            Vec::new()
        }
        Message::Selection(selection_message) => reduce_selection(state, selection_message),
        Message::Agent(agent_message) => reduce_agent(state, agent_message),
        _ => Vec::new(),
    }
}

/// Writes the cascade's post-transition openness back to the state,
/// refreshes the registered card geometry, and projects the framework
/// focus onto iced's router.
///
/// Every hamburger transition ends here so the three follow-on effects
/// cannot be forgotten by one arm of the match.
pub(super) fn settle(state: &mut AppState, mut tasks: Vec<Task<Message>>) -> Vec<Task<Message>> {
    state.overlay.hamburger_open = state.overlay.hamburger_cascade.is_open();
    if !state.overlay.hamburger_open {
        // The corridor indexes the root card's rows, and those rows went
        // with the card. A guard left pointing at one would hold the next
        // menu's first hover for a grace window it never earned — or, if
        // the new tree put a submenu on the same index, answer `Preserve`
        // and stop that branch opening at all.
        state.overlay.hamburger_aim.reset();
    }
    state.refresh_hamburger_rects();
    tasks.extend(focus_projection(&state.overlay.menu_focus));
    tasks
}

/// Projects the framework focus model onto iced's focus router.
///
/// Only emits when the framework actually has a focused member: pushing a
/// focus task with nothing focused would ask iced to focus an id that no
/// live widget answers to.
fn focus_projection(focus: &FocusState) -> Vec<Task<Message>> {
    if focus.current().is_some() {
        vec![hoarfrost::bridge::focus_task(focus)]
    } else {
        Vec::new()
    }
}

/// Resolves the [`UserCommand`] an activation publishes.
///
/// `card` is a **snapshot** of the card taken before the cascade was driven,
/// not a live borrow: an activation whose `ClosePolicy` closes the tree has
/// already removed the card by the time the outcome exists, so a live lookup
/// would return `None` and the user's pick would be silently dropped.
fn activation_command(card: &Option<Menu>, outcome: &CascadeOutcome) -> Option<UserCommand> {
    let activation = outcome.activation()?;
    let key = card.as_ref()?.row(activation.row)?.key().to_owned();
    command_for_activation(&key, &activation.effect)
}

/// Drives a hamburger activation and reports the ones that go nowhere.
///
/// The behaviour is exactly what the two call sites did inline — resolve the
/// command and route it, otherwise return no tasks. What is new is the middle
/// case: an activation that produced **no** command. With
/// `map_or_else(Vec::new, …)` a dead row and a non-activating key were
/// indistinguishable, so a menu row that swallowed the user's click left no
/// trace in the log.
///
/// Only an activation that *did* activate and still resolved to no command is
/// an `ERROR`. An outcome with no activation at all — an arrow key on a card
/// with nothing focused — is the normal shape of that input and logs nothing.
pub(super) fn dispatch_activation(
    state: &mut AppState,
    snapshot: &Option<Menu>,
    outcome: &CascadeOutcome,
    trigger: &'static str,
) -> Vec<Task<Message>> {
    if let Some(command) = activation_command(snapshot, outcome) {
        return route_command(state, command);
    }
    if let Some(activation) = outcome.activation() {
        let activated_key = snapshot
            .as_ref()
            .and_then(|menu| menu.rows().get(activation.row))
            .map(|row| row.key());
        // Intentional inert status/placeholder rows (`KEY_CHATGPT_SIGNING_IN`,
        // `KEY_NO_MODELS`) stay open with no command by design; do not emit a
        // false-positive MENU-4004 error when clicked.
        if matches!(
            activated_key,
            Some(crate::ui_iced::hamburger::KEY_CHATGPT_SIGNING_IN)
                | Some(crate::ui_iced::hamburger::KEY_NO_MODELS)
        ) {
            return Vec::new();
        }
        tracing::error!(
            error_code = menu_codes::ACTIVATION_UNRESOLVED,
            menu = %snapshot
                .as_ref()
                .map(|menu| safe_menu_id(menu.id()))
                .unwrap_or_else(|| "<card already gone>".to_string()),
            surface = "hamburger",
            trigger,
            row = activation.row,
            card_snapshot_present = snapshot.is_some(),
            closes_menu = activation.closes_menu,
            "Hamburger row activated but resolved to no UserCommand: the click is dead"
        );
    }
    Vec::new()
}

/// Reports the hamburger open request's outcome ([NFR-001], [NFR-004]).
///
/// Two refusals, and they are not the same thing:
///
/// * `AlreadyOpen` is the cascade correctly absorbing a repeated "open" so
///   the card cannot flicker closed-and-open. The user still sees the menu
///   they asked for, so this is `DEBUG` — not a failure, and `ERROR` here
///   would be spam on any caller that re-issues the open.
/// * `NoFocusableRows` means the built menu has nothing the keyboard can
///   enter, so **no card mounts at all** and the ☰ click does nothing. That
///   is a failure: `ERROR`.
///
/// Any other reason `open` can return is a contradiction between the menu
/// builder and the cascade, and is `ERROR` carrying the reason's label and
/// row index — never the raw variant, whose [`MenuId`] payload is redacted
/// ([NFR-009]).
pub(super) fn log_hamburger_open(menu: &Menu, outcome: &CascadeOutcome, viewport: Size) {
    let Some(reason) = outcome.ignored_reason() else {
        return;
    };
    match reason {
        IgnoredReason::AlreadyOpen { card } => {
            tracing::debug!(
                error_code = menu_codes::HAMBURGER_ALREADY_OPEN,
                menu = %safe_menu_id(card),
                surface = "hamburger",
                trigger = TRIGGER_HAMBURGER_OPEN,
                row_count = menu.rows().len(),
                viewport_w = viewport.width,
                viewport_h = viewport.height,
                "Hamburger open request was a no-op: this tree is already showing"
            );
        }
        IgnoredReason::NoFocusableRows { card } => {
            tracing::error!(
                error_code = menu_codes::HAMBURGER_NO_FOCUSABLE_ROWS,
                menu = %safe_menu_id(card),
                surface = "hamburger",
                trigger = TRIGGER_HAMBURGER_OPEN,
                row_count = menu.rows().len(),
                viewport_w = viewport.width,
                viewport_h = viewport.height,
                "Hamburger open refused: the built menu has no keyboard-navigable row, so no card can mount"
            );
        }
        other => {
            tracing::error!(
                error_code = menu_codes::HAMBURGER_OPEN_REFUSED,
                menu = %safe_menu_id(menu.id()),
                surface = "hamburger",
                trigger = TRIGGER_HAMBURGER_OPEN,
                reason = refusal_label(Some(other)),
                reason_row = ?refusal_row(Some(other)),
                row_count = menu.rows().len(),
                viewport_w = viewport.width,
                viewport_h = viewport.height,
                "Hamburger open refused for a reason `open` should never return: builder and cascade disagree"
            );
        }
    }
}

/// Reports a hover on a submenu parent that opened nothing ([NFR-004]).
///
/// `DEBUG`, not `ERROR`: the corridor deliberately holds a switch for its
/// grace window (§4.8.2), so "not yet" is the normal answer and a later
/// deadline may still land it. It is logged because when a submenu *never*
/// opens, this is the line proving the hover reached the reducer and the
/// cascade declined rather than the event never arriving at all.
///
/// Non-parent rows and successful switches log nothing.
pub(super) fn log_submenu_hover(
    cascade: &MenuCascade,
    card: &MenuId,
    row: usize,
    switched: bool,
    trigger: &'static str,
) {
    if switched {
        return;
    }
    let is_parent = cascade
        .card_menu(card)
        .and_then(|menu| menu.row(row))
        .is_some_and(|row| row.is_submenu_parent());
    if !is_parent {
        return;
    }
    tracing::debug!(
        error_code = menu_codes::SUBMENU_HOVER_NOT_OPENED,
        menu = %safe_menu_id(card),
        surface = "hamburger",
        trigger,
        row,
        open_cards = cascade.open_cards().len(),
        "Hover on a submenu parent opened no card (aim corridor held, or the branch declined to open)"
    );
}
