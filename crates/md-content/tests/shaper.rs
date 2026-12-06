use gpui::TestAppContext;
use md_content::shaper::{GpuiShaper, ShapeCache, ShapeMedia, ShapePart};
use md_core::block::BlockKind;
use md_core::inline::{InlineAlign, InlineMarks, InlineRun};
use md_layout::shaper::ShapeIdentity;
use md_theme::DocumentTheme;
use std::rc::Rc;

fn media() -> ShapeMedia {
    ShapeMedia {
        mermaid_fitted: Rc::new(Default::default()),
        math_metrics: Rc::new(Default::default()),
        math_gen: 0,
        image_sizes: Rc::new(Default::default()),
        image_failed: Rc::new(Default::default()),
        image_gen: 0,
        link_dests: Rc::new(Default::default()),
        link_raw: Rc::new(Default::default()),
        block_image_dest: Rc::new(Default::default()),
        block_code_lang: Rc::new(Default::default()),
    }
}

fn super_run(range: std::ops::Range<u32>) -> [InlineRun; 1] {
    [InlineRun {
        display_range: range,
        source_range: None,
        marks: InlineMarks::SUPER,
        link: None,
    }]
}

#[gpui::test]
fn band_mode_preserves_trailing_hard_breaks(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(window, app, &theme, 1.0, ShapeCache::new(), media());

        let plain = shaper.artifact(
            "a\n\n",
            &[],
            400.0,
            BlockKind::Paragraph,
            ShapeIdentity::default(),
        );
        assert_eq!(plain.rows, 3, "plain path: one new row per newline");

        let runs = super_run(0..1);
        let art = shaper.artifact(
            "a\n\n",
            &runs,
            400.0,
            BlockKind::Paragraph,
            ShapeIdentity::default(),
        );
        assert_eq!(
            art.rows, 3,
            "band path: the blank row after the final hard newline must not be lost (newline count + 1)"
        );
        let (_, row) = shaper.position_for_offset(&art, "a\n\n".len(), InlineAlign::Start, 400.0);
        assert_eq!(row, 2, "the caret at end of text must land on that last blank row (0-based)");

        let art = shaper.artifact(
            "a",
            &runs,
            400.0,
            BlockKind::Paragraph,
            ShapeIdentity {
                index: 2,
                ..Default::default()
            },
        );
        assert_eq!(art.rows, 1, "no trailing newline, no blank row to append");
    });
}

#[gpui::test]
fn band_wrapped_row_start_round_trips(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(window, app, &theme, 1.0, ShapeCache::new(), media());
        let text = "one two three four five six x";
        let runs = [InlineRun {
            display_range: (text.len() as u32 - 1)..text.len() as u32,
            source_range: None,
            marks: InlineMarks::SUPER,
            link: None,
        }];
        let art = shaper.artifact(
            text,
            &runs,
            75.0,
            BlockKind::Paragraph,
            ShapeIdentity::default(),
        );
        assert!(
            art.bands.len() > 1,
            "premise: wrapping really produced multiple bands"
        );
        let seam = match &art.bands[1].parts[0] {
            ShapePart::Text { byte_start, .. } => *byte_start,
            _ => panic!("the fixture's second band should start with text"),
        };

        let hit = shaper.offset_for_position(&art, 0.0, 1, InlineAlign::Start, 75.0);
        assert_eq!(
            hit, seam,
            "clicking at the row start hits the seam offset (premise: the forward mapping is right)"
        );

        let position = shaper.position_for_offset(&art, hit, InlineAlign::Start, 75.0);
        assert_eq!(
            position.1, 1,
            "clicking the row start of a wrapped row must keep the caret on that row"
        );

        let mid = seam + 1;
        let position = shaper.position_for_offset(&art, mid, InlineAlign::Start, 75.0);
        assert_eq!(position.1, 1, "an in-row offset keeps its row assignment");
    });
}

#[gpui::test]
fn plain_wrapped_row_start_puts_the_caret_on_the_next_row(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(window, app, &theme, 1.0, ShapeCache::new(), media());
        let text = "one two three four five six x";
        let art = shaper.artifact(
            text,
            &[],
            75.0,
            BlockKind::Paragraph,
            ShapeIdentity::default(),
        );
        assert!(art.bands.is_empty(), "premise: this is the band-free path");
        assert!(art.rows > 1, "premise: the paragraph really wrapped");
        let seam = shaper.offset_for_position(&art, 0.0, 1, InlineAlign::Start, 75.0);
        assert!(seam > 0, "premise: the second row starts past the first");

        let selection = shaper.position_for_offset(&art, seam, InlineAlign::Start, 75.0);
        assert_eq!(
            selection.1, 0,
            "a selection ending on the seam still ends the row above it"
        );

        let caret = shaper.caret_position_for_offset(&art, seam, InlineAlign::Start, 75.0);
        assert_eq!(
            caret.1, 1,
            "the caret on the seam belongs to the row that starts there"
        );
        assert_eq!(
            caret.0, 0.0,
            "the caret on the seam sits at the left edge of that row"
        );
    });
}

