use crate::block::{BlockId, BlockKind};
use crate::document::edit::{Caret, Sel};
use crate::document::focus::FocusBias;
use crate::document::{Document, editor_options, load_markdown};

fn caret(block: BlockId, offset: usize) -> Caret {
    Caret { block, offset }
}

fn sel(doc: &Document, a: usize, ao: usize, b: usize, bo: usize) -> Sel {
    let leaves = doc.text_leaves();
    Sel {
        anchor: caret(leaves[a], ao),
        head: caret(leaves[b], bo),
    }
}

fn copy_all(doc: &Document, i: usize) -> String {
    let leaves = doc.text_leaves();
    let len = doc
        .live_id(leaves[i])
        .map(|id| doc.caret_text(id).len())
        .expect("leaf");
    doc.copy_markdown(sel(doc, i, 0, i, len))
}

#[test]
fn collapsed_selection_copies_nothing() {
    let doc = load_markdown("hello\n", editor_options());
    let leaf = doc.text_leaves()[0];
    assert_eq!(doc.copy_markdown(Sel::collapsed(caret(leaf, 3))), "");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 2, 0, 2)), "");
}

#[test]
fn inline_slice_keeps_emphasis_source() {
    let doc = load_markdown("hello **bold** world\n", editor_options());
    let id = doc.live_id(doc.text_leaves()[0]).expect("leaf");
    assert_eq!(doc.display(id), "hello bold world");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 6, 0, 10)), "**bold**");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 6, 0, 8)), "bo");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 4, 0, 12)), "o **bold** w");
}

#[test]
fn inline_slice_keeps_code_span_and_link_source() {
    let doc = load_markdown("hello `d` and *em*\n", editor_options());
    let id = doc.live_id(doc.text_leaves()[0]).expect("leaf");
    assert_eq!(doc.display(id), "hello d and em");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 6, 0, 7)), "`d`");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 6, 0, 13)), "`d` and e");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 12, 0, 14)), "*em*");

    let link = load_markdown("go [here](https://ex.test) now\n", editor_options());
    let lid = link.live_id(link.text_leaves()[0]).expect("leaf");
    assert_eq!(link.display(lid), "go here now");
    assert_eq!(
        link.copy_markdown(sel(&link, 0, 3, 0, 7)),
        "[here](https://ex.test)"
    );
}

