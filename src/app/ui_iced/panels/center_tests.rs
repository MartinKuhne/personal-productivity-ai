//! Tests for `ui_iced/panels/center.rs`.
//!
//! Widget construction cannot be driven headlessly without the iced
//! simulator, so these tests cover the state/mapping layer the widget tree
//! is built from: the tab-title/active-index mapping, the tab-strip entry
//! constructor, the "Close Others" set, the tab-select / close command
//! construction, the full tab context-menu item → message table, the
//! UI-048 thinking gate and the view-model constructor.
//!
//! [RUST-006]: every filesystem path used here is either a synthetic
//! string that is never opened, or lives inside a `tempfile::TempDir`. In
//! particular every `from_app` call runs against a "System" content
//! library rooted in a temp dir, so the note-skill lookup never touches
//! the real user profile, and the PDF-backing test creates its `.md`/`.pdf`
//! pair inside a temp dir.

// Several assertions in the INT-11 section target compile-time token values
// on purpose: pinning the band budget and the indicator's weight is the whole
// point, so a retuned token must fail the suite rather than pass silently.
// `clippy::assertions_on_constants` cannot tell a spec pin from a tautology
// (same treatment as `left_tests.rs` and the framework's upstream
// `token/*_tests.rs` sidecars).
#![allow(clippy::assertions_on_constants)]

use super::*;
use crate::config::ContentLibrary;
use crate::ui_iced::message::TreeMessage;
use crate::ui_iced::test_helpers::test_app;
use tempfile::TempDir;

/// The visible labels of a context-row list, in render order.
fn row_labels(rows: &[ContextRow]) -> Vec<&str> {
    rows.iter().map(|item| item.label.as_str()).collect()
}

// --- fixtures -----------------------------------------------------------

/// A tab-strip entry for `path`, optionally active.
fn entry(path: &str, active: bool) -> TabEntry {
    TabEntry::new(PathBuf::from(path), active)
}

/// A synthetic note-skill descriptor (its file is never read by the view).
fn skill(name: &str, path: &str) -> SkillFile {
    SkillFile {
        name: name.to_string(),
        path: PathBuf::from(path),
    }
}

/// A test app whose "System" content library is rooted in a temp dir, so
/// `from_app`'s note-skill lookup stays off the real user profile
/// ([RUST-006]).
fn app_with_system_lib() -> (FastMdApp, TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut app = test_app();
    app.content_libraries_mut().push(ContentLibrary {
        root_folder: dir.path().to_string_lossy().to_string(),
        name: "System".to_string(),
        kind: "system".to_string(),
        readonly: false,
        priority: 0,
    });
    (app, dir)
}

/// Opens `paths` as tabs, in order.
fn open_tabs(app: &mut FastMdApp, paths: &[&str]) {
    for path in paths {
        app.tabs_mut().open_tab(PathBuf::from(path));
    }
}

/// Makes `path` the selected file.
fn select(app: &mut FastMdApp, path: &str) {
    *app.selection_mut().selected_file_mut() = Some(PathBuf::from(path));
}

/// The message a menu row with `label` carries.
fn message_for(items: &[ContextRow], label: &str) -> Message {
    items
        .iter()
        .find(|item| item.label == label)
        .unwrap_or_else(|| panic!("no menu row labelled {label:?}"))
        .message
        .clone()
}

// --- tab titles ---------------------------------------------------------

#[test]
fn tab_title_uses_the_file_name() {
    assert_eq!(tab_title(Path::new("docs/notes.md")), "notes.md");
    // `/` separates on every platform, so this case holds on the CI runner too.
    assert_eq!(tab_title(Path::new("/lib/a/b/Todo.MD")), "Todo.MD");
}

/// A drive-letter path only exposes a file name where drive prefixes exist. Off
/// Windows `tab_title` follows `std::path`, which sees one file name containing
/// backslashes - and a backslash is a legal POSIX file-name character, so
/// splitting on it would truncate real POSIX file names.
#[cfg(windows)]
#[test]
fn tab_title_of_a_windows_path_uses_the_file_name() {
    assert_eq!(tab_title(Path::new("C:\\lib\\a\\b\\Todo.MD")), "Todo.MD");
}

/// The off-Windows half of the same contract, pinned rather than left untested.
#[cfg(not(windows))]
#[test]
fn tab_title_of_a_windows_path_is_the_whole_name_off_windows() {
    assert_eq!(
        tab_title(Path::new("C:\\lib\\a\\b\\Todo.MD")),
        "C:\\lib\\a\\b\\Todo.MD",
        "off Windows the whole string is one file name"
    );
}

#[test]
fn tab_title_of_a_path_without_a_file_name_is_empty() {
    // Mirrors `Tabs::tab_strip`'s `unwrap_or_default` fallback.
    assert_eq!(tab_title(Path::new("/")), "");
}

// --- active-tab mapping -------------------------------------------------

#[test]
fn active_tab_index_finds_the_selected_path() {
    let paths = vec![
        PathBuf::from("a.md"),
        PathBuf::from("b.md"),
        PathBuf::from("c.md"),
    ];
    assert_eq!(active_tab_index(&paths, Some(Path::new("b.md"))), Some(1));
}

#[test]
fn active_tab_index_is_none_when_nothing_is_selected() {
    let paths = vec![PathBuf::from("a.md")];
    assert_eq!(active_tab_index(&paths, None), None);
}

#[test]
fn active_tab_index_is_none_when_the_selection_is_not_open() {
    let paths = vec![PathBuf::from("a.md")];
    assert_eq!(
        active_tab_index(&paths, Some(Path::new("never-opened.md"))),
        None
    );
}

#[test]
fn active_tab_index_on_an_empty_strip_is_none() {
    assert_eq!(active_tab_index(&[], Some(Path::new("a.md"))), None);
}

// --- tab-strip entries --------------------------------------------------

#[test]
fn tab_entries_preserve_strip_order_and_mark_only_the_active_tab() {
    let paths = vec![
        PathBuf::from("lib/one.md"),
        PathBuf::from("lib/two.md"),
        PathBuf::from("lib/three.md"),
    ];
    let tabs = tab_entries(&paths, Some(Path::new("lib/two.md")));

    assert_eq!(tabs.len(), 3);
    assert_eq!(
        tabs.iter()
            .map(|tab| tab.title.as_str())
            .collect::<Vec<_>>(),
        vec!["one.md", "two.md", "three.md"]
    );
    assert_eq!(
        tabs.iter().map(|tab| tab.active).collect::<Vec<_>>(),
        vec![false, true, false]
    );
    assert_eq!(tabs[1].path, PathBuf::from("lib/two.md"));
}

