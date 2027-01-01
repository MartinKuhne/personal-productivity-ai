//! The iced `view` — the render path for the whole application window.
//!
//! Renders the two-band / three-pane layout (top toolbar + middle pane grid:
//! left directory tree | center tabbed markdown | right agent dialog) with
//! the real panels mounted, plus the overlay host stacked above them. The
//! window chrome (title, icon, persisted geometry, scale) is supplied by the
//! builder chain in [`crate::ui_iced::app::launch`], not here.
//!
//! # Purity
//!
//! `view` reads [`AppState`] and builds widgets. It never publishes to a
//! bus, never touches the filesystem and never mutates anything — every
//! decision it makes (which overlays are mounted, what the document body
//! is) is already encoded in the state the reducer produced.
//!
//! # Why the view-models come from `AppState`
//!
//! Every panel function returns `Element<'_, Message>` that **borrows** its
//! view-model (the `pick_list` widgets hold references into the snapshot's
//! option vectors), so a view-model built inside `view` cannot outlive the
//! call (E0515). [`crate::ui_iced::app::AppState::rebuild_view_models`]
//! therefore runs at the end of every `update`, and `view` is a pure borrow
//! over the stored [`ViewModels`](crate::ui_iced::app::ViewModels).
//!
//! # Overlay z-order
//!
//! [`AppState::mounted_layers`] is the single selector that decides what
//! floats above the bands; the host mounts them in that order, bottom-most
//! first.
//!
//! Unit tests live in the sibling `view_tests.rs` sidecar.

use crate::bus::events::user_command::UserCommand;
use crate::markdown::ToCEntry;
use crate::markdown::parse_markdown_to_events;
use crate::markdown::table_width::DeficitStrategy;
use crate::ui::theme::Palette;
use crate::ui_iced::about::about_card;
use crate::ui_iced::agent::agent_panel_with_selection;
use crate::ui_iced::app::{AppState, OverlayLayer, TooltipId, band1_order};
use crate::ui_iced::batch_dialog::{BatchDialogViewModel, batch_modal};
use crate::ui_iced::dialogs::dialog_card;
use crate::ui_iced::editor::editor_modal;
use crate::ui_iced::find_dialog::FindDialogViewModel;
use crate::ui_iced::layout;
use crate::ui_iced::message::{LayoutMessage, Message, MovableCard};
use crate::ui_iced::overlay::modal_centered;
use crate::ui_iced::panels::center::{
    VIEWER_PADDING, center_panel_rendered_virtual_with_selection,
};
use crate::ui_iced::panels::left::left_panel;
use crate::ui_iced::panels::right::{
    TOC_ROW_RIGHT_PAD_PIXELS, TOC_ROW_VERTICAL_PAD_PIXELS, toc_indent_pixels,
};
use crate::ui_iced::panels::top::top_bar;
use crate::ui_iced::pointer_area::cursor_tracker;
use crate::ui_iced::render::table::TABLE_PERIMETER_WIDTH;
use crate::ui_iced::render::{
    RenderContext, render_cached_document_virtual_presynced, render_document,
};
use crate::ui_iced::table_width::{IcedTextMeasurer, TextMetrics};
use hoarfrost::surface::tooltip::{TooltipAnchor, TooltipStyle};
use hoarfrost::token::color::Palette as ProPalette;
use hoarfrost::token::typography::{self, TypeRung};
use hoarfrost::widget::button::ButtonVariant;
use hoarfrost::widget::button_widget::Button;
use iced::Length;
use iced::Size;
use iced::widget::{Space, column, container, scrollable, stack, text};
use std::path::PathBuf;

/// Vertical gap between the layout bands, in logical pixels.
const BAND_SPACING_PIXELS: f32 = 8.0;

/// Floor for the document render width so a collapsed-viewport solve never
/// gets a non-positive width.
const MIN_DOCUMENT_WIDTH_PIXELS: f32 = 240.0;

/// Stable iced widget id of the TOC-pane `scrollable`.
///
/// The reducer needs a stable id to aim a scroll operation at the pane, and
/// a widget without an explicit id is re-keyed on every rebuild and loses
/// its scroll position. Named once so the view and the reducer cannot drift
/// (§5 id-stability rule, [RUST-021]).
pub const TOC_SCROLLABLE_ID: &str = "toc_scroll";