#[test]
fn reversed_selection_copies_same_span() {
    let doc = load_markdown("hello **bold** world\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 10, 0, 6)), "**bold**");
    let two = load_markdown("alpha\n\nbeta\n", editor_options());
    assert_eq!(two.copy_markdown(sel(&two, 1, 3, 0, 2)), "pha\n\nbet");
}

#[test]
fn whole_leaf_copies_block_syntax() {
    let head = load_markdown("## title\n", editor_options());
    assert_eq!(copy_all(&head, 0), "## title");
    assert_eq!(head.copy_markdown(sel(&head, 0, 0, 0, 3)), "tit");

    let code = load_markdown("```rust\nfn x() {}\n```\n", editor_options());
    assert_eq!(copy_all(&code, 0), "```rust\nfn x() {}\n```");
    assert_eq!(code.copy_markdown(sel(&code, 0, 0, 0, 2)), "fn");

    let math = load_markdown("$$a+b$$\n", editor_options());
    assert_eq!(copy_all(&math, 0), "$$a+b$$");

    let mermaid = load_markdown("```mermaid\ngraph TD\n```\n", editor_options());
    assert_eq!(copy_all(&mermaid, 0), "```mermaid\ngraph TD\n```");

    let img = load_markdown("![alt](u.png)\n", editor_options());
    assert_eq!(img.kind(img.text_leaves()[0]), Some(BlockKind::Image));
    assert_eq!(copy_all(&img, 0), "![alt](u.png)");

    let front = load_markdown("---\ntitle: hi\n---\n", editor_options());
    assert_eq!(copy_all(&front, 0), "---\ntitle: hi\n---");
    assert_eq!(front.copy_markdown(sel(&front, 0, 0, 0, 5)), "title");
}

#[test]
fn whole_leaf_copy_round_trips_through_load() {
    for src in [
        "## title\n",
        "```rust\nfn x() {}\n```\n",
        "$$a+b$$\n",
        "![alt](u.png)\n",
        "hello **bold** `code`\n",
        "---\ntitle: hi\n---\n",
    ] {
        let doc = load_markdown(src, editor_options());
        let md = copy_all(&doc, 0);
        let again = load_markdown(&md, editor_options());
        let a = doc.live_id(doc.text_leaves()[0]).expect("leaf");
        let b = again.live_id(again.text_leaves()[0]).expect("leaf");
        assert_eq!(doc.kind(a.index), again.kind(b.index), "src={src:?}");
        assert_eq!(doc.display(a), again.display(b), "src={src:?}");
    }
}

#[test]
fn list_items_copy_with_markers() {
    let doc = load_markdown("- a\n- b\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 0, 1, 1)), "- a\n- b");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 1, 1, 1)), "- b");
    let long = load_markdown("- a\n- bb\n", editor_options());
    assert_eq!(long.copy_markdown(sel(&long, 0, 0, 1, 1)), "- a\n\nb");
}

#[test]
fn ordered_items_copy_from_the_source_start() {
    let doc = load_markdown("1. x\n2. y\n3. z\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 1, 0, 2, 1)), "1. y\n2. z");
    let task = load_markdown("- [ ] a\n- [x] b\n", editor_options());
    assert_eq!(
        task.copy_markdown(sel(&task, 0, 0, 1, 1)),
        "- [ ] a\n- [x] b"
    );
}

#[test]
fn copied_items_keep_marker_style_and_ordered_start() {
    let plus = load_markdown("+ a\n+ b\n", editor_options());
    assert_eq!(plus.copy_markdown(sel(&plus, 0, 0, 1, 1)), "+ a\n+ b");
    let star = load_markdown("* a\n* b\n", editor_options());
    assert_eq!(star.copy_markdown(sel(&star, 0, 0, 1, 1)), "* a\n* b");
    let paren = load_markdown("1) x\n2) y\n", editor_options());
    assert_eq!(paren.copy_markdown(sel(&paren, 0, 0, 1, 1)), "1) x\n2) y");
    let start = load_markdown("3. x\n4. y\n", editor_options());
    assert_eq!(start.copy_markdown(sel(&start, 0, 0, 1, 1)), "3. x\n4. y");
    let mid = load_markdown("3. x\n4. y\n5. z\n", editor_options());
    assert_eq!(mid.copy_markdown(sel(&mid, 1, 0, 2, 1)), "3. y\n4. z");
}

#[test]
fn blank_line_between_two_lists_survives_the_copy() {
    let doc = load_markdown("- a\n\n- b\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 0, 1, 1)), "- a\n\n- b");
}

#[test]
fn nested_list_item_lifts_outermost() {
    let doc = load_markdown("- a\n  - b\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 0, 1, 1)), "- a\n  - b");
    assert_eq!(doc.copy_markdown(sel(&doc, 1, 0, 1, 1)), "- b");
    let long = load_markdown("- a\n  - bb\n", editor_options());
    assert_eq!(long.copy_markdown(sel(&long, 1, 0, 1, 1)), "b");
}

#[test]
fn cross_block_copy_joins_with_blank_line() {
    let doc = load_markdown("alpha\n\nbeta\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 2, 1, 3)), "pha\n\nbet");
    let mixed = load_markdown("hello\n\n## t\n\n- a\n- b\n", editor_options());
    assert_eq!(
        mixed.copy_markdown(sel(&mixed, 0, 2, 3, 1)),
        "llo\n\n## t\n\n- a\n- b"
    );
}

#[test]
fn select_all_copy_round_trips_shape() {
    let src = "# title\n\nhello **bold**\n\n- a\n- b\n\n> quoted\n";
    let doc = load_markdown(src, editor_options());
    let leaves = doc.text_leaves();
    let last = doc.live_id(*leaves.last().expect("leaf")).expect("live");
    let all = doc.copy_markdown(Sel {
        anchor: caret(leaves[0], 0),
        head: caret(last.index, doc.caret_text(last).len()),
    });
    let again = load_markdown(&all, editor_options());
    let want: Vec<_> = doc
        .text_leaves()
        .into_iter()
        .filter_map(|b| doc.kind(b))
        .collect();
    let got: Vec<_> = again
        .text_leaves()
        .into_iter()
        .filter_map(|b| again.kind(b))
        .collect();
    assert_eq!(want, got, "all={all:?}");
    assert!(all.contains("# title"), "{all:?}");
    assert!(all.contains("**bold**"), "{all:?}");
    assert!(all.contains("- a\n- b"), "{all:?}");
}

#[test]
fn a_quoted_paragraph_copies_with_its_marker() {
    let doc = load_markdown("> hi\n", editor_options());
    assert_eq!(copy_all(&doc, 0), "> hi");
}

#[test]
fn a_whole_quote_copies_with_every_marker_it_needs() {
    for (source, copied) in [
        ("> hi\n", "> hi"),
        ("> a\n> b\n", "> a\n> b"),
        ("> a\n>\n> \n>\n> b\n", "> a\n>\n> \n>\n> b"),
        ("> > hi\n", "> > hi"),
        ("> - a\n> - b\n", "> - a\n> - b"),
        ("> # h\n> \n> p\n", "> # h\n>\n> p"),
        ("> hi\n\np\n", "> hi\n\np"),
        ("p\n\n> hi\n", "p\n\n> hi"),
    ] {
        let doc = load_markdown(source, editor_options());
        let all = copy_document(&doc);
        assert_eq!(all, copied, "source={source:?}");
        assert_eq!(
            load_markdown(&all, editor_options()).to_markdown(),
            copied,
            "the copy must reload to the same shape: source={source:?}"
        );
    }
}

#[test]
fn a_quote_inside_a_list_item_copies_as_the_quote() {
    let doc = load_markdown("- > a\n", editor_options());
    assert_eq!(copy_document(&doc), "> a");
    let doc = load_markdown("- > a\n  > b\n", editor_options());
    assert_eq!(copy_document(&doc), "> a\n> b");
}

#[test]
fn a_partial_quote_selection_still_copies_plain_text() {
    let doc = load_markdown("> hello\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 2, 0, 5)), "llo");
}

#[test]
fn table_cells_copy_as_plain_text() {
    let doc = load_markdown("| a | b |\n| --- | --- |\n| c | d |\n", editor_options());
    let leaves = doc.text_leaves();
    assert_eq!(doc.kind(leaves[0]), Some(BlockKind::TableCell));
    assert_eq!(copy_all(&doc, 0), "a");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 0, 1, 1)), "a\n\nb");
}

#[test]
fn a_whole_table_copies_with_its_structure() {
    let src = "| a | b |\n| --- | --- |\n| c | d |\n";
    let doc = load_markdown(src, editor_options());
    let copied = doc.copy_markdown(sel(&doc, 0, 0, 3, 1));
    assert_eq!(copied, "| a | b |\n| --- | --- |\n| c | d |");
    let again = load_markdown(&copied, editor_options());
    let want: Vec<_> = doc
        .text_leaves()
        .into_iter()
        .filter_map(|b| doc.kind(b))
        .collect();
    let got: Vec<_> = again
        .text_leaves()
        .into_iter()
        .filter_map(|b| again.kind(b))
        .collect();
    assert_eq!(want, got, "copied={copied:?}");
}

#[test]
fn a_partial_table_selection_still_copies_as_plain_text() {
    let doc = load_markdown("| a | b |\n| --- | --- |\n| c | d |\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 0, 2, 1)), "a\n\nb\n\nc");
    assert_eq!(doc.copy_markdown(sel(&doc, 1, 0, 2, 1)), "b\n\nc");
}

#[test]
fn a_whole_table_carries_the_reference_its_cells_use() {
    let doc = load_markdown(
        "| a | b |\n| --- | --- |\n| [x][r] | d |\n\n[r]: https://ex.test\n",
        editor_options(),
    );
    let copied = doc.copy_markdown(sel(&doc, 0, 0, 3, 1));
    assert!(copied.starts_with("| a | b |"), "copied={copied:?}");
    assert!(copied.contains("[r]: https://ex.test"), "copied={copied:?}");
}

#[test]
fn a_whole_table_rebuilds_when_it_is_not_pristine() {
    let doc = load_markdown("> | a | b |\n> | - | - |\n> | c | d |\n", editor_options());
    assert_eq!(
        doc.copy_markdown(sel(&doc, 0, 0, 3, 1)),
        "> | a | b |\n> | --- | --- |\n> | c | d |"
    );
}

#[test]
fn range_retarget_keeps_collapsed_inline_slice() {
    let mut doc = load_markdown("hello **bold** world\n", editor_options());
    let leaf = doc.text_leaves()[0];
    let (a, h) =
        doc.retarget_inline_focus_range(caret(leaf, 6), caret(leaf, 10), FocusBias::Neutral);
    let id = doc.live_id(leaf).expect("leaf");
    assert_eq!(doc.display(id), "hello bold world");
    assert_eq!((a.offset, h.offset), (6, 10));
    assert_eq!(doc.copy_markdown(Sel { anchor: a, head: h }), "**bold**");
}

#[test]
fn revealed_leaf_slices_visible_source() {
    let mut doc = load_markdown("hello **bold** world\n", editor_options());
    let leaf = doc.text_leaves()[0];
    let _ = doc.retarget_inline_focus(caret(leaf, 8));
    let id = doc.live_id(leaf).expect("leaf");
    assert_eq!(doc.display(id), "hello **bold** world");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 8, 0, 14)), "bold**");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 6, 0, 14)), "**bold**");
}

