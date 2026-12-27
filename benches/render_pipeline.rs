//! Criterion benchmarks for FastMD's Markdown rendering and editing pipeline.
//!
//! Covers the five hot paths behind interactive rendering performance:
//! - `parse_markdown_to_events` (1k-line doc, 10k-line doc, delimiter-heavy paragraph)
//! - `TableLayoutBuilder::build` + `compute_column_breakpoints` (20/60-token cells, 50/200 rows)
//! - `fira_sans_width` / `measure_fira_sans_batch` (cold unique, warm cache, batch)
//! - `DocumentRenderCache::refresh_with_doc` (cold load, width resize sweep, active-match sweep)
//! - `EditorViewModel::apply_action` (single char insert on 1k-line and 5k-line docs)
//!
//! # Running
//!
//! Local: `cargo bench --bench render_pipeline`
//! Quick: `cargo bench --bench render_pipeline -- --quick`

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use fastmd::markdown::{
    CellTokens, DeficitStrategy, Document, InlineElem, TableLayoutBuilder, TextStyle,
    compute_column_breakpoints, parse_markdown_to_events,
};
use fastmd::ui_iced::editor::EditorViewModel;
use fastmd::ui_iced::render::{DocumentRenderCache, RenderContext};
use fastmd::ui_iced::table_width::{
    IcedTextMeasurer, TextMetrics, fira_sans_width, measure_fira_sans_batch,
};
use iced::Font;
use iced::widget::text_editor::{Action, Edit};
use std::fmt::Write as _;
use std::hint::black_box;
use std::sync::Arc;

/// Generate a realistic Markdown document with roughly `target_lines` lines,
/// mixing headings, prose with search keywords, task lists, code blocks, and tables.
fn generate_markdown_doc(target_lines: usize) -> String {
    let mut out = String::with_capacity(target_lines * 48);
    let mut lines = 0usize;
    let mut section = 0usize;

    while lines < target_lines {
        section += 1;
        let _ = writeln!(out, "## Section {section}: Pipeline Overview\n");
        let _ = writeln!(
            out,
            "This paragraph describes the **rendering** *pipeline* with `benchmark` keyword occurrences and a [reference](https://example.com/{section}).\n"
        );
        let _ = writeln!(out, "- [x] Parse markdown events for section {section}");
        let _ = writeln!(out, "- [ ] Measure table columns for section {section}\n");
        let _ = writeln!(
            out,
            "```rust\nlet section = {section};\nprintln!(\"{{section}}\");\n```\n"
        );
        let _ = writeln!(out, "| Column A | Column B | Column C |");
        let _ = writeln!(out, "| --- | --- | --- |");
        let _ = writeln!(
            out,
            "| item-{section}-a | longer value describing benchmark case {section} | `code_{section}` |\n"
        );
        lines += 16;
    }

    out
}

/// Generate a single paragraph dense with CommonMark inline delimiters.
fn generate_delimiter_heavy_paragraph(repeat: usize) -> String {
    let mut out = String::with_capacity(repeat * 64);
    for i in 0..repeat {
        if i > 0 {
            out.push(' ');
        }
        let _ = write!(
            out,
            "*em_{i}* **strong_{i}** _u_{i}_ `code_{i}` ~~strike_{i}~~ [link_{i}](https://example.com/{i}) *unmatched"
        );
    }
    out
}

/// Build a synthetic table AST with `rows` rows, 4 columns, and `tokens_per_cell` words per cell.
fn build_table_ast(rows: usize, cols: usize, tokens_per_cell: usize) -> Vec<Vec<Vec<InlineElem>>> {
    let mut ast = Vec::with_capacity(rows);
    for r in 0..rows {
        let mut row = Vec::with_capacity(cols);
        for c in 0..cols {
            let mut text = String::with_capacity(tokens_per_cell * 7);
            for t in 0..tokens_per_cell {
                if t > 0 {
                    text.push(' ');
                }
                let _ = write!(text, "w{r}_{c}_{t}");
            }
            row.push(vec![InlineElem::Text(text, TextStyle::default())]);
        }
        ast.push(row);
    }
    ast
}

