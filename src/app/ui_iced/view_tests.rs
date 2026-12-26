//! Unit tests for the iced view (`src/app/ui_iced/view.rs`).
//!
//! iced elements are not inspectable without a renderer, so the view is
//! tested two ways:
//!
//! * **smoke** â€” the full tree builds for every state that changes its
//!   shape (no file / file selected / every overlay mounted);
//! * **selector** â€” [`AppState::mounted_layers`] is the pure "what is
//!   mounted, in what order" decision the host renders, so asserting on it
//!   asserts the z-order without needing a renderer.

use super::*;
use crate::bus::core::Bus;
use crate::bus::events::config::ConfigArrived;
use crate::config::{AppConfig, InMemoryConfigStorage};
use crate::ui_iced::app::{ContextMenu, OverlayLayer, build_state};
use crate::ui_iced::dialogs::DialogKind;
use crate::ui_iced::editor::EditorViewModel;
use crate::ui_iced::persisted::InMemoryUiStateStorage;
use iced_test::selector::Candidate;
use std::path::PathBuf;
use std::sync::Arc;

/// A fresh `AppState` over in-memory storage.
fn fresh_state() -> AppState {
    build_state(
        AppConfig::default(),
        &Bus::<ConfigArrived>::new(),
        Arc::new(InMemoryConfigStorage::new()),
        Arc::new(InMemoryUiStateStorage::new()),
        crate::ui::PersistedUiState::default(),
    )
}

/// Opens the background-process log window the way its `UserCommand` does.
fn show_logs(state: &mut AppState) {
    if let Ok(mut manager) = state.app.orchestrator.background_manager.lock() {
        manager.set_visible(true);
    }
}

/// Opens the agent debug window the way its `UserCommand` does.
fn show_debug(state: &mut AppState) {
    state.app.orchestrator.agent_panel_state.show_debug_window = true;
}

/// Opens a real single-file context menu at `point`.
///
/// Built from the production row producer rather than a hand-made item
/// list, so the mount and render assertions describe the menu the app
/// actually shows.
fn open_context_menu(state: &mut AppState, point: iced::Point) {
    let path = PathBuf::from("/notes/a.md");
    let rows = crate::ui_iced::panels::left::file_menu_items(&path, &[], false);
    state.overlay.context_menu = ContextMenu::open(
        crate::ui_iced::context_menu::ContextTarget::TreeFile { path },
        point,
        &rows,
        state.viewport,
    );
    assert!(
        state.overlay.context_menu.is_some(),
        "the fixture must actually open a card"
    );
}

#[test]
fn test_band_spacing_matches_task_contract() {
    assert_eq!(BAND_SPACING_PIXELS, 8.0);
}

#[test]
fn test_nothing_is_mounted_on_a_fresh_state() {
    let state = fresh_state();
    assert_eq!(
        state.mounted_layers(),
        Vec::<OverlayLayer>::new(),
        "a booted app shows only the three bands"
    );
}

#[test]
fn test_context_menu_mounts_only_when_a_card_actually_opened() {
    let mut state = fresh_state();

    state.overlay.context_menu = None;
    assert_eq!(
        state.mounted_layers(),
        Vec::<OverlayLayer>::new(),
        "no surface means no click-blocking layer"
    );

    open_context_menu(&mut state, iced::Point::new(10.0, 20.0));
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::ContextMenu]);
}

#[test]
fn test_editor_mounts_while_a_buffer_is_open() {
    let mut state = fresh_state();
    state.overlay.editor = Some(EditorViewModel::open("/notes/a.md", "# Title\n"));
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::Editor]);
}

#[test]
fn test_small_dialog_mounts_when_open() {
    let mut state = fresh_state();
    state.overlay.dialog.open(DialogKind::CreateDirectory {
        parent: PathBuf::from("/notes"),
    });
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::Dialog]);
}

#[test]
fn test_log_and_debug_windows_mount_from_their_domain_flags() {
    let mut state = fresh_state();
    show_logs(&mut state);
    state.rebuild_view_models();
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::Logs]);

    let mut state = fresh_state();
    show_debug(&mut state);
    state.rebuild_view_models();
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::AgentDebug]);
}

#[test]
fn test_tools_and_about_mount_individually() {
    let mut state = fresh_state();
    state.overlay.tools.open();
    assert_eq!(state.mounted_layers(), vec![OverlayLayer::Tools]);

    let mut state = fresh_state();
    state.overlay.about.open_about();
    assert_eq!(
        state.mounted_layers(),
        vec![OverlayLayer::About],
        "the credits list is a region of the About card, so it mounts with it \
         and never as a layer of its own"
    );
}

#[test]
fn test_batch_dialog_is_the_topmost_layer() {
    let mut state = fresh_state();
    state.overlay.batch.open(state.models.batch.clone());
    show_logs(&mut state);
    show_debug(&mut state);
    state.overlay.tools.open();
    state
        .overlay
        .options
        .open(&crate::config::AppConfig::default());
    state.overlay.about.open_about();
    state.overlay.editor = Some(EditorViewModel::open("/notes/a.md", "body"));
    state.overlay.dialog.open(DialogKind::DeleteConfirm {
        path: PathBuf::from("/notes/a.md"),
    });
    open_context_menu(&mut state, iced::Point::new(0.0, 0.0));
    state.rebuild_view_models();

    assert_eq!(
        state.mounted_layers(),
        vec![
            OverlayLayer::ContextMenu,
            OverlayLayer::Editor,
            OverlayLayer::Dialog,
            OverlayLayer::Logs,
            OverlayLayer::AgentDebug,
            OverlayLayer::Tools,
            OverlayLayer::Options,
            OverlayLayer::About,
            OverlayLayer::Batch,
        ],
        "z-order matches the intended draw order"
    );
}

