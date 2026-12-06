use super::support::{editor_with_doc, temp_md};
use crate::open_document::{OpenedDocument, StartupDocument, read_document};
use futures::FutureExt;
use futures::channel::oneshot;
use gpui::TestAppContext;

fn pending_startup(
    path: std::path::PathBuf,
) -> (
    StartupDocument,
    oneshot::Sender<std::io::Result<OpenedDocument>>,
) {
    let (send, receive) = oneshot::channel();
    let result = async move {
        receive
            .await
            .map_err(|_| std::io::Error::other("test loader stopped"))?
    }
    .boxed();
    (StartupDocument { path, result }, send)
}

#[gpui::test]
fn opening_a_document_hands_the_keyboard_to_the_editor(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("placeholder\n", cx);
    let path = temp_md("open-focus");
    std::fs::write(&path, "opened\n").expect("seed");

    cx.update(|window, app| {
        editor.update(app, |view, cx| {
            view.open_from_path(path.clone(), window, cx)
        });
    });
    cx.run_until_parked();

    let focus = cx.update(|_, app| editor.read(app).focus.clone());
    assert!(
        cx.update(|window, _| focus.is_focused(window)),
        "opening a document should hand the keyboard to the editor"
    );

    cx.simulate_input("x");
    let text = cx.update(|_, app| {
        let view = editor.read(app);
        let block = view.state.cursor.block;
        view.state.doc.text(block).unwrap_or("").to_string()
    });
    assert_eq!(
        text, "xopened",
        "typing straight after opening should land in the document"
    );

    let _ = std::fs::remove_file(&path);
}

#[gpui::test]
fn startup_window_opens_read_only_until_the_document_is_installed(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("", cx);
    let path = temp_md("startup-open");
    std::fs::write(&path, "opened\n").expect("seed");
    let (startup, send) = pending_startup(path.clone());

    cx.update(|window, app| {
        editor.update(app, |view, cx| {
            view.open_startup_document(startup, window, cx);
            assert!(view.state.doc.read_only());
        });
    });
    cx.run_until_parked();

    cx.update(|_, app| {
        let view = editor.read(app);
        assert!(view.state.doc.read_only());
        assert_eq!(view.startup_path.as_ref(), Some(&path));
        assert!(view.state.doc.source_path.is_none());
    });
    assert!(send.send(read_document(path.clone())).is_ok());
    cx.run_until_parked();

    cx.update(|_, app| {
        let view = editor.read(app);
        assert!(!view.state.doc.read_only());
        assert_eq!(view.state.doc.source_path.as_ref(), Some(&path));
        let block = view.state.cursor.block;
        assert_eq!(view.state.doc.text(block), Some("opened"));
    });

    let _ = std::fs::remove_file(&path);
}

#[gpui::test]
fn completed_startup_load_is_installed_once_with_its_original_disk_state(cx: &mut TestAppContext) {
    let path = temp_md("startup-prepared");
    std::fs::write(&path, "prepared before the window\n").expect("seed");
    // This real worker must finish without a GPUI task or a window to poll it.
    let startup = StartupDocument::start(path.clone());
    let opened = futures::executor::block_on(startup.result).expect("background read");
    let disk_state = opened.disk_state;
    std::fs::write(&path, "changed after loading\n").expect("external change");
    let startup = StartupDocument {
        path: path.clone(),
        result: futures::future::ready(Ok(opened)).boxed(),
    };
    let (editor, cx) = editor_with_doc("", cx);
    cx.update(|window, app| {
        editor.update(app, |view, cx| {
            view.open_startup_document(startup, window, cx);
        });
    });
    cx.run_until_parked();
    cx.update(|window, app| {
        let view = editor.read(app);
        assert_eq!(view.state.doc.source_path.as_ref(), Some(&path));
        assert_eq!(
            view.state.doc.text(view.state.cursor.block),
            Some("prepared before the window")
        );
        assert_eq!(view.save.source_disk_state, Some(disk_state));
        assert_ne!(
            view.save.source_disk_state,
            Some(crate::platform::fs_atomic::disk_state(&path).expect("disk state"))
        );
        assert!(!view.state.doc.read_only());
        assert!(view.startup_path.is_none());
        assert!(view.focus.is_focused(window));
    });
    cx.simulate_input("x");
    cx.update(|_, app| {
        let view = editor.read(app);
        assert_eq!(
            view.state.doc.text(view.state.cursor.block),
            Some("xprepared before the window")
        );
    });
    let _ = std::fs::remove_file(&path);
}

