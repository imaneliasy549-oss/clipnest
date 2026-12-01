//! The settings window.
//!
//! A clipboard manager's settings are nine lines of `key = value` that nobody
//! should have to find, and a setting that can only be changed by editing a file
//! is a setting most people will never change. This is that same file with a
//! window in front of it - not a second store: `config.ini` stays the single
//! source of truth, the comments in it survive an edit (see
//! `Config::save_preserving`), and the daemon is told to re-read it rather than
//! being restarted.
//!
//! Two things are deliberate. Every limit is a spin row with the *same* bounds
//! `config.rs` clamps to, so the window and the file cannot disagree about what
//! is allowed - `the_window_allows_what_the_file_allows` is what holds the two
//! tables together. And the second page answers "is this actually working": the
//! facts `clipnest doctor` prints, each with the one button that fixes it.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gdk;

use crate::config::{self, Config, PanelPaste, BYTES_PER_MB};
use crate::i18n::{self, t};
use crate::paste;
use crate::{app, install};

/// Its own application id: the daemon holds `dev.clipnest.Panel`, and a settings
/// window that took the same id would either join the daemon's process or fail to
/// start, depending on the order the two happened in.
const APP_ID: &str = "dev.clipnest.Settings";

/// The bounds of every numeric setting, as `(key, lowest, highest)`.
///
/// These are the same four arguments `config.rs` passes to `bounded`, and the
/// test at the bottom of this file is what keeps them from drifting: the window
/// must not offer a value the file would clamp away, or the other way round.
const RANGES: [(&str, i64, i64); 7] = [
    ("max_items", 1, 100_000),
    ("image_budget_mb", 0, 1_000_000),
    ("max_text_mb", 0, 64),
    ("max_image_mb", 0, 1024),
    ("panel_limit", 1, 1000),
    ("poll_interval_ms", 100, 10_000),
    ("max_age_days", 0, 3650),
];

fn range(key: &str) -> (i64, i64) {
    RANGES
        .iter()
        .find(|(name, _, _)| *name == key)
        .map(|(_, low, high)| (*low, *high))
        .unwrap_or((0, 100))
}

/// One row per setting, kept so the window can be read back and reset.
///
/// The panel shortcut is deliberately not here: it does not live in
/// `config.ini`, it lives in GNOME's own keybindings, and the row that changes
/// it writes there instead (see `shortcut_row`).
struct Fields {
    max_items: adw::SpinRow,
    image_budget_mb: adw::SpinRow,
    max_text_mb: adw::SpinRow,
    max_image_mb: adw::SpinRow,
    panel_limit: adw::SpinRow,
    poll_interval_ms: adw::SpinRow,
    max_age_days: adw::SpinRow,
    paste_key: adw::EntryRow,
    panel_paste: adw::ComboRow,
    language: adw::ComboRow,
    default_tab: adw::ComboRow,
    passwords_tab: adw::SwitchRow,
    mask_secrets: adw::SwitchRow,
    skip_apps: adw::EntryRow,
}

/// A numeric row: the bounds for `key`, and a unit hint in the subtitle.
fn spin(
    key: &'static str,
    title: &'static str,
    subtitle: &'static str,
    value: i64,
    step: f64,
) -> adw::SpinRow {
    let (low, high) = range(key);
    let row = adw::SpinRow::with_range(low as f64, high as f64, step);
    row.set_title(t(title));
    row.set_subtitle(t(subtitle));
    row.set_value(value as f64);
    row
}

