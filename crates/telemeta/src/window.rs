//! The parts of the window that stay the same.

use crate::{
    APP_ID,
    i18n::{tr, trf, trn},
};
use adw::prelude::*;
use gtk::gio;

pub struct Widgets {
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    pages: gtk::Stack,
    loading: gtk::Label,
    found: gtk::Label,
    setup: adw::Clamp,
    pub sidebar: gtk::ListBox,
    pub side_scroller: gtk::ScrolledWindow,
    pub split: adw::NavigationSplitView,
    pub content: gtk::Box,
    scroller: gtk::ScrolledWindow,
    pub title: adw::WindowTitle,
    pub names: gtk::Box,
    pub new_names: gtk::ToggleButton,
    pub rename: gtk::Button,
    pub banner: adw::Banner,
}

fn menu_button(menu: &gio::Menu) -> gtk::MenuButton {
    gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text(tr("Main Menu"))
        .menu_model(menu)
        .primary(true)
        .build()
}

fn menu(review: bool) -> gtk::MenuButton {
    let menu = gio::Menu::new();
    if review {
        let show = gio::Menu::new();
        show.append(Some(&tr("Open Folder…")), Some("win.open"));
        show.append(Some(&tr("Reload Folder")), Some("win.reload"));
        show.append(Some(&tr("Change Show…")), Some("win.change-show"));
        show.append(Some(&tr("Episode Order…")), Some("win.change-order"));
        menu.append_section(None, &show);
    }
    let undo = gio::Menu::new();
    undo.append(Some(&tr("Undo Last Rename")), Some("win.undo"));
    menu.append_section(None, &undo);
    let app = gio::Menu::new();
    app.append(Some(&tr("Preferences")), Some("win.preferences"));
    app.append(Some(&tr("About Telemeta")), Some("win.about"));
    menu.append_section(None, &app);
    menu_button(&menu)
}

fn splash() -> adw::ToolbarView {
    let button = gtk::Button::builder()
        .label(tr("Open Folder"))
        .action_name("win.open")
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    let page = adw::StatusPage::builder()
        .icon_name(APP_ID)
        .title("Telemeta")
        .description(tr("Open or drag in a folder to match its episodes"))
        .child(&button)
        .build();
    let header = adw::HeaderBar::builder().show_title(false).build();
    header.pack_end(&menu(false));
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&header);
    view
}

/// What is shown instead of the splash until there is a key for TMDB. The form for it is added later.
fn setup() -> (adw::ToolbarView, adw::Clamp) {
    let clamp = adw::Clamp::builder().maximum_size(400).build();
    let page = adw::StatusPage::builder()
        .icon_name(APP_ID)
        .title(tr("Connect to TMDB"))
        .description(tr(
            "Episode lists come from The Movie Database, the same source Plex uses. A key is free with an account.",
        ))
        .child(&clamp)
        .build();
    let about = gio::Menu::new();
    about.append(Some(&tr("About Telemeta")), Some("win.about"));
    let header = adw::HeaderBar::builder().show_title(false).build();
    header.pack_end(&menu_button(&about));
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&header);
    (view, clamp)
}

fn loading() -> (adw::ToolbarView, gtk::Label, gtk::Label) {
    let spinner = gtk::Spinner::builder().spinning(true).width_request(48).height_request(48).build();
    let label = gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).css_classes(["title-2"]).build();
    let found = gtk::Label::builder().css_classes(["dim-label", "numeric"]).build();
    let cancel = gtk::Button::builder()
        .label(tr("Cancel"))
        .action_name("win.cancel")
        .halign(gtk::Align::Center)
        .css_classes(["pill"])
        .build();
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(24)
        .valign(gtk::Align::Center)
        .vexpand(true)
        .build();
    page.append(&spinner);
    page.append(&label);
    page.append(&found);
    page.append(&cancel);
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&adw::HeaderBar::builder().show_title(false).build());
    (view, label, found)
}