#[test]
fn tab_entries_with_no_paths_is_empty() {
    assert!(tab_entries(&[], None).is_empty());
}

#[test]
fn tab_entry_new_derives_its_title_from_the_path() {
    let tab = entry("work/notes.md", true);
    assert_eq!(tab.title, "notes.md");
    assert!(tab.active);
}

// --- Close Others (UI-028) ---------------------------------------------

#[test]
fn other_tab_indices_excludes_only_the_kept_tab() {
    let tabs = vec![
        entry("a.md", false),
        entry("b.md", true),
        entry("c.md", false),
    ];
    assert_eq!(other_tab_indices(&tabs, 1), vec![0, 2]);
    assert_eq!(other_tab_indices(&tabs, 0), vec![1, 2]);
    assert_eq!(other_tab_indices(&tabs, 2), vec![0, 1]);
}

#[test]
fn other_tab_indices_of_a_single_tab_is_empty() {
    let tabs = vec![entry("a.md", true)];
    assert!(other_tab_indices(&tabs, 0).is_empty());
}

#[test]
fn other_tab_indices_with_an_out_of_range_keep_closes_everything() {
    let tabs = vec![entry("a.md", false), entry("b.md", false)];
    assert_eq!(other_tab_indices(&tabs, 9), vec![0, 1]);
}

// --- tab select / close commands ----------------------------------------

#[test]
fn tab_select_command_is_a_single_select_select_file() {
    // The tab strip never multi-selects.
    assert_eq!(
        tab_select_command(Path::new("lib/note.md")),
        UserCommand::SelectFile {
            path: PathBuf::from("lib/note.md"),
            multi: false,
        }
    );
}

#[test]
fn tab_close_message_wraps_close_tab() {
    assert_eq!(
        tab_close_message(3),
        Message::Command(UserCommand::CloseTab(3))
    );
    assert_eq!(
        tab_close_message(0),
        Message::Command(apply_tab_close_click(0))
    );
}

#[test]
fn context_menu_open_message_names_the_tab_index() {
    assert_eq!(
        tab_context_menu_open_message(2),
        Message::Tab(TabMessage::ContextMenuOpened { index: 2 })
    );
}

#[test]
fn context_menu_close_message_is_the_dismissal() {
    assert_eq!(
        tab_context_menu_close_message(),
        Message::Tab(TabMessage::ContextMenuClosed)
    );
}

#[test]
fn agent_session_close_message_clears_the_agent_session() {
    assert_eq!(
        agent_session_close_message(),
        Message::Command(UserCommand::ClearAgentSession)
    );
}

// --- tab context menu (UI-026..UI-034) ---------------------------------

#[test]
fn tab_context_menu_labels_are_in_the_expected_order() {
    let items = tab_context_menu_items(1, Path::new("lib/note.md"), &[]);
    assert_eq!(
        row_labels(&items),
        vec![
            strings::CLOSE_TAB_MENU,
            strings::CLOSE_OTHERS_MENU,
            strings::CLOSE_ALL_TABS_MENU,
            strings::EDIT_BUTTON,
            strings::OPEN_IN_EDITOR_ACTION,
            strings::COPY_PATH_ACTION,
            strings::SHOW_IN_EXPLORER_ACTION,
        ],
        "INT-3b reordered to §4.9.1's Tab Lifecycle | Edit & Automation | \
         Location runs; no label changed"
    );
}

#[test]
fn tab_context_menu_close_rows_map_to_their_tab_commands() {
    let items = tab_context_menu_items(4, Path::new("note.md"), &[]);

    assert_eq!(
        message_for(&items, strings::CLOSE_TAB_MENU),
        Message::Command(UserCommand::CloseTab(4))
    );
    assert_eq!(
        message_for(&items, strings::CLOSE_OTHERS_MENU),
        Message::Command(UserCommand::CloseOtherTabs(4))
    );
    assert_eq!(
        message_for(&items, strings::CLOSE_ALL_TABS_MENU),
        Message::Command(UserCommand::CloseAllTabs)
    );
}

#[test]
fn tab_context_menu_path_rows_map_to_their_commands() {
    let path = Path::new("C:\\lib\\note.md");
    let items = tab_context_menu_items(0, path, &[]);
    let owned = path.to_path_buf();

    assert_eq!(
        message_for(&items, strings::EDIT_BUTTON),
        Message::Command(UserCommand::OpenInEditor(owned.clone()))
    );
    assert_eq!(
        message_for(&items, strings::COPY_PATH_ACTION),
        Message::Command(UserCommand::CopyPath(owned.clone()))
    );
    assert_eq!(
        message_for(&items, strings::SHOW_IN_EXPLORER_ACTION),
        Message::Command(UserCommand::ShowInExplorer(owned.clone()))
    );
    assert_eq!(
        message_for(&items, strings::OPEN_IN_EDITOR_ACTION),
        Message::Command(UserCommand::OpenInEditor(owned))
    );
}

#[test]
fn tab_context_menu_note_skill_rows_map_to_deferred_skill_runs() {
    // UI-033: "Format Markdown" is a VFS-121 note skill, not a
    // `UserCommand`. The row carries the deferred intent; the reducer reads
    // the skill file and publishes `RunSkillPrompt`.
    let skills = vec![
        skill("FormatMarkdown", "C:\\sys\\Skills\\Note\\FormatMarkdown.md"),
        skill("summarize", "C:\\sys\\Skills\\Note\\summarize.md"),
    ];
    let items = tab_context_menu_items(2, Path::new("lib/note.md"), &skills);

    assert_eq!(items.len(), 9, "seven fixed rows plus one per skill");
    assert_eq!(
        message_for(&items, "FormatMarkdown"),
        Message::Tree(TreeMessage::SkillRunRequested {
            skill: PathBuf::from("C:\\sys\\Skills\\Note\\FormatMarkdown.md"),
            target_dir: None,
            target_file: Some(PathBuf::from("lib/note.md")),
        })
    );
    assert_eq!(
        message_for(&items, "summarize"),
        Message::Tree(TreeMessage::SkillRunRequested {
            skill: PathBuf::from("C:\\sys\\Skills\\Note\\summarize.md"),
            target_dir: None,
            target_file: Some(PathBuf::from("lib/note.md")),
        })
    );
}

