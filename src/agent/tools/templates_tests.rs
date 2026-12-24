//! Unit tests for the `get_template` tool implementation.

use super::*;
use crate::config::{AgentConfigBuilder, ContentLibrary};
use crate::tools::context::ToolContextBuilder;
use crate::tools::observer::DefaultFileObserver;
use crate::tools::vfs::{
    MockVirtualFileSystem, VfsDirEntry, VfsMetadata, VirtualFileSystem, VirtualFileSystemExt,
};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const SYS_ROOT: &str = "/virtual/system";

fn sys_library(name: &str, root: &str) -> ContentLibrary {
    ContentLibrary {
        name: name.to_string(),
        root_folder: root.to_string(),
        kind: "text".to_string(),
        readonly: false,
        priority: 0,
    }
}

fn build_ctx(
    sys_name: Option<&str>,
    libraries: Vec<ContentLibrary>,
    vfs: Arc<dyn VirtualFileSystem>,
) -> ToolContext {
    let config = AgentConfigBuilder::new()
        .with_system_library_name(sys_name.map(ToOwned::to_owned))
        .with_content_libraries(libraries)
        .build();
    ToolContextBuilder::new(Arc::new(config), Arc::new(DefaultFileObserver))
        .with_extension(Arc::new(VirtualFileSystemExt(vfs)))
        .build()
}

fn make_ctx_with_mock(
    sys_name: Option<&str>,
    files: &[(&str, &str)],
) -> (ToolContext, Arc<MockVirtualFileSystem>) {
    let display_name = sys_name.unwrap_or("System");
    let libs = vec![sys_library(display_name, SYS_ROOT)];
    let mock = Arc::new(MockVirtualFileSystem::with_libraries(libs.clone()));
    mock.add_dir(Path::new(SYS_ROOT).join(TEMPLATES_DIR_NAME));
    for (filename, content) in files {
        mock.add_file(
            Path::new(SYS_ROOT).join(TEMPLATES_DIR_NAME).join(filename),
            content.as_bytes(),
        );
    }
    let ctx = build_ctx(sys_name, libs, mock.clone());
    (ctx, mock)
}

/// Wrapper VFS that injects `read_dir` and/or `read_to_string` failures.
struct FailingVfs {
    inner: Arc<MockVirtualFileSystem>,
    fail_read_dir: bool,
    fail_read_paths: Vec<PathBuf>,
}

impl VirtualFileSystem for FailingVfs {
    fn resolve_virtual_path(
        &self,
        vpath: &str,
        allow_write: bool,
    ) -> Result<Option<crate::vfs::ResolvedVirtualPath>, String> {
        self.inner.resolve_virtual_path(vpath, allow_write)
    }

    fn resolve_writable(&self, vpath: &str) -> Result<PathBuf, String> {
        self.inner.resolve_writable(vpath)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        if self.fail_read_paths.iter().any(|p| p == path) {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "boom"));
        }
        self.inner.read_to_string(path)
    }

    fn write(&self, path: &Path, content: &[u8]) -> io::Result<()> {
        self.inner.write(path, content)
    }

    fn append(&self, path: &Path, content: &[u8]) -> io::Result<()> {
        self.inner.append(path, content)
    }

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        self.inner.create_dir_all(path)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<VfsDirEntry>> {
        if self.fail_read_dir {
            return Err(io::Error::new(io::ErrorKind::NotFound, "missing dir"));
        }
        self.inner.read_dir(path)
    }

    fn metadata(&self, path: &Path) -> io::Result<VfsMetadata> {
        self.inner.metadata(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.inner.rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }

    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64> {
        self.inner.copy(from, to)
    }
}

#[test]
fn exact_stem_match_strips_front_matter_and_returns_metadata() {
    let raw = "---\ntitle: \"  Trip Planning  \"\nsummary: \"  Plan a complete trip.  \"\ntags: [travel]\n---\n\n# Overview\nGoals here.";
    let (ctx, _vfs) = make_ctx_with_mock(None, &[("TripPlanning.md", raw)]);

    let res = tool_get_template(&ctx, "TripPlanning").expect("expected match");
    assert_eq!(res.name, "TripPlanning");
    assert_eq!(res.path, "System/Templates/TripPlanning.md");
    assert_eq!(res.title.as_deref(), Some("Trip Planning"));
    assert_eq!(res.summary.as_deref(), Some("Plan a complete trip."));
    assert_eq!(res.content, "# Overview\nGoals here.");
}

