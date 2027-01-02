//! Tier-2 `iced_test::Simulator` integration tests for read-only text selection
//! and editable agent prompt copy/cut/paste across the real `view` + `update` loop.
//!
//! # Test-environment safety ([RUST-006])
//!
//! Every test uses [`test_app_state`] (in-memory config and UI-state storage),
//! `iced_test::Simulator` (no window, `clipboard::Null`), or a local in-memory
//! [`MockClipboard`]. No real user path, `%APPDATA%`, `~/.fastmd*`, or OS
//! clipboard is ever read or written.

use hoarfrost::widget::text_input::{InputKind, TextInput};
use iced::advanced::layout::Limits;
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Shell, clipboard};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::mouse;
use iced::{Element, Event, Point, Rectangle, Size};
use iced_test::Simulator;
use iced_test::selector::Candidate;

use crate::config::ContentLibrary;
use crate::ui::strings;
use crate::ui_iced::agent::prompt_input::PROMPT_INPUT_ID;
use crate::ui_iced::app::{AppState, ContextMenu};
use crate::ui_iced::context_menu::{
    ContextTarget, KEY_COPY, KEY_CUT, KEY_PASTE, KEY_SELECT_ALL, root_id,
};
use crate::ui_iced::message::{
    AgentMessage, MenuMessage, Message, RenderMessage, SelectionMessage,
};
use crate::ui_iced::render::VIRTUALIZATION_BLOCK_THRESHOLD;
use crate::ui_iced::selectable_text::{
    SelectionSurfaceId, TextBlockId, TextPosition, TextSelection, line_bounds_at,
    prompt_input_wrapper, word_bounds_at,
};
use crate::ui_iced::test_helpers::test_app_state;
use crate::ui_iced::update::update;
use crate::ui_iced::view::view;

/// Headless simulator alias over the application `Message` channel.
type Sim<'a> = Simulator<'a, Message, iced::Theme, iced::Renderer>;

/// Logical viewport matching desktop visual captures.
const TEST_VIEWPORT: Size = Size::new(1200.0, 800.0);

/// Pure in-memory clipboard implementation for verifying read/write without touching the OS clipboard ([RUST-006]).
struct MockClipboard {
    content: Option<String>,
    writes: Vec<(clipboard::Kind, String)>,
}

impl MockClipboard {
    fn new(initial: Option<&str>) -> Self {
        Self {
            content: initial.map(str::to_owned),
            writes: Vec::new(),
        }
    }

    fn last_written(&self) -> Option<&str> {
        self.writes.last().map(|(_, text)| text.as_str())
    }
}

impl Clipboard for MockClipboard {
    fn read(&self, _kind: clipboard::Kind) -> Option<String> {
        self.content.clone()
    }

    fn write(&mut self, kind: clipboard::Kind, contents: String) {
        self.content = Some(contents.clone());
        self.writes.push((kind, contents));
    }
}

fn sim(state: &AppState) -> Sim<'_> {
    Simulator::with_size(iced::Settings::default(), TEST_VIEWPORT, view(state))
}

fn cursor_moved(position: Point) -> Event {
    Event::Mouse(mouse::Event::CursorMoved { position })
}

fn left_press() -> Event {
    Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
}

fn left_release() -> Event {
    Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
}

fn right_click() -> [Event; 2] {
    [
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right)),
    ]
}

fn ctrl_key(ch: &'static str, code: keyboard::key::Code) -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Character(ch.into()),
        modified_key: Key::Character(ch.into()),
        physical_key: keyboard::key::Physical::Code(code),
        location: Location::Standard,
        modifiers: Modifiers::COMMAND,
        text: None,
        repeat: false,
    })
}

fn drag(ui: &mut Sim<'_>, start: Point, end: Point) {
    ui.point_at(start);
    let _ = ui.simulate([cursor_moved(start), left_press()]);
    ui.point_at(end);
    let _ = ui.simulate([cursor_moved(end), left_release()]);
}

fn click(ui: &mut Sim<'_>, point: Point) {
    ui.point_at(point);
    let _ = ui.simulate([cursor_moved(point), left_press(), left_release()]);
}