#[test]
fn tab_context_menu_skill_rows_sit_inside_the_automation_run() {
    let skills = vec![skill("FormatMarkdown", "sys/FormatMarkdown.md")];
    let items = tab_context_menu_items(0, Path::new("note.md"), &skills);
    let index = items
        .iter()
        .position(|item| item.label == "FormatMarkdown")
        .expect("the skill row must be present");

    assert_eq!(items[index].group, ContextGroup::Automation);
    assert_eq!(
        items[index - 1].label,
        strings::OPEN_IN_EDITOR_ACTION,
        "the skill run follows the editor rows, not the whole menu"
    );
    assert_eq!(
        items[index + 1].label,
        strings::COPY_PATH_ACTION,
        "the Location run comes after automation, so skills are not last"
    );
}

// --- view model ---------------------------------------------------------

#[test]
fn vm_menu_items_for_out_of_range_index_is_empty() {
    let tabs = vec![entry("a.md", true)];
    let mut vm = CenterPanelViewModel {
        tab_strip: tab_strip_model(&tabs, Some(0)),
        tabs,
        active_tab: Some(0),
        show_agent_session: false,
        agent_status: String::new(),
        agent_running: false,
        thinking: String::new(),
        active_pdf_backed: false,
        note_skills: vec![skill("FormatMarkdown", "sys/FormatMarkdown.md")],
    };

    assert_eq!(vm.menu_items_for(0).len(), 8);
    assert!(vm.menu_items_for(1).is_empty());
    assert!(vm.menu_items_for(99).is_empty());

    vm.tabs.clear();
    vm.active_tab = None;
    vm.tab_strip = tab_strip_model(&vm.tabs, vm.active_tab);
    assert!(vm.menu_items_for(0).is_empty());
    assert!(!vm.has_tabs());
}

#[test]
fn vm_active_tab_entry_agrees_with_the_active_index() {
    let tabs = vec![entry("a.md", false), entry("b.md", true)];
    let mut vm = CenterPanelViewModel {
        tab_strip: tab_strip_model(&tabs, Some(1)),
        tabs,
        active_tab: Some(1),
        show_agent_session: false,
        agent_status: String::new(),
        agent_running: false,
        thinking: String::new(),
        active_pdf_backed: false,
        note_skills: Vec::new(),
    };

    assert_eq!(vm.active_tab_entry(), Some(&vm.tabs[1]));
    assert_eq!(
        vm.active_tab_entry().map(|tab| tab.title.as_str()),
        Some("b.md")
    );

    vm.active_tab = None;
    assert_eq!(vm.active_tab_entry(), None);

    vm.active_tab = Some(5);
    assert_eq!(vm.active_tab_entry(), None);
}

#[test]
fn from_app_carries_open_tabs_and_the_active_flag() {
    let (mut app, _dir) = app_with_system_lib();
    open_tabs(&mut app, &["docs/one.md", "docs/two.md", "docs/three.md"]);
    select(&mut app, "docs/two.md");

    let vm = CenterPanelViewModel::from_app(&app);

    assert_eq!(vm.active_tab, Some(1));
    assert_eq!(
        vm.tabs
            .iter()
            .map(|tab| tab.title.as_str())
            .collect::<Vec<_>>(),
        vec!["one.md", "two.md", "three.md"]
    );
    assert_eq!(
        vm.tabs.iter().map(|tab| tab.active).collect::<Vec<_>>(),
        vec![false, true, false]
    );
    assert!(vm.has_tabs());
    assert_eq!(
        vm.active_tab_entry().map(|tab| tab.path.as_path()),
        Some(Path::new("docs/two.md"))
    );
}

#[test]
fn from_app_reports_no_active_tab_when_the_selection_is_not_open() {
    let (mut app, _dir) = app_with_system_lib();
    open_tabs(&mut app, &["docs/one.md"]);
    select(&mut app, "docs/other.md");

    let vm = CenterPanelViewModel::from_app(&app);
    assert_eq!(vm.active_tab, None);
    assert_eq!(vm.active_tab_entry(), None);
    assert!(vm.has_tabs());
}

#[test]
fn from_app_with_no_tabs_renders_an_empty_strip() {
    let (app, _dir) = app_with_system_lib();
    let vm = CenterPanelViewModel::from_app(&app);
    assert!(vm.tabs.is_empty());
    assert_eq!(vm.active_tab, None);
    assert!(!vm.has_tabs());
}

#[test]
fn from_app_flags_a_pdf_backed_active_document() {
    let dir = tempfile::tempdir().expect("temp dir");
    let markdown = dir.path().join("note.md");
    std::fs::write(&markdown, b"# note").expect("write md");
    std::fs::write(dir.path().join("note.pdf"), b"%PDF").expect("write pdf");

    let (mut app, _dir) = app_with_system_lib();
    app.pdf_backing_tracker()
        .process_discovered(std::slice::from_ref(&markdown));
    open_tabs(&mut app, &[markdown.to_str().unwrap()]);
    select(&mut app, markdown.to_str().unwrap());

    let vm = CenterPanelViewModel::from_app(&app);
    assert!(vm.active_pdf_backed);
}

#[test]
fn from_app_does_not_flag_pdf_backing_for_a_plain_document() {
    let dir = tempfile::tempdir().expect("temp dir");
    let markdown = dir.path().join("plain.md");
    std::fs::write(&markdown, b"# plain").expect("write md");

    let (mut app, _dir) = app_with_system_lib();
    app.pdf_backing_tracker()
        .process_discovered(std::slice::from_ref(&markdown));
    open_tabs(&mut app, &[markdown.to_str().unwrap()]);
    select(&mut app, markdown.to_str().unwrap());

    let vm = CenterPanelViewModel::from_app(&app);
    assert!(
        !vm.active_pdf_backed,
        "a .md with no .pdf sibling is not PDF-backed"
    );
}

