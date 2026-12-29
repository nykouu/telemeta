//! The episodes of a season and the files for them.

use crate::{
    app::{App, Status, View, season_title},
    i18n::{tr, trf, trn},
    orders,
};
use adw::prelude::*;
use gtk::{gdk, gio, pango};
use std::rc::Rc;
use telemeta_core::{Error, Match, Outcome, Reason, Review, Slot};

fn status_page(icon: &str, title: &str, text: &str, button: Option<(&str, &str)>) -> adw::StatusPage {
    let page = adw::StatusPage::builder()
        .icon_name(icon)
        .title(title)
        .description(gtk::glib::markup_escape_text(text))
        .build();
    if let Some((label, action)) = button {
        page.set_child(Some(
            &gtk::Button::builder()
                .label(label)
                .action_name(action)
                .halign(gtk::Align::Center)
                .css_classes(["pill", "suggested-action"])
                .build(),
        ));
    }
    page
}

pub fn explain(e: &Error) -> String {
    match e {
        Error::Key => tr("TMDB does not accept the key"),
        Error::Offline(_) => tr("TMDB cannot be reached. Check the internet connection"),
        Error::NotFound => tr("TMDB does not have this show"),
        Error::Answer(e) => trf("TMDB gave an answer that Telemeta does not understand: {0}", &[e]),
    }
}

fn reason(m: &Match) -> Option<String> {
    if m.sure {
        return None;
    }
    Some(match m.reason {
        Reason::Title => tr("Similar title"),
        Reason::Date => tr("Date is not certain"),
        Reason::NumberAndRuntime => tr("Different title"),
        Reason::Neighbors => tr("Guessed from nearby files"),
        Reason::NumberOnly => tr("Only number matches"),
        Reason::RuntimeOnly => tr("Only runtime matches"),
        Reason::Manual => return None,
    })
}

/// The number in the name as it is now.
fn old_number(r: &Review, file: usize) -> String {
    let f = &r.files[file];
    let mut text = match (f.season(), f.parsed.episodes.first(), f.parsed.date) {
        (Some(s), Some(e), _) => Slot::new(s, *e).to_string(),
        (None, Some(e), _) => format!("E{e:02}"),
        (_, None, Some(d)) => format!("{}-{:02}-{:02}", d.year, d.month, d.day),
        _ => return tr("No number"),
    };
    if let [_, .., last] = f.parsed.episodes[..] {
        text += &format!("–{last:02}");
    }
    text
}

fn new_number(m: &Match) -> String {
    match m.slots[..] {
        [first, .., last] => format!("{first}–{:02}", last.number),
        _ => m.slots[0].to_string(),
    }
}

fn file_menu(r: &Review, file: usize, here: Option<u32>, doubtful: bool) -> gtk::MenuButton {
    let id = file as u32;
    let menu = gio::Menu::new();
    let item = |label: &str, action: &str| {
        let i = gio::MenuItem::new(Some(label), None);
        i.set_action_and_target_value(Some(action), Some(&id.to_variant()));
        i
    };
    let first = gio::Menu::new();
    if doubtful {
        first.append_item(&item(&tr("Confirm"), "win.confirm"));
    }
    first.append_item(&item(&tr("Choose Episode…"), "win.choose-episode"));
    let seasons = gio::Menu::new();
    for s in r.show.seasons().into_iter().filter(|s| Some(*s) != here) {
        let i = gio::MenuItem::new(Some(&season_title(&r.show, s)), None);
        i.set_action_and_target_value(Some("win.move-to-season"), Some(&(id, s).to_variant()));
        seasons.append_item(&i);
    }
    if seasons.n_items() > 0 {
        first.append_submenu(Some(&tr("Move to Season")), &seasons);
    }
    menu.append_section(None, &first);
    let last = gio::Menu::new();
    if here.is_some() {
        last.append_item(&item(&tr("Not an Episode"), "win.remove"));
    }
    last.append_item(&item(&tr("Show in Files"), "win.show-file"));
    menu.append_section(None, &last);
    gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .tooltip_text(tr("File Options"))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .menu_model(&menu)
        .build()
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .ellipsize(pango::EllipsizeMode::End)
        .css_classes(classes.to_vec())
        .build()
}