#[test]
fn test_view_builds_without_selected_file() {
    let state = fresh_state();
    let _element: iced::Element<'_, Message> = view(&state);
}

#[test]
fn test_view_builds_with_selected_file() {
    let mut state = fresh_state();
    state.app.selection_mut().selected_file = Some(PathBuf::from("/notes/a.md"));
    let _element: iced::Element<'_, Message> = view(&state);
}

#[test]
fn test_view_builds_with_every_overlay_mounted() {
    let mut state = fresh_state();
    state.overlay.batch.open(state.models.batch.clone());
    show_logs(&mut state);
    show_debug(&mut state);
    state.overlay.tools.open();
    state
        .overlay
        .options
        .open(&crate::config::AppConfig::default());
    state.overlay.about.open_about();
    state.overlay.editor = Some(EditorViewModel::open("/notes/a.md", "# Title\n"));
    state.overlay.dialog.open(DialogKind::Rename {
        path: PathBuf::from("/notes/a.md"),
    });
    open_context_menu(&mut state, iced::Point::new(4.0, 4.0));
    state.rebuild_view_models();

    let _element: iced::Element<'_, Message> = view(&state);
}

#[test]
fn test_view_builds_while_the_agent_session_has_results() {
    let mut state = fresh_state();
    state.app.orchestrator.agent_panel_state.show_results = true;
    state.rebuild_view_models();
    let _element: iced::Element<'_, Message> = view(&state);
}

#[test]
fn test_live_view_mounts_and_routes_the_agent_prompt_controls() {
    use crate::ui::strings;
    use crate::ui_iced::agent::prompt_input::PROMPT_INPUT_ID;
    use crate::ui_iced::message::AgentMessage;
    use crate::ui_iced::update::update;

    let mut state = fresh_state();
    assert!(
        !state.app.orchestrator.agent_panel_state.show_results,
        "fresh state must start with show_results = false"
    );
    state.rebuild_view_models();

    let prompt_id = iced::widget::Id::from(PROMPT_INPUT_ID);
    let mut ui = iced_test::simulator(view(&state));
    assert!(
        ui.find(strings::AGENT_SESSION_HEADER).is_ok(),
        "the full live view must mount the agent session header in the right pane even when show_results is false"
    );
    let prompt_bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == prompt_id => Some(bounds),
            _ => None,
        })
        .expect("the full live view must expose the agent prompt field");
    assert!(
        prompt_bounds.width > 0.0 && prompt_bounds.height > 0.0,
        "the prompt field must receive usable right-pane bounds, got {prompt_bounds:?}"
    );

    ui.point_at(prompt_bounds.center());
    let _ = ui.simulate([
        iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
        iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
            iced::mouse::Button::Left,
        )),
    ]);
    let _ = ui.typewrite("summarize");
    let input_messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        input_messages.contains(&Message::Agent(AgentMessage::InputChanged {
            text: "summarize".to_string(),
        })),
        "typing in the mounted prompt must emit the existing agent input message, got {input_messages:?}"
    );

    for message in input_messages {
        let _ = update(&mut state, message);
    }
    state.rebuild_view_models();

    let mut ui = iced_test::simulator(view(&state));
    assert!(
        ui.find(strings::AGENT_SEND_BUTTON).is_ok(),
        "the mounted Send control must remain reachable in the live right pane"
    );
    let _ = ui.click(strings::AGENT_SEND_BUTTON);
    let send_messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        send_messages.contains(&Message::Agent(AgentMessage::Submit {
            text: "summarize".to_string(),
        })),
        "Send must use the existing agent message/reducer route, got {send_messages:?}"
    );
}

#[test]
fn test_live_view_shows_open_tabs_and_agent_pane_simultaneously() {
    use crate::ui::strings;

    let mut state = fresh_state();
    let tab_path = PathBuf::from("/notes/agent-owned.md");
    state.app.tabs_mut().open_tab(tab_path);

    for show_results in [false, true] {
        state.app.orchestrator.agent_panel_state.show_results = show_results;
        state.rebuild_view_models();

        let mut ui = iced_test::simulator(view(&state));
        assert!(
            ui.find("agent-owned.md").is_ok(),
            "open document tab must remain visible in the center pane when show_results={show_results}"
        );
        assert!(
            ui.find(strings::AGENT_SESSION_HEADER).is_ok(),
            "agent dialog header must remain visible in the right pane when show_results={show_results}"
        );
    }
}