#[test]
fn from_app_reads_note_skills_from_the_system_library_read_only() {
    let (mut app, dir) = app_with_system_lib();
    let note_dir = dir.path().join("Skills").join("Note");
    std::fs::create_dir_all(&note_dir).expect("note skills dir");
    std::fs::write(note_dir.join("FormatMarkdown.md"), b"format this note").expect("seed skill");
    open_tabs(&mut app, &["docs/note.md"]);
    select(&mut app, "docs/note.md");

    let vm = CenterPanelViewModel::from_app(&app);
    let items = vm.menu_items_for(0);

    let format_row = items
        .iter()
        .find(|item| item.label == "FormatMarkdown")
        .expect("FormatMarkdown row (UI-033)");
    assert_eq!(
        format_row.message,
        Message::Tree(TreeMessage::SkillRunRequested {
            skill: note_dir.join("FormatMarkdown.md"),
            target_dir: None,
            target_file: Some(PathBuf::from("docs/note.md")),
        })
    );
}

#[test]
fn from_app_without_a_note_skill_folder_yields_no_skill_rows() {
    let (mut app, _dir) = app_with_system_lib();
    open_tabs(&mut app, &["docs/note.md"]);
    select(&mut app, "docs/note.md");

    let vm = CenterPanelViewModel::from_app(&app);
    assert!(vm.note_skills.is_empty());
    assert_eq!(vm.menu_items_for(0).len(), 7);
}

#[test]
fn from_app_agent_session_gate_follows_show_results() {
    let (mut app, _dir) = app_with_system_lib();
    assert!(!CenterPanelViewModel::from_app(&app).show_agent_session);

    app.orchestrator.agent_panel_state.show_results = true;
    assert!(CenterPanelViewModel::from_app(&app).show_agent_session);

    app.orchestrator.agent_panel_state.show_results = false;
    assert!(!CenterPanelViewModel::from_app(&app).show_agent_session);
}

#[test]
fn from_app_carries_agent_status_and_thinking() {
    let (mut app, _dir) = app_with_system_lib();
    app.agent_mut().set_status("running tools".to_string());
    app.orchestrator.agent_transcript.thinking = "weighing options".to_string();

    let vm = CenterPanelViewModel::from_app(&app);
    assert_eq!(vm.agent_status, "running tools");
    assert!(!vm.agent_running);
    assert_eq!(vm.thinking, "weighing options");
    assert!(vm.show_thinking());
}

// --- UI-048 thinking gate ----------------------------------------------

#[test]
fn thinking_section_visible_only_when_the_buffer_has_content() {
    assert!(!thinking_section_visible(""));
    assert!(thinking_section_visible("reasoning"));
    // Whitespace is still content.
    assert!(thinking_section_visible(" "));
}

#[test]
fn vm_show_thinking_uses_the_gate() {
    let mut vm = CenterPanelViewModel {
        tabs: Vec::new(),
        active_tab: None,
        show_agent_session: true,
        agent_status: String::new(),
        agent_running: false,
        thinking: String::new(),
        active_pdf_backed: false,
        note_skills: Vec::new(),
        tab_strip: TabStripModel::new(),
    };
    assert!(!vm.show_thinking());

    vm.thinking = "step 1".to_string();
    assert!(vm.show_thinking());
}

// --- Native hoarfrost::TabStrip model bridge ----------------------------

#[test]
fn tab_item_id_and_index_lookup_round_trip() {
    let tabs = vec![
        entry("docs/alpha.md", false),
        entry("docs/beta.md", true),
        entry("docs/gamma.md", false),
    ];

    assert_eq!(tab_item_id(Path::new("docs/beta.md")), "docs/beta.md");
    assert_eq!(tab_index_by_id(&tabs, "docs/alpha.md"), Some(0));
    assert_eq!(tab_index_by_id(&tabs, "docs/beta.md"), Some(1));
    assert_eq!(tab_index_by_id(&tabs, "docs/gamma.md"), Some(2));
    assert_eq!(tab_index_by_id(&tabs, "docs/missing.md"), None);
}

#[test]
fn tab_strip_model_maps_entries_active_id_and_tooltips() {
    let tabs = vec![
        entry("docs/one.md", false),
        entry("docs/two.md", true),
        entry("docs/three.md", false),
    ];

    let model = tab_strip_model(&tabs, Some(1));
    assert_eq!(model.tabs.len(), 3);
    assert_eq!(model.tabs[0].id, "docs/one.md");
    assert_eq!(model.tabs[0].title, "one.md");
    assert_eq!(model.tabs[0].tooltip.as_deref(), Some("docs/one.md"));
    assert!(!model.tabs[0].is_dirty);
    assert!(!model.tabs[0].is_pinned);

    assert_eq!(model.active_id.as_deref(), Some("docs/two.md"));
    assert_eq!(model.mru_history, vec!["docs/two.md".to_string()]);
}

#[test]
fn tab_strip_model_handles_empty_none_and_out_of_range_active() {
    let empty = tab_strip_model(&[], None);
    assert!(empty.tabs.is_empty());
    assert_eq!(empty.active_id, None);
    assert!(empty.mru_history.is_empty());

    let tabs = vec![entry("docs/one.md", false)];
    let no_active = tab_strip_model(&tabs, None);
    assert_eq!(no_active.active_id, None);
    assert!(no_active.mru_history.is_empty());

    let out_of_range = tab_strip_model(&tabs, Some(9));
    assert_eq!(out_of_range.active_id, None);
    assert!(out_of_range.mru_history.is_empty());
}

#[test]
fn strip_height_and_hoarfrost_tab_styling_match_spec() {
    use hoarfrost::token::color::Palette as ProPalette;
    use hoarfrost::token::size;

    assert_eq!(STRIP_HEIGHT, hf_tab_strip::TAB_STRIP_HEIGHT);
    assert_eq!(STRIP_HEIGHT, size::CONTROL_LG);

    let pro = ProPalette::dark();
    let active = hf_tab_strip::resolve_tab_style(&pro, true, false, false);
    assert_eq!(active.background, pro.surface_overlay);
    assert_eq!(active.text_color, pro.text_strong);
    assert_eq!(active.top_accent, pro.accent_border);
    assert_eq!(
        hf_tab_strip::resolve_tab_font(true).weight,
        iced::font::Weight::Semibold
    );
    assert_eq!(
        hf_tab_strip::resolve_tab_font(false).weight,
        iced::Font::DEFAULT.weight
    );
}