#[gpui::test]
fn mixed_paragraph_scaling_stays_near_linear(cx: &mut TestAppContext) {
    fn shape_mixed_paragraph(
        window: &gpui::Window,
        app: &gpui::App,
        theme: &md_theme::DocumentTheme,
        count: usize,
    ) -> (usize, f64) {
        let shaper = GpuiShaper::new(window, app, theme, 1.0, ShapeCache::new(), media());
        let text = format!("{}x", "word ".repeat(count));
        let mut runs: Vec<_> = (0..count)
            .map(|n| InlineRun {
                display_range: (n * 5) as u32..(n * 5 + 4) as u32,
                source_range: None,
                marks: if n % 2 == 0 {
                    InlineMarks::EM
                } else {
                    InlineMarks::STRONG
                },
                link: None,
            })
            .collect();
        runs.push(InlineRun {
            display_range: (text.len() - 1) as u32..text.len() as u32,
            source_range: None,
            marks: InlineMarks::SUPER,
            link: None,
        });
        let start = std::time::Instant::now();
        let art = shaper.artifact(
            &text,
            &runs,
            700.0,
            BlockKind::Paragraph,
            Default::default(),
        );
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
        println!(
            "band styled_words={count}, bytes={}, bands={}, elapsed_ms={elapsed_ms:.3}",
            text.len(),
            art.bands.len()
        );
        assert!(!art.bands.is_empty());
        (text.len(), elapsed_ms)
    }

    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let (base_bytes, base_ms) = shape_mixed_paragraph(window, app, &theme, 1000);
        let (_, mid_ms) = shape_mixed_paragraph(window, app, &theme, 2000);
        let (top_bytes, top_ms) = shape_mixed_paragraph(window, app, &theme, 4000);
        assert_eq!(
            top_bytes - base_bytes,
            15_000,
            "the step layout must be a clean 4x relation"
        );
        let ratio = top_ms / base_ms.max(0.001);
        println!("scaling ratio 4000/1000 = {ratio:.2} (mid {mid_ms:.3}ms)");
        assert!(
            ratio < 8.0,
            "layout of mixed words and styled spans is still superlinear: 4000 words run {ratio:.1}x \
             slower than 1000 (linear would be ~4x, quadratic ~16x)"
        );
    });
}

#[gpui::test]
fn long_token_keeps_last_wrap_row_open(cx: &mut gpui::TestAppContext) {
    fn band_row_widths(art: &md_content::shaper::ShapeArtifact) -> Vec<f64> {
        art.bands
            .iter()
            .map(|band| {
                band.parts
                    .iter()
                    .map(|part| match part {
                        ShapePart::Text { line, x, .. } => *x + f32::from(line.width()) as f64,
                        ShapePart::Math { x, width, .. } | ShapePart::Image { x, width, .. } => {
                            *x + *width
                        }
                    })
                    .fold(0.0, f64::max)
            })
            .collect()
    }

    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(window, app, &theme, 1.0, ShapeCache::new(), media());
        let text = "abcdefghijklmnopq x";
        let runs = super_run((text.len() - 1) as u32..text.len() as u32);
        let art = shaper.artifact(
            text,
            &runs,
            100.0,
            BlockKind::Paragraph,
            ShapeIdentity::default(),
        );
        let widths = band_row_widths(&art);
        println!("long token rows={}, widths={widths:?}", art.rows);
        assert_eq!(
            art.rows, 2,
            "the last short row after wrapping a long token must keep receiving what follows"
        );
    });
}

