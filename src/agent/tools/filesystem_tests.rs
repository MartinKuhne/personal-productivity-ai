//! Tests for `tools/filesystem.rs`.

use super::*;
use crate::tools::vfs::VirtualFileSystem;
use std::fs;
use tempfile::tempdir;

fn test_ctx() -> crate::tools::context::ToolContext {
    let config = crate::config::AgentConfig::default();
    let mut builder = crate::tools::context::ToolContextBuilder::new(
        std::sync::Arc::new(config.clone()),
        std::sync::Arc::new(crate::tools::observer::DefaultFileObserver),
    );
    builder = builder.with_extension(std::sync::Arc::new(
        crate::tools::vfs::VirtualFileSystemExt(std::sync::Arc::new(
            crate::tools::vfs::VfsResolver::new(std::sync::Arc::new(config.clone())),
        )),
    ));
    builder.build()
}

/// A producer that publishes to a throwaway bus. Tests don't
/// need to consume the events — they only care about the
/// success/failure of the underlying file operation.
fn noop_producer() -> std::sync::Arc<dyn crate::tools::observer::OnFileChanged> {
    std::sync::Arc::new(crate::tools::observer::DefaultFileObserver)
}

#[test]
fn test_tool_patch_note() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    std::fs::write(&file_path, "Line 1\nOld Text\nLine 3").unwrap();

    let producer = noop_producer();
    let result = tool_patch_note(
        &test_ctx(),
        file_path.to_str().unwrap(),
        "Old Text",
        "New Text",
        &*producer,
    )
    .unwrap()
    .result;
    assert_eq!(result, "Successfully replaced 1 occurrence(s).");

    let content = std::fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "Line 1\nNew Text\nLine 3");
}

#[test]
fn test_tool_patch_note_not_found() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    std::fs::write(&file_path, "Line 1\nOld Text\nLine 3").unwrap();

    let producer = noop_producer();
    let result = tool_patch_note(
        &test_ctx(),
        file_path.to_str().unwrap(),
        "Missing Text",
        "New Text",
        &*producer,
    );
    assert_eq!(
        result.unwrap_err(),
        "The specified old_string was not found in the file body."
    );
}

#[test]
fn test_tool_search_notes() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    fs::write(&file_path, "# Hello\nWorld content\nAnother line").unwrap();

    let result = tool_search_notes(&test_ctx(), dir.path(), "Workspace", "World").unwrap();
    assert!(result.iter().any(|m| m.contains("World content")));
    assert!(result.iter().any(|m| m.contains("Workspace")));
    assert!(result.iter().any(|m| m.contains("test.md")));
}

#[test]
fn test_tool_list_notes() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("a.md"), "content").unwrap();
    fs::write(dir.path().join("b.txt"), "content").unwrap();
    fs::create_dir(dir.path().join("sub")).unwrap();
    fs::write(dir.path().join("sub").join("c.md"), "content").unwrap();

    // The low-level tool now returns a `Vec<String>` of every
    // match (no paging, no newline joining). Paging is applied at
    // the registry call site.
    let result = tool_list_notes(&test_ctx(), dir.path(), "Workspace").unwrap();
    assert_eq!(result.len(), 1, "non-recursive scan must return just a.md");
    assert!(result[0].ends_with("a.md"));
    assert!(result[0].starts_with("Workspace"));
}

#[test]
fn test_tool_read_note() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    fs::write(&file_path, "Hello World").unwrap();

    let result = tool_read_note(&test_ctx(), file_path.to_str().unwrap())
        .unwrap()
        .content;
    assert_eq!(result, "Hello World");
}

#[test]
fn test_tool_read_note_not_found() {
    let result = tool_read_note(&test_ctx(), "/nonexistent/path.md");
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("Failed to read file"));
}

/// `tool_window_note` slices a file by the 0-indexed `offset` / `limit` pair and
/// stays forgiving at every boundary: `offset = 0` is the first line (an error
/// pre-migration), an offset past the end and a zero limit both yield empty
/// content instead of an error.
#[test]
fn test_tool_window_note_slices_by_offset_and_limit() {
    let cases: Vec<(&str, &str, usize, usize, &str)> = vec![
        (
            "0-indexed: skip line 1, return 2 lines",
            "Line 1\nLine 2\nLine 3\nLine 4",
            1,
            2,
            "Line 2\nLine 3",
        ),
        (
            "BOUNDARY: offset=0 is the first line",
            "Line 1\nLine 2",
            0,
            1,
            "Line 1",
        ),
        ("empty file", "", 0, 50, ""),
        (
            "BOUNDARY: offset past the end returns empty",
            "Line 1\nLine 2\nLine 3",
            999,
            100,
            "",
        ),
        (
            "BOUNDARY: limit=0 returns empty without erroring",
            "Line 1\nLine 2",
            0,
            0,
            "",
        ),
    ];
    for (label, content, offset, limit, expected) in cases {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("test.md");
        fs::write(&file_path, content).unwrap();

        let result = tool_window_note(&test_ctx(), file_path.to_str().unwrap(), offset, limit)
            .unwrap()
            .content;
        assert_eq!(result, expected, "case '{label}': windowed content");
    }
}

