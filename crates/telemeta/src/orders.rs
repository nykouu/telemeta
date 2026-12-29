//! The dialog for choosing between the order of TMDB and the episode groups that people made there.

use crate::{
    app::App,
    i18n::{tr, trf, trn},
    season::explain,
};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::RefCell, rc::Rc};
use telemeta_core::{Error, Numbers, Order, OrderKind, Review, Show, Tmdb};

/// The name of the order a show is in.
pub fn name(show: &Show) -> String {
    show.order.as_ref().map_or_else(|| tr("TMDB Order"), title)
}

fn title(order: &Order) -> String {
    if order.name.trim().is_empty() { kind(order.kind) } else { order.name.trim().to_owned() }
}

fn kind(kind: OrderKind) -> String {
    match kind {
        OrderKind::AirDate => tr("Original Air Date"),
        OrderKind::Absolute => tr("Absolute"),
        OrderKind::Dvd => tr("DVD"),
        OrderKind::Digital => tr("Digital"),
        OrderKind::StoryArc => tr("Story Arcs"),
        OrderKind::Production => tr("Production"),
        OrderKind::Tv => tr("TV"),
        OrderKind::Other => tr("Other Order"),
    }
}

/// Reads an order from TMDB, or takes the one of TMDB itself for `None`.
fn load(tmdb: &Tmdb, base: &Show, id: Option<&str>) -> Result<Show, Error> {
    id.map_or_else(|| Ok(base.clone()), |id| tmdb.in_order(base, id))
}

struct Chooser {
    app: Rc<App>,
    index: usize,
    dialog: adw::Dialog,
    pages: gtk::Stack,
    message: adw::StatusPage,
    accept: gtk::Button,
    checks: RefCell<Vec<gtk::CheckButton>>,
    /// Which order the files have now: find out, that of TMDB, or one of the others.
    numbers: adw::ComboRow,
    orders: RefCell<Vec<Order>>,
}

pub fn dialog(app: &Rc<App>) {
    let index = app.selected.get().0;
    let Some(base) = app.entries.borrow().get(index).and_then(|e| Some(e.review()?.base.clone())) else { return };

    let cancel = gtk::Button::with_label(&tr("Cancel"));
    let accept =
        gtk::Button::builder().label(tr("Use Order")).css_classes(["suggested-action"]).sensitive(false).build();
    let header = adw::HeaderBar::builder().show_end_title_buttons(false).show_start_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&accept);
    let spinner = gtk::Spinner::builder()
        .spinning(true)
        .width_request(32)
        .height_request(32)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    let message = adw::StatusPage::builder().css_classes(["compact"]).build();
    let numbers = adw::ComboRow::builder()
        .title(tr("Files Are Numbered In"))
        .subtitle(tr("The order that the file names follow now"))
        .build();
    let pages = gtk::Stack::builder().vexpand(true).build();
    pages.add_named(&spinner, Some("wait"));
    pages.add_named(&message, Some("message"));
    let view = adw::ToolbarView::builder().content(&pages).build();
    view.add_top_bar(&header);
    let dialog =
        adw::Dialog::builder().title(tr("Episode Order")).content_width(560).content_height(600).child(&view).build();
    let chooser = Rc::new(Chooser {
        app: app.clone(),
        index,
        dialog: dialog.clone(),
        pages,
        message,
        accept: accept.clone(),
        checks: RefCell::default(),
        numbers,
        orders: RefCell::default(),
    });
    let d = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = d.upgrade() {
            d.close();
        }
    });
    // The dialog owns the chooser through this handler.
    let c = chooser.clone();
    accept.connect_clicked(move |_| c.accept());
    let (weak, tmdb) = (Rc::downgrade(&chooser), app.tmdb());
    glib::spawn_future_local(async move {
        let found = gio::spawn_blocking(move || tmdb.orders(base.id)).await;
        let Some(this) = weak.upgrade() else { return };
        match found {
            Ok(Ok(orders)) if orders.is_empty() => {
                this.say(&tr("No Other Orders"), &tr("Nobody has made episode groups for this show on TMDB"));
            }
            Ok(Ok(orders)) => this.fill(orders),
            Ok(Err(e)) => this.say(&tr("Orders Not Found"), &explain(&e)),
            Err(_) => this.say(&tr("Orders Not Found"), ""),
        }
    });
    dialog.present(Some(&app.ui.window));
}