/// The type rung a Table-of-Contents entry label sits on — `type.ui_compact`
/// (`UIF-TOK-004`), the same 13px / 18px-line rung the left-hand file tree
/// paints its row labels at
/// ([`crate::ui_iced::panels::left::ROW_TEXT_SIZE`]).
///
/// The ToC and the tree are read side by side, so they are stated as one
/// rung rather than two numbers that can drift ([RUST-021]). §2.4 names
/// `type.ui_compact` for exactly this usage — "dense UI lists: directory
/// tree rows, table of contents".
///
/// Held as a whole [`TypeRung`] rather than a bare point size because the
/// row needs the line box as well, and that box must cross into iced through
/// [`TypeRung::iced_line_height`]: `impl From<f32> for iced::LineHeight`
/// produces `LineHeight::Relative(factor)`, so handing `.line_height(...)`
/// the rung's raw `18.0` asks iced for 13 × 18 = **234px per line**.
pub const TOC_TEXT_RUNG: TypeRung = typography::UI_COMPACT;

/// Renders the two-band layout plus the overlay host (`ViewFn`,
/// `iced-0.14.0/src/application.rs:628-638`).
pub fn view(state: &AppState) -> iced::Element<'_, Message> {
    overlay_host(state)
}

/// The two bands (top toolbar + middle 3-pane grid) with the real panels
/// mounted.
///
/// The middle grid unconditionally mounts the left directory tree, center
/// tabbed markdown views, and right agent dialog. The preserved TOC builder
/// ([`toc_body`]) stays in code but is intentionally not mounted here.
fn base_bands(state: &AppState) -> iced::Element<'_, Message> {
    let bands = column![
        container(top_bar(&state.models.top)).width(Length::Fill),
        container(layout::middle_band(
            &state.panes,
            || left_panel(&state.models.left),
            || center_body(state),
            || agent_panel_with_selection(
                &state.models.agent,
                state.overlay.text_selection.clone()
            ),
            |event| Message::Layout(LayoutMessage::PaneResized(event)),
        ))
        .width(Length::Fill)
        .height(Length::Fill),
    ]
    .spacing(BAND_SPACING_PIXELS);

    // CursorTracker records root-space pointer coordinates into the lock-free
    // CursorSlot during Widget::update with zero published messages, giving
    // context menus, dialogs, and tooltips exact coordinates without waking
    // the Elm loop on idle mouse movement.
    cursor_tracker(bands, state.overlay.cursor_slot.clone()).into()
}

/// The center pane body: always renders tabbed markdown views (open document
/// or empty-state prompt).
fn center_body(state: &AppState) -> iced::Element<'_, Message> {
    let has_tabs = state.models.center.has_tabs();
    let document = has_tabs.then(|| document_body(state));
    let selection = has_tabs.then(|| state.overlay.text_selection.clone());
    center_panel_rendered_virtual_with_selection(
        &state.models.center,
        document,
        selection,
        |snapshot| {
            Message::Layout(LayoutMessage::DocumentScrolled {
                offset_y: snapshot.offset_y,
                viewport_height: snapshot.viewport_height,
            })
        },
    )
}

/// Builds a [`RenderContext`] from explicit document-rendering inputs, wiring
/// the active table-wrap strategy, the single-lock Fira Sans glyph measurer,
/// and any active in-document find highlight state.
pub(crate) fn build_document_render_context<'a>(
    strategy: DeficitStrategy,
    loaded_path: Option<PathBuf>,
    find: &'a FindDialogViewModel,
) -> RenderContext<'a> {
    let mut ctx = RenderContext::new(strategy, loaded_path)
        .with_measurer(IcedTextMeasurer::fira_sans(TextMetrics::FASTMD));
    if let Some(term) = find.active_search_term() {
        ctx = ctx.with_search(term).with_active_match(find.match_index);
    }
    ctx
}

/// Builds the [`RenderContext`] for the live document view, wiring the active
/// table-wrap strategy, the real Fira Sans glyph measurer, any active
/// in-document find highlight state, and the shared read-only selection store.
pub(crate) fn document_render_context(state: &AppState) -> RenderContext<'_> {
    let tabs = &state.app.orchestrator.tabs;
    let strategy = state.app.orchestrator.config.deficit_strategy();
    build_document_render_context(strategy, tabs.loaded_path.clone(), &state.models.find)
        .with_selection(state.overlay.text_selection.clone())
}