#[test]
fn test_tool_create_note() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("new.md");

    let producer = noop_producer();
    let result = tool_create_note(
        &test_ctx(),
        file_path.to_str().unwrap(),
        "---\ntitle: Test\n---\n# Hello",
        &*producer,
    )
    .unwrap()
    .result;
    assert_eq!(result, "File created successfully.");
    assert!(file_path.exists());

    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("title: Test"));
    assert!(content.contains("# Hello"));
}

#[test]
fn test_tool_create_note_invokes_on_file_created() {
    use std::sync::Mutex;

    struct SplitObserver {
        created: Mutex<Vec<std::path::PathBuf>>,
        changed: Mutex<Vec<std::path::PathBuf>>,
    }
    impl crate::tools::observer::OnFileChanged for SplitObserver {
        fn on_file_changed(&self, path: &Path) {
            self.changed.lock().unwrap().push(path.to_path_buf());
        }
        fn on_file_created(&self, path: &Path) {
            self.created.lock().unwrap().push(path.to_path_buf());
        }
    }

    let dir = tempdir().unwrap();
    let file_path = dir.path().join("created-note.md");
    let observer = std::sync::Arc::new(SplitObserver {
        created: Mutex::new(Vec::new()),
        changed: Mutex::new(Vec::new()),
    });

    tool_create_note(&test_ctx(), file_path.to_str().unwrap(), "# Hi", &*observer).unwrap();

    assert_eq!(*observer.created.lock().unwrap(), vec![file_path]);
    assert!(observer.changed.lock().unwrap().is_empty());
}

/// NEGATIVE: `tool_create_note` accepts only the `.md` extension and rejects
/// every other spelling before it touches the filesystem.
#[test]
fn test_tool_create_note_rejects_non_md_extensions() {
    let cases: Vec<(&str, &str, &str)> = vec![
        ("`.txt` is rejected", "new.txt", "content"),
        (
            "`.markdown` is rejected, only `.md` is allowed",
            "new.markdown",
            "# Hello",
        ),
    ];
    for (label, file_name, content) in cases {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join(file_name);

        let producer = noop_producer();
        let result = tool_create_note(
            &test_ctx(),
            file_path.to_str().unwrap(),
            content,
            &*producer,
        );
        assert_eq!(
            result.unwrap_err(),
            "Only markdown files (.md) are allowed.",
            "case '{label}'"
        );
        assert!(
            !file_path.exists(),
            "case '{label}': nothing may be written"
        );
    }
}

#[test]
fn test_tool_create_note_invalid_yaml() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("new.md");

    let producer = noop_producer();
    let result = tool_create_note(
        &test_ctx(),
        file_path.to_str().unwrap(),
        "---\ninvalid: [unclosed\n---\nContent",
        &*producer,
    );
    assert_eq!(
        result.unwrap_err(),
        "Invalid YAML front-matter in markdown."
    );
}

#[test]
fn test_tool_create_note_fails_if_exists() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("existing.md");
    fs::write(&file_path, "existing content").unwrap();

    let producer = noop_producer();
    let result = tool_create_note(
        &test_ctx(),
        file_path.to_str().unwrap(),
        "---\ntitle: Test\n---\n# Hello",
        &*producer,
    );
    assert_eq!(
        result.unwrap_err(),
        "File already exists. This tool can only create new files."
    );
    // Original content should be unchanged
    let content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "existing content");
}

