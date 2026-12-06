use crate::ShellAssets;
use crate::open_document::StartupDocument;
use crate::shell::{CloseFind, Shell};
use gpui::{
    App, AppContext, Bounds, KeyBinding, Pixels, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowOptions, px,
};
use md_core::doc::Doc;
use md_core::document::{editor_options, load_markdown};
use md_theme::DocumentTheme;
use std::path::PathBuf;
use std::time::Instant;

use crate::Error;

pub struct RunConfig {
    pub title: SharedString,
    pub notice: Option<Error>,
}

pub fn run(doc: Doc, config: RunConfig) {
    run_prepared(move || (doc, None, config.notice), config.title, None);
}

type PreparedDocument = (
    Doc,
    Option<crate::platform::fs_atomic::DiskState>,
    Option<Error>,
);

pub fn run_from_path(path: PathBuf) {
    let title = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("markdown")
        .to_owned();
    md_render::cold_trace::mark_startup_document_pending();
    let startup = StartupDocument::start(path);
    run_prepared(
        || {
            let mut doc = Doc::new(load_markdown("", editor_options()));
            doc.set_read_only(true);
            (doc, None, None)
        },
        title.into(),
        Some(startup),
    );
}

fn run_prepared(
    prepare: impl FnOnce() -> PreparedDocument + 'static,
    title: SharedString,
    startup: Option<StartupDocument>,
) {
    md_render::cold_trace::mark_gpui();
    gpui_platform::application()
        .with_http_client(md_content::images::http_client())
        .with_assets(ShellAssets::from_crate_assets())
        .run(move |cx: &mut App| {
            md_render::cold_trace::log(&format!(
                "cold gpui run-callback after {:.1}ms",
                md_render::cold_trace::gpui_ms()
            ));
            cx.bind_keys([KeyBinding::new("escape", CloseFind, None)]);

            let theme = DocumentTheme::one_dark();
            let centered = || {
                Bounds::centered(
                    None,
                    gpui::size(
                        px(theme.chrome.window_width),
                        px(theme.chrome.window_height),
                    ),
                    cx,
                )
            };
            let displays: Vec<Bounds<Pixels>> = cx
                .displays()
                .iter()
                .map(|display| display.bounds())
                .collect();
            let saved = crate::store::window::WindowStore::discover()
                .and_then(|store| store.load())
                .filter(|geometry| geometry.center_is_visible(&displays));
            let window_bounds = match saved {
                Some(geometry) if geometry.maximized => {
                    WindowBounds::Maximized(geometry.restore_bounds())
                }
                Some(geometry) => WindowBounds::Windowed(geometry.restore_bounds()),
                None => WindowBounds::Windowed(centered()),
            };
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(window_bounds),
                    window_min_size: Some(gpui::size(
                        px(theme.chrome.window_min_width),
                        px(theme.chrome.window_min_height),
                    )),
                    titlebar: Some(TitlebarOptions {
                        title: Some(title.clone()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    app_id: Some(crate::app_icon::APP_ID.into()),
                    ..Default::default()
                },
                {
                    let startup_path_is_some = startup.is_some();
                    move |window, cx| {
                        let (doc, disk_state, notice) = prepare();
                        let shell = cx.new(|cx| Shell::new(doc, cx));
                        shell.update(cx, |s, cx| {
                            s.boot(notice, window, cx);
                            if let Some(disk_state) = disk_state {
                                s.set_startup_disk_state(disk_state, cx);
                            }
                            if let Some(startup) = startup {
                                s.open_startup_document(startup, window, cx);
                            }
                        });
                        observe_frame_after(window, "first-window", false);
                        if !startup_path_is_some {
                            observe_startup_document_frame(window);
                        }
                        #[cfg(feature = "bench-support")]
                        crate::interact_probe::spawn(window, shell.downgrade(), cx);
                        #[cfg(feature = "bench-support")]
                        crate::preview_probe::spawn(window, shell.downgrade(), cx);
                        let handle = shell.clone();
                        window.on_window_should_close(cx, move |window, cx| {
                            handle.update(cx, |s, cx| s.on_window_should_close(window, cx))
                        });
                        let flush_handle = shell.clone();
                        cx.on_window_closed(move |cx, _window_id| {
                            #[cfg(feature = "bench-support")]
                            let flushed = flush_handle.clone();
                            flush_handle.update(cx, |s, cx| {
                                s.flush_window_geometry();
                                #[cfg(feature = "bench-support")]
                                s.bench_report_media("close-before", cx);
                                s.release_media(cx);
                                #[cfg(feature = "bench-support")]
                                s.bench_report_media("close-after", cx);
                            });
                            #[cfg(feature = "bench-support")]
                            cx.defer(move |cx| {
                                flushed.update(cx, |s, cx| {
                                    s.bench_report_media("close-flushed", cx);
                                });
                            });
                        })
                        .detach();
                        shell
                    }
                },
            )
            .expect("open_window");
            crate::app_icon::apply();
            md_render::cold_trace::log(&format!(
                "cold open_window after {:.1}ms",
                md_render::cold_trace::gpui_ms()
            ));

            cx.on_window_closed(|cx, _window_id| cx.quit()).detach();
            cx.activate(true);
        });
}

fn observe_frame_after(window: &Window, stage: &'static str, exit_after: bool) {
    if !md_render::cold_trace::present_once_enabled() {
        return;
    }
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |_, cx| {
            let observed_at = Instant::now();
            #[cfg(windows)]
            // SAFETY: DwmFlush takes no pointers or handles and has no caller preconditions.
            let flush_ok = unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() >= 0 };
            #[cfg(not(windows))]
            let flush_ok = false;
            let dwm_flush_at = Instant::now();
            md_render::cold_trace::log_present(stage, observed_at, dwm_flush_at, flush_ok);
            if exit_after && md_render::cold_trace::stop_after_document_present() {
                // Let main drop the logging guard after this measured endpoint.
                cx.quit();
            }
        });
    });
}

pub(crate) fn observe_startup_document_frame(window: &Window) {
    observe_frame_after(window, "first-document", true);
}