#[gpui::test]
fn superseded_startup_load_does_not_clear_the_newer_pending_document(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("", cx);
    let old_path = temp_md("startup-old");
    let new_path = temp_md("startup-new");
    std::fs::write(&old_path, "old\n").expect("seed old");
    std::fs::write(&new_path, "new\n").expect("seed new");
    let (old, old_send) = pending_startup(old_path.clone());
    let (new, new_send) = pending_startup(new_path.clone());
    cx.update(|window, app| {
        editor.update(app, |view, cx| {
            view.open_startup_document(old, window, cx);
            view.open_startup_document(new, window, cx);
        });
    });
    cx.run_until_parked();
    assert!(old_send.send(read_document(old_path.clone())).is_ok());
    cx.run_until_parked();
    cx.update(|_, app| {
        let view = editor.read(app);
        assert!(view.state.doc.source_path.is_none());
        assert_eq!(view.startup_path.as_ref(), Some(&new_path));
        assert!(view.state.doc.read_only());
    });
    assert!(new_send.send(read_document(new_path.clone())).is_ok());
    cx.run_until_parked();
    cx.update(|_, app| {
        let view = editor.read(app);
        assert_eq!(view.state.doc.source_path.as_ref(), Some(&new_path));
        assert_eq!(view.state.doc.text(view.state.cursor.block), Some("new"));
        assert!(view.startup_path.is_none());
        assert!(!view.state.doc.read_only());
    });
    let _ = std::fs::remove_file(&old_path);
    let _ = std::fs::remove_file(&new_path);
}

#[gpui::test]
fn late_startup_result_does_not_replace_a_document_opened_after_it(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("", cx);
    let old_path = temp_md("startup-late");
    let new_path = temp_md("startup-replacement");
    std::fs::write(&old_path, "late\n").expect("seed old");
    std::fs::write(&new_path, "replacement\n").expect("seed new");
    let (old, send) = pending_startup(old_path.clone());
    cx.update(|window, app| {
        editor.update(app, |view, cx| {
            view.open_startup_document(old, window, cx);
            view.open_from_path(new_path.clone(), window, cx);
        });
    });
    cx.run_until_parked();
    cx.simulate_input("x");
    assert!(send.send(read_document(old_path.clone())).is_ok());
    cx.run_until_parked();
    cx.update(|_, app| {
        let view = editor.read(app);
        assert_eq!(view.state.doc.source_path.as_ref(), Some(&new_path));
        assert_eq!(
            view.state.doc.text(view.state.cursor.block),
            Some("xreplacement")
        );
        assert!(view.startup_path.is_none());
        assert!(!view.state.doc.read_only());
    });
    let _ = std::fs::remove_file(&old_path);
    let _ = std::fs::remove_file(&new_path);
}

#[gpui::test]
fn failed_startup_read_exits_loading_and_restores_editability(cx: &mut TestAppContext) {
    let path = temp_md("startup-missing");
    let startup = StartupDocument::start(path.clone());
    let result = futures::executor::block_on(startup.result);
    assert!(
        result
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    );
    let startup = StartupDocument {
        path,
        result: futures::future::ready(result).boxed(),
    };
    let (editor, cx) = editor_with_doc("", cx);
    cx.update(|window, app| {
        editor.update(app, |view, cx| {
            view.open_startup_document(startup, window, cx)
        });
    });
    cx.run_until_parked();
    cx.update(|_, app| {
        let view = editor.read(app);
        assert!(view.startup_path.is_none());
        assert!(!view.state.doc.read_only());
        assert!(view.notice.is_some());
        assert!(view.state.doc.source_path.is_none());
    });
}

#[gpui::test]
fn dropped_startup_sender_exits_loading(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("", cx);
    let (startup, send) = pending_startup(temp_md("startup-canceled"));
    cx.update(|window, app| {
        editor.update(app, |view, cx| {
            view.open_startup_document(startup, window, cx)
        });
    });
    cx.run_until_parked();
    drop(send);
    cx.run_until_parked();
    cx.update(|_, app| {
        let view = editor.read(app);
        assert!(view.startup_path.is_none());
        assert!(!view.state.doc.read_only());
        assert!(view.notice.is_some());
    });
}

#[gpui::test]
fn invalid_normal_open_keeps_the_startup_request_pending(cx: &mut TestAppContext) {
    let (editor, cx) = editor_with_doc("", cx);
    let path = temp_md("startup-invalid-other");
    std::fs::write(&path, "opened\n").expect("seed");
    let (startup, send) = pending_startup(path.clone());
    cx.update(|window, app| {
        editor.update(app, |view, cx| {
            view.open_startup_document(startup, window, cx);
            view.open_from_path(path.with_extension("exe"), window, cx);
            assert_eq!(view.startup_path.as_ref(), Some(&path));
            assert!(view.state.doc.read_only());
        });
    });
    cx.run_until_parked();
    assert!(send.send(read_document(path.clone())).is_ok());
    cx.run_until_parked();
    cx.update(|_, app| {
        assert_eq!(editor.read(app).state.doc.source_path.as_ref(), Some(&path));
    });
    let _ = std::fs::remove_file(&path);
}