/// The settings as the widgets currently show them.
///
/// Returns the messages to show instead when something does not make sense, so a
/// half-valid window cannot quietly write a file the daemon would reject.
fn collect(fields: &Fields) -> Result<Config, Vec<String>> {
    let mut problems = Vec::new();
    let paste_key = match fields.paste_key.text().trim() {
        // The same spellings the file accepts, so a value typed here and the same
        // value typed into the file mean the same thing.
        "" | "none" | "off" | "no" => None,
        spelled => match paste::Accelerator::parse(spelled) {
            Ok(accelerator) => Some(accelerator),
            Err(err) => {
                problems.push(err);
                None
            }
        },
    };

    let language = match fields.language.selected() {
        1 => Some(i18n::Lang::En),
        2 => Some(i18n::Lang::Fa),
        // `auto` - and a settings file with no `language` line at all, which is
        // the same state: the locale decides.
        _ => None,
    };

    if !problems.is_empty() {
        return Err(problems);
    }

    // The combo lists the tabs in `Tab::ALL` order, so the index is the tab.
    let default_tab = crate::kind::Tab::ALL
        .get(fields.default_tab.selected() as usize)
        .copied()
        .unwrap_or(crate::kind::Tab::All);

    Ok(Config {
        max_items: fields.max_items.value() as i64,
        image_budget_bytes: fields.image_budget_mb.value() as i64 * BYTES_PER_MB,
        max_text_bytes: fields.max_text_mb.value() as i64 * BYTES_PER_MB,
        max_image_bytes: fields.max_image_mb.value() as i64 * BYTES_PER_MB,
        panel_limit: fields.panel_limit.value() as i64,
        poll_interval_ms: fields.poll_interval_ms.value() as u32,
        max_age_days: fields.max_age_days.value() as i64,
        paste_key,
        panel_paste: PanelPaste::ALL
            .get(fields.panel_paste.selected() as usize)
            .copied()
            .unwrap_or_default(),
        language,
        default_tab,
        // A switch row keeps its state in its `active` property.
        passwords_tab: fields.passwords_tab.is_active(),
        mask_secrets: fields.mask_secrets.is_active(),
        // The same parser the file uses, so `keepassxc, bitwarden` typed here
        // and the same line in the file cannot mean two different things.
        skip_apps: config::app_list(&fields.skip_apps.text()),
    })
}

/// Writes the settings and asks the running daemon to use them.
///
/// Returns the message to show. The two steps are reported separately on purpose:
/// "saved" and "in force" are different facts, and a window that reports only the
/// first is exactly how a setting ends up looking applied while the daemon keeps
/// using the old limits.
fn apply(config: &Config) -> String {
    let mut notes = match config.save_preserving(&Config::path()) {
        Ok(notes) => notes,
        Err(err) => return format!("{}: {err}", t("cannot write the settings file")),
    };

    match crate::bus_call("Reload", None) {
        Ok(reply) => {
            for index in 0..reply.child_value(1).n_children() {
                if let Some(note) = reply.child_value(1).child_value(index).str() {
                    notes.push(note.to_string());
                }
            }
            if notes.is_empty() {
                format!(
                    "{} \u{00b7} {}",
                    t("Saved"),
                    t("the daemon is using them now")
                )
            } else {
                format!(
                    "{} \u{00b7} {}: {}",
                    t("Saved"),
                    t("the daemon kept these lines unchanged"),
                    notes.join("; ")
                )
            }
        }
        // Saved but not in force, and worth saying out loud: without a running
        // daemon there is nobody to re-read the file yet.
        Err(_) => format!(
            "{} \u{00b7} {}",
            t("Saved"),
            t("the daemon is not running, so these are saved for its next start")
        ),
    }
}

/// A row that only reports something, with the value on the right.
fn info_row(title: &'static str, value: &str, subtitle: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(t(title));
    let label = gtk::Label::new(Some(value));
    label.add_css_class("dim-label");
    row.add_suffix(&label);
    if !subtitle.is_empty() {
        row.set_subtitle(subtitle);
    }
    row
}

pub fn run() -> std::process::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_activate(build);
    app.run_with_args::<&str>(&[]);
    std::process::ExitCode::SUCCESS
}