fn right_click_at(ui: &mut Sim<'_>, point: Point) {
    ui.point_at(point);
    let _ = ui.simulate([cursor_moved(point)]);
    let _ = ui.simulate(right_click());
}

fn menu_keys(menu: &ContextMenu) -> Vec<&str> {
    let Some(card) = menu.cascade.open_cards().first() else {
        return Vec::new();
    };
    menu.cascade
        .card_menu(card.id())
        .map(|m| {
            m.rows()
                .iter()
                .filter(|row| !row.is_separator())
                .map(|row| row.key())
                .collect()
        })
        .unwrap_or_default()
}

fn row_index_by_key(
    menu: &ContextMenu,
    key: &str,
) -> (hoarfrost::surface::menu::model::MenuId, usize) {
    let root = root_id(&menu.target);
    let row = menu
        .cascade
        .card_menu(&root)
        .expect("root context card open")
        .rows()
        .iter()
        .position(|r| !r.is_separator() && r.key() == key)
        .unwrap_or_else(|| panic!("expected row {key:?} in menu {:?}", menu_keys(menu)));
    (root, row)
}

fn state_with_document(
    markdown: &str,
    yaml: Option<serde_norway::Value>,
) -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("sample.md");
    std::fs::write(&path, markdown).expect("write fixture");

    let mut state = test_app_state();
    state.viewport = TEST_VIEWPORT;
    state.app.content_libraries_mut().push(ContentLibrary {
        root_folder: dir.path().to_string_lossy().to_string(),
        name: "Notes".to_string(),
        kind: "system".to_string(),
        readonly: false,
        priority: 0,
    });
    state
        .app
        .orchestrator
        .workspace
        .all_files
        .push(path.clone());
    state.app.orchestrator.selection.selected_file = Some(path.clone());
    state.app.orchestrator.tabs.tabs.push(path.clone());
    state.app.orchestrator.tabs.loaded_path = Some(path);
    state.app.orchestrator.tabs.current_markdown = markdown.to_string();
    state.app.orchestrator.tabs.current_yaml = yaml;
    state.app.orchestrator.tabs.sync_document_if_stale();
    state.rebuild_view_models();
    (state, dir)
}

fn seed_agent_turns(state: &mut AppState, thinking: &str, user: &str, assistant: &str) {
    state.app.agent_mut().set_status("Ready".to_string());
    state.app.agent_mut().set_running(false);
    let transcript = &mut state.app.orchestrator.agent_transcript;
    transcript.thinking = thinking.to_string();
    transcript.content = format!(
        "{}{}\n\n{}",
        strings::AGENT_USER_TURN_MARKER,
        user,
        assistant
    );
    state.overlay.thinking_expanded = !thinking.is_empty();
    state.rebuild_view_models();
}

fn find_prompt_input_bounds(ui: &mut Sim<'_>) -> Rectangle {
    let expected = iced::widget::Id::from(PROMPT_INPUT_ID);
    ui.find(move |candidate: Candidate<'_>| match candidate {
        Candidate::TextInput {
            id: Some(id),
            bounds,
            ..
        } if *id == expected => Some(bounds),
        _ => None,
    })
    .expect("agent prompt input must be discoverable by PROMPT_INPUT_ID")
}

// ---------------------------------------------------------------------------
// 1. Markdown Viewer — drag, multi-click, Shift+click, Ctrl+A/C, menu, links, table, YAML, virtualized
// ---------------------------------------------------------------------------

