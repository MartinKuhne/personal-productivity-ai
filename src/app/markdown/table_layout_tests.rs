use super::*;
use crate::markdown::table_width::CellTokens;

struct MockMeasurer {
    char_width: f32,
    space_width: f32,
    line_height: f32,
}

impl TextMeasurer for MockMeasurer {
    fn measure_cell(&self, cell: &[InlineElem]) -> (f32, f32, CellTokens) {
        let mut text = String::new();
        for elem in cell {
            if let InlineElem::Text(t, _) = elem {
                text.push_str(t);
            }
        }

        if text.is_empty() {
            return (
                0.0,
                0.0,
                CellTokens {
                    token_widths: vec![],
                },
            );
        }

        let max_w = (text.chars().count() as f32) * self.char_width;
        let tokens: Vec<&str> = text.split_whitespace().collect();
        let mut min_w = 0.0_f32;
        let mut token_widths = Vec::new();

        for t in tokens {
            let w = (t.chars().count() as f32) * self.char_width;
            if w > min_w {
                min_w = w;
            }
            token_widths.push(w);
        }

        (max_w, min_w, CellTokens { token_widths })
    }

    fn space_width(&self) -> f32 {
        self.space_width
    }

    fn line_height(&self) -> f32 {
        self.line_height
    }
}

fn text_elem(s: &str) -> InlineElem {
    InlineElem::Text(s.to_string(), Default::default())
}

#[test]
fn test_table_layout_builder_surplus() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    let ast = vec![vec![vec![text_elem("Hello World")], vec![text_elem("Foo")]]];

    let builder = TableLayoutBuilder::new(&measurer, 500.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(10.0, 2.0);
    let layout = builder.build(&ast);

    assert!(!layout.needs_horizontal_scroll);
    assert_eq!(layout.rows[0][0].width, 110.0);
    assert_eq!(layout.rows[0][1].width, 30.0);
    assert_eq!(layout.rows[0][0].height, 20.0);
    assert_eq!(layout.total_width, 140.0 + 10.0);
}

#[test]
fn test_table_layout_builder_deficit_wrapping() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    let ast = vec![vec![
        vec![text_elem("A very long sentence")],
        vec![text_elem("Short")],
    ]];

    let builder = TableLayoutBuilder::new(&measurer, 150.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(10.0, 2.0);
    let layout = builder.build(&ast);

    assert!(!layout.needs_horizontal_scroll);
    assert_eq!(layout.rows[0][0].width, 90.0);
    assert_eq!(layout.rows[0][1].width, 50.0);
    assert_eq!(layout.rows[0][0].height, 60.0);
    assert_eq!(layout.total_height, 60.0);
}

#[test]
fn test_table_layout_builder_fallback_horizontal_scroll() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    let ast = vec![vec![
        vec![text_elem("Unbreakable")],
        vec![text_elem("AlsoLong")],
    ]];

    let builder = TableLayoutBuilder::new(&measurer, 100.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(10.0, 2.0);
    let layout = builder.build(&ast);

    assert!(layout.needs_horizontal_scroll);
    assert_eq!(layout.rows[0][0].width, 110.0);
    assert_eq!(layout.rows[0][1].width, 80.0);
}

#[test]
fn test_table_layout_builder_fallback_wraps_multi_word_columns_to_min_content() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    // Col 0: "Unbreakable" -> min=110, max=110
    // Col 1: "short words that should wrap nicely" -> min=60 ("should"/"nicely"), max=350
    // Available = 150, spacing = 10 -> content_avail = 140 < sum_min (170), so scroll fallback engages.
    let ast = vec![vec![
        vec![text_elem("Unbreakable")],
        vec![text_elem("short words that should wrap nicely")],
    ]];

    let builder = TableLayoutBuilder::new(&measurer, 150.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(10.0, 2.0);
    let layout = builder.build(&ast);

    assert!(layout.needs_horizontal_scroll);
    assert_eq!(
        layout.rows[0][0].width, 110.0,
        "single-token column stays at its unbreakable token width"
    );
    assert_eq!(
        layout.rows[0][1].width, 60.0,
        "multi-word prose column must wrap down to min_content instead of expanding to unwrapped max_w"
    );
    assert!(
        layout.rows[0][1].height > 20.0,
        "wrapped prose cell must span multiple lines, got height {}",
        layout.rows[0][1].height
    );
}

#[test]
fn test_table_layout_builder_empty_ast_returns_empty() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    let builder = TableLayoutBuilder::new(&measurer, 500.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(10.0, 2.0);
    let layout = builder.build(&[]);

    assert!(layout.rows.is_empty());
    assert_eq!(layout.total_width, 0.0);
    assert_eq!(layout.total_height, 0.0);
    assert!(!layout.needs_horizontal_scroll);
}