fn build(app: &adw::Application) {
    if gdk::Display::default().is_none() {
        eprintln!("clipnest: no display, so the settings window cannot open");
        return;
    }
    // One switch for the whole window, before any widget exists: a half-mirrored
    // dialog (an RTL label inside an LTR row) is worse than either direction.
    gtk::Widget::set_default_direction(if i18n::is_rtl() {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
    });

    let loaded = Config::load();
    let base = loaded.config.clone();
    let fields = fields_for(&base);

    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(t("Settings"))
        .default_width(560)
        .default_height(720)
        .build();

    let header = adw::HeaderBar::new();
    let apply_button = gtk::Button::with_label(t("Apply"));
    apply_button.add_css_class("suggested-action");
    header.pack_start(&apply_button);
    let reset = gtk::Button::with_label(t("Reset everything"));
    header.pack_end(&reset);

    let toasts = adw::ToastOverlay::new();
    let view = adw::PreferencesPage::new();

    // ---- the settings themselves ------------------------------------------
    let limits = adw::PreferencesGroup::new();
    limits.set_title(t("History"));
    limits.set_description(Some(t(
        "The settings file is the same file 'clipnest config' prints",
    )));

    for row in &[
        fields.max_items.clone().upcast::<adw::PreferencesRow>(),
        fields.image_budget_mb.clone().upcast(),
        fields.max_text_mb.clone().upcast(),
        fields.max_image_mb.clone().upcast(),
        fields.panel_limit.clone().upcast(),
        fields.poll_interval_ms.clone().upcast(),
        fields.max_age_days.clone().upcast(),
        fields.language.clone().upcast(),
    ] {
        limits.add(row);
    }
    view.add(&limits);

    // ---- what the panel shows ---------------------------------------------
    let panel = adw::PreferencesGroup::new();
    panel.set_title(t("Panel"));
    panel.set_description(Some(t(
        "How the clipboard list looks and behaves when you open it",
    )));
    for row in &[
        fields.default_tab.clone().upcast::<adw::PreferencesRow>(),
        fields.panel_paste.clone().upcast(),
        fields.paste_key.clone().upcast(),
        shortcut_row(&window, &toasts).upcast(),
    ] {
        panel.add(row);
    }
    view.add(&panel);

    // ---- privacy -----------------------------------------------------------
    let privacy = adw::PreferencesGroup::new();
    privacy.set_title(t("Privacy"));
    privacy.set_description(Some(t(
        "Nothing leaves this machine; these decide what is kept at all",
    )));
    for row in &[
        fields.passwords_tab.clone().upcast::<adw::PreferencesRow>(),
        fields.mask_secrets.clone().upcast(),
        fields.skip_apps.clone().upcast(),
    ] {
        privacy.add(row);
    }
    view.add(&privacy);

    // ---- lines the file could not be understood ---------------------------
    //
    // Shown rather than dropped: the file is edited by hand as well as here, and
    // a typo in it is otherwise only visible through `clipnest config`.
    if !loaded.notes.is_empty() {
        let problems = adw::PreferencesGroup::new();
        problems.set_title(t(
            "the settings file has lines that could not be understood",
        ));
        for note in &loaded.notes {
            let row = adw::ActionRow::new();
            row.set_title(note);
            problems.add(&row);
        }
        view.add(&problems);
    }

    let fields = Rc::new(RefCell::new(fields));
    let apply_now: Rc<dyn Fn()> = {
        let fields = fields.clone();
        let toasts = toasts.clone();
        Rc::new(move || {
            let fields = fields.borrow();
            match collect(&fields) {
                Ok(config) => toasts.add_toast(adw::Toast::new(&apply(&config))),
                Err(problems) => {
                    // Logged as well as shown: a toast is gone in four seconds,
                    // and the same complaint from `clipnest config` should be
                    // findable in the journal.
                    for problem in problems {
                        eprintln!("clipnest: {problem}");
                        toasts.add_toast(adw::Toast::new(&problem));
                    }
                }
            }
        })
    };

    {
        let apply_now = apply_now.clone();
        apply_button.connect_clicked(move |_| apply_now());
    }
    {
        let fields = fields.clone();
        let apply_now = apply_now.clone();
        reset.connect_clicked(move |_| {
            reset_fields(&fields.borrow());
            apply_now();
        });
    }

    build_status_page(&view, &toasts, apply_now.clone());

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&view));
    toasts.set_child(Some(&toolbar));
    window.set_content(Some(&toasts));
    window.present();
}

