//! Dialogs for choosing a show and an episode.

use crate::{
    app::{App, Status, season_title},
    i18n::{tr, trf, trn},
    season::{explain, show_cut_text},
};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use telemeta_core::{Choice, Slot, text::normalize};

fn poster(app: &App, path: Option<&str>) -> gtk::Picture {
    let picture = gtk::Picture::builder()
        .width_request(52)
        .height_request(78)
        .content_fit(gtk::ContentFit::Cover)
        .overflow(gtk::Overflow::Hidden)
        .margin_top(9)
        .margin_bottom(9)
        .css_classes(["poster"])
        .build();
    if let Some(path) = path {
        let (tmdb, path, p) = (app.tmdb(), path.to_owned(), picture.clone());
        glib::spawn_future_local(async move {
            if let Ok(Some(bytes)) = gio::spawn_blocking(move || tmdb.poster(&path)).await
                && let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes))
            {
                p.set_paintable(Some(&texture));
            }
        });
    }
    picture
}

struct Chooser {
    app: Rc<App>,
    index: usize,
    dialog: adw::Dialog,
    list: gtk::ListBox,
    pages: gtk::Stack,
    message: gtk::Label,
    accept: gtk::Button,
    picked: Cell<Option<u64>>,
    round: Cell<u64>,
    /// The first row, which makes one group of all.
    group: RefCell<Option<gtk::CheckButton>>,
}

/// Escape clears a search entry instead of closing the dialog, unless told otherwise.
fn close_on_escape(search: &gtk::SearchEntry, dialog: &adw::Dialog) {
    let dialog = dialog.downgrade();
    search.connect_stop_search(move |_| {
        if let Some(d) = dialog.upgrade() {
            d.close();
        }
    });
}

/// Lets the person choose what show an entry is.
pub fn dialog(app: &Rc<App>, index: usize) {
    let (name, known) = {
        let entries = app.entries.borrow();
        let Some(entry) = entries.get(index) else { return };
        let known = if let Status::Unclear(c) = &entry.status { Some(c.clone()) } else { None };
        (entry.group.folder.show.clone(), known)
    };
    let cancel = gtk::Button::with_label(&tr("Cancel"));
    let accept =
        gtk::Button::builder().label(tr("Use Show")).css_classes(["suggested-action"]).sensitive(false).build();
    let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&accept);
    let search = gtk::SearchEntry::builder().placeholder_text(tr("Search TMDB")).text(&name).build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .margin_start(3)
        .margin_end(3)
        .margin_top(3)
        .margin_bottom(6)
        .build();
    let message =
        gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).css_classes(["dim-label"]).build();
    let spinner =
        gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).valign(gtk::Align::Center).build();
    let pages = gtk::Stack::new();
    pages.add_named(
        &gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&list).build(),
        Some("list"),
    );
    pages.add_named(&spinner, Some("wait"));
    pages.add_named(&message, Some("message"));
    pages.set_vexpand(true);
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(15)
        .margin_top(6)
        .margin_bottom(12)
        .margin_start(21)
        .margin_end(21)
        .build();
    if known.as_ref().is_some_and(|k| k.len() > 1) {
        let intro = gtk::Label::builder().label(trf("Several shows match “{0}”", &[&name])).wrap(true).build();
        content.append(&intro);
    }
    content.append(&search);
    content.append(&pages);
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&header);
    let dialog =
        adw::Dialog::builder().title(tr("Choose Show")).content_width(580).content_height(500).child(&view).build();
    dialog.set_focus(Some(&search));
    close_on_escape(&search, &dialog);

    let chooser = Rc::new(Chooser {
        app: app.clone(),
        index,
        dialog: dialog.clone(),
        list,
        pages,
        message,
        accept: accept.clone(),
        picked: Cell::new(None),
        round: Cell::new(0),
        group: RefCell::default(),
    });
    cancel.connect_clicked({
        let d = dialog.downgrade();
        move |_| {
            if let Some(d) = d.upgrade() {
                d.close();
            }
        }
    });
    accept.connect_clicked({
        let c = Rc::downgrade(&chooser);
        move |_| {
            if let Some(c) = c.upgrade() {
                c.accept();
            }
        }
    });
    let first = Cell::new(true);
    // The dialog owns the chooser through this handler.
    let c = chooser.clone();
    search.connect_search_changed(move |s| {
        // The entry reports the name it begins with, which was searched for already.
        if !(first.replace(false) && s.text() == c.name()) {
            c.search(&s.text());
        }
    });
    match known.filter(|k| !k.is_empty()) {
        Some(known) => chooser.fill(&known),
        None => chooser.search(&name),
    }
    dialog.present(Some(&app.ui.window));
}

impl Chooser {
    fn name(&self) -> String {
        self.app.entries.borrow().get(self.index).map(|e| e.group.folder.show.clone()).unwrap_or_default()
    }

    fn say(&self, text: &str) {
        self.message.set_label(text);
        self.pages.set_visible_child_name("message");
    }