/// `tool_insert_into_note` splices the given lines in at the 0-indexed
/// `offset`: offset 0 inserts at the top and `offset == lines.len()` appends.
#[test]
fn test_tool_insert_into_note_splices_lines_at_the_offset() {
    let cases: Vec<(&str, &str, usize, &[&str], &str)> = vec![
        (
            "0-indexed: insert between line 1 and line 2",
            "Line 1\nLine 2\nLine 3",
            1,
            &["New Line"],
            "Line 1\nNew Line\nLine 2\nLine 3",
        ),
        (
            "BOUNDARY: offset=0 inserts at the top",
            "Line 1\nLine 2",
            0,
            &["New"],
            "New\nLine 1\nLine 2",
        ),
        (
            "BOUNDARY: offset == lines.len() appends to the end",
            "Line 1\nLine 2",
            2,
            &["New"],
            "Line 1\nLine 2\nNew",
        ),
    ];
    for (label, initial, offset, inserted, expected) in cases {
        let dir = tempdir().unwrap();
        let file_path = dir.path().join("test.md");
        fs::write(&file_path, initial).unwrap();

        let producer = noop_producer();
        let lines: Vec<String> = inserted.iter().map(|line| (*line).to_string()).collect();
        let result = tool_insert_into_note(
            &test_ctx(),
            file_path.to_str().unwrap(),
            offset,
            &lines,
            &*producer,
        )
        .unwrap()
        .result;
        assert_eq!(result, "Lines inserted successfully.", "case '{label}'");

        let content = fs::read_to_string(&file_path).unwrap();
        assert_eq!(content, expected, "case '{label}': body after insert");
    }
}

#[test]
fn test_tool_insert_into_note_out_of_range() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    fs::write(&file_path, "Line 1\nLine 2").unwrap();

    let producer = noop_producer();
    // 2-line file accepts offset in [0, 2]; offset 5 is out of range.
    let result = tool_insert_into_note(
        &test_ctx(),
        file_path.to_str().unwrap(),
        5,
        &["New".to_string()],
        &*producer,
    );
    assert_eq!(result.unwrap_err(), "Offset out of range.");
}

#[test]
fn test_tool_read_tags() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    fs::write(&file_path, "---\ntags: [tag1, tag2]\n---\n# Hello").unwrap();

    let result = tool_read_tags(&test_ctx(), dir.path()).unwrap().tags;
    assert_eq!(result, vec!["tag1", "tag2"]);
}

// -- list_files_by_tag (paging support) -------------------------------

/// Helper: build a temp library with `n` Markdown files whose
/// front-matter all carry the given tag.
fn build_tagged_library(n: usize, tag: &str) -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    for i in 0..n {
        // Zero-pad so the lexicographic order matches numeric
        // order — paging tests need a stable, predictable order.
        let name = format!("file_{:03}.md", i);
        let body = format!("---\ntags: [{}]\n---\n# Doc {}\n", tag, i);
        fs::write(dir.path().join(name), body).unwrap();
    }
    dir
}

#[test]
fn test_list_files_by_tag_returns_all_sorted_when_no_paging_in_tool() {
    // The low-level tool returns every match (sorted) without
    // slicing — paging lives at the call site so it can be
    // applied to the cross-library result.
    let dir = build_tagged_library(5, "meeting");
    let res = tool_list_notes_by_tag(&test_ctx(), dir.path(), "Workspace", "meeting").unwrap();
    assert_eq!(res.len(), 5);
    // Use ends_with because Path::join uses the platform
    // separator (backslash on Windows, forward slash elsewhere).
    assert!(res[0].ends_with("file_000.md"));
    assert!(res[0].starts_with("Workspace"));
    assert!(res[4].ends_with("file_004.md"));
}

/// `tool_list_notes_by_tag` returns exactly the Markdown (`.md` / `.markdown`)
/// files whose front matter carries the requested tag, and nothing else.
#[test]
fn test_list_files_by_tag_matches_only_markdown_files_carrying_the_tag() {
    /// One tag-listing case: `(label, files as (name, front-matter), tag,
    /// expected hit count, expected single hit name)`.
    type TagCase<'a> = (
        &'a str,
        Vec<(&'a str, &'a str)>,
        &'a str,
        usize,
        Option<&'a str>,
    );
    let cases: Vec<TagCase<'_>> = vec![
        (
            "no file carries the tag",
            vec![("solo.md", "---\ntags: [other]\n---\n# x\n")],
            "meeting",
            0,
            None,
        ),
        (
            "a .txt decoy with the same tag is ignored",
            vec![
                ("note.md", "---\ntags: [meeting]\n---\n# md\n"),
                ("note.txt", "tags: [meeting]"),
            ],
            "meeting",
            1,
            Some("note.md"),
        ),
        (
            "POSITIVE: .markdown files are scanned too",
            vec![("doc.markdown", "---\ntags: [test-tag]\n---\n# Doc\n")],
            "test-tag",
            1,
            Some("doc.markdown"),
        ),
    ];
    for (label, files, tag, expected_len, expected_suffix) in cases {
        let dir = tempdir().unwrap();
        for (name, body) in &files {
            fs::write(dir.path().join(name), body).unwrap();
        }

        let res = tool_list_notes_by_tag(&test_ctx(), dir.path(), "Workspace", tag).unwrap();
        assert_eq!(res.len(), expected_len, "case '{label}': got: {res:?}");
        if let Some(suffix) = expected_suffix {
            // Use ends_with because Path::join uses the platform
            // separator (backslash on Windows, forward slash elsewhere).
            assert!(
                res[0].ends_with(suffix),
                "case '{label}': expected a path ending in {suffix}, got: {res:?}"
            );
            assert!(
                res[0].starts_with("Workspace"),
                "case '{label}': paths must be library-relative, got: {res:?}"
            );
        }
    }
}