#[test]
fn test_markdown_view_drag_select_heading_paragraph_ctrl_a_ctrl_c_and_context_menu() {
    let md = "# Heading One\n\nAlpha beta gamma delta.";
    let (mut state, _dir) = state_with_document(md, None);

    // Drag across heading and paragraph in the full view.
    let mut ui = sim(&state);
    let heading = ui.find("Heading One").expect("heading visible").bounds();
    let para = ui
        .find("Alpha beta gamma delta.")
        .expect("paragraph visible")
        .bounds();

    drag(
        &mut ui,
        Point::new(heading.x + 2.0, heading.center_y()),
        Point::new(para.x + para.width - 2.0, para.center_y()),
    );

    let selected = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::MarkdownViewer)
        .expect("drag across heading + paragraph must select text");
    assert!(
        selected.contains("Heading One") && selected.contains("Alpha beta gamma delta."),
        "expected both heading and paragraph in selection, got {selected:?}"
    );
    assert!(
        selected.contains("\n\n"),
        "expected paragraph separator between heading and paragraph, got {selected:?}"
    );

    // Right-click opens Copy + Select All context menu.
    right_click_at(&mut ui, para.center());
    let emitted: Vec<Message> = ui.into_messages().collect();
    assert!(
        emitted.contains(&Message::Selection(SelectionMessage::ContextMenuOpened {
            surface: SelectionSurfaceId::MarkdownViewer,
        })),
        "right-click in markdown viewer must emit ContextMenuOpened, got {emitted:?}"
    );
    for msg in emitted {
        let _ = update(&mut state, msg);
    }

    let menu = state
        .overlay
        .context_menu
        .as_ref()
        .expect("markdown context menu must open");
    assert_eq!(menu.target, ContextTarget::MarkdownViewer);
    assert_eq!(menu_keys(menu), vec![KEY_COPY, KEY_SELECT_ALL]);

    // Click Copy row inside the live rebuilt view and verify reducer emits clipboard write task.
    let (root, copy_row) = row_index_by_key(menu, KEY_COPY);
    let mut menu_ui = sim(&state);
    let _ = menu_ui.click(strings::COPY_ACTION);
    let copy_msgs: Vec<Message> = menu_ui.into_messages().collect();
    assert!(
        copy_msgs.contains(&Message::Menu(MenuMessage::RowPicked {
            card: root.clone(),
            row: copy_row,
        })),
        "clicking Copy must publish RowPicked, got {copy_msgs:?}"
    );
    let task = update(
        &mut state,
        Message::Menu(MenuMessage::RowPicked {
            card: root,
            row: copy_row,
        }),
    );
    assert!(
        task.units() >= 1,
        "Copy row execution must return a clipboard write task"
    );
    assert!(
        state.overlay.context_menu.is_none(),
        "Copy row must dismiss the context menu"
    );

    // Ctrl+A selects all and Ctrl+C triggers copy handling on the scope.
    let mut key_ui = sim(&state);
    let _ = key_ui.simulate([
        ctrl_key("a", keyboard::key::Code::KeyA),
        ctrl_key("c", keyboard::key::Code::KeyC),
    ]);
    assert_eq!(
        state
            .overlay
            .text_selection
            .selected_text(SelectionSurfaceId::MarkdownViewer)
            .as_deref(),
        Some("Heading One\n\nAlpha beta gamma delta.")
    );
}

#[test]
fn test_markdown_view_double_click_triple_click_and_shift_extend() {
    let md = "First word_two third\n\nSecond paragraph here.";
    let (state, _dir) = state_with_document(md, None);
    let mut ui = sim(&state);

    let first_bounds = ui
        .find("First word_two third")
        .expect("first paragraph")
        .bounds();
    let second_bounds = ui
        .find("Second paragraph here.")
        .expect("second paragraph")
        .bounds();

    // Double-click selects a single word run inside the first block.
    let word_pt = Point::new(first_bounds.x + 2.0, first_bounds.center_y());
    click(&mut ui, word_pt);
    click(&mut ui, word_pt);
    let dbl = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::MarkdownViewer)
        .expect("double-click must select word");
    let (w_lo, w_hi) = word_bounds_at("First word_two third", 0);
    assert_eq!(dbl, &"First word_two third"[w_lo..w_hi]);

    // Triple-click selects the entire line.
    click(&mut ui, word_pt);
    let tpl = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::MarkdownViewer)
        .expect("triple-click must select line");
    let (l_lo, l_hi) = line_bounds_at("First word_two third", 0);
    assert_eq!(tpl, &"First word_two third"[l_lo..l_hi]);

    // Single-click inside first block, then Shift+click inside second block extends selection.
    state
        .overlay
        .text_selection
        .set_selection(TextSelection::new(
            SelectionSurfaceId::MarkdownViewer,
            TextPosition::new(TextBlockId(0), 0),
            TextPosition::new(TextBlockId(0), 5),
        ));
    let _ = ui.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(
        Modifiers::SHIFT,
    ))]);
    click(
        &mut ui,
        Point::new(
            second_bounds.x + second_bounds.width - 2.0,
            second_bounds.center_y(),
        ),
    );
    let _ = ui.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(
        Modifiers::empty(),
    ))]);

    let extended = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::MarkdownViewer)
        .expect("shift+click must extend selection across blocks");
    assert!(
        extended.starts_with("First") && extended.contains("Second"),
        "expected extended cross-block selection, got {extended:?}"
    );
}