// --- UI-034 cross-menu parity ------------------------------------------
//
// UI-034 requires the tab menu's file actions to be available,
// identically, on a directory-tree file row; the test below asserts the two
// menus actually agree.

#[test]
fn tab_menu_file_actions_match_the_tree_file_menu() {
    use crate::ui_iced::panels::left::file_menu_items;

    let path = Path::new("/lib/notes.md");
    let skills = vec![skill("FormatMarkdown", "sys/Skills/Note/FormatMarkdown.md")];

    let tab_items = tab_context_menu_items(0, path, &skills);
    let tree_items = file_menu_items(path, &skills, false);

    let message_for = |items: &[ContextRow], label: &str| -> Option<Message> {
        items
            .iter()
            .find(|item| item.label == label)
            .map(|item| item.message.clone())
    };

    for label in [
        strings::EDIT_BUTTON,
        strings::COPY_PATH_ACTION,
        strings::SHOW_IN_EXPLORER_ACTION,
    ] {
        let from_tree = message_for(&tree_items, label);
        assert!(
            from_tree.is_some(),
            "UI-034: the tree file menu must offer {label}"
        );
        assert_eq!(
            message_for(&tab_items, label),
            from_tree,
            "UI-034: {label} must publish the same message from the tab menu and the tree menu"
        );
    }

    // The Format Markdown quick task (UI-019 / UI-033) is the same row in
    // both menus, carrying the same skill + target file.
    assert_eq!(
        message_for(&tab_items, "FormatMarkdown"),
        message_for(&tree_items, "FormatMarkdown"),
        "UI-034: the Format Markdown skill row must be identical in both menus"
    );
}

/// The caller-supplied note-skill listing must be used verbatim, so
/// `ViewModels::from_app` can read the skill directory once per rebuild and
/// share it with the left panel instead of each panel hitting the FS.
#[test]
fn from_app_with_note_skills_uses_the_supplied_listing() {
    let app = crate::ui::FastMdApp::empty_state(crate::config::AppConfig::default());
    let supplied = vec![crate::config::SkillFile {
        name: "SuppliedSkill".to_string(),
        path: std::path::PathBuf::from("/skills/SuppliedSkill.md"),
    }];

    let vm = CenterPanelViewModel::from_app_with_note_skills(&app, supplied.clone());

    assert_eq!(
        vm.note_skills, supplied,
        "the supplied listing must land in the snapshot untouched"
    );
}

/// `from_app` and `from_app_with_note_skills` must agree on everything except
/// where the listing came from.
#[test]
fn from_app_and_the_parameterized_form_agree_apart_from_the_listing() {
    let app = crate::ui::FastMdApp::empty_state(crate::config::AppConfig::default());
    let read_by_panel = CenterPanelViewModel::from_app(&app);
    let supplied = vec![crate::config::SkillFile {
        name: "SuppliedSkill".to_string(),
        path: std::path::PathBuf::from("/skills/SuppliedSkill.md"),
    }];
    let injected = CenterPanelViewModel::from_app_with_note_skills(&app, supplied.clone());

    assert_eq!(
        injected.tabs, read_by_panel.tabs,
        "the tab strip must not differ"
    );
    assert_eq!(
        injected.active_tab, read_by_panel.active_tab,
        "the active tab must not differ"
    );
    assert_eq!(
        injected.show_agent_session, read_by_panel.show_agent_session,
        "the agent-session gate must not differ"
    );
    assert_eq!(
        injected.note_skills, supplied,
        "only the listing source differs"
    );
}

#[test]
fn document_viewer_scrollable_id_is_stable_and_named() {
    assert_eq!(DOCUMENT_VIEWER_SCROLLABLE_ID, "document_viewer_scroll");
}

#[test]
fn agent_session_close_button_id_is_stable_and_named() {
    assert_eq!(AGENT_SESSION_CLOSE_BUTTON_ID, "agent_session_close");
}

// --- tab-strip geometry, measured headlessly via hoarfrost::TabStrip ---

use iced_test::selector::Candidate;

/// Sub-pixel tolerance for comparing measured layout rectangles.
const LAYOUT_TOLERANCE: f32 = 0.001;

/// A headless iced driver over the app's `Message` (tier 2).
type Sim<'a> = iced_test::Simulator<'a, Message, iced::Theme, iced::Renderer>;

/// Lays `element` out in a window of `size`, headless.
fn laid_out(size: iced::Size, element: iced::Element<'_, Message>) -> Sim<'_> {
    iced_test::Simulator::with_size(iced_test::core::Settings::default(), size, element)
}

/// The laid-out bounds of the container carrying `id`.
fn bounds_of(ui: &mut Sim<'_>, id: iced::widget::Id) -> iced::Rectangle {
    let for_selector = id.clone();
    ui.find(move |candidate: Candidate<'_>| match candidate {
        Candidate::Container {
            id: Some(found),
            bounds,
            ..
        } if *found == for_selector => Some(bounds),
        _ => None,
    })
    .unwrap_or_else(|err| panic!("container {id:?} should be reachable: {err:?}"))
}

/// `(viewport bounds, content bounds)` of the scrollable carrying `id`.
fn scrollable_bounds(
    ui: &mut Sim<'_>,
    id: &'static str,
) -> Option<(iced::Rectangle, iced::Rectangle)> {
    let expected = iced::widget::Id::from(id);
    ui.find(move |candidate: Candidate<'_>| match candidate {
        Candidate::Scrollable {
            id: Some(found),
            bounds,
            content_bounds,
            ..
        } if *found == expected => Some((bounds, content_bounds)),
        _ => None,
    })
    .ok()
}

/// `(viewport bounds, content bounds)` of the first scrollable in the tree.
fn any_scrollable_bounds(ui: &mut Sim<'_>) -> Option<(iced::Rectangle, iced::Rectangle)> {
    ui.find(|candidate: Candidate<'_>| match candidate {
        Candidate::Scrollable {
            bounds,
            content_bounds,
            ..
        } => Some((bounds, content_bounds)),
        _ => None,
    })
    .ok()
}

