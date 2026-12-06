use futures::FutureExt;
use futures::channel::oneshot;
use futures::future::BoxFuture;
use md_core::doc::Doc;
use md_core::document::{dump_structure, editor_options, load_markdown_owned};
use std::io;
use std::path::PathBuf;

pub(crate) struct OpenedDocument {
    pub(crate) doc: Doc,
    pub(crate) disk_state: crate::platform::fs_atomic::DiskState,
}

pub(crate) struct StartupDocument {
    pub(crate) path: PathBuf,
    pub(crate) result: BoxFuture<'static, io::Result<OpenedDocument>>,
}

impl StartupDocument {
    pub(crate) fn start(path: PathBuf) -> Self {
        let (send, receive) = oneshot::channel();
        let read_path = path.clone();
        // Starting a GPUI executor first would serialize loading behind platform
        // initialization. The receiver wakes the UI task without blocking it.
        let worker = std::thread::Builder::new()
            .name("startup-document".into())
            .spawn(move || {
                if !send.is_canceled() {
                    let _ = send.send(read_document(read_path));
                }
            });
        let result = async move {
            drop(worker?);
            receive
                .await
                .map_err(|_| io::Error::other("startup document worker stopped"))?
        }
        .boxed();
        Self { path, result }
    }
}

pub(crate) fn read_document(path: PathBuf) -> io::Result<OpenedDocument> {
    if !crate::platform::open_markdown::is_markdown_path(&path) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a Markdown file",
        ));
    }
    let read_started = std::time::Instant::now();
    let (markdown, disk_state) = crate::platform::fs_atomic::read_to_string_with_state(&path)?;
    let read_ms = read_started.elapsed().as_secs_f64() * 1000.0;
    let source_bytes = markdown.len();
    let load_started = std::time::Instant::now();
    let document = load_markdown_owned(markdown, editor_options());
    let load_ms = load_started.elapsed().as_secs_f64() * 1000.0;
    tracing::info!(
        path = %path.display(),
        read_ms,
        load_ms,
        source = source_bytes,
        "parsed startup markdown"
    );
    if tracing::enabled!(tracing::Level::DEBUG) {
        let arena_nodes = dump_structure(&document).lines().count();
        let blocks = document.preorder().len();
        let leaves = document.text_leaves().len();
        let markdown_bytes = document.to_markdown().len();
        tracing::debug!(
            path = %path.display(),
            blocks,
            leaves,
            live = document.arena.live_count(),
            tombstones = document.arena.tombstone_count(),
            intern = document.intern_len(),
            links = document.links.len(),
            markdown = markdown_bytes,
            dump = arena_nodes,
            replace = document.is_full_replace(),
            "startup markdown diagnostics"
        );
    }
    Ok(OpenedDocument {
        doc: Doc::with_path(document, Some(path)),
        disk_state,
    })
}