#[test]
fn copied_reference_definition_survives_reload() {
    let doc = load_markdown(
        "See [the docs][docs].\n\n[docs]: https://example.test/docs \"the title\"\n",
        editor_options(),
    );
    let piece = copy_all(&doc, 0);
    assert_eq!(
        piece,
        "See [the docs][docs].\n\n[docs]: https://example.test/docs \"the title\""
    );
    let reloaded = load_markdown(&piece, editor_options());
    assert!(
        reloaded
            .links
            .iter()
            .any(|l| l.dest == "https://example.test/docs" && l.title == "the title"),
        "dest/title lost on reload"
    );
}

#[test]
fn copy_takes_only_definitions_the_selection_uses() {
    let doc = load_markdown(
        "See [the docs][docs].\n\nAlso [the blog][blog].\n\n[docs]: https://example.test/docs\n[blog]: https://example.test/blog\n",
        editor_options(),
    );
    let piece = copy_all(&doc, 0);
    assert!(
        piece.contains("[docs]: https://example.test/docs"),
        "{piece}"
    );
    assert!(
        !piece.contains("[blog]: https://example.test/blog"),
        "{piece}"
    );
}

#[test]
fn copying_across_a_rule_preserves_it() {
    let doc = load_markdown("alpha\n\n---\n\nomega\n", editor_options());
    let leaves = doc.text_leaves();
    let last_len = doc
        .live_id(leaves[1])
        .map(|id| doc.caret_text(id).len())
        .expect("leaf");
    let copied = doc.copy_markdown(sel(&doc, 0, 0, 1, last_len));
    let reloaded = load_markdown(&copied, editor_options());
    assert!(
        reloaded
            .preorder()
            .into_iter()
            .any(|id| reloaded.kind(id.index) == Some(BlockKind::ThematicBreak)),
        "rule lost: {copied:?}"
    );
    assert!(
        copied.contains("alpha") && copied.contains("omega"),
        "{copied:?}"
    );
}

