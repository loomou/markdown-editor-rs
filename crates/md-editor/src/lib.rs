pub const APP_NAME: &str = "Markdown Editor RS";

pub mod app;
pub mod app_icon;
mod open_document;

#[cfg(feature = "bench-support")]
pub mod interact_probe;

#[cfg(feature = "bench-support")]
pub mod preview_probe;

pub mod measure;

pub mod shell;
pub mod view;

pub use md_editor_ui::{error, keymap, platform, store, ui};

#[deprecated(note = "the floating widgets were folded into view; use md_editor::view::find_bar")]
pub mod widgets {
    pub use crate::view::find_bar;
}

pub use error::Error;

pub use shell::{CloseFind, Shell};
pub use ui::icons::ShellAssets;