/// The status page: the facts `clipnest doctor` prints, each with the button
/// that fixes it.
///
/// Built from the same D-Bus calls the CLI makes (`Status`, `DiskUsage`,
/// `PasteStatus`, `Refusals`) rather than from a parallel set of checks, because
/// two sets of checks that disagree is exactly how a status page starts lying.
fn build_status_page(
    view: &adw::PreferencesPage,
    toasts: &adw::ToastOverlay,
    apply_now: Rc<dyn Fn()>,
) {
    let status = adw::PreferencesGroup::new();
    status.set_title(t("Status"));

    let (daemon_value, daemon_note, settings_behind) = daemon_state();
    status.add(&info_row("Daemon", &daemon_value, &daemon_note));

    let (database_value, database_note) = database_state();
    status.add(&info_row("Database", &database_value, &database_note));

    let (paste_value, paste_note) = paste_state();
    let paste_row = adw::ActionRow::new();
    paste_row.set_title(t("Auto-paste permission"));
    paste_row.set_subtitle(&paste_note);
    let paste_label = gtk::Label::new(Some(&paste_value));
    paste_label.add_css_class("dim-label");
    paste_row.add_suffix(&paste_label);
    if !paste::status().ready() {
        let ask = gtk::Button::with_label(t("Ask for permission"));
        let toasts = toasts.clone();
        ask.connect_clicked(move |_| {
            let _ = crate::bus_call("PreparePaste", None);
            toasts.add_toast(adw::Toast::new(t(
                "a permission dialog may appear; allowing it makes picking paste",
            )));
        });
        paste_row.add_suffix(&ask);
    }
    status.add(&paste_row);

    let (extension_value, extension_note) = extension_state();
    status.add(&info_row("Extension", &extension_value, &extension_note));

    // Absent rather than zero: a line that always reads "0" is a line people
    // learn to skip, and this one matters when it is not zero.
    if let Some(note) = refusal_note() {
        let row = adw::ActionRow::new();
        row.set_title(t("Refused copies"));
        row.set_subtitle(&note);
        status.add(&row);
    }
    view.add(&status);

    // The one action this page offers: put whatever the daemon has not picked up
    // yet into force, which is how a hand-edited file takes effect without a
    // restart.
    if settings_behind {
        let group = adw::PreferencesGroup::new();
        let row = adw::ActionRow::new();
        row.set_title(t("the daemon is still using the older settings"));
        let reload = gtk::Button::with_label(t("Reload"));
        reload.connect_clicked(move |_| apply_now());
        row.add_suffix(&reload);
        group.add(&row);
        view.add(&group);
    }
}

/// Puts every row back to the value a missing line would fall back to.
fn reset_fields(fields: &Fields) {
    let defaults = Config::default();
    fields.max_items.set_value(defaults.max_items as f64);
    fields
        .image_budget_mb
        .set_value((defaults.image_budget_bytes / BYTES_PER_MB) as f64);
    fields
        .max_text_mb
        .set_value((defaults.max_text_bytes / BYTES_PER_MB) as f64);
    fields
        .max_image_mb
        .set_value((defaults.max_image_bytes / BYTES_PER_MB) as f64);
    fields.panel_limit.set_value(defaults.panel_limit as f64);
    fields
        .poll_interval_ms
        .set_value(defaults.poll_interval_ms as f64);
    fields.max_age_days.set_value(defaults.max_age_days as f64);
    fields
        .paste_key
        .set_text(&paste_key_text(&Config::default()));
    fields.panel_paste.set_selected(0);
    fields.language.set_selected(0);
    fields.default_tab.set_selected(0);
    fields.passwords_tab.set_active(defaults.passwords_tab);
    fields.mask_secrets.set_active(defaults.mask_secrets);
    fields.skip_apps.set_text(&defaults.skip_apps.join(", "));
}