impl Widgets {
    pub fn new(app: &adw::Application) -> Self {
        let sidebar = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .selection_mode(gtk::SelectionMode::Single)
            .build();
        let open = gtk::Button::builder()
            .icon_name("document-open-symbolic")
            .tooltip_text(tr("Open Another Folder"))
            .action_name("win.open")
            .build();
        let side_header = adw::HeaderBar::new();
        side_header.pack_start(&open);
        let side = adw::ToolbarView::new();
        side.add_top_bar(&side_header);
        let side_scroller =
            gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&sidebar).build();
        side.set_content(Some(&side_scroller));

        let current = gtk::ToggleButton::builder().label(tr("Current Names")).active(true).build();
        let new_names = gtk::ToggleButton::builder().label(tr("New Names")).group(&current).build();
        let names = gtk::Box::builder().css_classes(["linked"]).build();
        names.append(&current);
        names.append(&new_names);
        let title = adw::WindowTitle::new("", "");
        let rename = gtk::Button::builder().action_name("win.rename").css_classes(["suggested-action"]).build();
        let header = adw::HeaderBar::builder().title_widget(&title).build();
        header.pack_start(&names);
        header.pack_end(&menu(true));
        header.pack_end(&rename);
        let banner = adw::Banner::builder().button_label(tr("Confirm All")).action_name("win.confirm-all").build();
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .margin_top(24)
            .margin_bottom(24)
            .margin_start(12)
            .margin_end(12)
            .build();
        let clamp = adw::Clamp::builder().maximum_size(860).tightening_threshold(860).child(&content).build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&clamp)
            .build();
        let main = adw::ToolbarView::builder().content(&scroller).build();
        main.add_top_bar(&header);
        main.add_top_bar(&banner);
        let split = adw::NavigationSplitView::builder()
            .sidebar(&adw::NavigationPage::new(&side, "Telemeta"))
            .content(&adw::NavigationPage::new(&main, &tr("Episodes")))
            .min_sidebar_width(240.0)
            .max_sidebar_width(300.0)
            .build();

        let pages = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        let (setup_page, setup) = setup();
        pages.add_named(&splash(), Some("splash"));
        pages.add_named(&setup_page, Some("setup"));
        let (loading_page, loading, found) = loading();
        pages.add_named(&loading_page, Some("loading"));
        pages.add_named(&split, Some("review"));
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&pages));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Telemeta")
            .default_width(1160)
            .default_height(720)
            .width_request(360)
            .height_request(360)
            .content(&toasts)
            .build();
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 760sp").unwrap());
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        narrow.add_setter(&names, "visible", Some(&false.to_value()));
        window.add_breakpoint(narrow);
        Self {
            window,
            toasts,
            pages,
            loading,
            found,
            setup,
            sidebar,
            side_scroller,
            split,
            content,
            scroller,
            title,
            names,
            new_names,
            rename,
            banner,
        }
    }

    pub fn show_splash(&self) {
        self.pages.set_visible_child_name("splash");
    }

    pub fn show_setup(&self, form: &gtk::Box) {
        self.setup.set_child(Some(form));
        self.pages.set_visible_child_name("setup");
    }

    pub fn show_loading(&self, folder: &str) {
        self.loading.set_label(&trf("Looking in “{0}”", &[&folder]));
        self.set_found(0);
        self.pages.set_visible_child_name("loading");
    }

    pub fn set_found(&self, files: usize) {
        self.found.set_label(&if files == 0 {
            tr("Reading folders…")
        } else {
            trn("{0} video found", "{0} videos found", files)
        });
    }

    pub fn show_review(&self) {
        self.pages.set_visible_child_name("review");
    }

    pub fn scroll_position(&self) -> f64 {
        self.scroller.vadjustment().value()
    }

    pub fn scroll_to(&self, position: f64) {
        self.scroller.vadjustment().set_value(position);
    }
}
