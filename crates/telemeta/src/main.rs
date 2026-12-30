mod app;
mod choose;
mod dialogs;
mod i18n;
mod orders;
mod place;
mod season;
mod sidebar;
mod window;

use adw::prelude::*;
use gtk::{gio, glib};
use std::{fs, path::Path};

pub const APP_ID: &str = "io.github.nykouu.Telemeta";

/// Where translations are: beside the program when it is installed or unpacked, else the system's.
fn locale_folder() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("TELEMETA_LOCALEDIR") {
        return dir.into();
    }
    let exe = std::env::current_exe().ok().and_then(|e| e.canonicalize().ok());
    let near = exe.as_deref().and_then(Path::parent).map(|bin| bin.join("../share/locale"));
    near.filter(|d| d.is_dir()).unwrap_or_else(|| "/usr/share/locale".into())
}

/// Makes the app icon available, also when the app is not installed.
fn load_icon(display: &gtk::gdk::Display) {
    let theme = glib::user_cache_dir().join("telemeta/icons");
    let file = theme.join(format!("hicolor/scalable/apps/{APP_ID}.svg"));
    let icon = include_str!("../data/icon.svg");
    if fs::read_to_string(&file).is_ok_and(|t| t == icon)
        || fs::create_dir_all(file.parent().unwrap()).and_then(|()| fs::write(&file, icon)).is_ok()
    {
        gtk::IconTheme::for_display(display).add_search_path(theme);
    }
    gtk::Window::set_default_icon_name(APP_ID);
}

fn main() -> glib::ExitCode {
    // SAFETY: nothing else runs yet, so no other thread reads the locale while it changes.
    unsafe { gettextrs::setlocale(gettextrs::LocaleCategory::LcAll, "") };
    let _ = gettextrs::bindtextdomain(i18n::DOMAIN, locale_folder());
    let _ = gettextrs::bind_textdomain_codeset(i18n::DOMAIN, "UTF-8");
    glib::set_application_name("Telemeta");
    let app = adw::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_OPEN).build();
    app.add_main_option(
        "version",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        &i18n::tr("Show the version and quit"),
        None,
    );
    // Answered before anything else starts, so it works without a display.
    app.connect_handle_local_options(|_, options| {
        if options.contains("version") {
            println!("Telemeta {}", env!("CARGO_PKG_VERSION"));
            return std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        std::ops::ControlFlow::Continue(())
    });
    app.connect_startup(|app| {
        let display = gtk::gdk::Display::default().expect("GTK has a display after it starts");
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("../data/style.css"));
        gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        load_icon(&display);
        for (action, keys) in [
            ("win.open", &["<Control>o"][..]),
            ("win.undo", &["<Control>z"]),
            ("win.rename", &["<Control>Return"]),
            ("win.reload", &["F5", "<Control>r"]),
            ("win.preferences", &["<Control>comma"]),
            ("window.close", &["<Control>w", "<Control>q"]),
        ] {
            app.set_accels_for_action(action, keys);
        }
    });
    app.connect_activate(|app| match app.active_window() {
        Some(w) => w.present(),
        None => drop(app::App::new(app)),
    });
    app.connect_open(|app, files, _| {
        let new = app::App::new(app);
        if let Some(file) = files.first() {
            new.open_file(file);
        }
    });
    app.run()
}