#[test]
fn copying_past_a_skipped_item_keeps_the_top_level_rule() {
    let doc = load_markdown("- a\n\n  ---\n\n  b\n\n---\n\nc\n", editor_options());
    let rules = doc
        .preorder()
        .into_iter()
        .filter(|id| doc.kind(id.index) == Some(BlockKind::ThematicBreak))
        .count();
    assert_eq!(rules, 2, "fixture must hold two rules");
    let leaves = doc.text_leaves();
    let last_len = doc
        .live_id(leaves[2])
        .map(|id| doc.caret_text(id).len())
        .expect("leaf");
    let copied = doc.copy_markdown(sel(&doc, 0, 0, 2, last_len));
    let reloaded = load_markdown(&copied, editor_options());
    let rules = reloaded
        .preorder()
        .into_iter()
        .filter(|id| reloaded.kind(id.index) == Some(BlockKind::ThematicBreak))
        .count();
    assert_eq!(rules, 2, "a rule was dropped: {copied:?}");
}

#[test]
fn copying_across_empty_code_preserves_the_block() {
    let doc = load_markdown("alpha\n\n```rust\n```\n\nomega\n", editor_options());
    let leaves = doc.text_leaves();
    assert_eq!(doc.kind(leaves[1]), Some(BlockKind::CodeBlock));
    let last_len = doc
        .live_id(leaves[2])
        .map(|id| doc.caret_text(id).len())
        .expect("leaf");
    let copied = doc.copy_markdown(sel(&doc, 0, 0, 2, last_len));
    let reloaded = load_markdown(&copied, editor_options());
    assert!(
        reloaded
            .text_leaves()
            .iter()
            .any(|&id| reloaded.kind(id) == Some(BlockKind::CodeBlock)),
        "empty code lost: {copied:?}"
    );
    assert!(copied.contains("rust"), "lang lost: {copied:?}");
}