impl Chooser {
    fn say(&self, title: &str, text: &str) {
        self.message.set_title(title);
        self.message.set_description(Some(&glib::markup_escape_text(text)));
        self.pages.set_visible_child_name("message");
    }

    fn fill(&self, orders: Vec<Order>) {
        let current = {
            let entries = self.app.entries.borrow();
            let review = entries.get(self.index).and_then(|e| e.review());
            review.and_then(|r| Some(r.show.order.as_ref()?.id.clone()))
        };
        let group = adw::PreferencesGroup::builder()
            .title(tr("Name Files In"))
            .description(tr(
                "Plex only knows TMDB’s own order. Choose another one if Plex uses the same order from TheTVDB for this show, or if the files are for another player",
            ))
            .build();
        let mut checks: Vec<gtk::CheckButton> = vec![];
        let mut add = |title: &str, subtitle: &str, active: bool| {
            let check = gtk::CheckButton::builder().valign(gtk::Align::Center).build();
            check.set_group(checks.first());
            check.set_active(active);
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(title)
                .subtitle(subtitle)
                .subtitle_lines(3)
                .activatable_widget(&check)
                .build();
            row.add_prefix(&check);
            group.add(&row);
            checks.push(check);
        };
        add(&tr("TMDB Order"), &tr("What Plex expects, unless it is set to another order"), current.is_none());
        let mut names = vec![tr("Detect Automatically"), tr("TMDB Order")];
        for o in &orders {
            let seasons = trn("{0} season", "{0} seasons", o.seasons as usize);
            let episodes = trn("{0} episode", "{0} episodes", o.episodes as usize);
            let mut text = trf("{0} • {1}, {2}", &[&kind(o.kind), &seasons, &episodes]);
            if !o.description.trim().is_empty() {
                text = format!("{text}\n{}", o.description.split_whitespace().collect::<Vec<_>>().join(" "));
            }
            add(&title(o), &text, current.as_ref() == Some(&o.id));
            names.push(title(o));
        }
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        self.numbers.set_model(Some(&gtk::StringList::new(&names)));
        let now = adw::PreferencesGroup::builder()
            .title(tr("Current Names"))
            .description(tr("Titles and dates in the file names tell the order. Set it yourself if they have none"))
            .build();
        now.add(&self.numbers);
        let page = adw::PreferencesPage::new();
        page.add(&group);
        page.add(&now);
        self.pages.add_named(&page, Some("list"));
        self.pages.set_visible_child_name("list");
        self.checks.replace(checks);
        self.orders.replace(orders);
        self.accept.set_sensitive(true);
    }

    fn accept(self: &Rc<Self>) {
        let orders = self.orders.borrow();
        let picked = self.checks.borrow().iter().position(gtk::CheckButton::is_active).unwrap_or(0);
        let id = |i: usize| orders.get(i).map(|o| o.id.clone());
        let target = picked.checked_sub(1).and_then(id);
        let from = self.numbers.selected() as usize;
        let source = from.checked_sub(2).and_then(id);
        let (review, group): (Review, _) = {
            let entries = self.app.entries.borrow();
            let Some(entry) = entries.get(self.index) else { return };
            let Some(review) = entry.review() else { return };
            (review.clone(), entry.group.clone())
        };
        self.accept.set_sensitive(false);
        self.pages.set_visible_child_name("wait");
        let (this, tmdb, chosen) = (self.clone(), self.app.tmdb(), target.clone());
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || {
                let show = load(&tmdb, &review.base, target.as_deref())?;
                let numbers = match from {
                    0 => Numbers::Detect { otherwise_target: false },
                    _ if source == target => Numbers::Target,
                    _ => Numbers::Of(Box::new(load(&tmdb, &review.base, source.as_deref())?)),
                };
                Ok::<_, Error>(review.reordered(group, show, &numbers))
            })
            .await;
            match done {
                Ok(Ok(review)) => {
                    this.dialog.close();
                    this.app.use_order(this.index, review, chosen);
                }
                Ok(Err(e)) => this.say(&tr("Order Not Loaded"), &explain(&e)),
                Err(_) => this.say(&tr("Order Not Loaded"), ""),
            }
        });
    }
}