#[test]
fn test_markdown_view_link_click_without_drag_emits_link_activated() {
    // Include a preceding heading so the link is not Block 0 (guards against
    // sibling blocks prematurely consuming pending_link_block on release).
    let md = "# Intro\n\n[Rust Guide](https://example.com/rust) is linked.";
    let (state, _dir) = state_with_document(md, None);
    let mut ui = sim(&state);

    let bounds = ui
        .find("Rust Guide is linked.")
        .expect("link paragraph")
        .bounds();
    // Click near the start where the "Rust Guide" link span renders.
    click(&mut ui, Point::new(bounds.x + 12.0, bounds.center_y()));
    let emitted: Vec<Message> = ui.into_messages().collect();
    assert!(
        emitted.iter().any(|msg| matches!(
            msg,
            Message::Render(RenderMessage::LinkActivated { url, .. })
                if url == "https://example.com/rust"
        )),
        "clicking link without drag must emit LinkActivated, got {emitted:?}"
    );
    assert!(
        !state
            .overlay
            .text_selection
            .has_selection(SelectionSurfaceId::MarkdownViewer),
        "plain link click must leave no selection"
    );
}

#[test]
fn test_markdown_view_table_tab_separated_and_yaml_front_matter() {
    let mut map = serde_norway::Mapping::new();
    map.insert(
        serde_norway::Value::String("title".to_string()),
        serde_norway::Value::String("SpecDoc".to_string()),
    );
    let md = "| ColA | ColB |\n| --- | --- |\n| V1 | V2 |";
    let (state, _dir) = state_with_document(md, Some(serde_norway::Value::Mapping(map)));

    let mut ui = sim(&state);
    // Focus viewer scope via click inside table cell.
    let cell = ui.find("ColA").expect("table header visible").bounds();
    click(&mut ui, cell.center());
    let _ = ui.simulate([ctrl_key("a", keyboard::key::Code::KeyA)]);

    let selected = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::MarkdownViewer)
        .expect("Ctrl+A must extract YAML + table");
    assert!(
        selected.contains("title\tSpecDoc"),
        "expected YAML key/value tab-separated, got {selected:?}"
    );
    assert!(
        selected.contains("ColA\tColB"),
        "expected table header cells tab-separated, got {selected:?}"
    );
    assert!(
        selected.contains("V1\tV2"),
        "expected table body cells tab-separated, got {selected:?}"
    );
}

#[test]
fn test_markdown_view_virtualized_ctrl_a_extracts_entire_document() {
    let count = VIRTUALIZATION_BLOCK_THRESHOLD + 30;
    let md: String = (0..count)
        .map(|i| format!("Paragraph number {i:03} content."))
        .collect::<Vec<_>>()
        .join("\n\n");
    let (state, _dir) = state_with_document(&md, None);

    let mut ui = sim(&state);
    let first = ui
        .find("Paragraph number 000 content.")
        .expect("first virtualized block visible")
        .bounds();
    click(&mut ui, first.center());
    let _ = ui.simulate([ctrl_key("a", keyboard::key::Code::KeyA)]);

    let selected = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::MarkdownViewer)
        .expect("Ctrl+A on virtualized doc must select entire document");
    let last_marker = format!("Paragraph number {:03} content.", count - 1);
    assert!(
        selected.contains("Paragraph number 000 content."),
        "virtualized Ctrl+A missing first block"
    );
    assert!(
        selected.contains(&last_marker),
        "virtualized Ctrl+A missing last block {last_marker:?}"
    );
}