#[test]
fn collapsed_selection_on_an_empty_leaf_copies_nothing() {
    let doc = load_markdown("alpha\n\n```rust\n```\n\nomega\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 1, 0, 1, 0)), "");
}

#[test]
fn partial_copy_keeps_literal_markdown_characters() {
    let source = "before \\*literal\\* after\n";
    let doc = load_markdown(source, editor_options());
    assert_eq!(
        doc.collapsed_text_of(doc.text_leaves()[0]),
        Some("before *literal* after")
    );
    let copied = doc.copy_markdown(sel(&doc, 0, 7, 0, 16));
    assert_eq!(copied, "*literal*");
}

#[test]
fn partial_copy_of_plain_text_is_unescaped() {
    let doc = load_markdown("before literal after\n", editor_options());
    let copied = doc.copy_markdown(sel(&doc, 0, 7, 0, 14));
    assert_eq!(copied, "literal");
}

#[test]
fn copy_keeps_reference_definitions_with_entities_and_escapes() {
    let doc = load_markdown(
        "[go][r]\n\n[r]: https://example.test/?a=1&amp;b=2\n",
        editor_options(),
    );
    let leaf = doc.live_id(doc.text_leaves()[0]).expect("leaf");
    assert_eq!(doc.link_at(leaf, 0), Some("https://example.test/?a=1&b=2"));
    let copied = copy_all(&doc, 0);
    assert_eq!(
        copied, "[go][r]\n\n[r]: https://example.test/?a=1&amp;b=2",
        "definition with entity must travel with the fragment"
    );
    let reloaded = load_markdown(&copied, editor_options());
    let leaf = reloaded.live_id(reloaded.text_leaves()[0]).expect("leaf");
    assert_eq!(
        reloaded.link_at(leaf, 0),
        Some("https://example.test/?a=1&b=2"),
        "link must resolve after reload"
    );

    let bs = "\\";
    let esc = load_markdown(
        &format!("[e][x]\n\n[x]: https://e.test/{bs}~x\n"),
        editor_options(),
    );
    let copied = copy_all(&esc, 0);
    assert_eq!(
        copied,
        format!("[e][x]\n\n[x]: https://e.test/{bs}~x"),
        "{copied:?}"
    );
    let reloaded = load_markdown(&copied, editor_options());
    let leaf = reloaded.live_id(reloaded.text_leaves()[0]).expect("leaf");
    assert_eq!(reloaded.link_at(leaf, 0), Some("https://e.test/~x"));

    let angle = load_markdown(
        "[a][q]\n\n[q]: <https://e.test/sp ace> \"ti tle\"\n",
        editor_options(),
    );
    let copied = copy_all(&angle, 0);
    assert!(
        copied.contains("[q]: <https://e.test/sp ace> \"ti tle\""),
        "{copied:?}"
    );
}

#[test]
fn collapsed_selection_returns_no_reference_definition() {
    let doc = load_markdown("[go][r]\n\n[r]: https://example.test\n", editor_options());
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 1, 0, 1)), "");
    assert_eq!(doc.copy_markdown(sel(&doc, 0, 2, 0, 2)), "");
}

#[test]
fn partial_copy_after_a_multibyte_character_does_not_panic() {
    for source in ["\u{4e2d}1x\n", "\u{1f600}2. y\n", "a\u{0301}3) z\n"] {
        let doc = load_markdown(source, editor_options());
        let copied = doc.copy_markdown(sel(&doc, 0, 0, 0, source.trim_end().len() - 1));
        assert!(!copied.is_empty(), "src={source:?}");
    }
}

#[test]
fn partial_copy_hands_back_the_text_without_escaping_it() {
    for (source, from, to, want) in [
        ("x2. 10\n", 1, 6, "2. 10"),
        ("a 1. b\n", 0, 6, "a 1. b"),
        ("x12) one\n", 1, 8, "12) one"),
        ("a - b\n", 1, 4, " - "),
        ("a > b\n", 0, 4, "a > "),
        ("x&y z\n", 0, 4, "x&y "),
        ("snake_case and C++\n", 0, 17, "snake_case and C+"),
    ] {
        let doc = load_markdown(source, editor_options());
        let copied = doc.copy_markdown(sel(&doc, 0, from, 0, to));
        assert_eq!(copied, want, "src={source:?} [{from}..{to}]");
    }
}

#[test]
fn multiline_reference_definitions_travel_with_the_copy() {
    for source in [
        "[text][r]\n\n[r]:\n target\n",
        "[text][r]\n\n[r]: target\n \"title\"\n",
    ] {
        let doc = load_markdown(source, editor_options());
        let copied = copy_all(&doc, 0);
        assert!(copied.contains("[r]:"), "definition missing: {copied:?}");
        let reloaded = load_markdown(&copied, editor_options());
        let leaf = reloaded.live_id(reloaded.text_leaves()[0]).expect("leaf");
        assert_eq!(
            reloaded.link_at(leaf, 0),
            Some("target"),
            "copied={copied:?}"
        );
    }
}

#[test]
fn copying_literal_dollars_and_carets_hands_back_the_text() {
    let doc = load_markdown(
        r"pre \$x\$ post
",
        editor_options(),
    );
    let block = doc.text_leaves()[0];
    let copied = doc.copy_markdown(Sel {
        anchor: caret(block, 4),
        head: caret(block, 7),
    });
    assert_eq!(copied, "$x$");

    let doc = load_markdown(
        r"pre \^x\^ post
",
        editor_options(),
    );
    let block = doc.text_leaves()[0];
    let copied = doc.copy_markdown(Sel {
        anchor: caret(block, 4),
        head: caret(block, 7),
    });
    assert_eq!(copied, "^x^");
}

