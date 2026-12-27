//! Criterion micro-benchmarks for the Fair Table Width Algorithm (FTWA).
//!
//! Benchmarks the historical baseline (`ProportionalToSlack`) and production
//! default (`HybridMinPenaltyWaterFill`) across surplus (`1.2`), exact-fit
//! (`1.0`), and deficit (`0.8`, `0.5`) viewport regimes from 3 to 1000 columns
//! with realistic populated breakpoint curves (2–4 breakpoints per column) so
//! the deficit solver is exercised at scale instead of hitting early returns.
//!
//! # Running
//!
//! Local: `cargo bench --bench table_width`
//! Quick: `cargo bench --bench table_width -- --quick`

use criterion::{BenchmarkId, Criterion, Throughput, criterion_group, criterion_main};
use fastmd::markdown::{Breakpoint, DeficitStrategy, ftwa};
use std::hint::black_box;

/// The two strategies perf-tracked in the default grid.
const BENCH_STRATEGIES: &[(&str, DeficitStrategy)] = &[
    (
        "v1_proportional_to_slack",
        DeficitStrategy::ProportionalToSlack,
    ),
    (
        "default_hybrid_min_penalty_water_fill",
        DeficitStrategy::HybridMinPenaltyWaterFill,
    ),
];

/// One row in the benchmark regime grid.
struct Regime {
    /// Number of columns (3 to 1000 for scaling coverage).
    n_columns: usize,
    /// Viewport multiplier relative to `sum_max` (`< 1.0` deficit, `1.0` exact, `> 1.0` surplus).
    viewport_factor: f32,
}

const REGIMES: &[Regime] = &[
    // 3 columns (small markdown table).
    Regime {
        n_columns: 3,
        viewport_factor: 1.2,
    },
    Regime {
        n_columns: 3,
        viewport_factor: 1.0,
    },
    Regime {
        n_columns: 3,
        viewport_factor: 0.5,
    },
    // 10 columns (typical markdown table).
    Regime {
        n_columns: 10,
        viewport_factor: 1.2,
    },
    Regime {
        n_columns: 10,
        viewport_factor: 1.0,
    },
    Regime {
        n_columns: 10,
        viewport_factor: 0.8,
    },
    Regime {
        n_columns: 10,
        viewport_factor: 0.5,
    },
    // 100 columns (large multi-section markdown table).
    Regime {
        n_columns: 100,
        viewport_factor: 1.2,
    },
    Regime {
        n_columns: 100,
        viewport_factor: 1.0,
    },
    Regime {
        n_columns: 100,
        viewport_factor: 0.8,
    },
    Regime {
        n_columns: 100,
        viewport_factor: 0.5,
    },
    // 1000 columns (big CSV-as-table worst case).
    Regime {
        n_columns: 1000,
        viewport_factor: 1.2,
    },
    Regime {
        n_columns: 1000,
        viewport_factor: 0.8,
    },
    Regime {
        n_columns: 1000,
        viewport_factor: 0.5,
    },
];

/// Pre-built inputs for a single regime.
struct RegimeInputs {
    max: Vec<f32>,
    min: Vec<f32>,
    breakpoints: Vec<Vec<Breakpoint>>,
    available: f32,
}

/// Build realistic ascending-width, decreasing-extra-line breakpoints in `(min, max)`.
fn build_column_breakpoints(col_idx: usize) -> Vec<Breakpoint> {
    match col_idx % 3 {
        0 => vec![
            Breakpoint {
                width: 40.0,
                extra_lines: 2,
            },
            Breakpoint {
                width: 72.0,
                extra_lines: 1,
            },
        ],
        1 => vec![
            Breakpoint {
                width: 32.0,
                extra_lines: 3,
            },
            Breakpoint {
                width: 55.0,
                extra_lines: 2,
            },
            Breakpoint {
                width: 80.0,
                extra_lines: 1,
            },
        ],
        _ => vec![
            Breakpoint {
                width: 28.0,
                extra_lines: 4,
            },
            Breakpoint {
                width: 44.0,
                extra_lines: 3,
            },
            Breakpoint {
                width: 62.0,
                extra_lines: 2,
            },
            Breakpoint {
                width: 84.0,
                extra_lines: 1,
            },
        ],
    }
}

fn build_inputs(n: usize, viewport_factor: f32) -> RegimeInputs {
    let max: Vec<f32> = (0..n).map(|_| 100.0).collect();
    let min: Vec<f32> = (0..n).map(|_| 20.0).collect();
    let sum_max: f32 = 100.0 * n as f32;
    let available = sum_max * viewport_factor;
    let breakpoints: Vec<Vec<Breakpoint>> = (0..n).map(build_column_breakpoints).collect();
    RegimeInputs {
        max,
        min,
        breakpoints,
        available,
    }
}

fn bench_table_width(c: &mut Criterion) {
    let mut group = c.benchmark_group("table_width_ftwa");
    group.sample_size(20);

    for regime in REGIMES {
        let inputs = build_inputs(regime.n_columns, regime.viewport_factor);
        let n = inputs.max.len();

        for (strategy_label, strategy) in BENCH_STRATEGIES {
            group.throughput(Throughput::Elements(n as u64));
            group.bench_with_input(
                BenchmarkId::from_parameter(format!(
                    "n{}_v{}_{}",
                    n,
                    (regime.viewport_factor * 100.0) as u32,
                    strategy_label
                )),
                &inputs,
                |b, inputs| {
                    b.iter(|| {
                        let d = ftwa(
                            black_box(&inputs.max),
                            black_box(&inputs.min),
                            black_box(&inputs.breakpoints),
                            black_box(inputs.available),
                            black_box(*strategy),
                        );
                        assert_eq!(d.widths.len(), inputs.max.len());
                    });
                },
            );
        }
    }
    group.finish();
}

criterion_group!(benches, bench_table_width);
criterion_main!(benches);