/// The widgets for one set of settings, without a window around them.
///
/// Split out so the rows can be built and read back by a test, which is how
/// "the window shows what the file says" is checked rather than assumed.
fn fields_for(base: &Config) -> Fields {
    Fields {
        max_items: spin(
            "max_items",
            "Entries to keep",
            "Unpinned entries older than this are removed",
            base.max_items,
            10.0,
        ),
        image_budget_mb: spin(
            "image_budget_mb",
            "Image budget (MB)",
            "Total size all images may take; 0 keeps none",
            base.image_budget_bytes / BYTES_PER_MB,
            16.0,
        ),
        max_text_mb: spin(
            "max_text_mb",
            "Largest text (MB)",
            "0 turns this kind of capture off",
            base.max_text_bytes / BYTES_PER_MB,
            1.0,
        ),
        max_image_mb: spin(
            "max_image_mb",
            "Largest image (MB)",
            "A bigger copy is not recorded at all",
            base.max_image_bytes / BYTES_PER_MB,
            1.0,
        ),
        panel_limit: spin(
            "panel_limit",
            "Rows the panel loads",
            "History",
            base.panel_limit,
            10.0,
        ),
        poll_interval_ms: spin(
            "poll_interval_ms",
            "How often the shell looks at the clipboard (ms)",
            "History",
            base.poll_interval_ms as i64,
            50.0,
        ),
        max_age_days: spin(
            "max_age_days",
            "Keep entries for (days)",
            "0 keeps them forever",
            base.max_age_days,
            1.0,
        ),
        paste_key: {
            let row = adw::EntryRow::new();
            row.set_title(t("Auto-paste shortcut"));
            row.set_tooltip_text(Some(t("What is typed into the window you came from")));
            row.set_text(&paste_key_text(base));
            row
        },
        panel_paste: {
            let row = adw::ComboRow::new();
            row.set_title(t("Auto-paste from the panel"));
            let labels = PanelPaste::ALL.map(|mode| t(mode.label()));
            row.set_model(Some(&gtk::StringList::new(&labels)));
            row.set_selected(
                PanelPaste::ALL
                    .iter()
                    .position(|mode| *mode == base.panel_paste)
                    .unwrap_or(0) as u32,
            );
            row
        },
        language: {
            let row = adw::ComboRow::new();
            row.set_title(t("Language"));
            row.set_model(Some(&gtk::StringList::new(&[
                t("auto (follow the system)"),
                "English",
                "فارسی",
            ])));
            row.set_selected(match base.language {
                Some(i18n::Lang::En) => 1,
                Some(i18n::Lang::Fa) => 2,
                None => 0,
            });
            row
        },
        default_tab: {
            let row = adw::ComboRow::new();
            row.set_title(t("Tab the panel opens on"));
            let names: Vec<&str> = crate::kind::Tab::ALL
                .iter()
                .map(|tab| t(tab.label()))
                .collect();
            row.set_model(Some(&gtk::StringList::new(&names)));
            row.set_selected(
                crate::kind::Tab::ALL
                    .iter()
                    .position(|tab| *tab == base.default_tab)
                    .unwrap_or(0) as u32,
            );
            row
        },
        passwords_tab: switch(
            "Offer the Passwords tab",
            "Groups everything that looks like a credential in one place",
            base.passwords_tab,
        ),
        mask_secrets: switch(
            "Hide credentials until selected",
            "A password is drawn as dots until you pick it",
            base.mask_secrets,
        ),
        skip_apps: {
            let row = adw::EntryRow::new();
            row.set_title(t("Never record copies from these applications"));
            row.set_tooltip_text(Some(t(
                "Separated by commas. Matched against the name GNOME reports for the window",
            )));
            row.set_text(&base.skip_apps.join(", "));
            row
        },
    }
}

fn switch(title: &'static str, subtitle: &'static str, value: bool) -> adw::SwitchRow {
    let row = adw::SwitchRow::new();
    row.set_title(t(title));
    row.set_subtitle(t(subtitle));
    row.set_active(value);
    row
}