#[test]
fn copying_a_complete_styled_link_keeps_its_text() {
    use crate::doc::Doc;
    let doc = Doc::new(load_markdown(
        "lead [**bold** tail](url) after\n",
        editor_options(),
    ));
    let block = doc.text_leaves()[0];
    let copied = doc.copy_markdown(Sel {
        anchor: caret(block, 5),
        head: caret(block, 14),
    });
    let reloaded = Doc::new(load_markdown(&copied, editor_options()));
    let leaf = reloaded.text_leaves()[0];
    assert_eq!(
        reloaded.collapsed_text(leaf),
        Some("bold tail"),
        "copied={copied:?}"
    );
    assert_eq!(
        reloaded.link_at(caret(leaf, 1)),
        Some("url"),
        "copied={copied:?}"
    );
}

fn copy_document(doc: &Document) -> String {
    let leaves = doc.text_leaves();
    let last = *leaves.last().expect("leaf");
    let len = doc
        .live_id(last)
        .map(|id| doc.caret_text(id).len())
        .expect("leaf");
    doc.copy_markdown(Sel {
        anchor: caret(leaves[0], 0),
        head: caret(last, len),
    })
}

#[test]
fn blank_paragraphs_keep_their_count_in_the_copy() {
    for (source, copied) in [
        ("a\n\nb\n", "a\n\nb"),
        ("a\n\n\n\nb\n", "a\n\n\n\nb"),
        ("a\n\n\n\n\n\nb\n", "a\n\n\n\n\n\nb"),
        ("# t\n\na\n\n\n\nb\n\n- a\n", "# t\n\na\n\n\n\nb\n\n- a"),
    ] {
        let doc = load_markdown(source, editor_options());
        let all = copy_document(&doc);
        assert_eq!(all, copied, "source={source:?}");
        assert_eq!(
            load_markdown(&all, editor_options()).to_markdown(),
            copied,
            "the copy must reload to the same shape: source={source:?}"
        );
    }
}

#[test]
fn an_empty_paragraph_between_two_lists_survives_the_copy() {
    let source = "- a\n\n\n\n- b\n";
    let doc = load_markdown(source, editor_options());
    let all = copy_document(&doc);
    assert_eq!(all, "- a\n\n\n\n- b");
    let again = load_markdown(&all, editor_options());
    let lists: Vec<_> = again
        .preorder()
        .into_iter()
        .filter(|&id| again.kind(id.index) == Some(BlockKind::List))
        .collect();
    assert_eq!(lists.len(), 2, "copied={all:?}");
}

#[test]
fn a_loose_list_copies_its_items_adjacent() {
    let source = "- a\n- b\n\n  c\n";
    let doc = load_markdown(source, editor_options());
    let all = copy_document(&doc);
    assert_eq!(all, "- a\n- b\n\n  c");
    let again = load_markdown(&all, editor_options());
    let lists: Vec<_> = again
        .preorder()
        .into_iter()
        .filter(|&id| again.kind(id.index) == Some(BlockKind::List))
        .collect();
    assert_eq!(
        lists.len(),
        1,
        "the items must stay one list: copied={all:?}"
    );
    assert!(again.extra(lists[0]).list_loose(), "copied={all:?}");
}

#[test]
fn a_small_selection_does_not_walk_the_whole_document() {
    use crate::document::query::{doc_walks, reset_doc_walks};

    let mut source = String::new();
    for index in 0..1000 {
        source.push_str(&format!("paragraph {index} with a handful of words\n\n"));
    }
    let doc = load_markdown(&source, editor_options());
    let first = doc.first_text_leaf().expect("leaf");
    let leaves = doc.text_leaves();
    let last = *leaves.last().expect("leaf");
    let leaf_count = leaves.len();
    doc.cmp_reading_order(first, last);
    let sel = Sel {
        anchor: caret(first, 0),
        head: caret(first, 7),
    };
    reset_doc_walks();
    let copied = doc.copy_markdown(sel);
    let walks = doc_walks();
    assert_eq!(copied, "paragra");
    assert_eq!(
        walks, 0,
        "a seven byte copy walked {walks} nodes of a {leaf_count} leaf document"
    );
}

