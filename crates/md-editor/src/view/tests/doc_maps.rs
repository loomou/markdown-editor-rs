use super::super::{DocShapeMaps, jobs::extra_snapshots};
use md_core::block::BlockKind;
use md_core::doc::Doc;
use md_core::document::edit::{Command, Sel, apply};
use md_core::document::{Caret, Document, editor_options, load_markdown};
use std::collections::HashMap;
use std::path::PathBuf;

fn doc_of(src: &str) -> Doc {
    Doc::new(load_markdown(src, editor_options()))
}

fn synced(src: &str) -> (Doc, DocShapeMaps) {
    let doc = doc_of(src);
    let mut maps = DocShapeMaps::empty();
    maps.sync(&doc);
    (doc, maps)
}

fn type_at(doc: &mut Doc, leaf: u32, text: &str) {
    let at = Caret {
        block: leaf,
        offset: 0,
    };
    let _ = apply(
        &mut doc.document,
        Sel::collapsed(at),
        Command::Insert { text: text.into() },
    );
}

fn first_of(doc: &Doc, kind: BlockKind) -> u32 {
    doc.document
        .preorder()
        .into_iter()
        .find(|id| doc.document.arena.get(*id).map(|n| n.kind) == Some(kind))
        .map(|id| id.index)
        .expect("block of that kind")
}

fn rebuilt(doc: &Doc) -> (HashMap<u32, String>, HashMap<u32, String>) {
    extra_snapshots(doc)
}

#[test]
fn loaded_resource_maps_match_a_fresh_scan() {
    let mut doc = Doc::with_path(
        md_core::document::load_markdown_owned(
            "---\ntitle: demo\n---\n\n![alt](pic.png)\n\n```Rust\nlet a = 1;\n```\n".into(),
            editor_options(),
        ),
        Some(PathBuf::from("document.md")),
    );
    doc.enable_trailing_blank();
    let mut maps = DocShapeMaps::empty();
    maps.sync(&doc);
    assert_eq!(maps.block_image_dest.len(), 1);
    assert_eq!(maps.block_code_lang.len(), 2);
    assert!(doc.document.take_loaded_extras().is_none());
    let (images, languages) = rebuilt(&doc);
    assert_eq!(*maps.block_image_dest, images);
    assert_eq!(*maps.block_code_lang, languages);
}

#[test]
fn text_edit_leaves_the_extra_maps_identical() {
    let src = "```rust\nlet a = 1;\n```\n\npara with ![alt](https://i/1.png) inline\n\n![solo](https://i/2.png)\n";
    let (mut doc, mut maps) = synced(src);
    let before = (maps.block_image_dest.clone(), maps.block_code_lang.clone());
    assert!(!before.1.is_empty(), "the lang table must not be empty");

    let leaf = first_of(&doc, BlockKind::Paragraph);
    type_at(&mut doc, leaf, "X");
    assert!(
        doc.document.pending_changes().is_text_only(),
        "this edit must count as plain text"
    );
    maps.sync(&doc);

    let after = rebuilt(&doc);
    assert_eq!(*maps.block_image_dest, after.0);
    assert_eq!(*maps.block_code_lang, after.1);
    assert!(std::rc::Rc::ptr_eq(&maps.block_image_dest, &before.0));
    assert!(std::rc::Rc::ptr_eq(&maps.block_code_lang, &before.1));
}

#[test]
fn opening_a_fence_updates_the_lang_map() {
    let (mut doc, mut maps) = synced("text\n");
    assert!(maps.block_code_lang.is_empty());

    let leaf = first_of(&doc, BlockKind::Paragraph);
    let n = doc.document.text_of(leaf).map(str::len).unwrap_or(0);
    let at = Caret {
        block: leaf,
        offset: 0,
    };
    let _ = apply(
        &mut doc.document,
        Sel {
            anchor: at,
            head: Caret {
                block: leaf,
                offset: n,
            },
        },
        Command::Insert {
            text: "```rust".into(),
        },
    );
    let at = Caret {
        block: leaf,
        offset: 7,
    };
    let _ = apply(&mut doc.document, Sel::collapsed(at), Command::Break);
    assert_eq!(doc.document.kind(leaf), Some(BlockKind::CodeBlock));

    maps.sync(&doc);
    assert_eq!(
        maps.block_code_lang.get(&leaf).map(String::as_str),
        Some("rust")
    );
    assert_eq!(*maps.block_code_lang, rebuilt(&doc).1);
}