#[test]
fn test_live_view_orders_left_center_right_panes_left_to_right() {
    use crate::ui::strings;
    use crate::ui_iced::agent::prompt_input::PROMPT_INPUT_ID;
    use crate::ui_iced::agent::transcript::AGENT_TRANSCRIPT_SCROLLABLE_ID;
    use crate::ui_iced::panels::center::TAB_STRIP_BAND_ID;

    let mut state = fresh_state();
    state.app.tabs_mut().open_tab(PathBuf::from("/notes/a.md"));
    state.rebuild_view_models();

    let mut ui = laid_out(iced::Size::new(1200.0, 800.0), view(&state));

    let left_bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::Text {
                content, bounds, ..
            } if content == strings::WORKSPACE_HEADER => Some(bounds),
            _ => None,
        })
        .expect("left pane must render workspace header");

    let center_id = iced::widget::Id::from(TAB_STRIP_BAND_ID);
    let center_bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::Container {
                id: Some(id),
                bounds,
                ..
            } if *id == center_id => Some(bounds),
            _ => None,
        })
        .expect("center pane must render tab strip band");

    let prompt_id = iced::widget::Id::from(PROMPT_INPUT_ID);
    let prompt_bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::TextInput {
                id: Some(id),
                bounds,
                ..
            } if *id == prompt_id => Some(bounds),
            _ => None,
        })
        .expect("right pane must render prompt input");

    let transcript_id = iced::widget::Id::from(AGENT_TRANSCRIPT_SCROLLABLE_ID);
    let transcript_bounds = ui
        .find(|candidate: Candidate<'_>| match candidate {
            Candidate::Scrollable {
                id: Some(id),
                bounds,
                ..
            } if *id == transcript_id => Some(bounds),
            _ => None,
        })
        .expect("right pane must render agent transcript scrollable");

    assert!(
        left_bounds.x < center_bounds.x,
        "left pane ({left_bounds:?}) must sit to the left of center pane ({center_bounds:?})"
    );
    assert!(
        center_bounds.x < prompt_bounds.x && center_bounds.x < transcript_bounds.x,
        "center pane ({center_bounds:?}) must sit to the left of right pane ({prompt_bounds:?}, {transcript_bounds:?})"
    );
}

#[test]
fn test_live_view_does_not_mount_toc_or_bottom_band_controls() {
    let mut state = fresh_state();
    state.app.selection_mut().selected_file = Some(PathBuf::from("/notes/a.md"));
    state.app.orchestrator.tabs.toc = vec![
        ToCEntry::new("Getting Started", 1, "Getting Started"),
        ToCEntry::new("Nitty Gritty", 2, "Nitty Gritty"),
    ];
    state.rebuild_view_models();

    let mut ui = laid_out(iced::Size::new(1200.0, 800.0), view(&state));
    assert!(
        ui.find(iced::widget::Id::from(TOC_SCROLLABLE_ID)).is_err(),
        "ToC scrollable must not be mounted in the live view"
    );
    assert!(
        ui.find("Getting Started").is_err() && ui.find("Nitty Gritty").is_err(),
        "ToC heading labels must not be mounted in the live view"
    );
    assert!(
        ui.find(iced::widget::Id::from("bottom_command_input"))
            .is_err(),
        "bottom band command input must not exist in the live view"
    );
    assert!(
        ui.find(iced::widget::Id::from("bottom_stop_button"))
            .is_err(),
        "bottom band stop button must not exist in the live view"
    );
}

#[test]
fn test_document_width_never_collapses_below_the_floor() {
    let mut state = fresh_state();
    state.viewport = iced::Size::new(100.0, 100.0);
    assert!(
        document_width(&state) >= MIN_DOCUMENT_WIDTH_PIXELS,
        "a tiny viewport must not hand the table solver a non-positive width"
    );
}

#[test]
fn test_document_width_excludes_both_side_panels_when_the_toc_shows() {
    use crate::ui_iced::layout::{PANE_SPACING_PIXELS, apply_pane_widths};
    use crate::ui_iced::panels::center::VIEWER_PADDING;
    use crate::ui_iced::render::table::TABLE_PERIMETER_WIDTH;

    let mut state = fresh_state();
    state.viewport = iced::Size::new(1000.0, 700.0);
    state.app.layout.set_width(Some(300.0));
    state.app.layout.set_right_width(Some(200.0));
    apply_pane_widths(&mut state.panes, &state.band, &state.app.layout, 1000.0);
    state.app.orchestrator.tabs.toc = vec![crate::markdown::ToCEntry::new("Intro", 1, "Intro")];
    state.app.selection_mut().selected_file = Some(PathBuf::from("/notes/a.md"));

    // 1000 - 300 - 200 - 2*gutter(4) = 496 center pane; minus 2*VIEWER_PADDING(16)
    // and 2*TABLE_PERIMETER_WIDTH(2) = 478.
    let expected = 1000.0
        - 300.0
        - 200.0
        - 2.0 * PANE_SPACING_PIXELS
        - 2.0 * VIEWER_PADDING
        - 2.0 * TABLE_PERIMETER_WIDTH;
    assert!(
        (document_width(&state) - expected).abs() <= 0.5,
        "expected {expected}, got {}",
        document_width(&state)
    );
}

#[test]
fn test_document_width_tracks_right_split_even_when_toc_is_hidden() {
    use crate::ui_iced::layout::{PANE_SPACING_PIXELS, apply_pane_widths};
    use crate::ui_iced::panels::center::VIEWER_PADDING;
    use crate::ui_iced::render::table::TABLE_PERIMETER_WIDTH;

    let mut state = fresh_state();
    state.viewport = iced::Size::new(1000.0, 700.0);
    state.app.layout.set_width(Some(300.0));
    state.app.layout.set_right_width(Some(200.0));
    apply_pane_widths(&mut state.panes, &state.band, &state.app.layout, 1000.0);

    // Even when the ToC body is empty, PaneKind::Right still owns its split in
    // PaneGrid, so the center pane's actual width is still ~496px, not 700px.
    let expected = 1000.0
        - 300.0
        - 200.0
        - 2.0 * PANE_SPACING_PIXELS
        - 2.0 * VIEWER_PADDING
        - 2.0 * TABLE_PERIMETER_WIDTH;
    assert!(
        (document_width(&state) - expected).abs() <= 0.5,
        "hidden ToC still leaves PaneKind::Right in the grid: expected {expected}, got {}",
        document_width(&state)
    );
}