// ---------------------------------------------------------------------------
// 2. Agent Transcript — drag, Ctrl+A/C, context menu, links
// ---------------------------------------------------------------------------

#[test]
fn test_agent_transcript_drag_select_ctrl_a_menu_and_link_activation() {
    let mut state = test_app_state();
    state.viewport = TEST_VIEWPORT;
    seed_agent_turns(
        &mut state,
        "Reasoning step one.",
        "User prompt question",
        "# Assistant Heading\n\n[Docs](https://example.com/docs) has the answer.\n\n- Bullet item\n\n```rust\nlet x = 1;\n```",
    );

    let mut ui = sim(&state);
    let user_bounds = ui
        .find("User prompt question")
        .expect("user turn visible")
        .bounds();
    let heading_bounds = ui
        .find("Assistant Heading")
        .expect("assistant heading visible")
        .bounds();

    // Drag across user turn and assistant heading.
    drag(
        &mut ui,
        Point::new(user_bounds.x + 2.0, user_bounds.center_y()),
        Point::new(
            heading_bounds.x + heading_bounds.width - 2.0,
            heading_bounds.center_y(),
        ),
    );
    let dragged = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::AgentTranscript)
        .expect("drag across user + assistant turn must select text");
    assert!(
        dragged.contains("User prompt question") && dragged.contains("Assistant Heading"),
        "unexpected transcript drag selection: {dragged:?}"
    );

    // Right-click opens Copy + Select All menu for AgentTranscript.
    right_click_at(&mut ui, user_bounds.center());
    let emitted: Vec<Message> = ui.into_messages().collect();
    assert!(
        emitted.contains(&Message::Selection(SelectionMessage::ContextMenuOpened {
            surface: SelectionSurfaceId::AgentTranscript,
        })),
        "right-click in transcript must emit ContextMenuOpened, got {emitted:?}"
    );
    for msg in emitted {
        let _ = update(&mut state, msg);
    }
    let menu = state
        .overlay
        .context_menu
        .as_ref()
        .expect("agent transcript menu must open");
    assert_eq!(menu.target, ContextTarget::AgentTranscript);
    assert_eq!(menu_keys(menu), vec![KEY_COPY, KEY_SELECT_ALL]);

    // Trigger Select All from the menu and verify thinking + user + assistant + list + code are included.
    let (root, select_all_row) = row_index_by_key(menu, KEY_SELECT_ALL);
    let _ = update(
        &mut state,
        Message::Menu(MenuMessage::RowPicked {
            card: root,
            row: select_all_row,
        }),
    );
    let all = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::AgentTranscript)
        .expect("Select All must select full transcript");
    for needle in [
        "Reasoning step one.",
        "User prompt question",
        "Assistant Heading",
        "Docs has the answer.",
        "Bullet item",
        "let x = 1;",
    ] {
        assert!(
            all.contains(needle),
            "full transcript selection missing {needle:?}: {all:?}"
        );
    }

    // Clicking transcript link without drag still emits LinkActivated with source_file: None.
    let mut link_ui = sim(&state);
    let answer_bounds = link_ui
        .find("Docs has the answer.")
        .expect("assistant paragraph visible")
        .bounds();
    click(
        &mut link_ui,
        Point::new(answer_bounds.x + 12.0, answer_bounds.y + 8.0),
    );
    let link_msgs: Vec<Message> = link_ui.into_messages().collect();
    assert!(
        link_msgs.iter().any(|msg| matches!(
            msg,
            Message::Render(RenderMessage::LinkActivated { url, source_file: None })
                if url == "https://example.com/docs"
        )),
        "clicking transcript link without drag must emit LinkActivated, got {link_msgs:?}"
    );
}

// ---------------------------------------------------------------------------
// 3. Agent Prompt — Ctrl+V normalization, Ctrl+C/X/A, context menu, history recall
// ---------------------------------------------------------------------------