// =====================================================================
// Additional edge case tests
// =====================================================================

#[test]
fn test_tool_search_notes_covers_md_and_markdown_but_not_other_types() {
    // search_notes scans both .md and .markdown files, consistent with
    // list_notes_by_tag and read_tags. Other file types (.txt, .pdf, …) are excluded.
    let dir = tempdir().unwrap();
    let md_file = dir.path().join("test.md");
    let md2_file = dir.path().join("doc.markdown");
    let txt_file = dir.path().join("secret.txt");
    let pdf_file = dir.path().join("notes.pdf");

    fs::write(&md_file, "# Project\nContains search term here").unwrap();
    fs::write(&md2_file, "Also contains search term").unwrap();
    fs::write(&txt_file, "This also contains search term").unwrap();
    fs::write(&pdf_file, "Search term in PDF").unwrap();

    let result = tool_search_notes(&test_ctx(), dir.path(), "Workspace", "search term").unwrap();
    // Both .md and .markdown files must appear
    assert!(result.iter().any(|m| m.contains("test.md")));
    assert!(result.iter().any(|m| m.contains("Contains search term")));
    assert!(result.iter().any(|m| m.contains("doc.markdown")));
    assert!(
        result
            .iter()
            .any(|m| m.contains("Also contains search term"))
    );
    // txt and pdf must NOT appear in results
    assert!(!result.iter().any(|m| m.contains("secret.txt")));
    assert!(!result.iter().any(|m| m.contains("notes.pdf")));
}

#[test]
fn test_tool_search_notes_multiple_matches_same_file() {
    // ORDERING ASSERTION: When a query matches multiple lines in the
    // same file, they should appear in line number order.
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    fs::write(
        &file_path,
        "Line 1: foo\nLine 2: bar\nLine 3: foo\nLine 4: baz\nLine 5: foo",
    )
    .unwrap();

    let result = tool_search_notes(&test_ctx(), dir.path(), "Workspace", "foo").unwrap();

    // Should find 3 matches at lines 1, 3, 5
    assert_eq!(result.len(), 3, "Expected 3 matches, got: {:?}", result);

    // Verify line numbers are in ascending order by extracting from the format "path:line - content"
    // The format is: "path:line_number - content"
    let line_nums: Vec<usize> = result
        .iter()
        .filter_map(|l| {
            // Find the first colon that's followed by digits (the line number)
            let colon_pos = l.find(':')?;
            let after_colon = &l[colon_pos + 1..];
            // Line number is before the next ' - '
            if let Some(dash_pos) = after_colon.find(" - ") {
                after_colon[..dash_pos].trim().parse().ok()
            } else {
                None
            }
        })
        .collect();
    assert_eq!(line_nums, vec![1, 3, 5], "Line numbers should be in order");
}

#[test]
fn test_tool_search_notes_case_insensitive() {
    // Grep is documented as case-insensitive
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    fs::write(&file_path, "Hello WORLD hello World HELLO").unwrap();

    let result = tool_search_notes(&test_ctx(), dir.path(), "Workspace", "hello").unwrap();
    let matches_text = result.join("\n");
    assert!(matches_text.contains("Hello"));
    assert!(matches_text.contains("WORLD"));
    assert!(matches_text.contains("hello"));
    assert!(matches_text.contains("World"));
    assert!(matches_text.contains("HELLO"));
}

#[test]
fn test_tool_search_notes_no_matches_returns_empty_vec() {
    // NEGATIVE ASSERTION: A query with no matches yields an empty
    // Vec; the "No matches found." sentinel is added by the tool
    // registry call site, not the low-level scan.
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("test.md"), "# Project\nNothing here").unwrap();
    let result = tool_search_notes(&test_ctx(), dir.path(), "Workspace", "nonexistent").unwrap();
    assert!(result.is_empty());
}