#[test]
fn exact_filename_match_succeeds() {
    let (ctx, _vfs) = make_ctx_with_mock(None, &[("TripPlanning.md", "# Body")]);

    let res = tool_get_template(&ctx, "TripPlanning.md").expect("expected match");
    assert_eq!(res.name, "TripPlanning");
    assert_eq!(res.path, "System/Templates/TripPlanning.md");
    assert_eq!(res.content, "# Body");
}

#[test]
fn case_insensitive_stem_and_filename_match() {
    let (ctx, _vfs) = make_ctx_with_mock(None, &[("TripPlanning.md", "# Body")]);

    assert_eq!(
        tool_get_template(&ctx, "tripplanning").unwrap().name,
        "TripPlanning"
    );
    assert_eq!(
        tool_get_template(&ctx, "TRIPPLANNING.MD").unwrap().name,
        "TripPlanning"
    );
    assert_eq!(
        tool_get_template(&ctx, "tripplanning.markdown")
            .unwrap()
            .name,
        "TripPlanning"
    );
}

#[test]
fn markdown_extension_supported_case_insensitively() {
    let (ctx, _vfs) = make_ctx_with_mock(
        None,
        &[
            ("Alpha.markdown", "# Alpha"),
            ("Beta.MD", "# Beta"),
            ("Gamma.MARKDOWN", "# Gamma"),
        ],
    );

    let alpha = tool_get_template(&ctx, "Alpha").unwrap();
    assert_eq!(alpha.path, "System/Templates/Alpha.markdown");
    assert_eq!(tool_get_template(&ctx, "beta").unwrap().name, "Beta");
    assert_eq!(tool_get_template(&ctx, "gamma").unwrap().name, "Gamma");
}

#[test]
fn yaml_title_match_is_case_insensitive() {
    let raw = "---\ntitle: Product Comparison Guide\nsummary: Compare options.\n---\n# Matrix";
    let (ctx, _vfs) = make_ctx_with_mock(None, &[("ProductResearch.md", raw)]);

    let res = tool_get_template(&ctx, "  product comparison guide  ").unwrap();
    assert_eq!(res.name, "ProductResearch");
    assert_eq!(res.path, "System/Templates/ProductResearch.md");
    assert_eq!(res.title.as_deref(), Some("Product Comparison Guide"));
    assert_eq!(res.summary.as_deref(), Some("Compare options."));
    assert_eq!(res.content, "# Matrix");
}

#[test]
fn exact_stem_wins_before_yaml_title_match() {
    let (ctx, _vfs) = make_ctx_with_mock(
        None,
        &[
            ("Alpha.md", "---\ntitle: Beta\n---\n# Alpha body"),
            ("Beta.md", "# Beta body"),
        ],
    );

    let res = tool_get_template(&ctx, "Beta").unwrap();
    assert_eq!(res.name, "Beta");
    assert_eq!(res.content, "# Beta body");
}

#[test]
fn template_without_front_matter_returns_full_body_and_none_meta() {
    let body = "  # Raw Template\n\nNo YAML here.";
    let (ctx, _vfs) = make_ctx_with_mock(None, &[("Plain.md", body)]);

    let res = tool_get_template(&ctx, "Plain").unwrap();
    assert!(res.title.is_none());
    assert!(res.summary.is_none());
    assert_eq!(res.content, body);
}

#[test]
fn blank_front_matter_fields_become_none() {
    let raw = "---\ntitle: \"   \"\nsummary: \"\"\n---\nBody text";
    let (ctx, _vfs) = make_ctx_with_mock(None, &[("BlankMeta.md", raw)]);

    let res = tool_get_template(&ctx, "BlankMeta").unwrap();
    assert!(res.title.is_none());
    assert!(res.summary.is_none());
    assert_eq!(res.content, "Body text");
}

#[test]
fn custom_system_library_name_is_used() {
    let (ctx, _vfs) = make_ctx_with_mock(Some("MySystem"), &[("TripPlanning.md", "# Plan")]);

    let res = tool_get_template(&ctx, "TripPlanning").unwrap();
    assert_eq!(res.path, "MySystem/Templates/TripPlanning.md");
}

#[test]
fn invalid_template_names_are_rejected() {
    let (ctx, _vfs) = make_ctx_with_mock(None, &[("TripPlanning.md", "# Plan")]);

    for bad in [
        "",
        "   ",
        "..",
        "../TripPlanning",
        "a..b",
        "Templates/TripPlanning",
        "Templates\\TripPlanning",
        ".keep",
        ".hidden.md",
        "Trip\0Planning",
    ] {
        let err = tool_get_template(&ctx, bad).expect_err(&format!("expected error for {bad:?}"));
        assert!(!err.is_empty(), "error should be non-empty for {bad:?}");
    }
}