/// Build synthetic `CellTokens` for `compute_column_breakpoints`.
fn build_cell_tokens(rows: usize, tokens_per_cell: usize) -> Vec<CellTokens> {
    (0..rows)
        .map(|r| CellTokens {
            token_widths: (0..tokens_per_cell)
                .map(|t| 18.0 + ((r * 7 + t * 13) % 45) as f32)
                .collect(),
        })
        .collect()
}

fn bench_parse_markdown(c: &mut Criterion) {
    let mut group = c.benchmark_group("render_pipeline_parse_markdown");
    group.sample_size(20);

    let doc_1k = generate_markdown_doc(1_000);
    let doc_10k = generate_markdown_doc(10_000);
    let delim_heavy = generate_delimiter_heavy_paragraph(250);

    for (label, input) in [
        ("doc_1k_lines", doc_1k.as_str()),
        ("doc_10k_lines", doc_10k.as_str()),
        ("delimiter_heavy_paragraph", delim_heavy.as_str()),
    ] {
        group.throughput(Throughput::Bytes(input.len() as u64));
        group.bench_with_input(BenchmarkId::from_parameter(label), input, |b, md| {
            b.iter(|| {
                let events = parse_markdown_to_events(black_box(md));
                black_box(events.len())
            });
        });
    }

    group.finish();
}

fn bench_table_layout_and_breakpoints(c: &mut Criterion) {
    let mut group = c.benchmark_group("render_pipeline_table_layout");
    group.sample_size(15);

    let measurer = IcedTextMeasurer::heuristic(TextMetrics::FASTMD);
    let cases = [(50, 20), (200, 20), (50, 60), (200, 60)];

    for (rows, tokens) in cases {
        let ast = build_table_ast(rows, 4, tokens);
        group.throughput(Throughput::Elements((rows * 4) as u64));
        group.bench_with_input(
            BenchmarkId::new("builder_build", format!("r{rows}_t{tokens}")),
            &ast,
            |b, ast| {
                b.iter(|| {
                    let layout = TableLayoutBuilder::new(
                        &measurer,
                        black_box(900.0),
                        DeficitStrategy::HybridMinPenaltyWaterFill,
                    )
                    .build(black_box(ast));
                    black_box(layout.total_height)
                });
            },
        );

        let cell_tokens = build_cell_tokens(rows, tokens);
        group.throughput(Throughput::Elements(rows as u64));
        group.bench_with_input(
            BenchmarkId::new("compute_column_breakpoints", format!("r{rows}_t{tokens}")),
            &cell_tokens,
            |b, tokens_slice| {
                b.iter(|| {
                    let bps = compute_column_breakpoints(black_box(tokens_slice), black_box(3.8));
                    black_box(bps.len())
                });
            },
        );
    }

    group.finish();
}

fn bench_fira_sans_measurement(c: &mut Criterion) {
    let mut group = c.benchmark_group("render_pipeline_fira_sans");
    group.sample_size(20);

    let font = Font::DEFAULT;
    let size = TextMetrics::FASTMD.body_size;

    let warm_samples: Vec<String> = (0..64)
        .map(|i| format!("warm_token_{i}_measurement"))
        .collect();
    for s in &warm_samples {
        let _ = fira_sans_width(s, font, size);
    }
    let warm_requests: Vec<(&str, Font, f32)> = warm_samples
        .iter()
        .map(|s| (s.as_str(), font, size))
        .collect();

    group.throughput(Throughput::Elements(warm_samples.len() as u64));
    group.bench_function("warm_cache_single", |b| {
        b.iter(|| {
            let mut sum = 0.0_f32;
            for s in &warm_samples {
                sum += fira_sans_width(black_box(s.as_str()), font, size);
            }
            black_box(sum)
        });
    });

    group.bench_function("warm_cache_batch", |b| {
        b.iter(|| {
            let widths = measure_fira_sans_batch(black_box(&warm_requests));
            black_box(widths.len())
        });
    });

    let mut cold_counter = 0_u64;
    group.throughput(Throughput::Elements(1));
    group.bench_function("cold_unique_single", |b| {
        b.iter(|| {
            cold_counter += 1;
            let unique = format!("cold_unique_token_{cold_counter}_shaping");
            black_box(fira_sans_width(black_box(unique.as_str()), font, size))
        });
    });

    let mut batch_counter = 0_u64;
    group.throughput(Throughput::Elements(16));
    group.bench_function("cold_unique_batch_16", |b| {
        b.iter(|| {
            batch_counter += 1;
            let strings: Vec<String> = (0..16)
                .map(|i| format!("cold_batch_{batch_counter}_{i}_glyphs"))
                .collect();
            let requests: Vec<(&str, Font, f32)> =
                strings.iter().map(|s| (s.as_str(), font, size)).collect();
            let widths = measure_fira_sans_batch(black_box(&requests));
            black_box(widths.len())
        });
    });

    group.finish();
}

