#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use md_core::doc::Doc;
use md_core::document::{editor_options, load_markdown};
use md_editor::APP_NAME;
use md_editor::app::{RunConfig, run, run_from_path};
use std::path::PathBuf;

fn main() {
    md_render::cold_trace::mark_process_start();
    md_editor::platform::paths::migrate_legacy_state_dir();
    let _log = md_editor::platform::log::init();
    md_editor::store::settings::init_language();
    let startup_path = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .find(|path| md_editor::platform::open_markdown::is_markdown_path(path))
        .or_else(|| std::env::var_os("MARKDOWN_EDITOR_RS_PATH").map(PathBuf::from));
    if let Some(path) = startup_path {
        run_from_path(path);
        return;
    }
    let (doc, title, notice) = match md_editor::store::recovery::startup() {
        Some((doc, title)) => (doc, title, None),
        None => (
            Doc::new(load_markdown("", editor_options())),
            APP_NAME.to_string(),
            None,
        ),
    };

    run(
        doc,
        RunConfig {
            title: title.into(),
            notice,
        },
    );
}