/// The active document rendered through the zero-copy virtualized markdown path
/// (front-matter table above the body, FTWA table solve, task checkboxes).
///
/// Reuses [`AppState::document_cache`] whenever its key matches (`TBL-044`),
/// avoiding markdown re-parsing, FTWA re-solving, and per-frame string clones.
fn document_body(state: &AppState) -> iced::Element<'_, Message> {
    let tabs = &state.app.orchestrator.tabs;
    let width = document_width(state);
    let ctx = document_render_context(state);
    let cached = tabs
        .current_doc_revision()
        .and_then(|rev| {
            state
                .document_cache
                .get_if_matching_rev(rev, tabs.loaded_path.as_ref(), width, &ctx)
        })
        .or_else(|| {
            state.document_cache.get_if_matching(
                &tabs.current_markdown,
                tabs.current_yaml.as_ref(),
                tabs.loaded_path.as_ref(),
                width,
                &ctx,
            )
        });
    if let Some((front_matter_rows, blocks)) = cached
        && let Some(height_index) = state.document_cache.height_index()
    {
        if let Some(store) = ctx.selection.as_ref() {
            state.document_cache.sync_selection_blocks(store);
        }
        return render_cached_document_virtual_presynced(
            front_matter_rows,
            blocks,
            height_index,
            state.overlay.doc_scroll,
            &ctx,
        );
    }

    let events = parse_markdown_to_events(&tabs.current_markdown);
    render_document(&events, tabs.current_yaml.as_ref(), width, &ctx)
}

/// The width the document render solve gets: the exact laid-out width of
/// [`PaneKind::Center`](layout::PaneKind::Center) minus the viewer's
/// horizontal padding and the table perimeter frame.
///
/// Queries the live `pane_grid` layout directly so the solver budget always
/// matches the pixels iced actually allocates to the center pane (including
/// inter-pane gutters and the right pane's split area even when the ToC body
/// is empty).
pub(crate) fn document_width(state: &AppState) -> f32 {
    let center = layout::center_pane_width(&state.panes, &state.band, state.viewport);
    let inner = center - 2.0 * VIEWER_PADDING - 2.0 * TABLE_PERIMETER_WIDTH;
    inner.max(MIN_DOCUMENT_WIDTH_PIXELS)
}

/// The preserved Table-of-Contents pane body: one button per heading, each
/// publishing a [`UserCommand::ScrollToHeader`]. The per-level left pad comes
/// from [`toc_indent_pixels`].
///
/// Kept in code for the preserved TOC pane ([`crate::ui_iced::panels::right`]),
/// and intentionally not mounted in [`view`] while the right pane hosts
/// the agent dialog.
///
/// The row's furniture — [`TOC_ROW_RIGHT_PAD_PIXELS`],
/// [`TOC_ROW_VERTICAL_PAD_PIXELS`] and the button's own padding — is stated
/// once, in [`crate::ui_iced::panels::right`], because
/// [`auto_fit_width`](crate::ui_iced::panels::right::auto_fit_width) has to
/// charge the pane for exactly what this function builds (defect #14).
pub fn toc_body(state: &AppState) -> iced::Element<'_, Message> {
    let rows: Vec<iced::Element<'_, Message>> = state
        .app
        .orchestrator
        .tabs
        .toc
        .iter()
        .map(|entry| {
            let indent = toc_indent_pixels(entry.level);
            container(toc_entry_button(entry))
                .padding(iced::Padding {
                    top: TOC_ROW_VERTICAL_PAD_PIXELS,
                    right: TOC_ROW_RIGHT_PAD_PIXELS,
                    bottom: TOC_ROW_VERTICAL_PAD_PIXELS,
                    left: indent,
                })
                .width(Length::Fill)
                .into()
        })
        .collect();

    scrollable(column(rows).width(Length::Fill))
        .id(TOC_SCROLLABLE_ID)
        .height(Length::Fill)
        .into()
}

/// One ToC entry row's label, at the rung the file tree paints at.
///
/// The single place this pane turns [`TOC_TEXT_RUNG`] into a `text` widget,
/// so no call site restates a point size ([RUST-021], `UIF-TOK-004`).
/// Before this, the label carried no `.size()` at all and iced painted it at
/// its own 16px default — a rung above the tree it sits beside.
///
/// The line height goes through [`TypeRung::iced_line_height`], never the
/// rung's raw `f32`: `From<f32> for iced::LineHeight` is `Relative`, so a
/// bare `18.0` on a 13px font means 234px per line.
fn toc_entry_label(title: String) -> iced::widget::Text<'static> {
    text(title)
        .size(TOC_TEXT_RUNG.size)
        .line_height(TOC_TEXT_RUNG.iced_line_height())
}