/// A tab-strip snapshot with `count` tabs, the one at `active` selected.
fn strip_with_tabs(count: usize, active: Option<usize>) -> CenterPanelViewModel {
    let tabs: Vec<TabEntry> = (0..count)
        .map(|index| entry(&format!("docs/document-{index}.md"), Some(index) == active))
        .collect();
    let tab_strip = tab_strip_model(&tabs, active);

    CenterPanelViewModel {
        tabs,
        active_tab: active,
        show_agent_session: false,
        agent_status: String::new(),
        agent_running: false,
        thinking: String::new(),
        active_pdf_backed: false,
        note_skills: Vec::new(),
        tab_strip,
    }
}

/// The band's pinned height must survive both a single tab and an
/// overflowing stack of them — the scrollable must not grow the band.
#[test]
fn the_tab_strip_band_keeps_its_pinned_height_with_one_tab_and_with_many() {
    for count in [1usize, 8usize] {
        let vm = strip_with_tabs(count, Some(0));
        let mut ui = laid_out(iced::Size::new(900.0, 200.0), tab_strip(&vm));
        let band = bounds_of(&mut ui, TAB_STRIP_BAND_ID.into());

        assert_eq!(
            band.height, STRIP_HEIGHT,
            "the {count}-tab strip band measured {band:?}; its height must stay at \
             STRIP_HEIGHT ({STRIP_HEIGHT}) and the scrollable must not add a rail to it"
        );
    }
}

/// Overflowing tabs must be carried by a horizontal scrollable whose content
/// extent exceeds the viewport rather than overflowing past the strip band.
#[test]
fn overflowing_tabs_are_carried_by_a_horizontal_scrollable() {
    let viewport_width = 300.0;
    let vm = strip_with_tabs(8, Some(0));
    let mut ui = laid_out(iced::Size::new(viewport_width, 200.0), tab_strip(&vm));

    let band = bounds_of(&mut ui, TAB_STRIP_BAND_ID.into());
    assert_eq!(
        band.width, viewport_width,
        "the band must take exactly the width it is given, not the tabs' total"
    );

    let (scroll, content) = any_scrollable_bounds(&mut ui)
        .expect("hoarfrost::TabStrip must wrap overflowing tabs in a scrollable");

    assert!(
        scroll.width < band.width,
        "the scrollable ({:.1}px) sits inside the padded band ({:.1}px)",
        scroll.width,
        band.width
    );
    assert!(
        content.width > scroll.width,
        "8 tabs must actually overflow the viewport (content {:.1}px vs viewport {:.1}px)",
        content.width,
        scroll.width
    );
}

/// Visible tab titles must never paint outside the strip band.
#[test]
fn no_tab_paints_past_the_strip_band() {
    let vm = strip_with_tabs(8, Some(0));
    let mut ui = laid_out(iced::Size::new(300.0, 200.0), tab_strip(&vm));

    let band = bounds_of(&mut ui, TAB_STRIP_BAND_ID.into());
    let band_right = band.x + band.width;

    for index in 0..8 {
        let title = format!("document-{index}.md");
        let Ok(visible) = ui.find(move |candidate: Candidate<'_>| match candidate {
            Candidate::Text {
                content,
                visible_bounds,
                ..
            } if content == title.as_str() => Some(visible_bounds),
            _ => None,
        }) else {
            continue;
        };

        let Some(visible) = visible else {
            continue;
        };

        assert!(
            visible.x + visible.width <= band_right + LAYOUT_TOLERANCE,
            "tab {index} title paints out to x={:.1}, past the strip band's \
             right edge at x={:.1} (visible {visible:?}, band {band:?})",
            visible.x + visible.width,
            band_right
        );
    }
}

/// The laid-out bounds of the rendered text `content`, wherever it sits.
fn text_bounds(ui: &mut Sim<'_>, content: &str) -> Option<iced::Rectangle> {
    let needle = content.to_owned();
    ui.find(move |candidate: Candidate<'_>| match candidate {
        Candidate::Text {
            content: found,
            bounds,
            ..
        } if *found == needle => Some(bounds),
        _ => None,
    })
    .ok()
}

/// The width a tab label claims when it is the only thing in the strip.
fn intrinsic_label_width(path: &str) -> f32 {
    let mut vm = strip_with_tabs(0, None);
    vm.tabs.push(entry(path, false));
    vm.tab_strip = tab_strip_model(&vm.tabs, vm.active_tab);
    let title = vm.tabs[0].title.clone();
    let mut ui = laid_out(iced::Size::new(1200.0, STRIP_HEIGHT), tab_strip(&vm));
    text_bounds(&mut ui, &title)
        .expect("tab title should be rendered")
        .width
}

/// With more tabs than fit, the strip's horizontal scrollable keeps each tab
/// at its own width instead of squashing the trailing tab.
#[test]
fn a_crowded_strip_never_squashes_a_tab_below_its_own_width() {
    let intrinsic = intrinsic_label_width("docs/document-2.md");
    let vm = strip_with_tabs(3, Some(1));
    let mut ui = laid_out(iced::Size::new(400.0, STRIP_HEIGHT), tab_strip(&vm));

    let crowded = text_bounds(&mut ui, "document-2.md")
        .expect("the third tab's title must be rendered in the strip");
    assert!(
        crowded.width >= intrinsic - LAYOUT_TOLERANCE,
        "the third tab's label in a crowded strip measured {:.3}px against the \
         {:.3}px it claims on its own — the strip squeezed it instead of scrolling it",
        crowded.width,
        intrinsic
    );
}

/// A crowded tab's label must not paint over its own close button or past the band.
#[test]
fn a_crowded_tabs_label_does_not_paint_over_its_neighbour() {
    let vm = strip_with_tabs(3, Some(1));
    let mut ui = laid_out(iced::Size::new(400.0, STRIP_HEIGHT), tab_strip(&vm));

    let band = bounds_of(&mut ui, TAB_STRIP_BAND_ID.into());
    let label = text_bounds(&mut ui, "document-2.md")
        .expect("the third tab's title must be rendered in the strip");

    assert!(
        label.x >= band.x - LAYOUT_TOLERANCE
            && label.x + label.width <= band.x + band.width + LAYOUT_TOLERANCE,
        "the third tab's label ({label:?}) must stay within the strip band ({band:?})"
    );
}