#[test]
fn test_document_width_matches_actual_center_pane_inner_width() {
    use crate::ui_iced::layout::PANE_SPACING_PIXELS;
    use crate::ui_iced::panels::center::VIEWER_PADDING;
    use crate::ui_iced::render::table::TABLE_PERIMETER_WIDTH;

    // Fresh state has default pane ratios (0.25 / 0.5) and no ToC, yet
    // PaneGrid still allocates the right pane's split area on screen.
    let mut state = fresh_state();
    state.viewport = iced::Size::new(1000.0, 700.0);

    let regions = state
        .panes
        .layout()
        .pane_regions(PANE_SPACING_PIXELS, 50.0, state.viewport);
    let expected =
        regions[&state.band.center].width - 2.0 * VIEWER_PADDING - 2.0 * TABLE_PERIMETER_WIDTH;
    let actual = document_width(&state);
    assert!(
        (actual - expected).abs() <= 0.5,
        "document_width ({actual}) must match actual center pane inner width ({expected})"
    );
}

#[test]
fn test_document_body_uses_fira_sans_metrics_instead_of_uniform_heuristic() {
    use std::sync::Mutex;

    let mut state = fresh_state();
    state.viewport = iced::Size::new(1600.0, 700.0);
    state.app.orchestrator.tabs.current_markdown =
        "| A | B |\n| --- | --- |\n| iiiiiiiiii | MMMMMMMMMM |\n".to_string();

    let containers: Arc<Mutex<Vec<iced::Rectangle>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&containers);
    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        iced::Size::new(1600.0, 700.0),
        document_body(&state),
    );
    let _ = ui.find(move |candidate: Candidate<'_>| {
        if let Candidate::Container { bounds, .. } = candidate
            && let Ok(mut hits) = sink.lock()
        {
            hits.push(bounds);
        }
        None::<()>
    });

    let hits = containers.lock().expect("collector lock").clone();
    assert!(
        hits.len() >= 4,
        "expected table cell containers in rendered document_body, got {hits:?}"
    );
    let col0_width = hits[hits.len() - 2].width;
    let col1_width = hits[hits.len() - 1].width;
    assert!(
        col1_width > col0_width + 25.0,
        "document_body must measure tables with fira_sans_width so 'MMMMMMMMMM' \
         ({col1_width:.1}px) gets a strictly wider column than 'iiiiiiiiii' \
         ({col0_width:.1}px)"
    );
}

#[test]
fn toc_scrollable_id_is_stable_and_named() {
    assert_eq!(TOC_SCROLLABLE_ID, "toc_scroll");
}

// ---------------------------------------------------------------------------
// ToC entry typography + the icon-only tooltip crash guard (defect #13)
// ---------------------------------------------------------------------------
//
// Two defects lived in the same three lines of `toc_body`:
//
// * The entry label carried no `.size()`, so iced painted it at its 16px
//   default while the file tree beside it paints at `type.ui_compact`
//   (13px on an 18px line).
// * A one- or two-character markdown heading (`# A`) produces a row whose
//   content measures under `size::CONTROL_SM` (28x28). Hoarfrost's
//   `Button::outer_size` (`button_widget.rs:799`) `debug_assert!`s that an
//   icon-only button carries a tooltip, so simply scrolling a document that
//   opened with a short heading crashed the app.

/// The string every ToC typography probe measures â€” long enough that a 13px
/// and a 16px rendering of it cannot land on the same width.
const TOC_PROBE_TEXT: &str = "Getting Started With FastMD";

type Sim<'a> = iced_test::Simulator<'a, Message, iced::Theme, iced::Renderer>;