#[test]
fn test_table_layout_builder_ragged_rows_uses_max_columns() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    // First row has 2 columns, second row has 1 column.
    let ast = vec![
        vec![vec![text_elem("A")], vec![text_elem("B")]],
        vec![vec![text_elem("C")]],
    ];

    let builder = TableLayoutBuilder::new(&measurer, 500.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(10.0, 2.0);
    let layout = builder.build(&ast);

    assert_eq!(layout.rows.len(), 2);
    assert_eq!(layout.rows[0].len(), 2);
    assert_eq!(layout.rows[1].len(), 1);
}

#[test]
fn test_table_layout_builder_zero_width_cell_clamped_to_one() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    // An empty cell measures (0.0, 0.0) and must be clamped to a width of 1.0
    // (plus horizontal padding) so it is still visible.
    let ast = vec![vec![vec![], vec![text_elem("X")]]];

    let builder = TableLayoutBuilder::new(&measurer, 500.0, DeficitStrategy::ProportionalToSlack)
        .with_padding(4.0, 0.0)
        .with_spacing(10.0, 2.0);
    let layout = builder.build(&ast);

    assert_eq!(layout.rows[0][0].width, 1.0 + 4.0);
    assert_eq!(layout.rows[0][1].width, 10.0 + 4.0);
    assert_eq!(layout.total_width, (1.0 + 4.0) + (10.0 + 4.0) + 10.0);
}

#[test]
fn test_table_layout_builder_negative_available_width_clamps_to_zero() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    let ast = vec![vec![vec![text_elem("Foo")]]];

    let builder = TableLayoutBuilder::new(&measurer, -100.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(10.0, 2.0);
    let layout = builder.build(&ast);

    // content_avail is clamped to >= 0.0, which is below the column min width,
    // so the layout falls back to min-content widths and signals scroll.
    assert!(layout.needs_horizontal_scroll);
    assert_eq!(layout.rows.len(), 1);
    assert_eq!(layout.rows[0][0].width, 30.0);
}

#[test]
fn test_table_layout_builder_zero_spacing_no_padding_between_columns() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };

    let ast = vec![vec![vec![text_elem("A")], vec![text_elem("B")]]];

    let builder = TableLayoutBuilder::new(&measurer, 500.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(0.0, 0.0);
    let layout = builder.build(&ast);

    assert_eq!(layout.total_width, 10.0 + 10.0);
    assert_eq!(layout.rows[0][0].height, 20.0);
    assert_eq!(layout.total_height, 20.0);
}

#[test]
fn test_table_layout_builder_measures_each_cell_only_once() {
    use std::cell::Cell;

    struct CountingMeasurer {
        inner: MockMeasurer,
        calls: Cell<usize>,
    }

    impl TextMeasurer for CountingMeasurer {
        fn measure_cell(&self, cell: &[InlineElem]) -> (f32, f32, CellTokens) {
            self.calls.set(self.calls.get() + 1);
            self.inner.measure_cell(cell)
        }
        fn space_width(&self) -> f32 {
            self.inner.space_width()
        }
        fn line_height(&self) -> f32 {
            self.inner.line_height()
        }
    }

    let measurer = CountingMeasurer {
        inner: MockMeasurer {
            char_width: 10.0,
            space_width: 10.0,
            line_height: 20.0,
        },
        calls: Cell::new(0),
    };

    // 3 rows with 2 + 2 + 1 = 5 cells (includes a ragged row).
    let ast = vec![
        vec![vec![text_elem("Header A")], vec![text_elem("Header B")]],
        vec![
            vec![text_elem("short cell")],
            vec![text_elem("longer multi word cell")],
        ],
        vec![vec![text_elem("only one col")]],
    ];

    let layout = TableLayoutBuilder::new(&measurer, 200.0, DeficitStrategy::ProportionalToSlack)
        .with_spacing(10.0, 2.0)
        .build(&ast);

    assert_eq!(layout.rows.len(), 3);
    assert_eq!(
        measurer.calls.get(),
        5,
        "each of the 5 AST cells must be measured exactly once, not twice"
    );
}