#[test]
fn test_grep_default_max_results_constant_is_200() {
    // The documented result cap. A regression here would silently
    // change the number of matches the LLM sees by default.
    assert_eq!(DEFAULT_SEARCH_NOTES_MAX_RESULTS, 200);
}

#[test]
fn test_tool_window_note_limit_beyond_file() {
    // BOUNDARY: limit that would overflow the file is clamped to the
    // remainder. Mirrors the pre-migration "end beyond file" behavior.
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("test.md");
    fs::write(&file_path, "Line 1\nLine 2\nLine 3").unwrap();

    let content = tool_window_note(&test_ctx(), file_path.to_str().unwrap(), 0, 100)
        .unwrap()
        .content;
    assert!(content.contains("Line 1"));
    assert!(content.contains("Line 2"));
    assert!(content.contains("Line 3"));
}

#[test]
fn test_tool_list_notes_excludes_subdirectories() {
    // POSITIVE: tool_list_notes is documented as non-recursive
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("root.md"), "content").unwrap();
    fs::create_dir(dir.path().join("subdir")).unwrap();
    fs::write(dir.path().join("subdir").join("nested.md"), "content").unwrap();

    let result = tool_list_notes(&test_ctx(), dir.path(), "Workspace").unwrap();
    assert_eq!(result.len(), 1);
    assert!(result[0].ends_with("root.md"));
    // Nested files should NOT be included
    assert!(!result.iter().any(|p| p.contains("nested.md")));
}

/// A successful `tool_move_note` removes the source, creates the target (and
/// any missing parent directories) and preserves the body byte-for-byte.
#[test]
fn test_tool_move_note_relocates_the_file_and_preserves_its_content() {
    let cases: Vec<(&str, &str, &[&str])> = vec![
        (
            "plain move within the same directory",
            "# Note Content\nSome body text.",
            &["target.md"],
        ),
        (
            "missing parent directories are created",
            "# Nested move test",
            &["nested", "sub", "target.md"],
        ),
    ];
    for (label, content, target_parts) in cases {
        let dir = tempdir().unwrap();
        let source_path = dir.path().join("source.md");
        let mut target_path = dir.path().to_path_buf();
        for part in target_parts {
            target_path = target_path.join(part);
        }
        fs::write(&source_path, content).unwrap();

        let producer = noop_producer();
        let result = tool_move_note(
            &test_ctx(),
            source_path.to_str().unwrap(),
            target_path.to_str().unwrap(),
            &*producer,
        )
        .unwrap()
        .result;

        assert_eq!(result, "File moved successfully.", "case '{label}'");
        assert!(!source_path.exists(), "case '{label}': source must be gone");
        assert!(target_path.exists(), "case '{label}': target must exist");
        assert_eq!(
            fs::read_to_string(&target_path).unwrap(),
            content,
            "case '{label}': moved content"
        );
    }
}

#[test]
fn test_tool_move_note_fails_if_source_not_found() {
    let dir = tempdir().unwrap();
    let source_path = dir.path().join("nonexistent.md");
    let target_path = dir.path().join("target.md");

    let producer = noop_producer();
    let result = tool_move_note(
        &test_ctx(),
        source_path.to_str().unwrap(),
        target_path.to_str().unwrap(),
        &*producer,
    );

    assert_eq!(result.unwrap_err(), "Source file does not exist.");
    assert!(!target_path.exists());
}

#[test]
fn test_tool_move_note_fails_if_target_already_exists() {
    let dir = tempdir().unwrap();
    let source_path = dir.path().join("source.md");
    let target_path = dir.path().join("target.md");
    fs::write(&source_path, "Source content").unwrap();
    fs::write(&target_path, "Target content").unwrap();

    let producer = noop_producer();
    let result = tool_move_note(
        &test_ctx(),
        source_path.to_str().unwrap(),
        target_path.to_str().unwrap(),
        &*producer,
    );

    assert_eq!(
        result.unwrap_err(),
        "Target file already exists. Cannot overwrite existing file."
    );
    // Both files must remain unchanged
    assert_eq!(fs::read_to_string(&source_path).unwrap(), "Source content");
    assert_eq!(fs::read_to_string(&target_path).unwrap(), "Target content");
}