#[test]
fn the_first_cross_block_copy_does_not_build_a_document_order_index() {
    use crate::document::arena::READS;
    use crate::document::order::{rebuilds, reset_rebuilds};
    for size in [100, 10_000] {
        let doc = load_markdown(
            &format!("one\n\n> two\n\n{}", "tail\n\n".repeat(size)),
            editor_options(),
        );
        let first = doc.first_text_leaf().unwrap();
        let second = doc.nth_text_leaf_from(first, 1).unwrap();
        reset_rebuilds();
        READS.with(|r| r.set(0));
        let forward = Sel {
            anchor: caret(first, 0),
            head: caret(second, 3),
        };
        let a = doc.copy_markdown(forward);
        let b = doc.copy_markdown(Sel {
            anchor: forward.head,
            head: forward.anchor,
        });
        assert_eq!(a, "one\n\n> two");
        assert_eq!(b, a);
        assert_eq!(
            rebuilds(),
            0,
            "a local selection must not initialize a global rank"
        );
        assert!(READS.with(|r| r.get()) < 300, "size {size}");
    }
}

#[test]
fn a_rule_inside_a_copied_container_is_not_repeated() {
    for source in [
        "p\n\n> a\n>\n> ---\n>\n> b\n\nq\n",
        "p\n\n> a\n>\n> ---\n\nq\n",
        "> a\n>\n> ---\n\n---\n\nq\n",
        "> a\n>\n> ---\n",
        "a[^1]\n\n[^1]: x\n\n    ---\n\n    y\n\nz\n",
    ] {
        let doc = load_markdown(source, editor_options());
        let copied = copy_document(&doc);
        let want = source.trim_end_matches('\n');
        assert_eq!(copied, want, "source={source:?}");
        let reloaded = load_markdown(&copied, editor_options()).to_markdown();
        assert_eq!(
            reloaded.trim_end_matches('\n'),
            want,
            "the copy must reload to the same shape: source={source:?}"
        );
    }
}

#[test]
fn a_rule_after_a_copied_container_is_kept() {
    let source = "> a\n>\n> ---\n\n---\n\nq\n";
    let doc = load_markdown(source, editor_options());
    let copied = copy_document(&doc);
    assert_eq!(copied, source.trim_end_matches('\n'));
    let again = load_markdown(&copied, editor_options());
    let rules = again
        .preorder()
        .into_iter()
        .filter(|&id| again.kind(id.index) == Some(BlockKind::ThematicBreak))
        .count();
    assert_eq!(rules, 2, "both rules must survive: copied={copied:?}");
}

#[test]
fn rules_between_partial_leaves_keep_their_order_and_selection_boundary() {
    let doc = load_markdown(
        "before\n\n---\n\n> alpha\n>\n> ***\n>\n> beta\n>\n> ***\n\n***\n\nafter\n\n---\n\nexcluded",
        editor_options(),
    );
    for (a, ao, b, bo, expected) in [
        (0, 2, 1, 2, "fore\n\n---\n\nal"),
        (1, 2, 2, 2, "pha\n\n***\n\nbe"),
        (1, 2, 3, 2, "pha\n\n***\n\nbeta\n\n***\n\n***\n\naf"),
        (
            1,
            0,
            3,
            2,
            "> alpha\n>\n> ***\n>\n> beta\n>\n> ***\n\n***\n\naf",
        ),
        (0, 0, 1, 0, "before\n\n---"),
    ] {
        let forward = sel(&doc, a, ao, b, bo);
        assert_eq!(doc.copy_markdown(forward), expected);
        assert_eq!(
            doc.copy_markdown(Sel {
                anchor: forward.head,
                head: forward.anchor
            }),
            expected,
        );
    }
}

#[test]
fn copied_footnotes_follow_transitive_dependencies_and_live_definition_edits() {
    let mut doc = load_markdown(
        "use[^a]\n\n[^a]: first[^b]\n\n[^b]: second[^a]\n\n[^unused]: excluded",
        editor_options(),
    );
    let expected = "use[^a]\n\n[^a]: first[^b]\n\n[^b]: second[^a]";
    assert_eq!(copy_all(&doc, 0), expected);
    let leaf = doc
        .text_leaves()
        .into_iter()
        .find(|&id| {
            doc.live_id(id)
                .is_some_and(|id| doc.display(id).starts_with("second"))
        })
        .unwrap();
    doc.replace_text(leaf, 0..6, "changed");
    assert_eq!(copy_all(&doc, 0), expected.replace("second", "changed"));
    assert_eq!(copy_all(&doc, 0), expected.replace("second", "changed"));
}

