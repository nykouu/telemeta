//! What a window knows and does: the open folder, its shows, and renaming.

use crate::{
    choose, dialogs,
    i18n::{tr, trf, trn},
    orders, place,
    window::Widgets,
};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use telemeta_core::{
    Choice, Config, Error, Group, History, Home, Lookup, Numbers, Outcome, Progress, RenameError, Review, Show, Slot,
    Tmdb,
};

pub enum Status {
    Waiting,
    Unclear(Rc<Vec<Choice>>),
    Failed(Error),
    Ready(Box<Review>),
}

pub struct Entry {
    pub group: Group,
    pub status: Status,
    /// Whether it is listed under "Needs Review". The open show stays where it is while it changes.
    pub listed: Cell<Option<bool>>,
}

/// What an action of the window does with its parameter.
type Handler = Rc<dyn Fn(&Rc<App>, Option<&glib::Variant>)>;

/// What the content shows beside a show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Season(u32),
    /// Files that have no episode.
    Leftover,
}

impl Entry {
    pub fn title(&self) -> String {
        match &self.status {
            Status::Ready(r) => r.show.name.clone(),
            _ if self.group.folder.show.is_empty() => tr("Unknown Show"),
            _ => self.group.folder.show.clone(),
        }
    }

    pub fn review(&self) -> Option<&Review> {
        match &self.status {
            Status::Ready(r) => Some(r),
            _ => None,
        }
    }

    pub fn needs_review(&self) -> bool {
        match &self.status {
            Status::Waiting => false,
            Status::Unclear(_) | Status::Failed(_) => true,
            Status::Ready(r) => !r.doubtful().is_empty(),
        }
    }

    /// Where to begin: the first season with something to look at or to rename.
    fn first_view(&self, tidy: bool) -> View {
        let Some(r) = self.review() else { return View::Leftover };
        let of = |i: &usize| r.outcomes[*i].matched().map(|m| m.slots[0].season);
        let doubtful = r.doubtful();
        if let Some(s) = doubtful.iter().filter_map(of).min() {
            return View::Season(s);
        }
        if !r.leftover().is_empty() {
            return View::Leftover;
        }
        let any = r.ready(tidy).iter().filter_map(of).min();
        let first = (0..r.files.len()).filter_map(|i| of(&i)).min();
        View::Season(any.or(first).unwrap_or(1))
    }
}

pub struct App {
    pub ui: Widgets,
    pub config: RefCell<Config>,
    pub entries: RefCell<Vec<Entry>>,
    pub selected: Cell<(usize, View)>,
    pub new_names: Cell<bool>,
    root: RefCell<Option<PathBuf>>,
    /// A folder to open once there is a key.
    later: RefCell<Option<PathBuf>>,
    /// The sidebar is drawn again in a moment.
    pub sidebar_due: Cell<bool>,
    /// The scan that is running.
    scan: RefCell<Option<Arc<Progress>>>,
    history: History,
    /// Goes up with each folder, so that answers for an older one are dropped.
    round: Cell<u64>,
    waiting: RefCell<VecDeque<usize>>,
    /// How a show looked before a rename, by the time of that rename.
    before: RefCell<Vec<(u64, usize, Review)>>,
    /// While files are moved, nothing else changes.
    busy: Cell<bool>,
    toast: RefCell<Option<adw::Toast>>,
}

impl App {
    pub fn new(application: &adw::Application) -> Rc<Self> {
        let app = Rc::new(Self {
            ui: Widgets::new(application),
            config: RefCell::new(Config::load(&glib::user_config_dir().join("telemeta/config.json"))),
            entries: RefCell::default(),
            selected: Cell::new((0, View::Leftover)),
            new_names: Cell::new(false),
            root: RefCell::default(),
            later: RefCell::default(),
            sidebar_due: Cell::new(false),
            scan: RefCell::default(),
            history: History::new(glib::user_data_dir().join("telemeta/renames")),
            round: Cell::new(0),
            waiting: RefCell::default(),
            before: RefCell::default(),
            busy: Cell::new(false),
            toast: RefCell::default(),
        });
        app.connect();
        app.show_start();
        app.ui.window.present();
        app
    }