/// AGENTS §6 — the empty strip keeps the same widget tree, only its
/// content is empty.
#[test]
fn the_strip_band_is_still_allocated_with_no_tabs() {
    let vm = strip_with_tabs(0, None);
    let mut ui = laid_out(iced::Size::new(300.0, 200.0), tab_strip(&vm));

    let band = bounds_of(&mut ui, TAB_STRIP_BAND_ID.into());
    assert_eq!(
        band.height, STRIP_HEIGHT,
        "the empty strip must not collapse: it measured {band:?}"
    );
    assert_eq!(band.width, 300.0, "the empty strip still fills the pane");
    assert!(
        any_scrollable_bounds(&mut ui).is_some(),
        "the empty strip must still carry the same widget tree, scrollable included"
    );
}

/// The strip's band id must stay named and stable (§5 id-stability rule).
#[test]
fn the_tab_strip_ids_are_named_stable_and_unshared() {
    assert_eq!(TAB_STRIP_BAND_ID, "center.tab_strip.band");
}

/// The laid-out bounds of the tab's close button hit target container
/// (`24×24px`, `CLOSE_BUTTON_SIZE`) inside `hoarfrost::TabStrip`.
fn close_target_bounds_of(ui: &mut Sim<'_>) -> iced::Rectangle {
    ui.find(|candidate: Candidate<'_>| match candidate {
        Candidate::Container { bounds, .. }
            if (bounds.width - hf_tab_strip::CLOSE_BUTTON_SIZE).abs() <= LAYOUT_TOLERANCE
                && (bounds.height - hf_tab_strip::CLOSE_BUTTON_SIZE).abs() <= LAYOUT_TOLERANCE =>
        {
            Some(bounds)
        }
        _ => None,
    })
    .unwrap_or_else(|err| panic!("a 24x24 close target container should be reachable: {err:?}"))
}

#[test]
fn the_tab_close_button_is_a_compact_square_target_and_no_dirty_bullet_renders() {
    let vm = strip_with_tabs(1, Some(0));
    let mut ui = laid_out(iced::Size::new(1200.0, STRIP_HEIGHT), tab_strip(&vm));
    let close = close_target_bounds_of(&mut ui);
    let glyph = text_bounds(&mut ui, crate::ui::strings::ICON_CLOSE)
        .expect("close button must render the × glyph");

    assert_eq!(
        (close.width, close.height),
        (
            hf_tab_strip::CLOSE_BUTTON_SIZE,
            hf_tab_strip::CLOSE_BUTTON_SIZE
        ),
        "tab close button must be a compact square target (24x24), got {}x{}",
        close.width,
        close.height
    );
    assert!(
        glyph.x >= close.x - LAYOUT_TOLERANCE
            && glyph.x + glyph.width <= close.x + close.width + LAYOUT_TOLERANCE
            && glyph.y >= close.y - LAYOUT_TOLERANCE
            && glyph.y + glyph.height <= close.y + close.height + LAYOUT_TOLERANCE,
        "close glyph ({glyph:?}) must sit inside the 24x24 target ({close:?})"
    );
    assert!(
        text_bounds(&mut ui, "•").is_none(),
        "clean modal-editor tabs must not render a dirty bullet"
    );
}

// ---------------------------------------------------------------------------
// The viewer area and the agent-session band (the two branches the panel
// routes between below the strip)
// ---------------------------------------------------------------------------
//
// `center_panel_rendered` picks one of three postures — the agent-session band,
// the document viewer, or the empty-state prompt — and `viewer_area` picks one
// of three bodies inside the viewer. Each is a branch on the view-model
// (AGENTS §6), so each is proven by laying the branch out and looking for what
// it must and must not paint.

/// A viewer-area snapshot with `count` tabs, the first one active.
fn viewer_vm(count: usize) -> CenterPanelViewModel {
    strip_with_tabs(count, if count == 0 { None } else { Some(0) })
}

/// A snapshot with the agent-session band switched on and `thinking` in the
/// UI-048 buffer.
fn agent_session_vm(thinking: &str) -> CenterPanelViewModel {
    CenterPanelViewModel {
        show_agent_session: true,
        agent_status: "running".to_string(),
        agent_running: true,
        thinking: thinking.to_string(),
        ..strip_with_tabs(1, Some(0))
    }
}

/// Whether a container carrying `id` is mounted at all — the non-panicking
/// counterpart of [`bounds_of`], for the assertions that something must *not*
/// be there.
fn has_container(ui: &mut Sim<'_>, id: iced::widget::Id) -> bool {
    let expected = id.clone();
    ui.find(move |candidate: Candidate<'_>| match candidate {
        Candidate::Container {
            id: Some(found), ..
        } if *found == expected => Some(()),
        _ => None,
    })
    .is_ok()
}

/// The pane the viewer area is laid out in: tall enough that nothing the panel
/// paints is clipped away.
const VIEWER_VIEWPORT: iced::Size = iced::Size::new(800.0, 600.0);

/// No active tab, no rendered body → the empty-state prompt, inside the
/// always-allocated scrollable (AGENTS §6: an explicit placeholder, not a
/// collapsed container).
#[test]
fn the_viewer_area_prompts_when_no_document_is_active() {
    let vm = viewer_vm(0);
    let mut ui = laid_out(VIEWER_VIEWPORT, viewer_area(&vm, None));

    let prompt = text_bounds(&mut ui, crate::ui::strings::NO_FILE_SELECTED_PROMPT)
        .expect("with no active tab the viewer must render the empty-state prompt");
    assert!(
        prompt.width > 0.0 && prompt.height > 0.0,
        "the prompt must receive usable bounds, measured {prompt:?}"
    );
    assert!(
        scrollable_bounds(&mut ui, DOCUMENT_VIEWER_SCROLLABLE_ID).is_some(),
        "the empty state must still ride the same named scrollable"
    );
}

/// An active tab with no rendered body → the placeholder title, and no prompt.
#[test]
fn the_viewer_area_falls_back_to_the_document_title_without_a_rendered_body() {
    let mut vm = viewer_vm(1);
    vm.tabs[0] = entry("docs/preview-target.md", true);
    let title = vm.tabs[0].title.clone();
    assert_eq!(
        title, "preview-target.md",
        "the fixture's title is what the placeholder paints"
    );

    let mut ui = laid_out(VIEWER_VIEWPORT, viewer_area(&vm, None));
    let preview = text_bounds(&mut ui, &title)
        .expect("an active tab with no rendered body must show the placeholder title");
    assert!(
        preview.height > 0.0,
        "the placeholder title must be laid out, measured {preview:?}"
    );
    assert!(
        text_bounds(&mut ui, crate::ui::strings::NO_FILE_SELECTED_PROMPT).is_none(),
        "an active tab must not be told there is no file selected"
    );
}