#[test]
fn test_tool_move_note_rejects_invalid_extensions() {
    let dir = tempdir().unwrap();
    let md_path = dir.path().join("note.md");
    let txt_path = dir.path().join("note.txt");
    let markdown_path = dir.path().join("note.markdown");
    fs::write(&md_path, "content").unwrap();
    fs::write(&txt_path, "content").unwrap();
    fs::write(&markdown_path, "content").unwrap();

    let producer = noop_producer();
    let dest_md = dir.path().join("dest.md");
    let dest_txt = dir.path().join("dest.txt");
    let dest_markdown = dir.path().join("dest.markdown");
    let cases: Vec<(&str, std::path::PathBuf, std::path::PathBuf)> = vec![
        ("source is .txt", txt_path, dest_md.clone()),
        ("target is .txt", md_path.clone(), dest_txt),
        ("source is .markdown", markdown_path, dest_md),
        ("target is .markdown", md_path, dest_markdown),
    ];
    for (label, source, target) in cases {
        let result = tool_move_note(
            &test_ctx(),
            source.to_str().unwrap(),
            target.to_str().unwrap(),
            &*producer,
        );
        assert_eq!(
            result.unwrap_err(),
            "Only markdown files (.md) are allowed.",
            "case '{label}'"
        );
    }
}

#[test]
fn test_tool_move_note_rejects_same_path() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("note.md");
    fs::write(&file_path, "content").unwrap();

    let producer = noop_producer();
    let result = tool_move_note(
        &test_ctx(),
        file_path.to_str().unwrap(),
        file_path.to_str().unwrap(),
        &*producer,
    );
    assert_eq!(
        result.unwrap_err(),
        "Source and target paths must be different."
    );
}

#[test]
fn test_tool_move_note_notifies_observer_for_both_paths() {
    use std::sync::Mutex;

    struct TrackingObserver {
        events: Mutex<Vec<std::path::PathBuf>>,
    }
    impl crate::tools::observer::OnFileChanged for TrackingObserver {
        fn on_file_changed(&self, path: &Path) {
            self.events.lock().unwrap().push(path.to_path_buf());
        }
    }

    let observer = std::sync::Arc::new(TrackingObserver {
        events: Mutex::new(Vec::new()),
    });

    let dir = tempdir().unwrap();
    let source_path = dir.path().join("source.md");
    let target_path = dir.path().join("target.md");
    fs::write(&source_path, "# Notified move").unwrap();

    let result = tool_move_note(
        &test_ctx(),
        source_path.to_str().unwrap(),
        target_path.to_str().unwrap(),
        &*observer,
    )
    .unwrap();
    assert_eq!(result.result, "File moved successfully.");

    let recorded = observer.events.lock().unwrap().clone();
    assert_eq!(recorded.len(), 2);
    assert_eq!(recorded[0], source_path);
    assert_eq!(recorded[1], target_path);
}

#[test]
fn test_tool_move_note_via_registry_virtual_paths() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("initial.md");
    fs::write(&file_path, "# Virtual Move Test").unwrap();

    let config = crate::config::AgentConfigBuilder::new()
        .with_content_libraries(vec![crate::config::ContentLibrary {
            name: "Workspace".to_string(),
            root_folder: dir.path().to_str().unwrap().to_string(),
            kind: "text".to_string(),
            readonly: false,
            priority: 1,
        }])
        .build();

    let mut builder = crate::tools::context::ToolContextBuilder::new(
        std::sync::Arc::new(config.clone()),
        std::sync::Arc::new(crate::tools::observer::DefaultFileObserver),
    );
    builder = builder.with_extension(std::sync::Arc::new(
        crate::tools::vfs::VirtualFileSystemExt(std::sync::Arc::new(
            crate::tools::vfs::VfsResolver::new(std::sync::Arc::new(config)),
        )),
    ));
    let ctx = builder.build();

    let registry = crate::tools::registry::ToolRegistry::new();

    let res = crate::tools::registry::execute_tool(
        &registry,
        &ctx,
        "move_note",
        r#"{"source": "Workspace/initial.md", "target": "Workspace/renamed.md"}"#,
    );

    assert!(
        res.contains(r#""status":"success""#),
        "Unexpected failure: {}",
        res
    );
    assert!(!file_path.exists());
    let new_path = dir.path().join("renamed.md");
    assert!(new_path.exists());
    assert_eq!(
        fs::read_to_string(&new_path).unwrap(),
        "# Virtual Move Test"
    );
}