    pub fn tmdb(&self) -> Tmdb {
        let c = self.config.borrow();
        Tmdb::new(&c.key, &c.language, Some(glib::user_cache_dir().join("telemeta/tmdb")))
    }

    pub fn say(&self, text: &str) {
        self.show_toast(adw::Toast::builder().title(text).use_markup(false).build());
    }

    fn say_with(&self, text: &str, label: &str, action: impl Fn() + 'static) {
        let toast = adw::Toast::builder().title(text).use_markup(false).button_label(label).timeout(10).build();
        toast.connect_button_clicked(move |_| action());
        self.show_toast(toast);
    }

    fn show_toast(&self, toast: adw::Toast) {
        // The newest message replaces the one before, instead of waiting for it.
        if let Some(old) = self.toast.replace(Some(toast.clone())) {
            old.dismiss();
        }
        self.ui.toasts.add_toast(toast);
    }

    fn connect(self: &Rc<Self>) {
        let add = |name: &str, kind: Option<&glib::VariantTy>, f: Handler| {
            let action = gio::SimpleAction::new(name, kind);
            let app = Rc::downgrade(self);
            action.connect_activate(move |_, v| {
                let (app, f, v) = (app.clone(), f.clone(), v.cloned());
                // The menu it came from closes first. A dialog would else give the focus back to that menu.
                glib::idle_add_local_once(move || {
                    if let Some(app) = app.upgrade() {
                        f(&app, v.as_ref());
                    }
                });
            });
            self.ui.window.add_action(&action);
        };
        add("open", None, Rc::new(|a, _| a.pick_folder()));
        add("cancel", None, Rc::new(|a, _| a.cancel()));
        add("reload", None, Rc::new(|a, _| a.reload()));
        add("undo", None, Rc::new(|a, _| a.undo()));
        add("rename", None, Rc::new(|a, _| a.rename()));
        add(
            "preferences",
            None,
            Rc::new(|a, _| {
                if a.has_key() {
                    dialogs::preferences(a);
                }
            }),
        );
        add("key", None, Rc::new(|a, _| dialogs::key(a)));
        add("about", None, Rc::new(|a, _| dialogs::about(a)));
        add("change-show", None, Rc::new(|a, _| choose::dialog(a, a.selected.get().0)));
        add("change-order", None, Rc::new(|a, _| orders::dialog(a)));
        add("confirm-all", None, Rc::new(|a, _| a.confirm_all()));
        let two = glib::VariantTy::new("(uu)").unwrap();
        let one = Some(glib::VariantTy::UINT32);
        add(
            "move-to-season",
            Some(two),
            Rc::new(|a, v| {
                if let Some((file, season)) = v.and_then(glib::Variant::get::<(u32, u32)>) {
                    a.move_to_season(file as usize, season);
                }
            }),
        );
        let with_file = |f: fn(&Rc<Self>, usize)| -> Handler {
            Rc::new(move |a, v| {
                if let Some(file) = v.and_then(glib::Variant::get::<u32>) {
                    f(a, file as usize);
                }
            })
        };
        add(
            "confirm",
            one,
            with_file(|a, f| {
                a.change(|r| r.confirm(f));
            }),
        );
        add(
            "remove",
            one,
            with_file(|a, f| {
                a.change(|r| r.remove(f));
            }),
        );
        add("choose-episode", one, with_file(choose::episode));
        add("show-file", one, with_file(Self::show_file));

        let app = Rc::downgrade(self);
        self.ui.sidebar.connect_row_activated(move |_, row| {
            if let Some(app) = app.upgrade() {
                app.sidebar_activated(row.index());
            }
        });
        let app = Rc::downgrade(self);
        self.ui.new_names.connect_toggled(move |b| {
            if let Some(app) = app.upgrade() {
                app.new_names.set(b.is_active());
                app.refresh_content();
            }
        });
        let drop = gtk::DropTarget::new(gtk::gdk::FileList::static_type(), gtk::gdk::DragAction::COPY);
        let app = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            let file = value.get::<gtk::gdk::FileList>().ok().and_then(|l| l.files().first().cloned());
            match (app.upgrade(), file) {
                (Some(app), Some(file)) => {
                    app.open_file(&file);
                    true
                }
                _ => false,
            }
        });
        self.ui.window.add_controller(drop);
        // The window owns what it shows, for as long as it is open.
        let keep = RefCell::new(Some(self.clone()));
        self.ui.window.connect_close_request(move |_| {
            if keep.borrow().as_ref().is_some_and(|a| a.busy.get()) {
                return glib::Propagation::Stop;
            }
            keep.take();
            glib::Propagation::Proceed
        });
    }

    fn has_key(&self) -> bool {
        !self.config.borrow().key.is_empty()
    }

    /// The splash, or before it the setup, which leads to the folder that was asked for.
    fn show_start(self: &Rc<Self>) {
        if self.has_key() {
            return self.ui.show_splash();
        }
        let (form, entry) = dialogs::key_form(self, |app| {
            app.show_start();
            let later = app.later.take();
            if let Some(path) = later {
                app.open(&path);
            }
        });
        self.ui.show_setup(&form);
        entry.grab_focus();
    }

    fn pick_folder(self: &Rc<Self>) {
        if !self.has_key() {
            return;
        }
        let dialog = gtk::FileDialog::builder().title(tr("Open Folder")).modal(true).build();
        if let Some(root) = &*self.root.borrow() {
            dialog.set_initial_folder(Some(&gio::File::for_path(root)));
        }
        let app = self.clone();
        glib::spawn_future_local(async move {
            match dialog.select_folder_future(Some(&app.ui.window)).await {
                Ok(folder) => app.open_file(&folder),
                Err(e) if e.matches(gtk::DialogError::Dismissed) || e.matches(gtk::DialogError::Cancelled) => {}
                // The desktop's chooser is another program, and the portal between it and this one loses
                // every address that is not a local file, such as `smb://nas/media`. All that arrives
                // is that something was chosen. GTK's own chooser has no portal in between, and stands in
                // for this one time: the next folder may be one that the desktop does pass on.
                Err(_) => {
                    app.pick_folder_here();
                    app.say(&tr("The desktop did not pass the folder on. This often happens with network folders"));
                }
            }
        });
    }

    /// Lets the person choose a folder in a dialog of GTK, which knows network folders.
    #[allow(deprecated)]
    fn pick_folder_here(self: &Rc<Self>) {
        let dialog = gtk::FileChooserDialog::new(
            Some(&tr("Choose the Folder Again")),
            Some(&self.ui.window),
            gtk::FileChooserAction::SelectFolder,
            &[(&tr("Cancel"), gtk::ResponseType::Cancel), (&tr("Open"), gtk::ResponseType::Accept)],
        );
        dialog.set_modal(true);
        dialog.set_default_response(gtk::ResponseType::Accept);
        // Where it was, else at the first share that is connected.
        let share = || gio::VolumeMonitor::get().mounts().into_iter().map(|m| m.root()).find(|r| !r.is_native());
        let start = self.root.borrow().as_ref().map(gio::File::for_path).or_else(share);
        if let Some(start) = start {
            let _ = dialog.set_current_folder(Some(&start));
        }
        let app = self.clone();
        dialog.connect_response(move |dialog, response| {
            let chosen = dialog.file().filter(|_| response == gtk::ResponseType::Accept);
            dialog.destroy();
            if let Some(folder) = chosen {
                app.open_file(&folder);
            }
        });
        dialog.present();
    }

    /// Opens a folder that may be on the network.
    pub fn open_file(self: &Rc<Self>, file: &gio::File) {
        let (app, file) = (self.clone(), file.clone());
        glib::spawn_future_local(async move {
            match place::path_of(&file, &app.ui.window).await {
                Ok(path) => app.open(&path),
                Err(e) => app.say(&trf("“{0}” could not be opened: {1}", &[&file.parse_name(), &e])),
            }
        });
    }

    /// Stops looking for episodes, and goes back to what was open before.
    fn cancel(self: &Rc<Self>) {
        let Some(scan) = self.scan.take() else { return };
        scan.cancel.store(true, Ordering::Relaxed);
        self.round.set(self.round.get() + 1);
        if self.entries.borrow().is_empty() {
            return self.show_start();
        }
        self.ui.show_review();
        self.look_up_all();
    }

    fn reload(self: &Rc<Self>) {
        let root = self.root.borrow().clone();
        if let Some(root) = root {
            self.open(&root);
        }
    }

    pub fn open(self: &Rc<Self>, path: &Path) {
        if self.busy.get() {
            return;
        }
        if !self.has_key() {
            self.later.replace(Some(path.to_owned()));
            return;
        }
        if let Some(older) = self.scan.take() {
            older.cancel.store(true, Ordering::Relaxed);
        }
        let progress = Arc::new(Progress::default());
        self.scan.replace(Some(progress.clone()));
        let round = self.round.get() + 1;
        self.round.set(round);
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        self.ui.show_loading(&name);
        let (weak, shown) = (Rc::downgrade(self), progress.clone());
        glib::timeout_add_local(Duration::from_millis(150), move || match weak.upgrade() {
            Some(app) if app.round.get() == round && app.scan.borrow().is_some() => {
                app.ui.set_found(shown.found.load(Ordering::Relaxed));
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
        let (app, path, start) = (self.clone(), path.to_owned(), std::time::Instant::now());
        glib::spawn_future_local(async move {
            let found = gio::spawn_blocking(move || {
                // A file stands for the folder that it is in.
                let root = if path.is_dir() { path } else { path.parent().unwrap_or(&path).to_owned() };
                let root = root.canonicalize().unwrap_or(root);
                telemeta_core::scan_with(&root, &place::list, &progress).map(|scan| (root, scan))
            })
            .await;
            if app.round.get() != round {
                return;
            }
            app.scan.take();
            if let Ok(Ok((_, scan))) = &found {
                glib::g_debug!("telemeta", "{} shows found in {:?}", scan.groups.len(), start.elapsed());
            }
            let (root, scan) = match found {
                Ok(Ok(found)) => found,
                Ok(Err(e)) => {
                    app.close();
                    return app.say(&trf("“{0}” could not be read: {1}", &[&name, &e]));
                }
                Err(_) => {
                    app.close();
                    return app.say(&trf("“{0}” could not be read", &[&name]));
                }
            };
            if scan.groups.is_empty() {
                app.close();
                return app.say(&trf("No video files in “{0}”", &[&name]));
            }
            app.root.replace(Some(root));
            app.before.borrow_mut().clear();
            app.entries.replace(
                scan.groups
                    .into_iter()
                    .map(|group| Entry { group, status: Status::Waiting, listed: Cell::new(None) })
                    .collect(),
            );
            app.selected.set((0, View::Leftover));
            app.ui.show_review();
            app.refresh();
            app.look_up_all();
            if scan.unread > 0 {
                app.say(&trn("{0} folder could not be read", "{0} folders could not be read", scan.unread));
            }
        });
    }

    /// Leaves the folder.
    pub fn close(self: &Rc<Self>) {
        self.round.set(self.round.get() + 1);
        self.root.replace(None);
        self.entries.borrow_mut().clear();
        self.show_start();
    }

    /// Looks every show up that has no answer yet, a few at a time.
    pub fn look_up_all(self: &Rc<Self>) {
        let again: VecDeque<usize> = {
            let mut entries = self.entries.borrow_mut();
            let open = entries.iter_mut().enumerate().filter(|(_, e)| !matches!(e.status, Status::Ready(_)));
            open.map(|(i, e)| {
                e.status = Status::Waiting;
                e.listed.set(None);
                i
            })
            .collect()
        };
        self.round.set(self.round.get() + 1);
        self.waiting.replace(again);
        self.refresh();
        for _ in 0..4 {
            self.look_up_next();
        }
    }

    /// Starts over with what TMDB says, after its settings changed.
    pub fn look_up_again(self: &Rc<Self>) {
        for e in self.entries.borrow_mut().iter_mut() {
            if let Status::Ready(r) = &e.status {
                e.group.files.clone_from(&r.files);
                e.group.home = r.home.clone();
            }
            e.status = Status::Waiting;
        }
        self.before.borrow_mut().clear();
        self.look_up_all();
    }

    fn look_up_next(self: &Rc<Self>) {
        let Some(index) = self.waiting.borrow_mut().pop_front() else { return };
        let group = self.entries.borrow()[index].group.clone();
        let (tmdb, round, app) = (self.tmdb(), self.round.get(), self.clone());
        let orders = self.config.borrow().orders.clone();
        glib::spawn_future_local(async move {
            let status = gio::spawn_blocking(move || match telemeta_core::lookup(&tmdb, &group) {
                Ok(Lookup::Found(show)) => {
                    let order = orders.get(&show.id).cloned();
                    review_of(&tmdb, group, show, order).map(Ok)
                }
                Ok(Lookup::Unclear(c)) => Ok(Err(c)),
                Err(e) => Err(e),
            })
            .await;
            if app.round.get() != round {
                return;
            }
            let status = match status {
                Ok(Ok(Ok(review))) => Status::Ready(Box::new(review)),
                Ok(Ok(Err(choices))) => Status::Unclear(Rc::new(choices)),
                Ok(Err(e)) => Status::Failed(e),
                Err(_) => Status::Failed(Error::Answer(tr("internal error"))),
            };
            let key = matches!(status, Status::Failed(Error::Key));
            app.set_status(index, status);
            if key {
                // The others would fail in the same way.
                app.waiting.borrow_mut().clear();
                app.round.set(round + 1);
                return dialogs::key(&app);
            }
            app.look_up_next();
        });
    }

    fn set_status(self: &Rc<Self>, index: usize, status: Status) {
        {
            let entry = &mut self.entries.borrow_mut()[index];
            entry.status = status;
            entry.listed.set(None);
        }
        if self.selected.get().0 == index {
            self.select(index, None);
        } else if !self.sidebar_due.replace(true) {
            // In a large library many shows are found in a short time, and are drawn together.
            let app = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(200), move || {
                if let Some(app) = app.upgrade().filter(|a| a.sidebar_due.get()) {
                    app.refresh_sidebar();
                }
            });
        }
    }

    pub fn use_show(self: &Rc<Self>, index: usize, show: Show) {
        let group = {
            let mut entries = self.entries.borrow_mut();
            let entry = &mut entries[index];
            if let Status::Ready(r) = &entry.status {
                entry.group.files.clone_from(&r.files);
                entry.group.home = r.home.clone();
            }
            entry.group.clone()
        };
        self.set_status(index, Status::Waiting);
        let (app, round, tmdb) = (self.clone(), self.round.get(), self.tmdb());
        let order = self.config.borrow().orders.get(&show.id).cloned();
        glib::spawn_future_local(async move {
            let review = gio::spawn_blocking(move || review_of(&tmdb, group, show, order)).await;
            if app.round.get() != round {
                return;
            }
            let review = review.unwrap_or_else(|_| Err(Error::Answer(tr("internal error"))));
            app.set_status(index, review.map_or_else(Status::Failed, |r| Status::Ready(Box::new(r))));
        });
    }

    /// Shows a show in another order, and remembers that for the next time its folder is opened.
    pub fn use_order(self: &Rc<Self>, index: usize, review: Review, order: Option<String>) {
        dialogs::save(self, |c| {
            match order {
                Some(order) => c.orders.insert(review.show.id, order),
                None => c.orders.remove(&review.show.id),
            };
        });
        self.set_status(index, Status::Ready(Box::new(review)));
    }

    /// Shows a season, or the one of the show that needs it most.
    pub fn select(self: &Rc<Self>, index: usize, view: Option<View>) {
        let tidy = self.config.borrow().tidy;
        let view = view.or_else(|| Some(self.entries.borrow().get(index)?.first_view(tidy)));
        self.selected.set((index, view.unwrap_or(View::Leftover)));
        self.ui.scroll_to(0.0);
        self.refresh();
    }

    pub fn refresh(self: &Rc<Self>) {
        self.refresh_sidebar();
        self.refresh_content();
    }

    /// Changes the show that is open, unless its files are being moved.
    pub fn change<T>(self: &Rc<Self>, f: impl FnOnce(&mut Review) -> T) -> Option<T> {
        if self.busy.get() {
            return None;
        }
        let out = match &mut self.entries.borrow_mut().get_mut(self.selected.get().0)?.status {
            Status::Ready(r) => f(r),
            _ => return None,
        };
        self.refresh();
        Some(out)
    }

    fn confirm_all(self: &Rc<Self>) {
        if let (_, View::Season(season)) = self.selected.get() {
            self.change(|r| r.confirm_season(season));
        }
    }

    /// Changes one file and offers to take that back.
    fn change_with_undo(self: &Rc<Self>, text: &str, before: Vec<Outcome>) {
        let (app, index) = (Rc::downgrade(self), self.selected.get().0);
        let of = {
            let entries = self.entries.borrow();
            let Some(r) = entries.get(index).and_then(Entry::review) else { return };
            (r.show.id, r.show.order.as_ref().map(|o| o.id.clone()))
        };
        self.say_with(text, &tr("Undo"), move || {
            let Some(app) = app.upgrade() else { return };
            if app.selected.get().0 == index {
                app.change(|r| {
                    let same = (r.show.id, r.show.order.as_ref().map(|o| o.id.clone())) == of;
                    if same && r.outcomes.len() == before.len() {
                        r.outcomes.clone_from(&before);
                    }
                });
            }
        });
    }

    pub fn move_to_season(self: &Rc<Self>, file: usize, season: u32) {
        let result = self.change(|r| {
            if r.outcomes.get(file)?.matched().is_some_and(|m| m.slots[0].season == season) {
                return None;
            }
            let before = r.outcomes.clone();
            Some((before, r.place_in_season(file, season)))
        });
        match result.flatten() {
            Some((before, Some(slot))) => {
                self.change_with_undo(&trf("Moved to {0}, episode {1}", &[&season_name(season), &slot.number]), before);
            }
            Some((_, None)) => self.say(&trf("Every episode of {0} has a file", &[&season_name(season)])),
            None => {}
        }
    }

    pub fn move_to_episode(self: &Rc<Self>, file: usize, slot: Slot) {
        let result = self.change(|r| {
            let old = r.outcomes.get(file)?;
            if old.matched().is_some_and(|m| m.slots.contains(&slot)) {
                return None;
            }
            let before = r.outcomes.clone();
            r.place(file, slot);
            Some(before)
        });
        if let Some(before) = result.flatten() {
            self.change_with_undo(
                &trf("Moved to {0}, episode {1}", &[&season_name(slot.season), &slot.number]),
                before,
            );
        }
    }

    fn show_file(self: &Rc<Self>, file: usize) {
        let path = self
            .entries
            .borrow()
            .get(self.selected.get().0)
            .and_then(|e| Some(e.review()?.files.get(file)?.path.clone()));
        let Some(path) = path else { return };
        let app = self.clone();
        glib::spawn_future_local(async move {
            let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(path)));
            if launcher.open_containing_folder_future(Some(&app.ui.window)).await.is_err() {
                app.say(&tr("The folder could not be opened"));
            }
        });
    }

    fn rename(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let index = self.selected.get().0;
        let tidy = self.config.borrow().tidy;
        let Some(review) = self.entries.borrow().get(index).and_then(Entry::review).cloned() else { return };
        let files = review.ready(tidy);
        if files.is_empty() {
            return;
        }
        let moves = review.moves(&files);
        let mut keep: Vec<PathBuf> = self.root.borrow().iter().cloned().collect();
        if let Home::Existing(dir) = &review.home {
            keep.push(dir.clone());
        }
        self.set_busy(true);
        let (history, count, app) = (self.history.clone(), files.len(), self.clone());
        glib::spawn_future_local(async move {
            let mut after = review.clone();
            let done = gio::spawn_blocking(move || {
                history.apply(&moves, count, &keep).map(|batch| {
                    after.moved(&moves);
                    (batch, after)
                })
            })
            .await;
            app.set_busy(false);
            match done {
                Ok(Ok((batch, after))) => {
                    app.before.borrow_mut().push((batch.time, index, review));
                    app.entries.borrow_mut()[index].status = Status::Ready(Box::new(after));
                    app.refresh();
                    let again = Rc::downgrade(&app);
                    app.say_with(&trn("{0} File Renamed", "{0} Files Renamed", count), &tr("Undo"), move || {
                        if let Some(app) = again.upgrade() {
                            app.undo();
                        }
                    });
                }
                Ok(Err(e)) => app.rename_failed(&e),
                Err(_) => app.reload(),
            }
        });
    }

    fn rename_failed(self: &Rc<Self>, e: &RenameError) {
        let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let body = match e {
            RenameError::Exists(p) => {
                trf("“{0}” already exists in its folder. Move or delete that file, then try again.", &[&name(p)])
            }
            RenameError::Twice(p) => trf("Two files would be named “{0}”.", &[&name(p)]),
            RenameError::Failed { file, error } => trf("“{0}” could not be moved: {1}", &[&name(file), error]),
            RenameError::Journal(e) => trf("The undo history could not be written: {0}", &[e]),
            RenameError::Stuck { file, error, left } => trf(
                "“{0}” could not be moved: {1}. {2} other files could not be moved back and have their new names.",
                &[&name(file), error, left],
            ),
        };
        let stuck = matches!(e, RenameError::Stuck { .. });
        let heading = if stuck { tr("Only Some Files Were Renamed") } else { tr("No Files Were Renamed") };
        let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
        dialog.add_response("close", &tr("Close"));
        dialog.present(Some(&self.ui.window));
        if stuck {
            self.reload();
        }
    }

    fn undo(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let Some(batch) = self.history.last() else { return self.say(&tr("Nothing to undo")) };
        self.set_busy(true);
        let (history, app) = (self.history.clone(), self.clone());
        glib::spawn_future_local(async move {
            let (time, files) = (batch.time, batch.files);
            let left = gio::spawn_blocking(move || history.undo(&batch)).await.unwrap_or(usize::MAX);
            app.set_busy(false);
            let known = {
                let mut before = app.before.borrow_mut();
                before.iter().position(|(t, ..)| *t == time).map(|i| before.remove(i))
            };
            match known.filter(|_| left == 0) {
                Some((_, index, review)) => {
                    app.entries.borrow_mut()[index].status = Status::Ready(Box::new(review));
                    app.refresh();
                }
                None => app.reload(),
            }
            app.say(&if left == 0 {
                trn("{0} File Has Its Old Name Again", "{0} Files Have Their Old Names Again", files)
            } else {
                tr("Some files were moved since, and stay where they are")
            });
        });
    }

    fn set_busy(self: &Rc<Self>, busy: bool) {
        self.busy.set(busy);
        self.refresh_content();
    }

    pub fn is_busy(&self) -> bool {
        self.busy.get()
    }
}

/// Matches files in the order that was chosen for the show before, if there was one.
fn review_of(tmdb: &Tmdb, group: Group, show: Show, order: Option<String>) -> Result<Review, Error> {
    let Some(order) = order else { return Ok(Review::new(group, show)) };
    match tmdb.in_order(&show, &order) {
        Ok(ordered) => Ok(Review::in_order(group, show, ordered, &Numbers::Detect { otherwise_target: true })),
        // It was deleted on TMDB.
        Err(Error::NotFound) => Ok(Review::new(group, show)),
        Err(e) => Err(e),
    }
}

/// The name of a season, which can be that of a story arc.
pub fn season_title(show: &Show, season: u32) -> String {
    show.names.get(&season).map_or_else(|| season_name(season), |name| trf("{0}. {1}", &[&season, name]))
}

pub fn season_name(season: u32) -> String {
    if season == 0 { tr("Specials") } else { trf("Season {0}", &[&season]) }
}