#[gpui::test]
fn multiline_script_retains_its_first_line(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(window, app, &theme, 1.0, ShapeCache::new(), media());

        let doc = md_core::document::load_markdown(
            "before ^first\nsecond^ after\n",
            md_core::document::editor_options(),
        );
        let block = doc.text_leaves()[0];
        let node = doc.live_id(block).unwrap();
        let text = doc.text_of(block).unwrap();
        assert_eq!(text, "before first\nsecond after");
        assert!(
            doc.runs(node).iter().any(|run| run.marks.is_script()),
            "fixture: the script run must span the hard line"
        );
        let art = shaper.artifact(
            text,
            doc.runs(node),
            800.0,
            doc.kind(block).unwrap(),
            ShapeIdentity::default(),
        );
        let retained: String = art
            .bands
            .iter()
            .flat_map(|band| &band.parts)
            .filter_map(|part| match part {
                ShapePart::Text { line, .. } => Some(line.text.as_ref()),
                _ => None,
            })
            .collect();
        eprintln!("retained={retained:?}, rows={}", art.rows);
        assert_eq!(retained, text.replace('\n', ""));
        assert!(
            art.rows >= 2,
            "a hard line inside the atom must break the row"
        );
    });
}

#[gpui::test]
fn multiline_subscript_retains_its_first_line(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(window, app, &theme, 1.0, ShapeCache::new(), media());

        let doc = md_core::document::load_markdown(
            "before ~first\nsecond~ after\n",
            md_core::document::editor_options(),
        );
        let block = doc.text_leaves()[0];
        let node = doc.live_id(block).unwrap();
        let text = doc.text_of(block).unwrap();
        let art = shaper.artifact(
            text,
            doc.runs(node),
            800.0,
            doc.kind(block).unwrap(),
            ShapeIdentity::default(),
        );
        let retained: String = art
            .bands
            .iter()
            .flat_map(|band| &band.parts)
            .filter_map(|part| match part {
                ShapePart::Text { line, .. } => Some(line.text.as_ref()),
                _ => None,
            })
            .collect();
        eprintln!("retained={retained:?}, rows={}", art.rows);
        assert_eq!(retained, text.replace('\n', ""));
    });
}

fn media_with_langs(langs: &[(u32, &str)]) -> ShapeMedia {
    let mut m = media();
    m.block_code_lang = Rc::new(
        langs
            .iter()
            .map(|(index, lang)| (*index, (*lang).to_string()))
            .collect(),
    );
    m
}

#[gpui::test]
fn a_front_matter_body_is_highlighted_like_a_code_block(cx: &mut TestAppContext) {
    // This test compares colors after background preparation has completed.
    std::thread::spawn(|| {
        md_content::shaper::HighlightLanguage::for_name("yaml")
            .unwrap()
            .prepare();
    })
    .join()
    .unwrap();
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let text = "title: hello\ntags: rust";
        let shaper = GpuiShaper::new(
            window,
            app,
            &theme,
            1.0,
            ShapeCache::new(),
            media_with_langs(&[(0, "yaml"), (1, "yaml")]),
        );
        let front = shaper.artifact(
            text,
            &[],
            400.0,
            BlockKind::MetadataBlock,
            ShapeIdentity {
                index: 0,
                ..Default::default()
            },
        );
        let code = shaper.artifact(
            text,
            &[],
            400.0,
            BlockKind::CodeBlock,
            ShapeIdentity {
                index: 1,
                ..Default::default()
            },
        );
        assert!(
            !front.line_colors.is_empty(),
            "the well head promises yaml, so the body must be highlighted like a code block"
        );
        assert_eq!(front.line_colors, code.line_colors);
    });
}

fn media_with_image(index: u32, dest: &str) -> ShapeMedia {
    let mut m = media();
    m.block_image_dest = Rc::new([(index, dest.to_string())].into_iter().collect());
    m
}

fn image_block_artifact(
    shaper: &GpuiShaper,
    md: &str,
    width: f64,
) -> Rc<md_content::shaper::ShapeArtifact> {
    let doc = md_core::document::load_markdown(md, md_core::document::editor_options());
    let block = doc.text_leaves()[0];
    let node = doc.live_id(block).expect("the image leaf is live");
    let text = doc.text_of(block).expect("the leaf has text").to_owned();
    let kind = doc.kind(block).expect("the leaf has a kind");
    assert_eq!(
        kind,
        BlockKind::Image,
        "the fixture must land as an image block"
    );
    let runs = doc.runs(node).to_vec();
    shaper.artifact(&text, &runs, width, kind, ShapeIdentity::default())
}

#[gpui::test]
fn an_image_block_paints_the_picture_without_a_caption(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(
            window,
            app,
            &theme,
            1.0,
            ShapeCache::new(),
            media_with_image(0, "diagrams/overview.svg"),
        );
        let art = image_block_artifact(&shaper, "![The five stage relay](d.svg)\n", 600.0);
        assert_eq!(
            art.bands.len(),
            1,
            "an image block should paint the picture band only"
        );
        assert!(
            art.bands[0]
                .parts
                .iter()
                .all(|p| matches!(p, ShapePart::Image { .. })),
            "the single band should hold the image and no alt text"
        );
    });
}