/// Lays `element` out in a window of `viewport` size, headless.
fn laid_out(viewport: iced::Size, element: iced::Element<'_, Message>) -> Sim<'_> {
    iced_test::Simulator::with_size(iced_test::core::Settings::default(), viewport, element)
}

/// The laid-out bounds of `label`, measured through a shrink-wrapped
/// container carrying `id`.
///
/// iced 0.14's `Text` exposes `size` and `line_height` only as *builders* â€”
/// `format` is a private field with no reader â€” so the rung a label actually
/// carries is proven by measurement rather than by reading it back.
fn measured_label(id: &'static str, label: iced::widget::Text<'static>) -> iced::Rectangle {
    let probe = iced::widget::container(label)
        .id(iced::widget::Id::from(id))
        .width(Length::Shrink)
        .height(Length::Shrink);
    let mut ui = laid_out(iced::Size::new(1024.0, 512.0), probe.into());
    let bounds = ui
        .find(iced::widget::Id::from(id))
        .unwrap_or_else(|err| panic!("probe container {id:?} should be reachable: {err:?}"))
        .bounds();
    drop(ui);
    bounds
}

#[test]
fn toc_text_rung_is_the_same_ui_compact_rung_the_file_tree_paints() {
    assert_eq!(
        TOC_TEXT_RUNG.size,
        crate::ui_iced::panels::left::ROW_TEXT_SIZE,
        "the ToC is read side by side with the file tree, so both must name one rung"
    );
    assert_eq!(TOC_TEXT_RUNG.size, 13.0);
    assert_ne!(
        TOC_TEXT_RUNG.size, 16.0,
        "16px is iced's own default text size â€” painting at it was the defect"
    );
}

#[test]
fn toc_entry_label_measures_at_the_ui_compact_rung_not_iced_default() {
    let label = measured_label("toc_probe_label", toc_entry_label(TOC_PROBE_TEXT.into()));
    let at_rung = measured_label(
        "toc_probe_at_rung",
        text(TOC_PROBE_TEXT)
            .size(typography::UI_COMPACT.size)
            .line_height(typography::UI_COMPACT.iced_line_height()),
    );
    let at_iced_default = measured_label(
        "toc_probe_at_16",
        text(TOC_PROBE_TEXT)
            .size(16.0)
            .line_height(typography::UI_COMPACT.iced_line_height()),
    );

    assert_eq!(
        label.width, at_rung.width,
        "the ToC label must measure exactly as a `type.ui_compact` rendering of the \
         same string (toc={:.2}, rung={:.2})",
        label.width, at_rung.width
    );
    assert!(
        label.width < at_iced_default.width,
        "the ToC label must be narrower than the same string at iced's 16px default \
         (toc={:.2}, 16px={:.2})",
        label.width,
        at_iced_default.width
    );
}

#[test]
fn toc_entry_label_line_height_is_an_absolute_18px_not_the_relative_unit_trap() {
    let label = measured_label(
        "toc_probe_line_height",
        toc_entry_label(TOC_PROBE_TEXT.into()),
    );

    assert_eq!(
        label.height,
        typography::UI_COMPACT.line_height,
        "one `type.ui_compact` line must be 18px tall, got {:.2}",
        label.height
    );
    assert_ne!(
        label.height,
        typography::UI_COMPACT.size * typography::UI_COMPACT.line_height,
        "`From<f32> for iced::LineHeight` yields `Relative(factor)`, so a bare `18.0` on \
         a 13px font asks for 13 x 18 = 234px per line"
    );
}

#[test]
fn a_one_character_toc_entry_engages_the_icon_only_rule_and_satisfies_it() {
    let entry = ToCEntry::new("A", 1, "A");
    let button = toc_entry_button(&entry);
    let tiny = iced::Size::new(8.0, 16.0);

    assert!(
        button.is_icon_only(tiny),
        "a one-character heading measures under the icon-only floor, so the rule must be \
         engaged for this row"
    );
    assert_eq!(
        button.tooltip_violation(tiny),
        None,
        "an icon-only button with no tooltip trips `Button::outer_size`'s debug_assert and \
         crashes the app while the user is only scrolling a document"
    );
    assert_eq!(
        button.tooltip_text(),
        Some("A"),
        "the tooltip is the entry's own heading â€” no new user-facing copy is invented"
    );
}

#[test]
fn a_normal_toc_entry_keeps_its_ghost_variant_and_title_tooltip() {
    let entry = ToCEntry::new("Getting Started", 1, "Getting Started");
    let button = toc_entry_button(&entry);

    assert_eq!(
        button.variant(),
        ButtonVariant::Ghost,
        "the entry keeps the variant it always had"
    );
    assert_eq!(button.tooltip_text(), Some("Getting Started"));
    assert_eq!(
        button.tooltip_violation(iced::Size::new(8.0, 16.0)),
        None,
        "every entry carries its title as a tooltip, not only the tiny ones"
    );
}

#[test]
fn the_live_view_lays_out_a_one_character_toc_entry_without_crashing() {
    let mut state = fresh_state();
    state.app.selection_mut().selected_file = Some(PathBuf::from("/notes/a.md"));
    state.app.orchestrator.tabs.toc =
        vec![ToCEntry::new("A", 1, "A"), ToCEntry::new("Bb", 2, "Bb")];
    state.rebuild_view_models();

    let mut toc_ui = laid_out(iced::Size::new(300.0, 800.0), toc_body(&state));
    let bounds = toc_ui
        .find(iced::widget::Id::from(TOC_SCROLLABLE_ID))
        .map(|target| target.bounds())
        .unwrap_or_else(|err| {
            panic!("the preserved ToC pane must lay out a short-heading document: {err:?}")
        });
    drop(toc_ui);

    assert!(
        bounds.width > 0.0 && bounds.height > 0.0,
        "the preserved ToC pane must receive usable bounds, got {bounds:?}"
    );

    let mut live_ui = laid_out(iced::Size::new(1200.0, 800.0), view(&state));
    assert!(
        live_ui
            .find(iced::widget::Id::from(TOC_SCROLLABLE_ID))
            .is_err(),
        "the live view must not mount TOC_SCROLLABLE_ID while the right pane hosts the agent dialog"
    );
}

// ---------------------------------------------------------------------------
// The tooltip presentation layer (`UIF-ATOM-007`)
// ---------------------------------------------------------------------------
//
// `tooltip_layer` is the only part of the view that reads the hover-delay
// state machine, so it is driven through the real reducer rather than by
// hand-built state: the reducer arms the controller, the layer decides whether
// anything is visible, and the two have to agree.

use crate::ui::strings;
use crate::ui_iced::agent_debug::DEBUG_SCROLLABLE_ID;
use crate::ui_iced::batch_dialog::BATCH_CARD_ID;
use crate::ui_iced::logs::LOG_SCROLLABLE_ID;
use crate::ui_iced::message::LayoutMessage;
use crate::ui_iced::update::update;

/// A dynamic tooltip payload, for the one control that carries one.
fn payload(text: &str) -> Option<String> {
    Some(text.to_string())
}

#[test]
fn test_the_tooltip_layer_is_absent_while_nothing_is_active() {
    let state = fresh_state();
    assert!(
        tooltip_layer(&state).is_none(),
        "a booted app has no tooltip to present"
    );
}

#[test]
fn test_the_tooltip_layer_defers_to_its_controller_not_the_selector() {
    let mut state = fresh_state();
    // The selector names an active tooltip but no enter ever armed the
    // controller. The layer must stay down rather than paint an un-timed
    // tooltip: the controller owns visibility, the selector only owns *which*.
    state.overlay.tooltip.active_tooltip = Some(TooltipId::SearchTrigger);
    assert!(
        tooltip_layer(&state).is_none(),
        "an active selector over an unarmed controller must not mount the layer"
    );
}

#[test]
fn test_keyboard_focus_mounts_each_tooltip_with_its_own_text() {
    // `UIF-ATOM-007`: keyboard focus shows with a 0 ms delay, so every control
    // must be legible on the very frame it is reached by `Tab`.
    let cases: Vec<(&'static str, TooltipId, String)> = vec![
        (
            "SearchTrigger",
            TooltipId::SearchTrigger,
            strings::SEARCH_TRIGGER_TOOLTIP.to_string(),
        ),
        (
            "SearchClear",
            TooltipId::SearchClear,
            strings::SEARCH_CLEAR_TOOLTIP.to_string(),
        ),
        (
            "ToolsError",
            TooltipId::ToolsError,
            "Authentication: invalid credentials".to_string(),
        ),
    ];

    for (case, id, text) in cases {
        let mut state = fresh_state();
        let dynamic = (id == TooltipId::ToolsError).then(|| text.clone());
        // The tooltip lane mutates the overlay only and returns no task.
        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::TooltipFocusEnter {
                id,
                tooltip_text: dynamic,
            }),
        );

        assert_eq!(
            state.overlay.tooltip.active_tooltip,
            Some(id),
            "{case}: focus must make this the active tooltip"
        );
        let element = tooltip_layer(&state).unwrap_or_else(|| {
            panic!("{case}: keyboard focus has no delay, so the layer must mount")
        });
        let mut ui = iced_test::simulator(element);
        assert!(
            ui.find(text.as_str()).is_ok(),
            "{case}: the mounted layer must paint {text:?}"
        );
    }
}