#[test]
fn missing_system_library_returns_error() {
    let mock = Arc::new(MockVirtualFileSystem::new());
    let ctx = build_ctx(None, vec![sys_library("Notes", "/virtual/notes")], mock);

    let err = tool_get_template(&ctx, "TripPlanning").unwrap_err();
    assert!(
        err.contains("System") && err.contains("not configured"),
        "got: {err}"
    );
}

#[test]
fn missing_templates_directory_error_is_clear() {
    let libs = vec![sys_library("System", SYS_ROOT)];
    let inner = Arc::new(MockVirtualFileSystem::with_libraries(libs.clone()));
    let failing = Arc::new(FailingVfs {
        inner,
        fail_read_dir: true,
        fail_read_paths: vec![],
    });
    let ctx = build_ctx(None, libs, failing);

    let err = tool_get_template(&ctx, "TripPlanning").unwrap_err();
    assert!(err.contains("No templates directory"), "got: {err}");
    assert!(err.contains("System/Templates"), "got: {err}");
}

#[test]
fn empty_templates_directory_reports_none_found() {
    let (ctx, _vfs) = make_ctx_with_mock(None, &[]);

    let err = tool_get_template(&ctx, "TripPlanning").unwrap_err();
    assert!(err.contains("No templates were found"), "got: {err}");
}

#[test]
fn miss_lists_available_templates_sorted_case_insensitively() {
    let (ctx, _vfs) = make_ctx_with_mock(
        None,
        &[
            ("zeta.md", "# Zeta"),
            ("Alpha.md", "# Alpha"),
            ("middle.markdown", "# Middle"),
        ],
    );

    let err = tool_get_template(&ctx, "DoesNotExist").unwrap_err();
    assert!(
        err.contains("Available templates: Alpha, middle, zeta."),
        "got: {err}"
    );
}

#[test]
fn dotfiles_non_markdown_and_subdirectories_are_ignored() {
    let (ctx, vfs) = make_ctx_with_mock(
        None,
        &[
            (".keep", ""),
            (".secret.md", "# Secret"),
            ("notes.txt", "not markdown"),
            ("Good.md", "# Good"),
        ],
    );
    vfs.add_file(
        Path::new(SYS_ROOT)
            .join(TEMPLATES_DIR_NAME)
            .join("subdir")
            .join("Nested.md"),
        b"# Nested",
    );

    assert!(tool_get_template(&ctx, "notes").is_err());
    assert!(tool_get_template(&ctx, "Nested").is_err());
    let err = tool_get_template(&ctx, "Missing").unwrap_err();
    assert!(err.contains("Available templates: Good."), "got: {err}");
}

#[test]
fn vfs_read_error_on_matched_file_returns_error() {
    let libs = vec![sys_library("System", SYS_ROOT)];
    let inner = Arc::new(MockVirtualFileSystem::with_libraries(libs.clone()));
    let bad_path = Path::new(SYS_ROOT)
        .join(TEMPLATES_DIR_NAME)
        .join("Broken.md");
    inner.add_file(&bad_path, b"# Broken");
    let failing = Arc::new(FailingVfs {
        inner,
        fail_read_dir: false,
        fail_read_paths: vec![bad_path],
    });
    let ctx = build_ctx(None, libs, failing);

    let err = tool_get_template(&ctx, "Broken").unwrap_err();
    assert!(
        err.contains("Failed to read template 'Broken'"),
        "got: {err}"
    );
    assert!(err.contains("System/Templates/Broken.md"), "got: {err}");
}

#[test]
fn vfs_read_error_during_title_scan_falls_through_cleanly() {
    let libs = vec![sys_library("System", SYS_ROOT)];
    let inner = Arc::new(MockVirtualFileSystem::with_libraries(libs.clone()));
    let bad_path = Path::new(SYS_ROOT)
        .join(TEMPLATES_DIR_NAME)
        .join("Alpha.md");
    let good_path = Path::new(SYS_ROOT).join(TEMPLATES_DIR_NAME).join("Beta.md");
    inner.add_file(&bad_path, b"---\ntitle: Unreadable\n---\nBody");
    inner.add_file(&good_path, b"---\ntitle: Match Me\n---\n# Found");
    let failing = Arc::new(FailingVfs {
        inner,
        fail_read_dir: false,
        fail_read_paths: vec![bad_path],
    });
    let ctx = build_ctx(None, libs, failing);

    let res = tool_get_template(&ctx, "match me").unwrap();
    assert_eq!(res.name, "Beta");
    assert_eq!(res.content, "# Found");
}