#[test]
fn link_dests_grow_by_append_and_match_a_full_rebuild() {
    let (mut doc, mut maps) = synced("see [a](https://e/1) and ![i](https://i/1.png)\n");
    let start = maps.link_dests.len();
    assert_eq!(start, doc.document.links.len());

    let leaf = first_of(&doc, BlockKind::Paragraph);
    for i in 0..5 {
        type_at(&mut doc, leaf, &format!("[t{i}](https://t/{i}) "));
        maps.sync(&doc);
        assert_eq!(
            maps.link_dests.len(),
            doc.document.links.len(),
            "the level did not keep up after step {i}"
        );
    }
    assert!(
        doc.document.links.len() > start,
        "inserting a new link should grow the links table, or this case tests nothing"
    );

    let mut full = HashMap::new();
    let path = doc.source_path.as_deref();
    for (i, link) in doc.document.links.iter().enumerate() {
        full.insert(i as u32, md_content::images::cache_key(&link.dest, path));
    }
    assert_eq!(*maps.link_dests, full);
}

#[test]
fn data_urls_keep_only_a_compact_key_in_shape_maps() {
    let raw = "data:image/png;base64,AAAA";
    let (_doc, maps) = synced(&format!("![]({raw})\n"));
    let key = maps.link_dests.get(&0).expect("data key");
    assert_eq!(key.len(), 21);
    assert_ne!(key, raw);
    assert_eq!(maps.data_source_links.get(key), Some(&0));
    assert_eq!(maps.link_raw.get(&0).map(|v| v.0.as_str()), Some(raw));
}

#[test]
fn a_slot_that_changes_kind_drops_its_stale_lang() {
    let src = "para\n\n```rust\nlet a = 1;\n```\n\ntail\n";
    let (mut doc, mut maps) = synced(src);
    let code = first_of(&doc, BlockKind::CodeBlock);
    assert_eq!(
        maps.block_code_lang.get(&code).map(String::as_str),
        Some("rust")
    );

    let n = doc.document.text_of(code).map(str::len).unwrap_or(0);
    let _ = apply(
        &mut doc.document,
        Sel {
            anchor: Caret {
                block: code,
                offset: 0,
            },
            head: Caret {
                block: code,
                offset: n,
            },
        },
        Command::DeleteBackward,
    );
    let _ = apply(
        &mut doc.document,
        Sel::collapsed(Caret {
            block: code,
            offset: 0,
        }),
        Command::DeleteBackward,
    );
    assert_eq!(
        doc.document.kind(code),
        Some(BlockKind::Paragraph),
        "an emptied code block must revert to a paragraph and keep its old slot"
    );

    maps.sync(&doc);
    assert!(
        !maps.block_code_lang.contains_key(&code),
        "slot {code} is already a paragraph, yet the lang table still lists rust — the new paragraph would be highlighted as rust"
    );
    assert_eq!(*maps.block_code_lang, rebuilt(&doc).1);
}

#[test]
fn changing_the_source_path_recomputes_every_link() {
    let mut doc = Doc::with_path(
        load_markdown("see [a](./sub/x.md)\n", editor_options()),
        Some(PathBuf::from("/one/here.md")),
    );
    let mut maps = DocShapeMaps::empty();
    maps.sync(&doc);
    let first = maps.link_dests.get(&0).cloned().expect("one link");

    doc.source_path = Some(PathBuf::from("/two/there.md"));
    maps.sync(&doc);
    let second = maps.link_dests.get(&0).cloned().expect("one link");
    assert_ne!(
        first, second,
        "after the source file's directory changed, the relative link's key should change with it"
    );

    let mut full = HashMap::new();
    for (i, link) in doc.document.links.iter().enumerate() {
        full.insert(
            i as u32,
            md_content::images::cache_key(&link.dest, doc.source_path.as_deref()),
        );
    }
    assert_eq!(*maps.link_dests, full);
}