#[test]
fn test_the_tools_error_layer_mounts_on_the_empty_fallback_text() {
    // The marker's text is dynamic; with no payload the layer still mounts and
    // paints the `unwrap_or_default()` fallback rather than vanishing.
    let mut state = fresh_state();
    // The tooltip lane mutates the overlay only and returns no task.
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipFocusEnter {
            id: TooltipId::ToolsError,
            tooltip_text: None,
        }),
    );
    assert!(
        state.overlay.tooltip.tools_error_tooltip.is_none(),
        "a focus enter with no payload must not invent text"
    );
    assert!(
        tooltip_layer(&state).is_some(),
        "the tools-error layer still mounts with the empty fallback"
    );
}

#[test]
fn test_every_tooltip_lane_is_closed_by_its_matching_exit() {
    for id in [
        TooltipId::SearchTrigger,
        TooltipId::SearchClear,
        TooltipId::ToolsError,
    ] {
        let mut state = fresh_state();
        // The tooltip lane mutates the overlay only and returns no task.
        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::TooltipFocusEnter {
                id,
                tooltip_text: payload("boom"),
            }),
        );
        assert_eq!(
            state.overlay.tooltip.active_tooltip,
            Some(id),
            "the focus fixture must be open before it can be closed"
        );
        // The tooltip lane mutates the overlay only and returns no task.
        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::TooltipFocusExit { id }),
        );
        assert_eq!(
            state.overlay.tooltip.active_tooltip, None,
            "a focus exit on the active tooltip must clear it"
        );
        assert!(
            tooltip_layer(&state).is_none(),
            "the layer must come down with the tooltip it was presenting"
        );

        let mut state = fresh_state();
        // The tooltip lane mutates the overlay only and returns no task.
        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::TooltipHoverEnter {
                id,
                tooltip_text: payload("boom"),
            }),
        );
        assert_eq!(
            state.overlay.tooltip.active_tooltip,
            Some(id),
            "the hover fixture must be open before it can be closed"
        );
        // The tooltip lane mutates the overlay only and returns no task.
        let _ = update(
            &mut state,
            Message::Layout(LayoutMessage::TooltipHoverExit { id }),
        );
        assert_eq!(
            state.overlay.tooltip.active_tooltip, None,
            "a hover exit on the active tooltip must clear it"
        );
    }
}

#[test]
fn test_an_exit_for_another_control_leaves_the_active_tooltip_alone() {
    let mut state = fresh_state();
    // The tooltip lane mutates the overlay only and returns no task.
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipFocusEnter {
            id: TooltipId::SearchTrigger,
            tooltip_text: None,
        }),
    );
    // The tooltip lane mutates the overlay only and returns no task.
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverExit {
            id: TooltipId::SearchClear,
        }),
    );
    assert_eq!(
        state.overlay.tooltip.active_tooltip,
        Some(TooltipId::SearchTrigger),
        "an exit for a control that is not the active one must not dismiss it"
    );
}

#[test]
fn test_the_tools_error_payload_is_stored_on_enter_and_dropped_on_exit() {
    let mut state = fresh_state();
    // The tooltip lane mutates the overlay only and returns no task.
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverEnter {
            id: TooltipId::ToolsError,
            tooltip_text: payload("invalid credentials"),
        }),
    );
    assert_eq!(
        state.overlay.tooltip.tools_error_tooltip.as_deref(),
        Some("invalid credentials"),
        "the dynamic text has to reach the state the layer reads back"
    );

    // The tooltip lane mutates the overlay only and returns no task.
    let _ = update(
        &mut state,
        Message::Layout(LayoutMessage::TooltipHoverExit {
            id: TooltipId::ToolsError,
        }),
    );
    assert!(
        state.overlay.tooltip.tools_error_tooltip.is_none(),
        "leaving the marker must drop its text"
    );
    assert!(
        state.overlay.tooltip.tools_error_anchor.is_none(),
        "and the anchor it was placed against"
    );
}

// ---------------------------------------------------------------------------
// The overlay host's per-layer build
// ---------------------------------------------------------------------------

/// Whether the log card's own host exists after a sync.
fn logs_host_synced(state: &AppState) -> bool {
    state.overlay.logs_movable.is_some()
}