    fn search(self: &Rc<Self>, text: &str) {
        let round = self.round.get() + 1;
        self.round.set(round);
        self.picked.set(None);
        self.accept.set_sensitive(false);
        let text = text.trim().to_owned();
        if text.is_empty() {
            return self.say("");
        }
        self.pages.set_visible_child_name("wait");
        let (this, tmdb, group) =
            (Rc::downgrade(self), self.app.tmdb(), self.app.entries.borrow()[self.index].group.clone());
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || {
                let mut group = group;
                group.folder.show = text.clone();
                telemeta_core::compare(&tmdb, &group, tmdb.search(&text, None)?)
            })
            .await;
            let Some(this) = this.upgrade().filter(|t| t.round.get() == round) else { return };
            match found {
                Ok(Ok(found)) if found.is_empty() => this.say(&tr("No shows found")),
                Ok(Ok(found)) => this.fill(&found),
                Ok(Err(e)) => this.say(&explain(&e)),
                Err(_) => this.say(&tr("The search did not work")),
            }
        });
    }

    fn fill(self: &Rc<Self>, choices: &[Choice]) {
        self.list.remove_all();
        self.group.replace(None);
        for c in choices {
            let id = c.candidate.id;
            let check = gtk::CheckButton::builder().valign(gtk::Align::Center).build();
            let grouped = self.group.borrow().clone();
            match grouped {
                Some(first) => check.set_group(Some(&first)),
                None => drop(self.group.replace(Some(check.clone()))),
            }
            let this = Rc::downgrade(self);
            check.connect_toggled(move |b| {
                if let Some(this) = this.upgrade().filter(|_| b.is_active()) {
                    this.picked.set(Some(id));
                    this.accept.set_sensitive(true);
                }
            });
            let title = match c.candidate.year {
                Some(y) => format!("{} ({y})", c.candidate.name),
                None => c.candidate.name.clone(),
            };
            let mut lines = vec![];
            if let Some((n, all)) = c.titles {
                lines.push(if n == 0 {
                    tr("No episode titles match")
                } else {
                    trn("{0} of {1} episode titles matches", "{0} of {1} episode titles match", n)
                        .replace("{1}", &all.to_string())
                });
            }
            if !c.candidate.overview.is_empty() {
                lines.push(c.candidate.overview.clone());
            }
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&title)
                .subtitle(lines.join("\n"))
                .subtitle_lines(3)
                .activatable_widget(&check)
                .build();
            row.add_prefix(&poster(&self.app, c.candidate.poster.as_deref()));
            row.add_prefix(&check);
            self.list.append(&row);
        }
        if let Some(first) = &*self.group.borrow() {
            first.set_active(true);
        }
        self.pages.set_visible_child_name("list");
    }

    fn accept(self: &Rc<Self>) {
        let Some(id) = self.picked.get() else { return };
        self.accept.set_sensitive(false);
        self.pages.set_visible_child_name("wait");
        let (this, tmdb) = (self.clone(), self.app.tmdb());
        glib::spawn_future_local(async move {
            match gio::spawn_blocking(move || tmdb.show(id)).await {
                Ok(Ok(show)) => {
                    this.dialog.close();
                    this.app.use_show(this.index, show);
                }
                Ok(Err(e)) => this.say(&explain(&e)),
                Err(_) => this.say(&tr("The show could not be loaded")),
            }
        });
    }
}

/// Lets the person choose the episode for a file from all of the show.
pub fn episode(app: &Rc<App>, file: usize) {
    let entries = app.entries.borrow();
    let Some(review) = entries.get(app.selected.get().0).and_then(|e| e.review()) else { return };
    let Some(name) = review.files.get(file).map(telemeta_core::MediaFile::name) else { return };
    let search = gtk::SearchEntry::builder().placeholder_text(tr("Search Episodes")).build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .margin_start(3)
        .margin_end(3)
        .margin_top(3)
        .margin_bottom(6)
        .build();
    let dialog = adw::Dialog::builder().title(tr("Choose Episode")).content_width(520).content_height(560).build();
    let mut texts = vec![];
    for season in review.show.seasons() {
        for e in review.show.season(season) {
            let slot = Slot::new(season, e.number);
            let taken = review.file_at(slot).filter(|f| *f != file).map(|f| review.files[f].name());
            let title = if e.title.is_empty() { trf("Episode {0}", &[&e.number]) } else { e.title.clone() };
            let mut subtitle = trf("{0}, episode {1}", &[&season_title(&review.show, season), &e.number]);
            if taken.is_some() {
                subtitle = trf("{0} • Has a file", &[&subtitle]);
            }
            let row =
                adw::ActionRow::builder().use_markup(false).title(&title).subtitle(subtitle).activatable(true).build();
            let (a, d) = (Rc::downgrade(app), dialog.downgrade());
            row.connect_activated(move |_| {
                if let (Some(app), Some(dialog)) = (a.upgrade(), d.upgrade()) {
                    dialog.close();
                    app.move_to_episode(file, slot);
                }
            });
            list.append(&row);
            texts.push(normalize(&format!("{} {slot} {}x{}", e.title, season, e.number)));
        }
    }
    let wanted = Rc::new(RefCell::new(String::new()));
    let w = wanted.clone();
    list.set_filter_func(move |row| texts.get(row.index() as usize).is_none_or(|t| t.contains(&*w.borrow())));
    let l = list.clone();
    search.connect_search_changed(move |s| {
        wanted.replace(normalize(&s.text()));
        l.invalidate_filter();
    });
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_start(21)
        .margin_end(21)
        .margin_top(6)
        .build();
    let file_name = gtk::Label::builder()
        .label(name)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .css_classes(["dim-label"])
        .build();
    show_cut_text(&file_name, std::slice::from_ref(&file_name));
    content.append(&file_name);
    content.append(&search);
    content.append(
        &gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build(),
    );
    let view = adw::ToolbarView::builder().content(&content).build();
    view.add_top_bar(&adw::HeaderBar::new());
    dialog.set_child(Some(&view));
    dialog.set_focus(Some(&search));
    close_on_escape(&search, &dialog);
    dialog.present(Some(&app.ui.window));
}