#[test]
fn appending_does_not_clone_the_whole_table() {
    let (mut doc, mut maps) = synced("see [a](https://e/1)\n");
    let before = maps.link_dests.clone();
    let leaf = first_of(&doc, BlockKind::Paragraph);
    type_at(&mut doc, leaf, "[n](https://e/2) ");
    let grew = doc.document.links.len() > before.len();
    drop(before);
    assert!(grew, "inserting a new link should grow the links table");

    let ptr = std::rc::Rc::as_ptr(&maps.link_dests);
    maps.sync(&doc);
    assert_eq!(
        ptr,
        std::rc::Rc::as_ptr(&maps.link_dests),
        "with no outside holder, appending must grow the table in place instead of cloning it"
    );
}

#[test]
fn an_unchanged_document_is_not_touched_twice() {
    let (doc, mut maps) = synced("```rust\nx\n```\n\npara ![i](https://i/1.png)\n");
    let before = (
        maps.link_dests.clone(),
        maps.block_image_dest.clone(),
        maps.block_code_lang.clone(),
    );
    maps.sync(&doc);
    assert!(std::rc::Rc::ptr_eq(&maps.link_dests, &before.0));
    assert!(std::rc::Rc::ptr_eq(&maps.block_image_dest, &before.1));
    assert!(std::rc::Rc::ptr_eq(&maps.block_code_lang, &before.2));
}

#[test]
fn a_pasted_code_block_lands_in_the_lang_map() {
    let (mut doc, mut maps) = synced("head\n");
    assert!(maps.block_code_lang.is_empty());

    let leaf = first_of(&doc, BlockKind::Paragraph);
    let _ = doc.document.paste(
        leaf,
        4..4,
        "```python\nprint(1)\n```\n",
        md_core::document::PasteIntent::IndependentFragment,
    );
    maps.sync(&doc);

    assert_eq!(*maps.block_code_lang, rebuilt(&doc).1);
    assert!(
        maps.block_code_lang.values().any(|l| l == "python"),
        "the pasted code block must bring python into the table"
    );
}

#[test]
fn a_fresh_document_matches_the_old_three_pass_answer() {
    let src = "```rust\na\n```\n\n![solo](https://i/1.png)\n\npara [l](https://e/1) ![i](https://i/2.png)\n\n```\nno lang\n```\n\n> quote ![q](https://i/3.png)\n\n| a | b |\n| - | - |\n| c | ![t](https://i/4.png) |\n";
    let (doc, maps) = synced(src);

    let path = doc.source_path.as_deref();
    let mut links = HashMap::new();
    for (i, link) in doc.document.links.iter().enumerate() {
        links.insert(i as u32, md_content::images::cache_key(&link.dest, path));
    }
    let mut images = HashMap::new();
    for id in doc.document.preorder() {
        if let Some(d) = doc.document.extra(id).image_dest() {
            let dest = doc.document.link_dest(d).unwrap_or("");
            images.insert(id.index, md_content::images::cache_key(dest, path));
        }
    }
    let mut langs = HashMap::new();
    for id in doc.document.preorder() {
        if let md_core::block::NodeExtra::CodeFence { lang, .. } = doc.document.extra(id) {
            langs.insert(
                id.index,
                lang.and_then(|l| doc.document.lang(l))
                    .unwrap_or("")
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase(),
            );
        }
    }

    assert_eq!(*maps.link_dests, links);
    assert_eq!(*maps.block_image_dest, images);
    assert_eq!(*maps.block_code_lang, langs);
    assert!(
        !images.is_empty(),
        "the fixture should contain an image on its own line"
    );
    assert!(
        !langs.is_empty(),
        "the fixture should contain a fenced code block with a lang"
    );
    assert!(
        langs.values().any(|l| l.is_empty()),
        "the fixture's fence with no info string must still be listed"
    );
}

#[test]
fn for_each_extra_visits_in_preorder() {
    let src = "# h\n\n> q\n\n- a\n  - b\n\n| x | y |\n| - | - |\n| 1 | 2 |\n\n```rust\nc\n```\n";
    let doc: Document = load_markdown(src, editor_options());
    let expect: Vec<u32> = doc.preorder().into_iter().map(|id| id.index).collect();
    let mut got = Vec::new();
    doc.for_each_extra(|index, _| got.push(index));
    assert_eq!(got, expect);
}

#[test]
fn a_front_matter_registers_the_lang_its_marker_implies() {
    for (src, lang) in [
        ("---\ntitle: hi\n---\n", "yaml"),
        ("+++\ntitle = \"hi\"\n+++\n", "toml"),
    ] {
        let (doc, maps) = synced(src);
        let front = first_of(&doc, BlockKind::MetadataBlock);
        assert_eq!(
            maps.block_code_lang.get(&front).map(String::as_str),
            Some(lang),
            "{src:?} must highlight as {lang}"
        );
        assert_eq!(*maps.block_code_lang, rebuilt(&doc).1, "{src:?}");
    }
}