/// The ToC entry's button, tooltiped against the icon-only rule.
///
/// `UIF-ATOM-001`'s icon-only cell makes a tooltip mandatory on any button
/// whose content measures at or below `size::CONTROL_SM` (28×28), and
/// `Button::outer_size` (`button_widget.rs:799`) `debug_assert!`s that rule
/// the moment the box is computed. A markdown heading of one or two
/// characters (`# A`) makes a row label that small, so scrolling a document
/// that opens with a short heading crashed the app.
///
/// The tooltip is the entry's own heading, so no new user-facing copy is
/// invented; the shape matches the movable shell's `close_action`, which was
/// fixed the same way.
fn toc_entry_button(entry: &ToCEntry) -> Button<'static, Message> {
    Button::new(
        ButtonVariant::Ghost,
        toc_entry_label(entry.title.clone()),
        Message::Command(UserCommand::ScrollToHeader(entry.id.clone())),
        format!("toc_entry_{}", entry.id),
    )
    .palette(Palette::pro())
    .with_tooltip(entry.title.clone())
}

/// The overlay host: `base_bands` at slot 0, fixed positional slots for every
/// persistent overlay (using zero-size placeholders when closed so opening a
/// sibling never shifts indices and wipes widget `Tree` state), and transient
/// tail siblings (`gesture_capture_layer`, context menu, hamburger, tooltip).
///
/// Band-1 movable cards (`Logs`, `AgentDebug`) are rendered in
/// [`band1_order`] z-order so click-to-raise visually promotes the clicked card
/// above the other. Transient menus (`ZBand::Menu`, escape rank 3) sit at the
/// tail above modals (`ZBand::Modal`, rank 2) and Band-1 cards (rank 1).
///
/// The tooltip subsystem (`UIF-ATOM-007`) mounts as a presentation layer above
/// all z-bands — it is not a z-band itself and does not participate in escape
/// handling. Dismissal is a pre-pass in the reducer.
fn overlay_host(state: &AppState) -> iced::Element<'_, Message> {
    let [band1_bottom, band1_top] = band1_order(&state.overlay);
    let is_mounted = |layer: OverlayLayer| match layer {
        OverlayLayer::ContextMenu => state.overlay.context_menu.is_some(),
        OverlayLayer::Editor => state.overlay.editor.is_some(),
        OverlayLayer::Dialog => state.overlay.dialog.is_open(),
        OverlayLayer::Logs => state.models.logs.visible,
        OverlayLayer::AgentDebug => state.models.debug.visible,
        OverlayLayer::FindDialog => state.models.find.open,
        OverlayLayer::Tools => state.overlay.tools.is_open(),
        OverlayLayer::Options => state.overlay.options.is_open(),
        OverlayLayer::About => state.overlay.about.is_about(),
        OverlayLayer::Batch => state.overlay.batch.is_open(),
        OverlayLayer::AskQuestions => state.overlay.ask_questions.is_open(),
    };
    let slot = |layer: OverlayLayer| {
        if is_mounted(layer) {
            overlay_element(layer, state)
        } else {
            empty_slot()
        }
    };

    // Fixed positional slots (indices 0..=10) keep every persistent overlay's
    // widget `Tree` intact across sibling open/close transitions.
    let mut all = vec![
        base_bands(state),
        slot(OverlayLayer::Editor),
        slot(OverlayLayer::Dialog),
        slot(band1_bottom),
        slot(band1_top),
        slot(OverlayLayer::FindDialog),
        slot(OverlayLayer::Tools),
        slot(OverlayLayer::Options),
        slot(OverlayLayer::About),
        slot(OverlayLayer::Batch),
        slot(OverlayLayer::AskQuestions),
    ];

    // Tail sibling for active Band-1 drag/resize gesture capture so live cards
    // never flip between framed and stacked tags when a gesture starts/ends.
    if let Some(capturing_card) = capturing_movable_card(state) {
        all.push(crate::ui_iced::movable_shell::gesture_capture_layer(
            capturing_card,
        ));
    }

    if let Some(menu) = state.overlay.context_menu.as_ref() {
        all.extend(crate::ui_iced::context_menu::overlay_layers(
            &menu.cascade,
            &menu.rects,
        ));
    }

    if state.overlay.hamburger_open {
        all.extend(crate::ui_iced::hamburger::overlay_layers(
            &state.overlay.hamburger_cascade,
            &state.overlay.hamburger_rects,
        ));
    }

    // Tooltip presentation layer — mounted above all z-bands (`UIF-ATOM-007`).
    if let Some(tooltip_element) = tooltip_layer(state) {
        all.push(tooltip_element);
    }

    stack(all).into()
}