fn note(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder().label(text).css_classes(classes.to_vec()).build()
}

/// The two lines in the middle of a row, which take the space that is left.
fn texts(title: &str, name: &str) -> gtk::Box {
    let texts = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(3)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let title_label = label(title, &[]);
    let name_label = label(name, &["dim-label", "caption"]);
    name_label.set_ellipsize(pango::EllipsizeMode::Middle);
    texts.append(&title_label);
    texts.append(&name_label);
    show_cut_text(&texts, &[title_label, name_label]);
    texts
}

/// Shows the full text of labels that do not fit, while the pointer is over `area`.
pub fn show_cut_text(area: &impl IsA<gtk::Widget>, labels: &[gtk::Label]) {
    let labels: Vec<_> = labels.iter().map(gtk::prelude::ObjectExt::downgrade).collect();
    area.set_has_tooltip(true);
    area.connect_query_tooltip(move |_, _, _, _, tooltip| {
        let cut = labels.iter().filter_map(gtk::glib::WeakRef::upgrade).filter(|l| l.layout().is_ellipsized());
        let text = cut.map(|l| l.text().to_string()).collect::<Vec<_>>().join("\n");
        tooltip.set_text(Some(&text));
        !text.is_empty()
    });
}

fn drag_source(row: &gtk::ListBoxRow, file: usize, name: &str) {
    let source = gtk::DragSource::builder()
        .actions(gdk::DragAction::MOVE)
        .content(&gdk::ContentProvider::for_value(&(file as u32).to_value()))
        .build();
    let name = name.to_owned();
    source.connect_drag_begin(move |s, drag| {
        let icon =
            gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).css_classes(["dragged"]).build();
        icon.append(&label(&tr("Move to Another Episode"), &["heading"]));
        icon.append(&label(&name, &["dim-label", "caption"]));
        if let Ok(holder) = gtk::DragIcon::for_drag(drag).downcast::<gtk::DragIcon>() {
            holder.set_child(Some(&icon));
        }
        if let Some(row) = s.widget() {
            row.set_opacity(0.4);
        }
    });
    source.connect_drag_end(|s, _, _| {
        if let Some(row) = s.widget() {
            row.set_opacity(1.0);
        }
    });
    row.add_controller(source);
}

impl App {
    /// Draws the content anew, with the keyboard and the scroll position where they were.
    pub fn refresh_content(self: &Rc<Self>) {
        let focus = gtk::prelude::GtkWindowExt::focus(&self.ui.window);
        let row = focus.and_then(|f| f.ancestor(gtk::ListBoxRow::static_type())).and_downcast::<gtk::ListBoxRow>();
        let position = row.filter(|r| r.is_ancestor(&self.ui.content)).map(|r| r.index());
        let scroll = self.ui.scroll_position();
        self.draw_content();
        if let Some(position) = position
            && let Some(list) = self.ui.content.last_child().and_downcast::<gtk::ListBox>()
            && let Some(row) = list.row_at_index(position)
        {
            row.grab_focus();
        }
        let app = Rc::downgrade(self);
        // Once the new rows have their sizes.
        gtk::glib::idle_add_local_once(move || {
            if let Some(app) = app.upgrade() {
                app.ui.scroll_to(scroll);
            }
        });
    }