/// Whether the debug card's own host exists after a sync.
fn debug_host_synced(state: &AppState) -> bool {
    state.overlay.debug_movable.is_some()
}

/// Each movable utility layer draws the card its host owns, once
/// `rebuild_view_models` has synced that host.
#[test]
fn test_each_movable_utility_layer_mounts_its_synced_hosts_card() {
    for (case, open_card, host_synced, layer, scrollable_id) in [
        (
            "logs",
            show_logs as fn(&mut AppState),
            logs_host_synced as fn(&AppState) -> bool,
            OverlayLayer::Logs,
            LOG_SCROLLABLE_ID,
        ),
        (
            "agent debug",
            show_debug as fn(&mut AppState),
            debug_host_synced as fn(&AppState) -> bool,
            OverlayLayer::AgentDebug,
            DEBUG_SCROLLABLE_ID,
        ),
    ] {
        let mut state = fresh_state();
        open_card(&mut state);
        state.rebuild_view_models();
        assert!(
            host_synced(&state),
            "{case}: the sync must open the host this layer draws"
        );

        let mut ui = iced_test::simulator(overlay_element(layer, &state));
        assert!(
            ui.find(iced::widget::Id::from(scrollable_id)).is_ok(),
            "{case}: the mounted card must carry its named scrollable"
        );
    }
}

/// The fallback the docs promise: a selector that still says "mounted" over a
/// host the reducer has dropped must not panic inside a frame.
#[test]
fn test_a_movable_layer_without_its_host_degrades_to_an_empty_layer() {
    for (layer, scrollable_id, title) in [
        (
            OverlayLayer::Logs,
            LOG_SCROLLABLE_ID,
            strings::BACKGROUND_LOGS_WINDOW,
        ),
        (
            OverlayLayer::AgentDebug,
            DEBUG_SCROLLABLE_ID,
            strings::AGENT_DEBUG_WINDOW,
        ),
    ] {
        let mut state = fresh_state();
        show_logs(&mut state);
        show_debug(&mut state);
        state.rebuild_view_models();
        state.overlay.logs_movable = None;
        state.overlay.debug_movable = None;

        let mut ui = iced_test::simulator(overlay_element(layer, &state));
        assert!(
            ui.find(iced::widget::Id::from(scrollable_id)).is_err(),
            "the stand-in layer must not pretend to be the {layer:?} card"
        );
        assert!(
            ui.find(title).is_err(),
            "the stand-in layer must not paint the {layer:?} title"
        );
    }
}

#[test]
fn test_the_batch_layer_mounts_the_framed_card() {
    let mut state = fresh_state();
    state.overlay.batch.open(state.models.batch.clone());
    state.rebuild_view_models();
    assert!(
        state.mounted_layers().contains(&OverlayLayer::Batch),
        "the fixture must actually mount the batch layer"
    );

    let mut ui = iced_test::simulator(overlay_element(OverlayLayer::Batch, &state));
    assert!(
        ui.find(strings::BATCH_DIALOG_WINDOW).is_ok(),
        "the batch layer must paint the dialog's own title"
    );
    assert!(
        ui.find(iced::widget::Id::from(BATCH_CARD_ID)).is_ok(),
        "and carry the framed card's own id"
    );
}

#[test]
fn test_overlay_host_preserves_base_tree_across_context_menu_open_and_close() {
    use iced::advanced::widget::Tree;

    let mut state = fresh_state();
    state.overlay.context_menu = None;
    state.overlay.editor = Some(EditorViewModel::open("/notes/a.md", "body"));
    state.rebuild_view_models();

    let closed = view(&state);
    let mut tree = Tree::new(closed.as_widget());
    drop(closed);
    let base_tag = tree.children[0].tag;
    let editor_tag = tree.children[1].tag;
    let base_slot_count = tree.children.len();
    assert_eq!(
        base_slot_count, 11,
        "overlay_host must mount base_bands + 10 fixed positional overlay slots"
    );

    open_context_menu(&mut state, iced::Point::new(10.0, 20.0));
    let opened = view(&state);
    tree.diff(opened.as_widget());
    drop(opened);
    assert_eq!(
        tree.children[0].tag, base_tag,
        "opening the context menu must keep base_bands at root child 0 so Tree::diff preserves cached text paragraphs and scroll state"
    );
    assert_eq!(
        tree.children[1].tag, editor_tag,
        "opening the context menu must not shift or wipe open persistent overlay slots"
    );
    assert!(
        tree.children.len() > base_slot_count,
        "menu blocker and card must be appended as tail sibling layers"
    );

    state.overlay.context_menu = None;
    let closed_again = view(&state);
    tree.diff(closed_again.as_widget());
    drop(closed_again);
    assert_eq!(
        tree.children[0].tag, base_tag,
        "closing the context menu must keep base_bands at root child 0"
    );
    assert_eq!(
        tree.children[1].tag, editor_tag,
        "closing the context menu must preserve open persistent overlay slots"
    );
    assert_eq!(tree.children.len(), base_slot_count);
}