fn paste_key_text(config: &Config) -> String {
    config
        .paste_key
        .as_ref()
        .map(paste::Accelerator::describe)
        .unwrap_or_else(|| "none".to_string())
}

/// The shortcut those buttons are registered for, as GNOME currently has it.
fn registered_binding() -> Option<String> {
    install::shortcut_settings()
        .map(|(_, binding, _)| binding)
        .filter(|binding| !binding.trim().is_empty())
}

/// The row that changes the panel shortcut by pressing it.
///
/// This one setting does not live in `config.ini` and does not wait for Apply:
/// it is a GNOME keybinding, and it is written the moment the keys are pressed,
/// which is what a key recorder is expected to do. The subtitle says so, because
/// a row that ignores the Apply button without explaining itself looks broken.
fn shortcut_row(parent: &adw::ApplicationWindow, toasts: &adw::ToastOverlay) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(t("Panel shortcut"));
    row.set_subtitle(t(
        "Registered in GNOME \u{00b7} applied immediately, not by Apply",
    ));

    let label = gtk::Label::new(Some(
        &registered_binding().unwrap_or_else(|| t("not set").to_string()),
    ));
    label.add_css_class("dim-label");
    row.add_suffix(&label);

    let button = gtk::Button::with_label(t("Change"));
    {
        let parent = parent.clone();
        let toasts = toasts.clone();
        let label = label.clone();
        button.connect_clicked(move |_| {
            let label = label.clone();
            let toasts = toasts.clone();
            record_shortcut(&parent, move |binding, conflicts| {
                label.set_text(&binding);
                let message = match conflicts.first() {
                    Some(conflict) => format!(
                        "{} \u{00b7} {binding} {} {conflict}",
                        t("Saved"),
                        t("also triggers")
                    ),
                    None => format!("{} \u{00b7} {binding}", t("Saved")),
                };
                toasts.add_toast(adw::Toast::new(&message));
            });
        });
    }
    row.add_suffix(&button);
    row
}

/// A small window that records one key combination.
///
/// It has to be a window of its own: the keys are captured, so nothing else may
/// be listening. Escape leaves without changing anything, and every refusal - a
/// modifier on its own, a bare letter that would swallow that key everywhere -
/// is printed in the window so the next press can be a different one.
fn record_shortcut(
    parent: &adw::ApplicationWindow,
    on_done: impl Fn(String, Vec<String>) + 'static,
) {
    let dialog = adw::Window::builder()
        .transient_for(parent)
        .modal(true)
        .resizable(false)
        .default_width(400)
        .build();
    dialog.set_title(Some(t("Press the keys")));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
    content.set_margin_top(18);
    content.set_margin_bottom(18);
    content.set_margin_start(18);
    content.set_margin_end(18);

    let heading = gtk::Label::new(Some(t("Press the keys you want")));
    heading.add_css_class("title-2");
    content.append(&heading);

    // One line for the outcome, always present: an empty window that ignores a
    // key press looks frozen rather than explanatory.
    let message = gtk::Label::new(None);
    message.add_css_class("dim-label");
    message.set_wrap(true);
    message.set_text(t("Esc cancels"));
    message.set_tooltip_text(Some(t("Esc cancels")));
    content.append(&message);

    let close = gtk::Button::with_label(t("Cancel"));
    {
        let dialog = dialog.clone();
        close.connect_clicked(move |_| dialog.close());
    }
    content.append(&close);
    dialog.set_content(Some(&content));

    let on_done = Rc::new(on_done);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let dialog = dialog.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            // Escape belongs to the dialog, so it cannot also be the shortcut.
            if key == gdk::Key::Escape {
                dialog.close();
                return gtk::glib::Propagation::Stop;
            }
            let Some(name) = key.name() else {
                message.set_text(t("that key has no name to register"));
                return gtk::glib::Propagation::Stop;
            };
            let pressed = install::Pressed {
                key: name.to_string(),
                control: state.contains(gdk::ModifierType::CONTROL_MASK),
                shift: state.contains(gdk::ModifierType::SHIFT_MASK),
                alt: state.contains(gdk::ModifierType::ALT_MASK),
                // GDK reports the Windows key as either of these, depending on
                // the keyboard map; both mean Super here.
                super_key: state.contains(gdk::ModifierType::SUPER_MASK)
                    || state.contains(gdk::ModifierType::META_MASK),
            };
            let binding = match install::binding_from_press(&pressed) {
                Ok(binding) => binding,
                Err(err) => {
                    message.set_text(&err);
                    return gtk::glib::Propagation::Stop;
                }
            };
            match install::set_shortcut(&binding) {
                Ok(conflicts) => {
                    on_done(binding, conflicts);
                    dialog.close();
                }
                Err(err) => message.set_text(&err),
            }
            gtk::glib::Propagation::Stop
        });
    }
    dialog.add_controller(keys);
    dialog.present();
}