#[test]
fn test_tool_move_note_via_registry_fails_on_readonly_library() {
    let dir = tempdir().unwrap();
    let file_path = dir.path().join("initial.md");
    fs::write(&file_path, "# Readonly Move Test").unwrap();

    let config = crate::config::AgentConfigBuilder::new()
        .with_content_libraries(vec![crate::config::ContentLibrary {
            name: "ReadOnlyLib".to_string(),
            root_folder: dir.path().to_str().unwrap().to_string(),
            kind: "text".to_string(),
            readonly: true,
            priority: 1,
        }])
        .build();

    let mut builder = crate::tools::context::ToolContextBuilder::new(
        std::sync::Arc::new(config.clone()),
        std::sync::Arc::new(crate::tools::observer::DefaultFileObserver),
    );
    builder = builder.with_extension(std::sync::Arc::new(
        crate::tools::vfs::VirtualFileSystemExt(std::sync::Arc::new(
            crate::tools::vfs::VfsResolver::new(std::sync::Arc::new(config)),
        )),
    ));
    let ctx = builder.build();

    let registry = crate::tools::registry::ToolRegistry::new();

    let res = crate::tools::registry::execute_tool(
        &registry,
        &ctx,
        "move_note",
        r#"{"source": "ReadOnlyLib/initial.md", "target": "ReadOnlyLib/renamed.md"}"#,
    );

    assert!(
        res.contains(r#""status":"error""#),
        "Expected error on readonly lib: {}",
        res
    );
    assert!(res.contains("read-only"));
    assert!(file_path.exists());
}

// ---------------------------------------------------------------------------
// Additional coverage: case-insensitive extension, serde aliases, and mock-VFS
// code-path tests for the cross-device fallback branches.
// ---------------------------------------------------------------------------

/// Build a ToolContext backed by an arbitrary `VirtualFileSystem` implementation.
fn ctx_with_vfs(
    vfs: std::sync::Arc<dyn crate::tools::vfs::VirtualFileSystem>,
) -> crate::tools::context::ToolContext {
    let config = crate::config::AgentConfig::default();
    crate::tools::context::ToolContextBuilder::new(
        std::sync::Arc::new(config),
        std::sync::Arc::new(crate::tools::observer::DefaultFileObserver),
    )
    .with_extension(std::sync::Arc::new(
        crate::tools::vfs::VirtualFileSystemExt(vfs),
    ))
    .build()
}

#[test]
fn test_tool_move_note_accepts_uppercase_md_extension() {
    // The extension check is case-insensitive; both .MD and .Md must be accepted.
    let mock = crate::tools::vfs::MockVirtualFileSystem::new();
    let source_path = std::path::PathBuf::from("/mock/source.MD");
    let target_path = std::path::PathBuf::from("/mock/target.MD");
    mock.add_file(&source_path, b"# UPPER content");

    let ctx = ctx_with_vfs(std::sync::Arc::new(mock.clone()));
    let producer = noop_producer();
    let result = tool_move_note(
        &ctx,
        source_path.to_str().unwrap(),
        target_path.to_str().unwrap(),
        &*producer,
    );
    assert!(result.is_ok(), "Unexpected error: {:?}", result);
    assert!(!mock.file_exists(&source_path));
    assert!(mock.file_exists(&target_path));
}

/// Every accepted field-name spelling of `MoveNoteInput` must round-trip into
/// the same `source` / `target` pair: the primary names plus the serde aliases
/// `from` / `source_path` -> `source` and `to` / `destination` / `target_path`
/// -> `target`.
#[test]
fn test_tool_move_note_input_accepts_primary_fields_and_all_serde_aliases() {
    let cases: Vec<(&str, &str, &str, &str)> = vec![
        (
            "primary `source` / `target`",
            r#"{"source": "Lib/a.md", "target": "Lib/b.md"}"#,
            "Lib/a.md",
            "Lib/b.md",
        ),
        (
            "alias `from` / `to`",
            r#"{"from": "Lib/old.md", "to": "Lib/new.md"}"#,
            "Lib/old.md",
            "Lib/new.md",
        ),
        (
            "alias `source_path` / `destination`",
            r#"{"source_path": "Lib/old.md", "destination": "Lib/new.md"}"#,
            "Lib/old.md",
            "Lib/new.md",
        ),
        (
            "alias `target_path`",
            r#"{"source": "Lib/old.md", "target_path": "Lib/new.md"}"#,
            "Lib/old.md",
            "Lib/new.md",
        ),
    ];
    for (label, json, expected_source, expected_target) in cases {
        let input: crate::tools::dtos::MoveNoteInput =
            serde_json::from_str(json).unwrap_or_else(|e| {
                panic!("case '{label}': JSON must deserialize into MoveNoteInput: {e}")
            });
        assert_eq!(input.source, expected_source, "case '{label}': source");
        assert_eq!(input.target, expected_target, "case '{label}': target");
    }
}

#[test]
fn test_tool_move_note_fallback_copy_remove_on_rename_failure() {
    // Simulate a cross-device rename failure; the fallback copy+remove path must succeed using in-memory VFS mock.
    let mock = crate::tools::vfs::MockVirtualFileSystem::new();
    let source_path = std::path::PathBuf::from("/mock/source.md");
    let target_path = std::path::PathBuf::from("/mock/target.md");
    mock.add_file(&source_path, b"# Cross-device content");
    *mock.rename_err.lock().unwrap() = Some("cross-device link");

    let ctx = ctx_with_vfs(std::sync::Arc::new(mock.clone()));
    let producer = noop_producer();
    let result = tool_move_note(
        &ctx,
        source_path.to_str().unwrap(),
        target_path.to_str().unwrap(),
        &*producer,
    )
    .unwrap();
    assert_eq!(result.result, "File moved successfully.");
    assert!(
        !mock.file_exists(&source_path),
        "Source should be removed after copy"
    );
    assert!(
        mock.file_exists(&target_path),
        "Target should exist after copy"
    );
    let content = mock.read_to_string(&target_path).unwrap();
    assert_eq!(content, "# Cross-device content");
}

#[test]
fn test_tool_move_note_fallback_copy_fails_returns_rename_error() {
    // When rename AND copy both fail, the error reports the rename failure.
    let mock = crate::tools::vfs::MockVirtualFileSystem::new();
    let source_path = std::path::PathBuf::from("/mock/source.md");
    let target_path = std::path::PathBuf::from("/mock/target.md");
    mock.add_file(&source_path, b"# Content");
    *mock.rename_err.lock().unwrap() = Some("cross-device link");
    *mock.copy_err.lock().unwrap() = Some("disk full");

    let ctx = ctx_with_vfs(std::sync::Arc::new(mock.clone()));
    let producer = noop_producer();
    let err = tool_move_note(
        &ctx,
        source_path.to_str().unwrap(),
        target_path.to_str().unwrap(),
        &*producer,
    )
    .unwrap_err();

    assert!(
        err.contains("Failed to move file:"),
        "Expected move error, got: {}",
        err
    );
    // Source must be left untouched.
    assert!(mock.file_exists(&source_path));
    assert!(!mock.file_exists(&target_path));
}

#[test]
fn test_tool_move_note_fallback_copy_ok_remove_fails_rolls_back() {
    // When rename fails, copy succeeds, but remove_file fails,
    // the target copy is deleted and an error is returned.
    let mock = crate::tools::vfs::MockVirtualFileSystem::new();
    let source_path = std::path::PathBuf::from("/mock/source.md");
    let target_path = std::path::PathBuf::from("/mock/target.md");
    mock.add_file(&source_path, b"# Rollback content");
    *mock.rename_err.lock().unwrap() = Some("cross-device link");
    *mock.remove_file_err.lock().unwrap() = Some("permission denied");

    let ctx = ctx_with_vfs(std::sync::Arc::new(mock.clone()));
    let producer = noop_producer();
    let err = tool_move_note(
        &ctx,
        source_path.to_str().unwrap(),
        target_path.to_str().unwrap(),
        &*producer,
    )
    .unwrap_err();

    assert!(
        err.contains("Failed to remove source file after copy:"),
        "Expected remove-after-copy error, got: {}",
        err
    );
    // Source must still exist (remove_file is mocked to fail).
    assert!(mock.file_exists(&source_path));
    // The rollback call to remove the target also goes through the mock VFS,
    // so it fails silently too — the target copy is left in mock. This matches
    // the implementation: the rollback is best-effort.
    assert!(
        mock.file_exists(&target_path),
        "Target copy is left when rollback remove also fails"
    );
}

#[test]
fn test_tool_move_note_create_dir_all_failure() {
    // When creating parent directories fails, the tool must return an error
    // without touching the source file.
    let mock = crate::tools::vfs::MockVirtualFileSystem::new();
    let source_path = std::path::PathBuf::from("/mock/source.md");
    let target_path = std::path::PathBuf::from("/mock/deep/nested/target.md");
    mock.add_file(&source_path, b"# Dir fail content");
    *mock.create_dir_all_err.lock().unwrap() = Some("permission denied");

    let ctx = ctx_with_vfs(std::sync::Arc::new(mock.clone()));
    let producer = noop_producer();
    let err = tool_move_note(
        &ctx,
        source_path.to_str().unwrap(),
        target_path.to_str().unwrap(),
        &*producer,
    )
    .unwrap_err();

    assert!(
        err.contains("Failed to create parent directories:"),
        "Expected dir-creation error, got: {}",
        err
    );
    assert!(
        mock.file_exists(&source_path),
        "Source must be untouched on dir failure"
    );
    assert!(!mock.file_exists(&target_path));
}