    fn draw_content(self: &Rc<Self>) {
        let ui = &self.ui;
        while let Some(child) = ui.content.first_child() {
            ui.content.remove(&child);
        }
        ui.banner.set_revealed(false);
        let (index, view) = self.selected.get();
        let entries = self.entries.borrow();
        let entry = entries.get(index);
        let review = entry.and_then(|e| e.review());
        ui.names.set_sensitive(review.is_some());
        ui.rename.set_visible(review.is_some());
        let Some(entry) = entry else { return };
        ui.title.set_title(&entry.title());
        let Some(review) = review else {
            ui.title.set_subtitle(&trn("{0} file", "{0} files", entry.group.files.len()));
            let page = match &entry.status {
                Status::Failed(Error::Key) => status_page(
                    "dialog-password-symbolic",
                    &tr("TMDB Key Needed"),
                    &tr("Episode lists come from The Movie Database"),
                    Some((&tr("Enter Key…"), "win.key")),
                ),
                Status::Failed(e) => status_page(
                    "dialog-warning-symbolic",
                    &tr("Show Not Found"),
                    &explain(e),
                    Some((&tr("Search…"), "win.change-show")),
                ),
                Status::Unclear(c) if c.is_empty() => status_page(
                    "edit-find-symbolic",
                    &tr("Show Not Found"),
                    &trf("TMDB has no show named “{0}”", &[&entry.title()]),
                    Some((&tr("Search…"), "win.change-show")),
                ),
                Status::Unclear(_) => status_page(
                    "dialog-question-symbolic",
                    &tr("Which Show Is This?"),
                    &trf("Several shows match “{0}”", &[&entry.title()]),
                    Some((&tr("Choose Show…"), "win.change-show")),
                ),
                _ => status_page("folder-videos-symbolic", &tr("Looking Up Show"), &entry.title(), None),
            };
            page.set_vexpand(true);
            ui.content.append(&page);
            return;
        };

        let order = orders::name(&review.show);
        ui.title.set_subtitle(&review.show.year.map_or_else(|| order.clone(), |y| format!("{y} • {order}")));
        let tidy = self.config.borrow().tidy;
        let ready = review.ready(tidy).len();
        let busy = self.is_busy();
        ui.rename.set_label(&if busy {
            tr("Renaming…")
        } else if ready > 0 {
            trn("Rename {0} File", "Rename {0} Files", ready)
        } else if review.doubtful().is_empty() {
            tr("All Done")
        } else {
            tr("Rename Files")
        });
        if let Some(action) = ui.window.lookup_action("rename").and_downcast::<gio::SimpleAction>() {
            action.set_enabled(ready > 0 && !busy);
        }

        let head = gtk::Box::builder().spacing(12).build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .valign(gtk::Align::Start)
            .build();
        let (title, summary) = match view {
            View::Season(season) => {
                let rows = review.rows(season);
                let missing = rows.iter().filter(|r| r.file.is_none()).count();
                let mut files: Vec<usize> = rows.iter().filter_map(|r| r.file).collect();
                files.dedup();
                let doubtful = files.iter().filter(|f| review.outcomes[**f].matched().is_some_and(|m| !m.sure)).count();
                if doubtful > 1 {
                    ui.banner.set_title(&trn("{0} match to check", "{0} matches to check", doubtful));
                    ui.banner.set_revealed(true);
                }
                for r in rows {
                    let slot = Slot::new(season, r.episode.number);
                    let title = if r.episode.title.is_empty() {
                        trf("Episode {0}", &[&r.episode.number])
                    } else {
                        r.episode.title.clone()
                    };
                    list.append(&self.episode_row(review, slot, &title, r.episode.minutes, r.file, r.continued, tidy));
                }
                let count = trn("{0} file", "{0} files", files.len());
                let summary = if missing > 0 { trf("{0}, {1} missing", &[&count, &missing]) } else { count };
                (season_title(&review.show, season), summary)
            }
            View::Leftover => {
                let files = review.leftover();
                for &f in &files {
                    list.append(&leftover_row(review, f));
                }
                (tr("Files Without an Episode"), trn("{0} file", "{0} files", files.len()))
            }
        };
        let heading = label(&title, &["title-2"]);
        heading.set_hexpand(true);
        head.append(&heading);
        head.append(&note(&summary, &["dim-label"]));
        let change = gtk::Button::builder()
            .label(tr("Episode Order…"))
            .action_name("win.change-order")
            .valign(gtk::Align::Center)
            .build();
        head.append(&change);
        ui.content.append(&head);
        if list.first_child().is_some() {
            ui.content.append(&list);
        } else {
            ui.content.append(&status_page("object-select-symbolic", &tr("Every File Has an Episode"), "", None));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn episode_row(
        self: &Rc<Self>,
        r: &Review,
        slot: Slot,
        title: &str,
        minutes: Option<u32>,
        file: Option<usize>,
        continued: bool,
        tidy: bool,
    ) -> gtk::ListBoxRow {
        let line = gtk::Box::builder().spacing(12).css_classes(["episode"]).build();
        let row = gtk::ListBoxRow::builder().activatable(false).child(&line).build();
        let number = note(&slot.number.to_string(), &["title-4", "dim-label", "numeric"]);
        number.set_width_chars(3);
        number.set_xalign(1.0);
        line.append(&number);

        let drop = gtk::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
        let app = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            let (Some(app), Ok(file)) = (app.upgrade(), value.get::<u32>()) else { return false };
            gtk::glib::idle_add_local_once(move || app.move_to_episode(file as usize, slot));
            true
        });
        row.add_controller(drop);

        let Some(file) = file else {
            line.add_css_class("missing");
            let text = match minutes {
                Some(m) => trf("No file • {0} min", &[&m]),
                None => tr("No file"),
            };
            line.append(&texts(title, &text));
            return row;
        };
        let Outcome::Matched(m) = &r.outcomes[file] else { return row };
        if continued {
            line.append(&texts(title, &tr("In the same file as the episode above")));
            return row;
        }
        let current = r.files[file].name();
        let new = r.destination(file).and_then(|d| Some(d.file_name()?.to_string_lossy().into_owned()));
        let changes = r.changes(file, tidy);
        let name = if self.new_names.get() && changes { new.as_deref().unwrap_or(&current) } else { &current };
        line.append(&texts(title, name));
        if let Some(why) = reason(m) {
            line.add_css_class("doubt");
            line.append(&note(&why, &["warning", "caption"]));
            let confirm = gtk::Button::builder().label(tr("Confirm")).valign(gtk::Align::Center).build();
            confirm.set_action_target_value(Some(&(file as u32).to_variant()));
            confirm.set_action_name(Some("win.confirm"));
            line.append(&confirm);
        }
        if let Some(from) = r.leaves(file).and_then(std::path::Path::file_name) {
            let from = from.to_string_lossy();
            let tip = trf("Moves out of “{0}”", &[&from]);
            let text = label(&trf("From {0}", &[&from]), &["caption", "dim-label"]);
            text.set_max_width_chars(18);
            text.set_tooltip_text(Some(&tip));
            line.append(&text);
        }
        if r.renumbered(file) {
            let numbers = gtk::Box::builder().spacing(6).valign(gtk::Align::Center).build();
            numbers.append(&note(&old_number(r, file), &["dim-label", "numeric"]));
            numbers.append(&gtk::Image::from_icon_name("go-next-symbolic"));
            numbers.append(&note(&new_number(m), &["accent", "heading", "numeric"]));
            line.append(&numbers);
        } else if !changes {
            line.append(&note(&tr("No change"), &["dim-label"]));
        } else if r.leaves(file).is_none() {
            line.append(&note(&tr("New name"), &["dim-label"]));
        }
        line.append(&file_menu(r, file, Some(slot.season), !m.sure));
        drag_source(&row, file, &current);
        row
    }
}

fn leftover_row(r: &Review, file: usize) -> gtk::ListBoxRow {
    let line = gtk::Box::builder().spacing(12).css_classes(["episode"]).build();
    let row = gtk::ListBoxRow::builder().activatable(false).child(&line).build();
    let f = &r.files[file];
    let text = match &r.outcomes[file] {
        Outcome::Duplicate(slot) => trf("Another file is already {0}", &[slot]),
        Outcome::Outside(title) => trf("This order has no place for “{0}”", &[title]),
        _ => match f.minutes {
            Some(m) => trf("No episode fits • {0} min", &[&(m.round() as u32)]),
            None => tr("No episode fits"),
        },
    };
    line.append(&texts(&f.name(), &text));
    line.append(&file_menu(r, file, None, false));
    drag_source(&row, file, &f.name());
    row
}