/// The daemon's own line: its version, what it says, and whether the settings it
/// is using are the ones on disk.
fn daemon_state() -> (String, String, bool) {
    match crate::bus_call("Status", None) {
        Ok(reply) => {
            let summary = reply.child_value(0).str().unwrap_or("").to_string();
            let version = reply.child_value(1).str().unwrap_or("?").to_string();
            let in_force = reply.child_value(6).str().unwrap_or("").to_string();
            let behind = !in_force.is_empty() && in_force != Config::load().config.digest();
            let shown = if version == env!("CARGO_PKG_VERSION") {
                version
            } else {
                format!("{version} ({})", env!("CARGO_PKG_VERSION"))
            };
            (shown, summary, behind)
        }
        Err(err) => ("not running".to_string(), err, false),
    }
}

fn database_state() -> (String, String) {
    let path = crate::db::Store::path().display().to_string();
    match crate::bus_call("DiskUsage", None) {
        Ok(reply) => (
            app::human_bytes(reply.child_value(0).get::<u64>().unwrap_or(0) as i64),
            path,
        ),
        Err(_) => match crate::db::Store::open_reader() {
            Ok(store) => (app::human_bytes(store.disk_bytes()), path),
            Err(err) => ("unknown".to_string(), err.to_string()),
        },
    }
}

fn paste_state() -> (String, String) {
    let status = paste::status();
    (
        format!("{} / {}", status.state.as_str(), status.reason.as_str()),
        if status.note.is_empty() {
            status.reason.advice().to_string()
        } else {
            format!("{}\n{}", status.note, status.reason.advice())
        },
    )
}

fn extension_state() -> (String, String) {
    let (state, loaded) = crate::gnome_extension_info();
    let packaged = crate::bundled_extension_version();
    let note = if !install::extension_enabled() {
        t("the extension is not enabled; run 'clipnest setup'").to_string()
    } else {
        match (loaded, packaged) {
            (Some(running), Some(ships)) if running != ships => {
                t("the session is running an older extension; log out and back in").to_string()
            }
            _ => install::extension_uuid().to_string(),
        }
    };
    (state, note)
}