fn bench_document_render_cache(c: &mut Criterion) {
    let mut group = c.benchmark_group("render_pipeline_document_cache");
    group.sample_size(20);

    let doc_src = generate_markdown_doc(1_000);
    let doc = Arc::new(Document::new(doc_src));
    let ctx_base = RenderContext::new(DeficitStrategy::HybridMinPenaltyWaterFill, None);

    group.bench_function("cold_load_1k_lines", |b| {
        b.iter(|| {
            let mut cache = DocumentRenderCache::default();
            let rebuilt = cache.refresh_with_doc(1, black_box(&doc), None, 900.0, &ctx_base);
            black_box(rebuilt)
        });
    });

    let mut resize_cache = DocumentRenderCache::default();
    let _ = resize_cache.refresh_with_doc(1, &doc, None, 900.0, &ctx_base);
    let widths = [720.0_f32, 840.0, 960.0, 1080.0];
    let mut width_idx = 0usize;
    group.bench_function("width_resize_sweep", |b| {
        b.iter(|| {
            width_idx = (width_idx + 1) % widths.len();
            let rebuilt = resize_cache.refresh_with_doc(
                1,
                black_box(&doc),
                None,
                black_box(widths[width_idx]),
                &ctx_base,
            );
            black_box(rebuilt)
        });
    });

    let mut find_cache = DocumentRenderCache::default();
    let ctx_init = RenderContext::new(DeficitStrategy::HybridMinPenaltyWaterFill, None)
        .with_search("benchmark");
    let _ = find_cache.refresh_with_doc(1, &doc, None, 900.0, &ctx_init);
    let mut active_idx = 0usize;
    group.bench_function("active_match_find_next_sweep", |b| {
        b.iter(|| {
            active_idx = (active_idx + 1) % 32;
            let ctx = RenderContext::new(DeficitStrategy::HybridMinPenaltyWaterFill, None)
                .with_search("benchmark")
                .with_active_match(active_idx);
            let rebuilt = find_cache.refresh_with_doc(1, black_box(&doc), None, 900.0, &ctx);
            black_box(rebuilt)
        });
    });

    group.finish();
}

fn bench_editor_apply_action(c: &mut Criterion) {
    let mut group = c.benchmark_group("render_pipeline_editor_insert");
    group.sample_size(10);

    let doc_1k = generate_markdown_doc(1_000);
    let doc_5k = generate_markdown_doc(5_000);

    for (label, doc) in [("doc_1k_lines", &doc_1k), ("doc_5k_lines", &doc_5k)] {
        group.throughput(Throughput::Bytes(doc.len() as u64));
        group.bench_function(label, |b| {
            b.iter_batched(
                || EditorViewModel::open("bench.md", doc),
                |mut vm| {
                    let kind = vm.apply_action(black_box(Action::Edit(Edit::Insert('x'))));
                    black_box((kind, vm.is_dirty()))
                },
                BatchSize::SmallInput,
            );
        });
    }

    group.finish();
}

criterion_group!(
    benches,
    bench_parse_markdown,
    bench_table_layout_and_breakpoints,
    bench_fira_sans_measurement,
    bench_document_render_cache,
    bench_editor_apply_action,
);
criterion_main!(benches);
