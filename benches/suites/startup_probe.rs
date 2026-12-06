//! Fixed-work loader and initial-layout diagnostics. No native window or present.
use md_core::block::BlockKind;
use md_core::doc::Doc;
use md_core::document::{editor_options, load_markdown_owned, load_timings};
use md_layout::compose::{ComposeWindow, LeafMetrics, compose_window};
use md_layout::flow::HeightState;
use md_layout::spine::FlowSpine;
use md_theme::DocumentTheme;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let mut reps = 5;
    let mut paths = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--reps" => {
                reps = args
                    .next()
                    .expect("--reps requires a value")
                    .parse()
                    .expect("integer reps")
            }
            _ => paths.push(PathBuf::from(arg)),
        }
    }
    assert!(
        reps > 0 && !paths.is_empty(),
        "startup_probe [--reps N] file.md ..."
    );
    let theme = DocumentTheme::one_dark();
    let body = theme.type_role(BlockKind::Paragraph);
    let em = f64::from(body.size_px);
    let metrics = LeafMetrics {
        line_height: em * f64::from(body.line_height_em),
        em_width: em,
        heading1_mult: f64::from(theme.type_role(BlockKind::Heading(1)).size_px) / em,
        heading_mult: f64::from(theme.type_role(BlockKind::Heading(2)).size_px) / em,
        table_row_mult: 1.2,
        mermaid_max_height: theme.decoration.mermaid_max_height,
        image_placeholder_height: theme.decoration.image_placeholder_height,
        code_max_height: theme.decoration.code_max_height,
        math_max_height: theme.decoration.math_max_height,
        image_max_height: theme.decoration.image_max_height,
    };
    for path in paths {
        let source = std::fs::read_to_string(&path).expect("fixture");
        let label = path.file_stem().unwrap().to_string_lossy();
        let mut expected = None;
        for step in 0..=reps {
            // File I/O and the input copy are outside these CPU-stage timings.
            let input = source.clone();
            load_timings::begin();
            let start = Instant::now();
            let document = load_markdown_owned(input, editor_options());
            let load_ms = start.elapsed().as_secs_f64() * 1000.0;
            let times = load_timings::take();
            let start = Instant::now();
            let mut doc = Doc::with_path(document, Some(path.clone()));
            doc.enable_trailing_blank();
            let initialize_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            let counts = doc
                .document
                .take_loaded_text_counts()
                .expect("initial counts");
            let extras = doc.document.take_loaded_extras().expect("initial extras");
            let metadata_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            let tree = compose_window(
                &doc.document,
                &theme.layout_theme(),
                ComposeWindow {
                    top: 0.0,
                    bottom: 1800.0,
                    avail_width: 800.0,
                },
                &metrics,
            );
            let compose_ms = start.elapsed().as_secs_f64() * 1000.0;
            let start = Instant::now();
            // Fixed visible-height callback isolates initial spine construction.
            // Final text geometry/present are validated by the native App suite.
            let spine = FlowSpine::flatten(&tree, 800.0, &|id, _| {
                HeightState::Estimated(tree.deferred_height(id).unwrap_or(metrics.line_height))
            });
            let flatten_ms = start.elapsed().as_secs_f64() * 1000.0;
            let mut hash = DefaultHasher::new();
            doc.document.to_markdown().hash(&mut hash);
            let fingerprint = (
                hash.finish(),
                counts.total_chars,
                counts.total_words,
                extras.len(),
                doc.document.arena.live_count(),
                tree.nodes().len(),
                spine.len(),
                spine.total_height().to_bits(),
            );
            if let Some(expected) = expected {
                assert_eq!(fingerprint, expected);
            }
            expected = Some(fingerprint);
            println!(
                "startup-sample tier={label} step={step} warmup={} bytes={} load_ms={load_ms:.6} initialize_ms={initialize_ms:.6} metadata_ms={metadata_ms:.6} compose_ms={compose_ms:.6} flatten_ms={flatten_ms:.6} fingerprint={fingerprint:?} times={times:?}",
                step == 0,
                source.len()
            );
        }
    }
}