#[test]
fn test_table_layout_hybrid_matches_full_breakpoints_with_and_without_padding() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 5.0,
        line_height: 18.0,
    };
    let ast = vec![
        vec![
            vec![text_elem("alpha beta gamma delta")],
            vec![text_elem("one two")],
            vec![text_elem("short")],
        ],
        vec![
            vec![text_elem("epsilon zeta eta")],
            vec![text_elem("three four five")],
            vec![text_elem("x")],
        ],
    ];

    for padding_h in [0.0, 8.0] {
        for avail in [120.0, 220.0, 320.0, 900.0] {
            let layout = TableLayoutBuilder::new(
                &measurer,
                avail,
                DeficitStrategy::HybridMinPenaltyWaterFill,
            )
            .with_padding(padding_h, 2.0)
            .with_spacing(10.0, 2.0)
            .build(&ast);

            // Recompute expected widths using full `compute_column_breakpoints`.
            let n_cols = 3;
            let mut max_w = vec![0.0_f32; n_cols];
            let mut min_w = vec![0.0_f32; n_cols];
            let mut per_col: Vec<Vec<CellTokens>> = vec![Vec::new(); n_cols];
            for row in &ast {
                for (j, cell) in row.iter().enumerate() {
                    let (mx, mn, tok) = measurer.measure_cell(cell);
                    max_w[j] = max_w[j].max(mx);
                    min_w[j] = min_w[j].max(mn);
                    per_col[j].push(tok);
                }
            }
            for w in &mut max_w {
                *w = w.max(1.0) + padding_h;
            }
            for w in &mut min_w {
                *w = w.max(1.0) + padding_h;
            }
            let full_bps: Vec<_> = per_col
                .iter()
                .map(|c| compute_column_breakpoints(c, measurer.space_width()))
                .collect();
            let content_avail = (avail - 2.0 * 10.0).max(0.0);
            let expected = ftwa(
                &max_w,
                &min_w,
                &full_bps,
                content_avail,
                DeficitStrategy::HybridMinPenaltyWaterFill,
            );

            assert_eq!(
                layout.needs_horizontal_scroll,
                expected.needs_horizontal_scroll
            );
            for (j, &ew) in expected.widths.iter().enumerate() {
                assert!(
                    (layout.rows[0][j].width - ew).abs() < 1e-4,
                    "padding_h={padding_h} avail={avail} col={j}: got={} expected={ew}",
                    layout.rows[0][j].width
                );
            }
        }
    }
}

#[test]
fn test_table_layout_waterfill_ratio_skips_breakpoints_and_solves() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 10.0,
        line_height: 20.0,
    };
    let ast = vec![vec![
        vec![text_elem("one two three four")],
        vec![text_elem("five six")],
    ]];
    let layout = TableLayoutBuilder::new(&measurer, 180.0, DeficitStrategy::WaterFillRatio)
        .with_spacing(10.0, 2.0)
        .build(&ast);
    assert!(!layout.needs_horizontal_scroll);
    assert!((layout.total_width - 180.0).abs() < 1e-2);
}

#[test]
fn test_table_layout_all_five_strategies_on_unicode_and_emoji_table() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 6.0,
        line_height: 20.0,
    };
    let ast = vec![
        vec![vec![text_elem("日本語")], vec![text_elem("Status 🚀")]],
        vec![
            vec![text_elem("longer prose cell with multiple tokens")],
            vec![text_elem("OK 🎉")],
        ],
    ];
    let strategies = [
        DeficitStrategy::ProportionalToSlack,
        DeficitStrategy::BreakpointWaterFill,
        DeficitStrategy::WaterFillRatio,
        DeficitStrategy::LagrangePenalty,
        DeficitStrategy::HybridMinPenaltyWaterFill,
    ];
    for strategy in strategies {
        let layout = TableLayoutBuilder::new(&measurer, 260.0, strategy)
            .with_spacing(10.0, 2.0)
            .build(&ast);
        assert!(!layout.needs_horizontal_scroll, "strategy={strategy:?}");
        assert!(
            (layout.total_width - 260.0).abs() < 1e-2,
            "strategy={strategy:?} total_width={}",
            layout.total_width
        );
        assert!(layout.total_height >= 40.0, "strategy={strategy:?}");
    }
}

#[test]
fn test_table_layout_empty_rows_and_single_column_exact_fit() {
    let measurer = MockMeasurer {
        char_width: 10.0,
        space_width: 5.0,
        line_height: 18.0,
    };
    let empty_rows: Vec<Vec<Vec<InlineElem>>> = vec![vec![], vec![]];
    let empty_layout =
        TableLayoutBuilder::new(&measurer, 300.0, DeficitStrategy::HybridMinPenaltyWaterFill)
            .build(&empty_rows);
    assert!(empty_layout.rows.is_empty());
    assert_eq!(empty_layout.total_width, 0.0);

    let one_col = vec![vec![vec![text_elem("exact")]]];
    let exact =
        TableLayoutBuilder::new(&measurer, 50.0, DeficitStrategy::HybridMinPenaltyWaterFill)
            .with_spacing(10.0, 2.0)
            .build(&one_col);
    assert!(!exact.needs_horizontal_scroll);
    assert_eq!(exact.rows[0][0].width, 50.0);
    assert_eq!(exact.total_width, 50.0);
}
