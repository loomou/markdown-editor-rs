use gpui::{AppContext, BenchAppContext};
use md_bench::gpui_support::{FrameCase, cases_for_blocks, mount_shell};
use md_layout::hot_path;
use md_theme::{Density, LineBreakMode};
use std::time::Instant;

fn cases() -> Vec<FrameCase> {
    cases_for_blocks(&[10, 1_000, 10_000, 100_000])
}

// Fixed work, including both directions, outside Criterion's adaptive loop.
// Run with --test. These are test-platform CPU timings, not native present latency.
#[gpui::bench(inputs = cases(), input_name = "case", group = "probe/toggles", sample_size = 10)]
fn toggles(case: &FrameCase, cx: &mut BenchAppContext<'_, '_>) {
    let shell = mount_shell(case, cx);
    for _ in 0..8 {
        cx.run_until_idle();
    }
    for mode in ["density", "line-break", "variant", "reading"] {
        for step in 0..24 {
            hot_path::reset();
            hot_path::take_timings();
            let on = step % 2 == 0;
            let started = Instant::now();
            cx.update_entity(&shell, |shell, cx| {
                match mode {
                    "density" => shell.bench_set_density(
                        if on {
                            Density::Compact
                        } else {
                            Density::Normal
                        },
                        cx,
                    ),
                    "line-break" => shell.bench_set_line_break(
                        if on {
                            LineBreakMode::Optimal
                        } else {
                            LineBreakMode::Greedy
                        },
                        cx,
                    ),
                    "variant" => shell.bench_toggle_variant(cx),
                    "reading" => shell.bench_set_reading(on, cx),
                    _ => unreachable!(),
                }
                cx.notify();
            });
            let dispatch_ms = started.elapsed().as_secs_f64() * 1000.0;
            cx.run_until_idle();
            let total_ms = started.elapsed().as_secs_f64() * 1000.0;
            let times = hot_path::take_timings();
            let counts = hot_path::snapshot();
            let (_, height, materialized, shapes, bytes) =
                cx.read_entity(&shell, |shell, app| shell.bench_frame_metrics(app));
            assert!(height.is_finite() && height > 0.0 && materialized > 0);
            assert!(times.contains_key("prepaint"), "toggle must paint");
            eprintln!(
                "toggle-sample tier={} mode={mode} step={step} warmup={} on={on} dispatch_ms={dispatch_ms:.6} total_ms={total_ms:.6} height={height:.3} materialized={materialized} shapes={shapes} bytes={bytes} times={times:?} counts={counts}",
                case.label,
                step < 4,
            );
        }
    }
    cx.bench_iter(|_| {});
}

gpui::bench_group!(benches, toggles);
gpui::bench_main!(allocator = none; benches);