/// Returns the movable card currently holding pointer drag/resize capture, if any.
fn capturing_movable_card(state: &AppState) -> Option<MovableCard> {
    if state
        .overlay
        .logs_movable
        .as_ref()
        .is_some_and(|host| host.is_capturing())
    {
        return Some(MovableCard::Logs);
    }
    if state
        .overlay
        .debug_movable
        .as_ref()
        .is_some_and(|host| host.is_capturing())
    {
        return Some(MovableCard::AgentDebug);
    }
    None
}

/// Tooltip presentation layer — mounted above all z-bands (`UIF-ATOM-007`).
///
/// Pure presentation layer: reads the reducer-updated
/// [`TooltipState::visible`](crate::ui_iced::app::TooltipState::visible) flag
/// and [`OverlayState::live_cursor`](crate::ui_iced::app::OverlayState::live_cursor)
/// instead of calling `TimeMs::now()` during `view()`.
fn tooltip_layer(state: &AppState) -> Option<iced::Element<'_, Message>> {
    let tooltip = &state.overlay.tooltip;
    let active_tooltip = tooltip.active_tooltip?;
    if !tooltip.visible {
        return None;
    }

    // Get tooltip text and anchor for the active tooltip
    let (tooltip_text, anchor) = match active_tooltip {
        TooltipId::SearchTrigger => (crate::ui::strings::SEARCH_TRIGGER_TOOLTIP.to_string(), None),
        TooltipId::SearchClear => (crate::ui::strings::SEARCH_CLEAR_TOOLTIP.to_string(), None),
        TooltipId::ToolsError => {
            let text = tooltip.tools_error_tooltip.clone().unwrap_or_default();
            let anchor = tooltip.tools_error_anchor;
            (text, anchor)
        }
    };

    // Resolve tooltip style from palette
    let palette = ProPalette::dark();
    let style = TooltipStyle::resolve(&palette);

    // For now, use a simple anchored tooltip at cursor position
    // TODO: Proper anchor resolution from control layout
    let cursor = state.overlay.live_cursor().unwrap_or(iced::Point::ORIGIN);
    let anchor = anchor.unwrap_or(TooltipAnchor::Pointer(cursor));

    // Measure card size (approximate)
    let card_size = iced::Size::new(style.max_width.min(280.0), 40.0);

    // Resolve placement
    let viewport = iced::Rectangle::new(iced::Point::ORIGIN, state.viewport);
    let placement = anchor.resolve(card_size, viewport);

    // Build tooltip card
    let tooltip_element = container(
        text(tooltip_text)
            .size(style.font.size)
            .line_height(style.font.iced_line_height())
            .color(style.foreground),
    )
    .padding(iced::Padding {
        top: style.padding_vertical,
        bottom: style.padding_vertical,
        left: style.padding_horizontal,
        right: style.padding_horizontal,
    })
    .style(move |_theme: &iced::Theme| iced::widget::container::Style {
        background: Some(iced::Background::Color(style.background)),
        border: iced::Border {
            color: style.border_color,
            width: style.border_width,
            radius: style.radius.into(),
        },
        ..Default::default()
    })
    .width(Length::Shrink)
    .height(Length::Shrink);

    // Position as overlay at the resolved placement
    Some(
        container(tooltip_element)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::alignment::Horizontal::Left)
            .align_y(iced::alignment::Vertical::Top)
            .padding(iced::Padding {
                top: placement.rect().y,
                left: placement.rect().x,
                ..Default::default()
            })
            .into(),
    )
}