fn sync_and_check(doc: &mut Doc, maps: &mut DocShapeMaps, label: &str) -> bool {
    let images = std::rc::Rc::as_ptr(&maps.block_image_dest);
    let langs = std::rc::Rc::as_ptr(&maps.block_code_lang);
    maps.sync(doc);
    let fresh = rebuilt(doc);
    assert_eq!(
        *maps.block_image_dest, fresh.0,
        "{label}: the image table drifted from a full rebuild"
    );
    assert_eq!(
        *maps.block_code_lang, fresh.1,
        "{label}: the lang table drifted from a full rebuild"
    );
    images == std::rc::Rc::as_ptr(&maps.block_image_dest)
        && langs == std::rc::Rc::as_ptr(&maps.block_code_lang)
}

fn replace_all(doc: &mut Doc, block: u32, text: &str) {
    let n = doc.document.text_of(block).map(str::len).unwrap_or(0);
    let _ = doc.apply(
        Sel {
            anchor: Caret { block, offset: 0 },
            head: Caret { block, offset: n },
        },
        Command::Insert { text: text.into() },
    );
}

fn break_at(doc: &mut Doc, block: u32, offset: usize) {
    let _ = doc.apply(Sel::collapsed(Caret { block, offset }), Command::Break);
}

fn empty_block(doc: &mut Doc, block: u32) {
    let n = doc.document.text_of(block).map(str::len).unwrap_or(0);
    let _ = doc.apply(
        Sel {
            anchor: Caret { block, offset: 0 },
            head: Caret { block, offset: n },
        },
        Command::DeleteBackward,
    );
    let _ = doc.apply(
        Sel::collapsed(Caret { block, offset: 0 }),
        Command::DeleteBackward,
    );
}

#[test]
fn opening_a_fence_folds_into_the_tables() {
    let (mut doc, mut maps) = synced("head\n\n```rust\nlet a = 1;\n```\n\ntail\n");
    let tail = doc
        .document
        .text_leaves()
        .last()
        .copied()
        .expect("a tail paragraph");

    replace_all(&mut doc, tail, "```python");
    break_at(&mut doc, tail, 9);
    assert_eq!(doc.document.kind(tail), Some(BlockKind::CodeBlock));

    assert!(
        sync_and_check(&mut doc, &mut maps, "open a fence"),
        "opening a fence must fold into the tables instead of rebuilding them"
    );
    assert_eq!(
        maps.block_code_lang.get(&tail).map(String::as_str),
        Some("python")
    );
}

#[test]
fn deleting_a_fence_folds_and_drops_its_lang() {
    let (mut doc, mut maps) = synced("head\n\n```rust\nlet a = 1;\n```\n\ntail\n");
    let code = first_of(&doc, BlockKind::CodeBlock);
    assert_eq!(
        maps.block_code_lang.get(&code).map(String::as_str),
        Some("rust")
    );

    empty_block(&mut doc, code);
    assert_eq!(doc.document.kind(code), Some(BlockKind::Paragraph));

    assert!(
        sync_and_check(&mut doc, &mut maps, "delete a fence"),
        "deleting a fence must fold into the tables instead of rebuilding them"
    );
    assert!(
        !maps.block_code_lang.contains_key(&code),
        "the emptied slot must not keep its lang"
    );
}

#[test]
fn undo_and_redo_fold_the_tables_back_and_forth() {
    let (mut doc, mut maps) =
        synced("head\n\n```rust\nlet a = 1;\n```\n\n![solo](https://i/2.png)\n");
    let code = first_of(&doc, BlockKind::CodeBlock);
    assert_eq!(
        maps.block_code_lang.get(&code).map(String::as_str),
        Some("rust")
    );

    empty_block(&mut doc, code);
    assert!(sync_and_check(&mut doc, &mut maps, "delete a fence"));
    assert!(!maps.block_code_lang.contains_key(&code));

    let mut steps = 0;
    while doc.document.kind(code) != Some(BlockKind::CodeBlock) {
        assert!(doc.undo().is_some(), "the emptied fence must be undoable");
        steps += 1;
        assert!(steps <= 4, "undo never restored the fence");
    }
    assert!(
        sync_and_check(&mut doc, &mut maps, "undo the delete"),
        "undo must fold the re-inserted fence back in instead of rebuilding"
    );
    assert_eq!(
        maps.block_code_lang.get(&code).map(String::as_str),
        Some("rust"),
        "undo must bring the fence's lang back"
    );

    for _ in 0..steps {
        assert!(doc.redo().is_some(), "the delete must be redoable");
    }
    assert!(sync_and_check(&mut doc, &mut maps, "redo the delete"));
    assert_eq!(doc.document.kind(code), Some(BlockKind::Paragraph));
    assert!(!maps.block_code_lang.contains_key(&code));
}