/// A rendered body replaces the placeholder entirely — the title must not be
/// painted a second time underneath the real render.
#[test]
fn a_rendered_document_replaces_the_placeholder_in_the_viewer_area() {
    const RENDERED_MARKER: &str = "rendered-body-marker";

    let vm = viewer_vm(1);
    let title = vm.tabs[0].title.clone();
    let rendered: iced::Element<'static, Message> = iced::widget::text(RENDERED_MARKER).into();

    let mut ui = laid_out(VIEWER_VIEWPORT, viewer_area(&vm, Some(rendered)));
    assert!(
        text_bounds(&mut ui, RENDERED_MARKER).is_some(),
        "the body handed in by the root view must be what the viewer paints"
    );
    assert!(
        text_bounds(&mut ui, &title).is_none(),
        "the placeholder title must disappear once a real render is supplied"
    );
}

/// The agent-session band: header, status line and the UI-048 thinking block.
#[test]
fn the_agent_session_band_carries_its_header_status_and_thinking() {
    let vm = agent_session_vm("weighing the options");
    let mut ui = laid_out(VIEWER_VIEWPORT, agent_session_area(&vm));

    assert!(
        text_bounds(&mut ui, crate::ui::strings::AGENT_SESSION_HEADER).is_some(),
        "the band must carry the agent-session header"
    );
    let status = format!(
        "{}{}",
        crate::ui::strings::AGENT_STATUS_PREFIX,
        vm.agent_status
    );
    assert!(
        text_bounds(&mut ui, &status).is_some(),
        "the status line is the prefix plus the view-model's status, expected {status:?}"
    );
    assert!(
        text_bounds(&mut ui, crate::ui::strings::AGENT_THINKING_PROCESS).is_some(),
        "a non-empty thinking buffer must mount the disclosure heading"
    );
    assert!(
        text_bounds(&mut ui, "weighing the options").is_some(),
        "the buffered thinking text must be rendered, not just gated on"
    );
    assert!(
        ui.find(crate::ui::strings::AGENT_SESSION_CLOSE_BUTTON)
            .is_ok(),
        "the band must offer its own close control"
    );
}

/// The gate the other way: an empty buffer mounts no thinking block, but the
/// rest of the band is untouched (AGENTS §6 — the tree does not collapse).
#[test]
fn the_thinking_block_is_not_mounted_while_the_buffer_is_empty() {
    let vm = agent_session_vm("");
    assert!(
        !vm.show_thinking(),
        "the fixture must actually exercise the closed side of the gate"
    );

    let mut ui = laid_out(VIEWER_VIEWPORT, agent_session_area(&vm));
    assert!(
        text_bounds(&mut ui, crate::ui::strings::AGENT_THINKING_PROCESS).is_none(),
        "an empty thinking buffer must not mount the disclosure block"
    );
    assert!(
        text_bounds(&mut ui, crate::ui::strings::AGENT_SESSION_HEADER).is_some(),
        "closing the thinking block must not take the band with it"
    );
}

/// The panel-level routing: while the agent session owns the pane, neither the
/// tab strip nor the document viewer is mounted at all.
#[test]
fn the_agent_session_band_replaces_the_strip_and_the_viewer() {
    let vm = agent_session_vm("planning");
    let title = vm.tabs[0].title.clone();
    let mut ui = laid_out(VIEWER_VIEWPORT, center_panel_rendered(&vm, None));

    assert!(
        text_bounds(&mut ui, crate::ui::strings::AGENT_SESSION_HEADER).is_some(),
        "the agent band must be the pane's content"
    );
    assert!(
        !has_container(&mut ui, TAB_STRIP_BAND_ID.into()),
        "the tab strip must not be mounted behind the agent band"
    );
    assert!(
        scrollable_bounds(&mut ui, DOCUMENT_VIEWER_SCROLLABLE_ID).is_none(),
        "the document viewer must not be mounted behind the agent band"
    );
    assert!(
        text_bounds(&mut ui, &title).is_none(),
        "the open document must not be painted while the agent owns the pane"
    );
}

/// The document posture, for contrast: strip and viewer are mounted together
/// and no agent chrome leaks in.
#[test]
fn the_document_posture_mounts_the_strip_and_the_viewer_together() {
    let vm = strip_with_tabs(2, Some(1));
    let mut ui = laid_out(VIEWER_VIEWPORT, center_panel_rendered(&vm, None));

    assert!(
        has_container(&mut ui, TAB_STRIP_BAND_ID.into()),
        "the document posture must carry the tab strip"
    );
    assert!(
        scrollable_bounds(&mut ui, DOCUMENT_VIEWER_SCROLLABLE_ID).is_some(),
        "the document posture must carry the viewer scrollable"
    );
    assert!(
        text_bounds(&mut ui, crate::ui::strings::AGENT_SESSION_HEADER).is_none(),
        "no agent chrome may appear while the agent session is hidden"
    );
}

/// The three command constructors this module owns that no other test names.
/// They are the whole contract between the panel's controls and the reducer's
/// executor, so the mapping is pinned rather than assumed.
#[test]
fn the_panel_command_constructors_produce_the_intents_the_reducer_executes() {
    assert_eq!(
        clear_agent_session_command(),
        crate::bus::events::user_command::UserCommand::ClearAgentSession
    );
    assert_eq!(
        apply_tab_close_others_click(2),
        crate::bus::events::user_command::UserCommand::CloseOtherTabs(2)
    );
    assert_eq!(
        apply_tab_close_all_click(),
        crate::bus::events::user_command::UserCommand::CloseAllTabs
    );
    assert_ne!(
        apply_tab_close_click(1),
        apply_tab_close_others_click(1),
        "close-one and close-others are different intents on the same index"
    );
    assert_ne!(
        apply_tab_close_all_click(),
        apply_tab_close_others_click(0),
        "close-all is not close-others on some index"
    );
}