#[test]
fn test_agent_prompt_ctrl_v_normalizes_multiline_and_ctrl_c_x_a_use_clipboard() {
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum PromptMsg {
        Changed(String),
        Ctx(Option<(usize, usize)>, usize),
    }

    let store = crate::ui_iced::selectable_text::SelectionStore::new();
    let mut mock_clipboard = MockClipboard::new(Some("line one\nline two\r\nline three"));
    let mut renderer = hoarfrost::test_helpers::headless_renderer();
    let viewport = Rectangle::new(Point::ORIGIN, Size::new(400.0, 60.0));
    let limits = Limits::new(Size::ZERO, viewport.size());

    let build = |val: &str| -> Element<'_, PromptMsg, iced::Theme, iced::Renderer> {
        let input: TextInput<'_, PromptMsg, iced::Theme, iced::Renderer> = TextInput::new(
            InputKind::TextEntry,
            "Prompt",
            val,
            PromptMsg::Changed,
            "integration_prompt",
        );
        prompt_input_wrapper(input, val, store.clone())
            .on_context_menu(PromptMsg::Ctx)
            .into()
    };

    let mut current_value = String::new();
    let mut el = build(&current_value);
    let mut tree = Tree::new(&el);
    let mut messages = Vec::new();
    let node = el.as_widget_mut().layout(&mut tree, &renderer, &limits);
    let layout = iced::advanced::Layout::new(&node);
    let center = layout.bounds().center();

    // Focus the input with a left click.
    {
        let mut shell = Shell::new(&mut messages);
        el.as_widget_mut().update(
            &mut tree,
            &left_press(),
            layout,
            mouse::Cursor::Available(center),
            &renderer,
            &mut mock_clipboard,
            &mut shell,
            &viewport,
        );
        el.as_widget_mut().update(
            &mut tree,
            &left_release(),
            layout,
            mouse::Cursor::Available(center),
            &renderer,
            &mut mock_clipboard,
            &mut shell,
            &viewport,
        );
    }

    // Ctrl+V with multi-line clipboard produces single-space-normalized text.
    // iced::widget::text_input tracks modifiers from ModifiersChanged events.
    let mods_cmd = Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::COMMAND));
    let mods_none = Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::empty()));
    {
        let mut shell = Shell::new(&mut messages);
        el.as_widget_mut().update(
            &mut tree,
            &mods_cmd,
            layout,
            mouse::Cursor::Available(center),
            &renderer,
            &mut mock_clipboard,
            &mut shell,
            &viewport,
        );
        el.as_widget_mut().update(
            &mut tree,
            &ctrl_key("v", keyboard::key::Code::KeyV),
            layout,
            mouse::Cursor::Available(center),
            &renderer,
            &mut mock_clipboard,
            &mut shell,
            &viewport,
        );
    }
    for msg in messages.drain(..) {
        if let PromptMsg::Changed(next) = msg {
            current_value = next;
        }
    }
    assert_eq!(
        current_value, "line one line two line three",
        "multi-line Ctrl+V must collapse line breaks to single spaces without jamming words"
    );

    // Rebuild controlled widget with the new value, keeping the same Tree (focus + caret).
    let mut el = build(&current_value);
    el.as_widget_mut().diff(&mut tree);
    let node = el.as_widget_mut().layout(&mut tree, &renderer, &limits);
    let layout = iced::advanced::Layout::new(&node);

    // Ctrl+A selects all, Ctrl+C writes full prompt to clipboard.
    {
        let mut shell = Shell::new(&mut messages);
        el.as_widget_mut().update(
            &mut tree,
            &ctrl_key("a", keyboard::key::Code::KeyA),
            layout,
            mouse::Cursor::Available(center),
            &renderer,
            &mut mock_clipboard,
            &mut shell,
            &viewport,
        );
        el.as_widget_mut().update(
            &mut tree,
            &ctrl_key("c", keyboard::key::Code::KeyC),
            layout,
            mouse::Cursor::Available(center),
            &renderer,
            &mut mock_clipboard,
            &mut shell,
            &viewport,
        );
    }
    assert_eq!(
        mock_clipboard.last_written(),
        Some("line one line two line three")
    );

    // Ctrl+X writes full prompt to clipboard and clears the input value.
    mock_clipboard.writes.clear();
    {
        let mut shell = Shell::new(&mut messages);
        el.as_widget_mut().update(
            &mut tree,
            &ctrl_key("x", keyboard::key::Code::KeyX),
            layout,
            mouse::Cursor::Available(center),
            &renderer,
            &mut mock_clipboard,
            &mut shell,
            &viewport,
        );
    }
    assert_eq!(
        mock_clipboard.last_written(),
        Some("line one line two line three")
    );
    for msg in messages.drain(..) {
        if let PromptMsg::Changed(next) = msg {
            current_value = next;
        }
    }
    assert_eq!(current_value, "");
    {
        let mut shell = Shell::new(&mut messages);
        el.as_widget_mut().update(
            &mut tree,
            &mods_none,
            layout,
            mouse::Cursor::Available(center),
            &renderer,
            &mut mock_clipboard,
            &mut shell,
            &viewport,
        );
    }
    let _ = &mut renderer;
}