#[test]
fn renaming_a_fence_language_folds_the_new_lang_in() {
    let (mut doc, mut maps) = synced("```rust\nlet a = 1;\n```\n\ntail\n");
    let code = first_of(&doc, BlockKind::CodeBlock);
    assert_eq!(
        maps.block_code_lang.get(&code).map(String::as_str),
        Some("rust")
    );

    let _ = doc.apply(
        Sel::collapsed(Caret {
            block: code,
            offset: 0,
        }),
        Command::SetFenceLang {
            block: code,
            lang: "python".into(),
        },
    );
    assert!(
        sync_and_check(&mut doc, &mut maps, "rename the fence language"),
        "an attrs-only change must fold into the tables instead of rebuilding them"
    );
    assert_eq!(
        maps.block_code_lang.get(&code).map(String::as_str),
        Some("python"),
        "the fence must highlight as its new language"
    );

    let _ = doc.apply(
        Sel::collapsed(Caret {
            block: code,
            offset: 0,
        }),
        Command::SetFenceLang {
            block: code,
            lang: String::new(),
        },
    );
    assert!(sync_and_check(
        &mut doc,
        &mut maps,
        "clear the fence language"
    ));
    assert_eq!(
        maps.block_code_lang.get(&code).map(String::as_str),
        Some(""),
        "a fence with no info string must still be listed"
    );
}

#[test]
fn a_log_another_consumer_took_falls_back_to_a_full_rebuild() {
    let (mut doc, mut maps) = synced("head\n\ntail\n");
    let tail = doc
        .document
        .text_leaves()
        .last()
        .copied()
        .expect("a tail paragraph");

    replace_all(&mut doc, tail, "```python");
    break_at(&mut doc, tail, 9);
    let _ = doc.take_changes();

    let folded = sync_and_check(&mut doc, &mut maps, "after a consumed log");
    assert!(
        !folded,
        "a log another consumer already took must force a full rebuild"
    );
    assert!(
        maps.block_code_lang.values().any(|l| l == "python"),
        "the rebuild must still pick up the new fence"
    );
}

#[test]
fn repeated_destinations_keep_titles_data_sources_and_new_path_resolution() {
    let source = "[one](./image.png \"first\") [two](./image.png \"second\")\n\n![a](data:image/png;base64,AAAA)\n\n![b](data:image/png;base64,AAAA)\n\n```RuSt title\nlet x = 1;\n```\n";
    let mut doc = Doc::with_path(
        load_markdown(source, editor_options()),
        Some(PathBuf::from("/one/doc.md")),
    );
    let mut maps = DocShapeMaps::empty();
    for path in ["/one/doc.md", "/two/doc.md"] {
        doc.source_path = Some(PathBuf::from(path));
        maps.sync(&doc);
        for (index, link) in doc.document.links.iter().enumerate() {
            let key = md_content::images::cache_key(&link.dest, doc.source_path.as_deref());
            assert_eq!(maps.link_dests.get(&(index as u32)), Some(&key));
            assert_eq!(
                maps.link_raw.get(&(index as u32)),
                Some(&(link.dest.clone(), link.title.clone()))
            );
            if link.dest.starts_with("data:") {
                let stored = maps.data_source_links[&key];
                assert_eq!(doc.document.links[stored as usize].dest, link.dest);
            }
        }
        let (images, languages) = rebuilt(&doc);
        assert_eq!(*maps.block_image_dest, images);
        assert_eq!(*maps.block_code_lang, languages);
    }
    assert!(maps.link_raw.values().any(|(_, title)| title == "first"));
    assert!(maps.link_raw.values().any(|(_, title)| title == "second"));
}