/// Copies the daemon refused, if any. `None` keeps the row off the page: a line
/// that always reads "0" is a line people learn to skip.
fn refusal_note() -> Option<String> {
    let reply = crate::bus_call("Refusals", None).ok()?;
    let total = reply.child_value(0).get::<u32>().unwrap_or(0);
    if total == 0 {
        return None;
    }
    let array = reply.child_value(1);
    let mut parts = Vec::new();
    for index in 0..array.n_children() {
        let entry = array.child_value(index);
        parts.push(format!(
            "{}\u{00d7} {}",
            entry.child_value(1).str().unwrap_or("0"),
            entry.child_value(0).str().unwrap_or("?")
        ));
    }
    Some(format!(
        "{total}: {} \u{00b7} {}",
        parts.join(", "),
        t("raise max_text_mb or max_image_mb")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_allows_what_the_file_allows() {
        // The rows in the window and the clamps in `config.rs` are two tables, and
        // two tables drift. This is the check: for every setting, the window's
        // ceiling is exactly the file's ceiling (one more is clamped back down)
        // and its lowest value is exactly the file's lowest.
        for (key, low, high) in RANGES {
            let ceiling = read(&Config::parse(&format!("{key} = {high}")).0, key);
            assert_eq!(ceiling, high, "{key}: the window stops short of the file");

            let past = read(&Config::parse(&format!("{key} = {}", high + 1)).0, key);
            assert_eq!(
                past, high,
                "{key}: the window offers more than the file allows"
            );

            let floor = read(&Config::parse(&format!("{key} = {low}")).0, key);
            assert_eq!(floor, low, "{key}: the two floors disagree");

            let below = read(&Config::parse(&format!("{key} = {}", low - 1)).0, key);
            assert_eq!(
                below, low,
                "{key}: the window goes lower than the file allows"
            );
        }
    }

    #[test]
    fn every_range_is_a_setting_the_file_knows() {
        // A key renamed in `config.rs` would leave a row here that writes a line
        // the daemon reports as unknown, which is worse than a missing row.
        for (key, low, high) in RANGES {
            assert!(low <= high, "{key}: its range is inside out");
            let (config, notes) = Config::parse(&format!("{key} = {low}"));
            assert!(
                notes.is_empty(),
                "{key}: the file does not know this setting: {notes:?}"
            );
            let _ = config;
        }
    }

    /// Reads one setting back out of a parsed config, so the assertions above can
    /// talk about what the file *did* rather than what it was told.
    fn read(config: &Config, key: &str) -> i64 {
        match key {
            "max_items" => config.max_items,
            "image_budget_mb" => config.image_budget_bytes / BYTES_PER_MB,
            "max_text_mb" => config.max_text_bytes / BYTES_PER_MB,
            "max_image_mb" => config.max_image_bytes / BYTES_PER_MB,
            "panel_limit" => config.panel_limit,
            "poll_interval_ms" => config.poll_interval_ms as i64,
            "max_age_days" => config.max_age_days,
            other => panic!("{other} has no reader in this test"),
        }
    }

    /// Builds the real rows and reads the settings back out of them.
    ///
    /// Needs GTK, so it is `#[ignore]`d like the portal test:
    /// `cargo test -- --ignored` in a session. This is what makes "the window
    /// shows what the file says" a checked claim - every other test here works on
    /// values, and a row that quietly ignored its value would pass all of them.
    #[test]
    #[ignore = "needs a display and GTK (cargo test -- --ignored in a session)"]
    fn the_window_reads_back_what_the_file_says() {
        if gtk::init().is_err() {
            eprintln!("clipnest: no display, skipping the settings-window test");
            return;
        }
        let base = Config::parse(
            "max_items = 42\nmax_image_mb = 3\nmax_age_days = 9\npaste_key = <Super>v\npanel_paste = keyboard\nlanguage = fa\n",
        )
        .0;
        let fields = fields_for(&base);
        let read_back = collect(&fields).expect("a valid file must read back as it was written");
        assert_eq!(
            read_back, base,
            "the window changed a setting it was only showing"
        );

        // A binding that cannot work is refused here rather than written and
        // rejected by the daemon on the next start.
        fields.paste_key.set_text("Ctrl+v without brackets");
        assert!(collect(&fields).is_err());

        // Reset goes back to the defaults, which is what the button promises.
        reset_fields(&fields);
        assert_eq!(collect(&fields).unwrap(), Config::default());
    }

    #[test]
    fn the_default_shortcut_here_is_the_default_shortcut_there() {
        // The Reset button writes this constant. If the two ever disagree, Reset
        // would quietly set a binding the rest of the program does not expect.
        assert_eq!(
            paste_key_text(&Config::default()),
            paste::Accelerator::parse(crate::config::DEFAULT_PASTE_KEY)
                .expect("the default must parse")
                .describe()
        );
    }
}