#[test]
fn test_agent_prompt_right_click_menu_and_history_recall_roundtrip() {
    let mut state = test_app_state();
    state.viewport = TEST_VIEWPORT;
    state
        .app
        .orchestrator
        .agent_panel_state
        .prompt_history
        .push("recalled prompt");
    state.app.orchestrator.agent_panel_state.command_input = "hello world".to_string();
    state.rebuild_view_models();

    // Right-click the prompt inside the real view.
    let mut ui = sim(&state);
    let prompt_bounds = find_prompt_input_bounds(&mut ui);
    right_click_at(&mut ui, prompt_bounds.center());
    let emitted: Vec<Message> = ui.into_messages().collect();
    assert!(
        emitted.iter().any(|m| matches!(
            m,
            Message::Agent(AgentMessage::PromptContextMenuOpened { .. })
        )),
        "right-click in prompt must emit PromptContextMenuOpened, got {emitted:?}"
    );
    for msg in emitted {
        let _ = update(&mut state, msg);
    }
    let menu = state
        .overlay
        .context_menu
        .as_ref()
        .expect("prompt menu must open");
    assert_eq!(menu_keys(menu), vec![KEY_PASTE, KEY_SELECT_ALL]);

    // Open menu with active selection: Cut / Copy / Paste / Select All all appear.
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::PromptContextMenuOpened {
            selection: Some((0, 5)),
            cursor_pos: 5,
        }),
    );
    let menu = state.overlay.context_menu.as_ref().unwrap();
    assert_eq!(
        menu_keys(menu),
        vec![KEY_CUT, KEY_COPY, KEY_PASTE, KEY_SELECT_ALL]
    );

    // Cut removes "hello" and leaves " world".
    let (root, cut_row) = row_index_by_key(menu, KEY_CUT);
    let cut_task = update(
        &mut state,
        Message::Menu(MenuMessage::RowPicked {
            card: root,
            row: cut_row,
        }),
    );
    assert!(cut_task.units() >= 3);
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        " world"
    );

    // Recall previous prompt via ArrowUp history message, then paste normalized multi-line text.
    let _ = update(&mut state, Message::Agent(AgentMessage::HistoryPrevious));
    assert!(state.overlay.prompt_recalled);
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "recalled prompt"
    );

    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::PromptPasteReceived {
            text: Some(" plus\none\r\ntwo".to_string()),
            selection: None,
            cursor_pos: "recalled prompt".len(),
        }),
    );
    assert!(!state.overlay.prompt_recalled);
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "recalled prompt plus one two"
    );

    // Blur commit must preserve the post-paste value.
    let _ = update(
        &mut state,
        Message::Agent(AgentMessage::InputFocusCommitted {
            text: "recalled prompt plus one two".to_string(),
        }),
    );
    assert_eq!(
        state.app.orchestrator.agent_panel_state.command_input,
        "recalled prompt plus one two"
    );
}

// ---------------------------------------------------------------------------
// 4. Cross-surface isolation & AgentContext
// ---------------------------------------------------------------------------