fn image_boxes(art: &md_content::shaper::ShapeArtifact) -> ((f32, f32), (f32, f32)) {
    art.bands
        .iter()
        .flat_map(|band| &band.parts)
        .find_map(|part| match part {
            ShapePart::Image {
                slot_w,
                slot_h,
                raster_w,
                raster_h,
                ..
            } => Some((
                (*slot_w as f32, *slot_h as f32),
                (*raster_w as f32, *raster_h as f32),
            )),
            _ => None,
        })
        .expect("the fixture must shape one image part")
}

#[gpui::test]
fn a_narrower_column_reflows_but_never_resizes_the_raster(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let mut media = media_with_image(0, "big.png");
        media.image_sizes = Rc::new(
            [(
                md_content::images::SourceKey::new("big.png"),
                (2000u32, 1500u32),
            )]
            .into_iter()
            .collect(),
        );
        let shaper = GpuiShaper::new(window, app, &theme, 1.0, ShapeCache::new(), media);
        let narrow = image_block_artifact(&shaper, "![wide](big.png)\n", 600.0);
        let wide = image_block_artifact(&shaper, "![wide](big.png)\n", 1200.0);
        let (narrow_slot, narrow_raster) = image_boxes(&narrow);
        let (wide_slot, wide_raster) = image_boxes(&wide);
        assert_ne!(
            narrow_slot, wide_slot,
            "the layout box must follow the column, or the picture would overflow it"
        );
        assert_eq!(
            narrow_raster, wide_raster,
            "the raster box must not follow the viewport: resizing the window has to reflow the \
             page without decoding the picture again"
        );
        assert!(
            (wide_raster.0 - theme.decoration.image_max_width as f32).abs() < 32.0,
            "a picture wider than the column is rastered at the column cap, not at its native \
             2000 px; got {}",
            wide_raster.0
        );
    });
}

#[gpui::test]
fn an_inline_image_paragraph_keeps_its_text_at_the_left_edge(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(
            window,
            app,
            &theme,
            1.0,
            ShapeCache::new(),
            media_with_image(0, "inline.svg"),
        );
        let doc = md_core::document::load_markdown(
            "lead ![tag](inline.svg) tail\n",
            md_core::document::editor_options(),
        );
        let block = doc.text_leaves()[0];
        let node = doc.live_id(block).expect("the paragraph is live");
        let text = doc.text_of(block).expect("the leaf has text").to_owned();
        let kind = doc.kind(block).expect("the leaf has a kind");
        assert_eq!(
            kind,
            BlockKind::Paragraph,
            "an image inside a paragraph must stay a paragraph"
        );
        let runs = doc.runs(node).to_vec();
        let art = shaper.artifact(&text, &runs, 600.0, kind, ShapeIdentity::default());
        let lead_x = art
            .bands
            .iter()
            .flat_map(|b| b.parts.iter())
            .find_map(|p| match p {
                ShapePart::Text { x, line, .. } if line.text.as_ref().contains("lead") => Some(*x),
                _ => None,
            })
            .expect("the lead text should paint as its own band");
        assert!(
            lead_x.abs() < 0.5,
            "centering must stay scoped to a whole-block image caption: x={lead_x}"
        );
    });
}

#[gpui::test]
fn a_formula_keeps_its_height_and_lets_the_page_scroll(cx: &mut TestAppContext) {
    let cx = cx.add_empty_window();
    cx.update(|window, app| {
        let theme = DocumentTheme::one_dark();
        let shaper = GpuiShaper::new(window, app, &theme, 1.0, ShapeCache::new(), media());
        let natural = theme.decoration.math_max_height * 3.0;
        assert_eq!(
            shaper.well_view_height(BlockKind::Math, false, natural),
            natural,
            "a formula taller than the old cap has to keep its height; capping the well would \
             put a second scrollbar inside the card"
        );
        assert_eq!(
            shaper.well_view_height(BlockKind::Math, true, natural),
            theme.decoration.code_max_height,
            "the source editor still scrolls inside its card, the way a code block does"
        );
        assert_eq!(
            shaper.well_view_height(BlockKind::Mermaid, false, natural),
            theme.decoration.mermaid_max_height,
            "a diagram keeps the card cap until its raster stops sharing that constant"
        );
    });
}