#[test]
fn test_overlay_host_preserves_base_tree_across_hamburger_open_and_close() {
    use crate::ui_iced::message::MenuMessage;
    use crate::ui_iced::update::update;
    use iced::advanced::widget::Tree;

    let mut state = fresh_state();

    let closed = view(&state);
    let mut tree = Tree::new(closed.as_widget());
    drop(closed);
    let base_tag = tree.children[0].tag;
    let base_slot_count = tree.children.len();
    assert_eq!(
        base_slot_count, 11,
        "overlay_host must mount base_bands + 10 fixed positional overlay slots"
    );

    let _ = update(&mut state, Message::Menu(MenuMessage::Opened));
    assert!(
        state.overlay.hamburger_open,
        "fixture must open the hamburger menu"
    );
    let opened = view(&state);
    tree.diff(opened.as_widget());
    drop(opened);
    assert_eq!(
        tree.children[0].tag, base_tag,
        "opening the hamburger menu must keep base_bands at root child 0 so Tree::diff preserves cached text paragraphs and scroll state"
    );
    assert!(
        tree.children.len() > base_slot_count,
        "hamburger blocker and card must be appended as tail sibling layers"
    );

    let _ = update(&mut state, Message::Menu(MenuMessage::Closed));
    assert!(!state.overlay.hamburger_open);
    let closed_again = view(&state);
    tree.diff(closed_again.as_widget());
    drop(closed_again);
    assert_eq!(
        tree.children[0].tag, base_tag,
        "closing the hamburger menu must keep base_bands at root child 0"
    );
    assert_eq!(tree.children.len(), base_slot_count);
}

#[test]
fn test_base_bands_cursor_tracker_updates_slot_without_emitting_messages() {
    let state = fresh_state();
    let mut ui = iced_test::Simulator::with_size(
        iced_test::core::Settings::default(),
        state.viewport,
        base_bands(&state),
    );
    let pos = iced::Point::new(123.0, 456.0);
    let _ = ui.simulate([iced::Event::Mouse(iced::mouse::Event::CursorMoved {
        position: pos,
    })]);
    let messages: Vec<Message> = ui.into_messages().collect();
    assert!(
        messages.is_empty(),
        "idle cursor motion over base_bands must emit zero messages, got {messages:?}"
    );
    assert_eq!(
        state.overlay.cursor_slot.get(),
        Some(pos),
        "CursorTracker must record the latest root-space position in CursorSlot"
    );
}

#[test]
fn test_band1_click_to_raise_promotes_logs_above_agent_debug_in_draw_order() {
    use crate::ui_iced::message::{MovableCard, MovableMessage};
    use crate::ui_iced::update::update;
    use hoarfrost::surface::movable::MovableGeometry;

    let mut state = fresh_state();
    // Open both Band-1 movable cards so Logs is initially below AgentDebug.
    let _ = update(
        &mut state,
        Message::Command(UserCommand::ToggleBackgroundLogs(true)),
    );
    let _ = update(
        &mut state,
        Message::Command(UserCommand::ToggleDebugWindow(true)),
    );
    assert!(state.models.logs.visible);
    assert!(state.models.debug.visible);

    // Offset the two cards so Logs has an exposed clickable region (matching
    // real user interaction where click-to-raise hits an uncovered part of Logs).
    let viewport = iced::Rectangle::new(iced::Point::ORIGIN, state.viewport);
    if let Some(logs_host) = state.overlay.logs_movable.as_mut() {
        let mut storage = crate::ui_iced::persisted::UiStateGeometryStorage::new(
            &mut state.app.persisted_ui_state,
            state.storage.as_ref(),
        );
        logs_host.set_geometry(
            MovableGeometry::new(iced::Point::new(40.0, 40.0), iced::Size::new(500.0, 320.0)),
            &mut state.overlay.surfaces,
            &mut storage,
        );
    }
    if let Some(debug_host) = state.overlay.debug_movable.as_mut() {
        let mut storage = crate::ui_iced::persisted::UiStateGeometryStorage::new(
            &mut state.app.persisted_ui_state,
            state.storage.as_ref(),
        );
        debug_host.set_geometry(
            MovableGeometry::new(
                iced::Point::new(260.0, 180.0),
                iced::Size::new(500.0, 320.0),
            ),
            &mut state.overlay.surfaces,
            &mut storage,
        );
    }
    let _ = viewport;
    state.overlay.sync_surfaces();
    let click_pt = iced::Point::new(60.0, 120.0);
    state.overlay.cursor = Some(click_pt);
    state.overlay.cursor_slot.set(Some(click_pt));

    // Ensure AgentDebug starts on top of Logs before clicking Logs.
    state
        .overlay
        .surfaces
        .promote(&hoarfrost::surface::zorder::SurfaceId::new(
            crate::ui_iced::app::SURFACE_ID_AGENT_DEBUG,
        ));
    assert_eq!(
        band1_order(&state.overlay),
        [OverlayLayer::Logs, OverlayLayer::AgentDebug]
    );
    assert_eq!(
        state
            .overlay
            .surfaces
            .route_pointer(click_pt)
            .target()
            .surface_id()
            .map(|id| id.as_str()),
        Some(crate::ui_iced::app::SURFACE_ID_LOGS),
        "test setup must click an exposed pixel of Logs (logs={:?}, debug={:?})",
        state.overlay.logs_movable.as_ref().map(|h| h.card()),
        state.overlay.debug_movable.as_ref().map(|h| h.card()),
    );

    // Click inside the exposed Logs card body to promote Logs above AgentDebug.
    let _ = update(
        &mut state,
        Message::Movable(MovableMessage::BodyPressed {
            card: MovableCard::Logs,
        }),
    );

    let layers = state.mounted_layers();
    let logs_pos = layers
        .iter()
        .position(|l| *l == OverlayLayer::Logs)
        .expect("Logs layer must be mounted");
    let debug_pos = layers
        .iter()
        .position(|l| *l == OverlayLayer::AgentDebug)
        .expect("AgentDebug layer must be mounted");
    assert!(
        logs_pos > debug_pos,
        "clicking Logs must promote Logs above AgentDebug in draw order (got {layers:?})"
    );
}