#[test]
fn far_copy_work_depends_on_the_selection_not_the_unselected_suffix() {
    use crate::document::arena::READS;
    use crate::document::order::{rebuilds, reset_rebuilds};
    let mut work = Vec::new();
    for size in [400, 20_000] {
        let paragraphs: Vec<_> = (0..size).map(|i| format!("paragraph {i}")).collect();
        let doc = load_markdown(&paragraphs.join("\n\n"), editor_options());
        let forward = sel(&doc, 70, 3, 170, 7);
        let mut pieces = paragraphs[70..=170].to_vec();
        pieces[0] = pieces[0][3..].to_owned();
        *pieces.last_mut().unwrap() = pieces.last().unwrap()[..7].to_owned();
        let expected = pieces.join("\n\n");
        for selection in [
            forward,
            Sel {
                anchor: forward.head,
                head: forward.anchor,
            },
        ] {
            reset_rebuilds();
            READS.with(|r| r.set(0));
            assert_eq!(doc.copy_markdown(selection), expected);
            let reads = READS.with(|r| r.get());
            assert_eq!(
                rebuilds(),
                0,
                "a far copy must not initialize the global rank"
            );
            assert!(reads < 20_000, "size {size}: {reads} arena reads");
            work.push(reads);
        }
    }
    assert_eq!(
        &work[..2],
        &work[2..],
        "unselected suffix must not add copy work"
    );
}

#[test]
fn far_copy_keeps_slot_order_independent_through_split_undo_and_redo() {
    use crate::doc::Doc;
    use crate::document::Command;
    use crate::document::order::{rebuilds, reset_rebuilds};
    let mut doc = Doc::new(load_markdown(&"alpha\n\n".repeat(256), editor_options()));
    let leaves = doc.text_leaves();
    let original = doc.document.clone();
    let inserted = doc.apply(Sel::collapsed(caret(leaves[0], 1)), Command::Break);
    assert!(inserted.block > leaves[128]);
    let selection = Sel {
        anchor: inserted,
        head: caret(leaves[128], 5),
    };
    let expected = format!("lpha{}", "\n\nalpha".repeat(128));
    {
        let snapshot = doc.document.clone();
        reset_rebuilds();
        assert_eq!(snapshot.copy_markdown(selection), expected);
        assert_eq!(
            snapshot.copy_markdown(Sel {
                anchor: selection.head,
                head: selection.anchor
            }),
            expected
        );
        assert_eq!(rebuilds(), 0);
    }
    doc.undo().expect("undo split");
    let before_sel = Sel {
        anchor: caret(leaves[0], 0),
        head: caret(leaves[128], 5),
    };
    assert_eq!(
        doc.copy_markdown(before_sel),
        original.copy_markdown(before_sel)
    );
    doc.redo().expect("redo split");
    reset_rebuilds();
    assert_eq!(doc.copy_markdown(selection), expected);
    assert_eq!(rebuilds(), 0);
}

#[test]
fn far_copy_of_a_promoted_container_stops_at_its_selected_last_leaf() {
    use crate::document::order::{rebuilds, reset_rebuilds};
    for container in [
        "> a\n>\n> ---\n>\n> b\n>\n> ---",
        "- a\n  - b\n  - c\n- d",
        "| a | b |\n| --- | --- |\n| c | d |",
        "[^note]: a\n\n    ---\n\n    b",
    ] {
        let selected = format!("{}{container}", "prefix\n\n".repeat(64));
        let reference = load_markdown(&selected, editor_options());
        let end = reference.text_leaves().len() - 1;
        let doc = load_markdown(
            &format!("{selected}\n\n{}", "suffix\n\n".repeat(1000)),
            editor_options(),
        );
        let leaves = doc.text_leaves();
        let hi = doc.live_id(leaves[end]).unwrap();
        let forward = sel(&doc, 0, 0, end, doc.caret_text(hi).len());
        let expected = reference.to_markdown().trim_end_matches('\n').to_owned();
        reset_rebuilds();
        assert_eq!(doc.copy_markdown(forward), expected, "{container}");
        assert_eq!(
            doc.copy_markdown(Sel {
                anchor: forward.head,
                head: forward.anchor
            }),
            expected,
            "{container}"
        );
        assert_eq!(rebuilds(), 0);
    }
}

#[test]
fn range_order_matches_preorder_for_nested_and_newly_inserted_nodes() {
    use crate::document::order::{rebuilds, reset_rebuilds};
    let mut doc = load_markdown(
        &format!(
            "{}{}",
            "# head\n\n> quote\n>\n> - nested\n> - next\n\n".repeat(16),
            "tail"
        ),
        editor_options(),
    );
    let first = doc.first_text_leaf().unwrap();
    doc.split_leaf(first, 1);
    let order = doc.preorder();
    reset_rebuilds();
    for (i, &a) in order.iter().enumerate() {
        for (j, &b) in order.iter().enumerate() {
            assert_eq!(
                doc.range_order_compare(a, b),
                Some(i.cmp(&j)),
                "nodes {i}/{j}"
            );
        }
    }
    assert_eq!(rebuilds(), 0);
}
