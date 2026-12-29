//! The key for TMDB, preferences and credits.

use crate::{APP_ID, app::App, i18n::tr, season::explain};
use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;
use telemeta_core::{Error, Tmdb};

const KEY_PAGE: &str = "https://www.themoviedb.org/settings/api";

const LANGUAGES: [(&str, &str); 16] = [
    ("en-US", "English"),
    ("de-DE", "Deutsch"),
    ("es-ES", "Español (España)"),
    ("es-MX", "Español (México)"),
    ("fr-FR", "Français"),
    ("it-IT", "Italiano"),
    ("nl-NL", "Nederlands"),
    ("pl-PL", "Polski"),
    ("pt-BR", "Português (Brasil)"),
    ("pt-PT", "Português (Portugal)"),
    ("sv-SE", "Svenska"),
    ("tr-TR", "Türkçe"),
    ("ru-RU", "Русский"),
    ("ja-JP", "日本語"),
    ("ko-KR", "한국어"),
    ("zh-CN", "简体中文"),
];

pub fn save(app: &App, change: impl FnOnce(&mut telemeta_core::Config)) {
    change(&mut app.config.borrow_mut());
    let saved = app.config.borrow().save();
    if let Err(e) = saved {
        app.say(&crate::i18n::trf("Settings could not be saved: {0}", &[&e]));
    }
}

/// An entry for the key and a button that checks it. `done` runs once TMDB accepts the key and it is saved.
pub fn key_form(app: &Rc<App>, done: impl Fn(&Rc<App>) + 'static) -> (gtk::Box, adw::PasswordEntryRow) {
    let entry = adw::PasswordEntryRow::builder().title(tr("API key or read access token")).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    list.append(&entry);
    let error = gtk::Label::builder().css_classes(["error", "caption"]).wrap(true).visible(false).build();
    let link = gtk::LinkButton::with_label(KEY_PAGE, &tr("Get a Free Key"));
    let accept = gtk::Button::builder()
        .label(tr("Continue"))
        .halign(gtk::Align::Center)
        .sensitive(false)
        .css_classes(["pill", "suggested-action"])
        .build();
    let form = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).build();
    form.append(&list);
    form.append(&error);
    form.append(&link);
    form.append(&accept);
    entry.connect_changed({
        let (accept, error) = (accept.clone(), error.clone());
        move |e| {
            accept.set_sensitive(!e.text().trim().is_empty());
            error.set_visible(false);
        }
    });
    entry.connect_entry_activated({
        let accept = accept.clone();
        move |_| accept.emit_clicked()
    });
    let (app, done, row) = (Rc::downgrade(app), Rc::new(done), entry.clone());
    accept.connect_clicked(move |button| {
        let key = row.text().trim().to_owned();
        let Some(app) = app.upgrade().filter(|_| !key.is_empty()) else { return };
        button.set_sensitive(false);
        button.set_label(&tr("Checking…"));
        let (done, error, button) = (done.clone(), error.clone(), button.clone());
        glib::spawn_future_local(async move {
            let tmdb = Tmdb::new(&key, "en-US", None);
            let result = gio::spawn_blocking(move || tmdb.check().map(|()| key))
                .await
                .unwrap_or(Err(Error::Answer(String::new())));
            button.set_sensitive(true);
            button.set_label(&tr("Continue"));
            match result {
                Ok(key) => {
                    save(&app, |c| c.key = key);
                    done(&app);
                }
                Err(e) => {
                    error.set_label(&explain(&e));
                    error.set_visible(true);
                }
            }
        });
    });
    (form, entry)
}

/// Asks for another key when TMDB stops accepting the one that is saved, then looks the shows up.
pub fn key(app: &Rc<App>) {
    let dialog = adw::Dialog::builder().title(tr("TMDB Key Needed")).content_width(420).build();
    let d = dialog.downgrade();
    let (form, entry) = key_form(app, move |app| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
        app.look_up_all();
    });
    let body = gtk::Label::builder()
        .label(tr("TMDB does not accept the saved key anymore. Enter a new one to continue."))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_start(24)
        .margin_end(24)
        .margin_bottom(24)
        .build();
    content.append(&body);
    content.append(&form);
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.set_focus(Some(&entry));
    dialog.present(Some(&app.ui.window));
}

pub fn preferences(app: &Rc<App>) {
    let (old_key, old_language, tidy) = {
        let c = app.config.borrow();
        (c.key.clone(), c.language.clone(), c.tidy)
    };
    let key = adw::PasswordEntryRow::builder().title(tr("API key or read access token")).text(&old_key).build();
    let names: Vec<&str> = LANGUAGES.iter().map(|l| l.1).collect();
    let language = adw::ComboRow::builder()
        .title(tr("Episode Titles"))
        .subtitle(tr("Choose the language of the library in Plex"))
        .model(&gtk::StringList::new(&names))
        .selected(LANGUAGES.iter().position(|l| l.0 == old_language).unwrap_or(0) as u32)
        .build();
    let source = adw::PreferencesGroup::builder().title("TMDB").build();
    source.set_header_suffix(Some(&gtk::LinkButton::with_label(KEY_PAGE, &tr("Get a Free Key"))));
    source.add(&key);
    source.add(&language);
    let tidy_row = adw::SwitchRow::builder()
        .title(tr("Rename Every File"))
        .subtitle(tr("Also give new names to files that already have the right episode number"))
        .active(tidy)
        .build();
    let naming = adw::PreferencesGroup::builder().title(tr("File Names")).build();
    naming.add(&tidy_row);
    let page = adw::PreferencesPage::new();
    page.add(&source);
    page.add(&naming);
    let dialog = adw::PreferencesDialog::new();
    dialog.add(&page);
    let app_now = app.clone();
    tidy_row.connect_active_notify(move |r| {
        save(&app_now, |c| c.tidy = r.is_active());
        app_now.refresh();
    });
    let app_later = app.clone();
    dialog.connect_closed(move |_| {
        let new_key = key.text().trim().to_owned();
        let new_language = LANGUAGES[language.selected() as usize % LANGUAGES.len()].0;
        if new_key == old_key && new_language == old_language {
            return;
        }
        save(&app_later, |c| {
            c.key = new_key;
            c.language = new_language.to_owned();
        });
        if app_later.config.borrow().key.is_empty() {
            app_later.close();
        } else if !app_later.entries.borrow().is_empty() {
            app_later.look_up_again();
        }
    });
    dialog.present(Some(&app.ui.window));
}

pub fn about(app: &Rc<App>) {
    adw::AboutDialog::builder()
        .application_name("Telemeta")
        .application_icon(APP_ID)
        .developer_name("nykouu")
        .version(env!("CARGO_PKG_VERSION"))
        .license_type(gtk::License::Gpl30)
        .comments(tr("This product uses the TMDB API but is not endorsed or certified by TMDB."))
        .website("https://www.themoviedb.org")
        .build()
        .present(Some(&app.ui.window));
}
