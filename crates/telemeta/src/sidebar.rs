//! The shows and their seasons.

use crate::{
    app::{App, Entry, Status, View, season_title},
    choose,
    i18n::{tr, trf},
};
use adw::prelude::*;
use gtk::gdk;
use std::rc::Rc;

/// What a row stands for, stored on the row as its name.
enum Target {
    Show(usize),
    View(usize, View),
}

fn row(child: &impl IsA<gtk::Widget>, target: Option<&Target>) -> gtk::ListBoxRow {
    let name = match target {
        None => String::new(),
        Some(Target::Show(i)) => format!("show {i}"),
        Some(Target::View(i, View::Leftover)) => format!("left {i}"),
        Some(Target::View(i, View::Season(s))) => format!("season {i} {s}"),
    };
    let on = target.is_some();
    gtk::ListBoxRow::builder().child(child).name(name).selectable(on).activatable(on).build()
}

fn target(name: &str) -> Option<Target> {
    let mut words = name.split(' ');
    let kind = words.next()?;
    let index = words.next()?.parse().ok()?;
    Some(match kind {
        "show" => Target::Show(index),
        "left" => Target::View(index, View::Leftover),
        _ => Target::View(index, View::Season(words.next()?.parse().ok()?)),
    })
}

fn line(text: &str, classes: &[&str]) -> (gtk::Box, gtk::Label) {
    let line = gtk::Box::builder().spacing(8).css_classes(classes.to_vec()).build();
    let label =
        gtk::Label::builder().label(text).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
    line.append(&label);
    (line, label)
}

fn note(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).css_classes(["dimmed", "dim-label", "numeric", "caption"]).build()
}

fn warning(text: &str) -> gtk::Image {
    gtk::Image::builder().icon_name("dialog-warning-symbolic").tooltip_text(text).css_classes(["warning"]).build()
}

impl App {
    pub fn refresh_sidebar(self: &Rc<Self>) {
        let list = &self.ui.sidebar;
        self.sidebar_due.set(false);
        // The rows are made anew, and the keyboard and the scroll position should stay where they were.
        let scroll = self.ui.side_scroller.vadjustment().value();
        let app = Rc::downgrade(self);
        gtk::glib::idle_add_local_once(move || {
            if let Some(app) = app.upgrade() {
                app.ui.side_scroller.vadjustment().set_value(scroll);
            }
        });
        let focused = list.focus_child().is_some();
        list.remove_all();
        let entries = self.entries.borrow();
        let several = entries.len() > 1;
        for (i, e) in entries.iter().enumerate() {
            if i != self.selected.get().0 || e.listed.get().is_none() {
                e.listed.set(Some(e.needs_review()));
            }
        }
        let listed = |e: &Entry| e.listed.get() == Some(true);
        let sections = [
            (tr("Needs Review"), entries.iter().enumerate().filter(|(_, e)| listed(e)).collect::<Vec<_>>()),
            (
                tr("Looking Up"),
                entries.iter().enumerate().filter(|(_, e)| matches!(e.status, Status::Waiting)).collect(),
            ),
            (tr("Ready"), entries.iter().enumerate().filter(|(_, e)| e.review().is_some() && !listed(e)).collect()),
        ];
        for (title, shows) in sections {
            if shows.is_empty() {
                continue;
            }
            if several {
                let label =
                    gtk::Label::builder().label(title).xalign(0.0).css_classes(["nav-title", "dim-label"]).build();
                list.append(&row(&label, None));
            }
            for (i, entry) in shows {
                self.add_show(i, entry);
            }
        }
        if focused && let Some(row) = list.selected_row() {
            row.grab_focus();
        }
    }

    fn add_show(self: &Rc<Self>, index: usize, entry: &Entry) {
        let list = &self.ui.sidebar;
        let (selected, view) = self.selected.get();
        let open = index == selected && entry.review().is_some();
        let (line, label) = line(&entry.title(), &[]);
        if open {
            label.add_css_class("heading");
        }
        let arrow = if open { "pan-down-symbolic" } else { "pan-end-symbolic" };
        line.prepend(&gtk::Image::from_icon_name(arrow));
        match &entry.status {
            Status::Waiting => line.append(&gtk::Spinner::builder().spinning(true).build()),
            Status::Unclear(c) if c.is_empty() => line.append(&note(&tr("Not found"))),
            Status::Unclear(_) => line.append(&note(&tr("Which show?"))),
            Status::Failed(_) => line.append(&warning(&tr("Not found"))),
            Status::Ready(r) if !open => {
                let n = r.ready(self.config.borrow().tidy).len();
                if n > 0 {
                    line.append(&note(&trf("{0} to rename", &[&n])));
                } else if entry.needs_review() {
                    line.append(&warning(&tr("Has matches to check")));
                } else {
                    line.append(
                        &gtk::Image::builder().icon_name("object-select-symbolic").css_classes(["dim-label"]).build(),
                    );
                }
            }
            Status::Ready(_) => {}
        }
        let show = row(&line, Some(&Target::Show(index)));
        list.append(&show);
        if index == selected && !open {
            list.select_row(Some(&show));
        }
        let Some(review) = entry.review().filter(|_| open) else { return };

        for season in review.show.seasons() {
            let rows = review.rows(season);
            let have = rows.iter().filter(|r| r.file.is_some()).count();
            let doubt = rows.iter().filter_map(|r| review.outcomes[r.file?].matched()).any(|m| !m.sure);
            let (line, _) = self::line(&season_title(&review.show, season), &["season-row"]);
            if doubt {
                line.append(&warning(&tr("Has a match to check")));
            }
            line.append(&note(&trf("{0} of {1}", &[&have, &rows.len()])));
            let item = row(&line, Some(&Target::View(index, View::Season(season))));
            let drop = gtk::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
            let app = Rc::downgrade(self);
            drop.connect_drop(move |_, value, _, _| {
                let (Some(app), Ok(file)) = (app.upgrade(), value.get::<u32>()) else { return false };
                // The row goes away with this change, so the drop has to be over first.
                gtk::glib::idle_add_local_once(move || app.move_to_season(file as usize, season));
                true
            });
            item.add_controller(drop);
            list.append(&item);
            if view == View::Season(season) {
                list.select_row(Some(&item));
            }
        }
        let left = review.leftover().len();
        if left > 0 || view == View::Leftover {
            let (line, _) = self::line(&tr("No Episode"), &["season-row"]);
            if left > 0 {
                line.append(&warning(&tr("Files without an episode")));
            }
            line.append(&note(&left.to_string()));
            let item = row(&line, Some(&Target::View(index, View::Leftover)));
            list.append(&item);
            if view == View::Leftover {
                list.select_row(Some(&item));
            }
        }
    }

    pub fn sidebar_activated(self: &Rc<Self>, position: i32) {
        let name = self.ui.sidebar.row_at_index(position).map(|r| r.widget_name());
        match name.and_then(|n| target(&n)) {
            Some(Target::Show(i)) => {
                self.select(i, None);
                let unclear = matches!(self.entries.borrow()[i].status, Status::Unclear(_));
                self.ui.split.set_show_content(true);
                if unclear {
                    choose::dialog(self, i);
                }
            }
            Some(Target::View(i, view)) => {
                self.select(i, Some(view));
                self.ui.split.set_show_content(true);
            }
            None => {}
        }
    }
}