#[test]
fn test_cross_surface_isolation_between_markdown_transcript_and_prompt() {
    let (mut state, _dir) = state_with_document("# Doc Title\n\nDoc body text.", None);
    seed_agent_turns(&mut state, "", "Agent user line", "Agent assistant line");

    let mut ui = sim(&state);
    let doc_bounds = ui.find("Doc body text.").expect("doc body").bounds();
    let agent_bounds = ui.find("Agent user line").expect("agent line").bounds();
    let prompt_bounds = find_prompt_input_bounds(&mut ui);

    // 1. Select in Markdown viewer.
    drag(
        &mut ui,
        Point::new(doc_bounds.x + 2.0, doc_bounds.center_y()),
        Point::new(doc_bounds.x + doc_bounds.width - 2.0, doc_bounds.center_y()),
    );
    assert!(
        state
            .overlay
            .text_selection
            .has_selection(SelectionSurfaceId::MarkdownViewer)
    );
    assert_eq!(
        state.overlay.text_selection.active_surface(),
        Some(SelectionSurfaceId::MarkdownViewer)
    );

    // 2. Select in Agent transcript clears Markdown selection.
    drag(
        &mut ui,
        Point::new(agent_bounds.x + 2.0, agent_bounds.center_y()),
        Point::new(
            agent_bounds.x + agent_bounds.width - 2.0,
            agent_bounds.center_y(),
        ),
    );
    assert!(
        state
            .overlay
            .text_selection
            .has_selection(SelectionSurfaceId::AgentTranscript)
    );
    assert!(
        !state
            .overlay
            .text_selection
            .has_selection(SelectionSurfaceId::MarkdownViewer),
        "selecting in AgentTranscript must clear MarkdownViewer selection"
    );

    // 3. Clicking the Agent prompt clears read-only selection and scopes Ctrl+A/C to prompt.
    click(&mut ui, prompt_bounds.center());
    assert!(
        !state.overlay.text_selection.has_any_selection(),
        "focusing agent prompt must clear all read-only selections"
    );
    assert_eq!(state.overlay.text_selection.active_surface(), None);
    let _ = ui.simulate([
        ctrl_key("a", keyboard::key::Code::KeyA),
        ctrl_key("c", keyboard::key::Code::KeyC),
    ]);
    assert!(
        !state.overlay.text_selection.has_any_selection(),
        "Ctrl+A inside prompt must not select read-only surfaces"
    );
}

#[test]
fn test_agent_context_status_prefix_and_file_label_selection_and_menu() {
    let (mut state, dir) = state_with_document("# Active\n\nBody.", None);
    state
        .app
        .agent_mut()
        .set_status("Idle and ready".to_string());
    state.app.orchestrator.selection.selected_dir = Some(dir.path().to_path_buf());
    state.rebuild_view_models();

    let mut ui = sim(&state);
    let expected_status = format!("{}Idle and ready", strings::AGENT_STATUS_PREFIX);
    let status_bounds = ui
        .find(expected_status.as_str())
        .expect("agent status line")
        .bounds();

    // Right-click opens AgentContext menu (maps to ContextTarget::AgentTranscript in reducer).
    right_click_at(&mut ui, status_bounds.center());
    let emitted: Vec<Message> = ui.into_messages().collect();
    assert!(
        emitted.contains(&Message::Selection(SelectionMessage::ContextMenuOpened {
            surface: SelectionSurfaceId::AgentContext,
        })),
        "right-click on status line must emit AgentContext menu open, got {emitted:?}"
    );

    // Ctrl+A after activating AgentContext extracts status line, prompt prefix, and file label.
    assert!(
        state
            .overlay
            .text_selection
            .select_all(SelectionSurfaceId::AgentContext)
    );
    let all_context = state
        .overlay
        .text_selection
        .selected_text(SelectionSurfaceId::AgentContext)
        .expect("AgentContext Ctrl+A must extract context text");
    assert!(
        all_context.contains("Idle and ready"),
        "missing status line in {all_context:?}"
    );
    assert!(
        all_context.contains(&state.models.agent.prompt_prefix),
        "missing prompt prefix {:?} in {all_context:?}",
        state.models.agent.prompt_prefix
    );
    assert!(
        all_context.contains("sample.md"),
        "missing file label in {all_context:?}"
    );
}