/// Builds one mounted overlay layer as a full-screen blocking element.
fn overlay_element(layer: OverlayLayer, state: &AppState) -> iced::Element<'_, Message> {
    match layer {
        OverlayLayer::ContextMenu => unreachable!(
            "the context menu is appended as sibling layers after base_bands by overlay_host, never stacked here"
        ),
        OverlayLayer::Editor => match state.overlay.editor.as_ref() {
            Some(buffer) => editor_modal(buffer, state.viewport),
            None => empty_layer(),
        },
        OverlayLayer::Dialog => dialog_card(
            &state.overlay.dialog,
            state.overlay.dialog_anchor,
            state.viewport,
        ),
        OverlayLayer::Logs => movable_overlay_layer(MovableCard::Logs, state, |host| {
            crate::ui_iced::logs::background_logs_movable_card(host, &state.models.logs)
        }),
        OverlayLayer::AgentDebug => movable_overlay_layer(MovableCard::AgentDebug, state, |host| {
            crate::ui_iced::agent_debug::agent_debug_movable_card(host, &state.models.debug)
        }),
        OverlayLayer::FindDialog => {
            crate::ui_iced::find_dialog::find_dialog_overlay(&state.models.find)
        }
        OverlayLayer::Tools => crate::ui_iced::tools_dialog::tools_modal(
            &state.models.tools,
            state.viewport,
            state.overlay.tools.size_override(),
            state.overlay.tools.is_resizing(),
        ),
        OverlayLayer::Options => {
            crate::ui_iced::options_dialog::options_modal(&state.models.options, state.viewport)
        }
        OverlayLayer::About => modal_centered(
            about_card(
                &state.models.about,
                &state.models.attributions,
                state.viewport,
            ),
            Message::About(crate::ui_iced::message::AboutMessage::Absorbed),
            Message::About(crate::ui_iced::message::AboutMessage::CloseRequested),
        ),
        OverlayLayer::Batch => batch_layer(&state.models.batch, state.viewport),
        OverlayLayer::AskQuestions => crate::ui_iced::ask_questions_dialog::ask_questions_modal(
            &state.models.ask_questions,
            state.viewport,
        ),
    }
}

/// The batch dialog layer: the framed card centred over a scrim, with the
/// card-boundary absorption and `CancelBatch` as the dismiss.
fn batch_layer(view_model: &BatchDialogViewModel, viewport: Size) -> iced::Element<'_, Message> {
    batch_modal(view_model, viewport)
}

/// One Band-1 movable utility layer — **no scrim** (`UIF-MOV-003`, INT-6).
///
/// Replaces the `modal(...)` mount these two cards used before. The old
/// mount laid a full-area `scrim_blocker` under the card, which swallowed
/// every click outside it and made the log viewer a blocking dialog — the
/// exact thing §4.7 forbids, since the user watches these cards *while*
/// working in the document behind them.
///
/// Here the card is positioned at its host's own geometry over a
/// scrim-free full-screen container, so a press outside the card falls
/// through to Band 0. When the host is holding a drag or a resize, the
/// gesture capture lane is stacked on top so moves keep arriving after the
/// card has run out from under the pointer.
///
/// `build` receives the card's host so the caller can size its §4.7.1
/// bands from the host's resolved rectangles rather than a locally-computed
/// box. Falls back to an empty layer when no host is synced — a state the
/// reducer should never leave, but one that must not panic inside a frame.
fn movable_overlay_layer<'a>(
    card: MovableCard,
    state: &'a AppState,
    build: impl FnOnce(&'a hoarfrost::surface::movable::MovableHost) -> iced::Element<'a, Message>,
) -> iced::Element<'a, Message> {
    let host = match card {
        MovableCard::Logs => state.overlay.logs_movable.as_ref(),
        MovableCard::AgentDebug => state.overlay.debug_movable.as_ref(),
    };

    let Some(host) = host else {
        return empty_layer();
    };

    // Capture overlay lives as a tail sibling in `overlay_host` so live cards
    // keep a stable widget `Tree` tag when a drag or resize begins/ends.
    crate::ui_iced::overlay::movable_layer(build(host), host.geometry())
}

/// Zero-size placeholder preserving fixed positional slots inside
/// [`overlay_host`] without capturing pointer events.
///
/// Uses `Length::Shrink` rather than fixed `0×0` so iced's `Stack::push`
/// retains every slot and `Tree::diff` never shifts sibling indices.
fn empty_slot() -> iced::Element<'static, Message> {
    container(Space::new())
        .width(Length::Shrink)
        .height(Length::Shrink)
        .into()
}

/// An empty full-screen layer, standing in for a state the selector said was
/// mounted but the reducer has since cleared.
fn empty_layer() -> iced::Element<'static, Message> {
    container(text(""))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
