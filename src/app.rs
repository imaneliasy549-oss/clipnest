use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use glib::variant::ToVariant;
use gtk::{gdk, glib};

use crate::db::{now_ms, Content, Item, Snippet, Store};
use crate::i18n::{self, t};
use crate::kind::{self, Category, Tab};
use crate::paste::{self, Accelerator};
use crate::search;

/// The name the CLI and the shell extension call the daemon on.
pub const BUS_NAME: &str = "dev.clipnest.Daemon";
pub const OBJECT_PATH: &str = "/dev/clipnest/Daemon";
pub const INTERFACE: &str = "dev.clipnest.Daemon";
// The shell extension recognizes this format and skips our own clipboard writes.
const CLIPNEST_MIMETYPE: &str = "application/x-clipnest-selection";
/// GApplication's own identity, deliberately *not* `BUS_NAME`: it is taken while
/// the application registers, which would publish the API name a moment before
/// the interface behind it exists. See `register_dbus`.
const APP_ID: &str = "dev.clipnest.Panel";
/// `org.freedesktop.DBus.RequestName`: do not queue behind an existing owner.
const NAME_FLAG_DO_NOT_QUEUE: u32 = 4;
/// RequestName replies meaning "you own it now" / "you already did".
const NAME_REPLY_PRIMARY_OWNER: u32 = 1;
const NAME_REPLY_ALREADY_OWNER: u32 = 4;

/// How much memory the decoded thumbnails may take together.
///
/// Counting them was the wrong measure: a decoded 4K screenshot is roughly
/// 48 MiB, so allowing forty of them - which a history full of screenshots
/// reaches quickly - is nearly two gigabytes of RAM. The budget is in bytes, and
/// the decode that was touched longest ago goes first.
const TEXTURE_BUDGET_BYTES: i64 = 96 * 1024 * 1024;
/// Rows this far outside the viewport keep their thumbnail.
const VIEWPORT_MARGIN: f64 = 240.0;
/// How many rows a rebuild reads at least. See `candidate_window`: the tabs and
/// their badges are counted over this, so it is the difference between "the
/// Images tab is empty" and "there are no images".
const REBUILD_WINDOW: i64 = 300;
pub(crate) const DEFAULT_PAUSE_MINUTES: u32 = 15;
pub(crate) const MAX_PAUSE_MINUTES: u32 = 24 * 60;

/// The clipboard itself lives inside gnome-shell on Wayland (Mutter implements
/// no data-control protocol, so a plain background process cannot read it), so
/// the shell extension pushes changes to us through this interface.
const IFACE_XML: &str = r#"<node>
  <interface name="dev.clipnest.Daemon">
    <method name="PushText">
      <arg type="s" name="text" direction="in"/>
      <arg type="b" name="accepted" direction="out"/>
      <arg type="s" name="reason" direction="out"/>
    </method>
    <method name="PushImage">
      <arg type="s" name="mime" direction="in"/>
      <arg type="ay" name="data" direction="in"/>
      <arg type="b" name="accepted" direction="out"/>
      <arg type="s" name="reason" direction="out"/>
    </method>
    <!-- The same two calls with the name of the application the copy came
         from, which is what the skip list is matched against. Separate methods
         rather than an extra argument: an extension from an older build keeps
         calling `PushText` and keeps working, and an extension from a newer one
         falls back to it when the daemon does not know these yet. -->
    <method name="PushTextFrom">
      <arg type="s" name="text" direction="in"/>
      <arg type="s" name="application" direction="in"/>
      <arg type="b" name="accepted" direction="out"/>
      <arg type="s" name="reason" direction="out"/>
    </method>
    <method name="PushImageFrom">
      <arg type="s" name="mime" direction="in"/>
      <arg type="ay" name="data" direction="in"/>
      <arg type="s" name="application" direction="in"/>
      <arg type="b" name="accepted" direction="out"/>
      <arg type="s" name="reason" direction="out"/>
    </method>
    <method name="Toggle">
      <arg type="s" name="token" direction="in"/>
    </method>
    <method name="List">
      <arg type="u" name="limit" direction="in"/>
      <arg type="a(ussuub)" name="items" direction="out"/>
    </method>
    <method name="Search">
      <arg type="s" name="needle" direction="in"/>
      <arg type="u" name="limit" direction="in"/>
      <arg type="a(ussuub)" name="items" direction="out"/>
    </method>
    <method name="GetItem">
      <arg type="u" name="id" direction="in"/>
      <arg type="s" name="kind" direction="out"/>
      <arg type="s" name="text" direction="out"/>
      <arg type="u" name="width" direction="out"/>
      <arg type="u" name="height" direction="out"/>
      <arg type="s" name="mime" direction="out"/>
      <arg type="s" name="data" direction="out"/>
    </method>
    <method name="Pick">
      <arg type="u" name="id" direction="in"/>
    </method>
    <method name="Paste">
      <arg type="u" name="id" direction="in"/>
      <arg type="s" name="status" direction="out"/>
    </method>
    <method name="PreparePaste">
      <arg type="s" name="note" direction="out"/>
    </method>
    <method name="PasteStatus">
      <arg type="s" name="state" direction="out"/>
      <arg type="s" name="reason" direction="out"/>
      <arg type="s" name="note" direction="out"/>
    </method>
    <method name="SetPin">
      <arg type="u" name="id" direction="in"/>
      <arg type="b" name="pinned" direction="in"/>
    </method>
    <method name="Delete">
      <arg type="u" name="id" direction="in"/>
      <arg type="t" name="freed" direction="out"/>
    </method>
    <method name="Clear">
      <arg type="u" name="removed" direction="out"/>
      <arg type="t" name="freed" direction="out"/>
    </method>
    <method name="Vacuum">
      <arg type="t" name="freed" direction="out"/>
    </method>
    <method name="Config">
      <arg type="a(ss)" name="settings" direction="out"/>
    </method>
    <!-- The panel's own query, so `clipnest list --tab links` and the tab in the
         window are the same question asked of the same code. -->
    <method name="Browse">
      <arg type="s" name="needle" direction="in"/>
      <arg type="u" name="limit" direction="in"/>
      <arg type="s" name="tab" direction="in"/>
      <arg type="a(ussuub)" name="items" direction="out"/>
    </method>
    <method name="Categories">
      <arg type="u" name="window" direction="in"/>
      <arg type="a(ss)" name="counts" direction="out"/>
    </method>
    <method name="Refresh"/>
    <method name="SetCapturePause">
      <arg type="u" name="minutes" direction="in"/>
      <arg type="t" name="remaining_seconds" direction="out"/>
    </method>
    <method name="CaptureStatus">
      <arg type="t" name="remaining_seconds" direction="out"/>
    </method>
    <method name="Reload">
      <arg type="a(ss)" name="settings" direction="out"/>
      <arg type="as" name="notes" direction="out"/>
    </method>
    <method name="Refusals">
      <arg type="u" name="total" direction="out"/>
      <arg type="a(ss)" name="breakdown" direction="out"/>
    </method>
    <method name="DiskUsage">
      <arg type="t" name="database" direction="out"/>
      <arg type="t" name="reclaimable" direction="out"/>
    </method>
    <method name="Status">
      <arg type="s" name="summary" direction="out"/>
      <arg type="s" name="version" direction="out"/>
      <arg type="u" name="total" direction="out"/>
      <arg type="u" name="images" direction="out"/>
      <arg type="u" name="pinned" direction="out"/>
      <arg type="t" name="db_bytes" direction="out"/>
      <arg type="s" name="settings" direction="out"/>
    </method>
  </interface>
</node>"#;

/// The panel's own colours, one set per theme.
///
/// Written out rather than referenced from libadwaita's named colours because a
/// palette that cannot be looked at cannot be checked: `the_palette_stays_readable`
/// measures the contrast of every pair below, in both themes, so a colour added
/// here is a colour that has been through that test.
///
/// It is still a *libadwaita* palette in spirit - flat surfaces, one accent, no
/// gradients - so the panel reads as part of the desktop rather than as a
/// separate application sitting on top of it.
struct Palette {
    /// The panel background, and the colour text sits on.
    surface: &'static str,
    /// Ordinary text.
    on_surface: &'static str,
    /// Secondary text: the time, the size, the footer.
    dim: &'static str,
    /// The accent: selected rows, the pin, the tab that is on.
    accent: &'static str,
    /// Text drawn *on* the accent.
    on_accent: &'static str,
    /// A row under the pointer.
    hover: &'static str,
    /// The selected row, and text on it.
    selected: &'static str,
    on_selected: &'static str,
    /// A pinned row: the same surface, tinted towards the accent.
    pinned: &'static str,
    /// A credential: the one thing here that is meant to catch the eye.
    secret: &'static str,
    /// Hairlines: the panel edge, the separators.
    border: &'static str,
}

const LIGHT: Palette = Palette {
    surface: "#ffffff",
    on_surface: "#1c1b22",
    dim: "#5b5870",
    accent: "#5b45c8",
    on_accent: "#ffffff",
    hover: "#f2effc",
    selected: "#e4ddfb",
    on_selected: "#251a54",
    pinned: "#f7f4ff",
    secret: "#a3271f",
    border: "#e2ddf0",
};

const DARK: Palette = Palette {
    surface: "#1d1a28",
    on_surface: "#f3f1fa",
    dim: "#b6b0c9",
    accent: "#bda9ff",
    on_accent: "#241b45",
    hover: "#2a253a",
    selected: "#3a3163",
    on_selected: "#f7f5ff",
    pinned: "#272237",
    secret: "#ffb3aa",
    border: "#332d47",
};

/// The stylesheet, with the palette of the theme in force spliced in.
///
/// The body is a plain string rather than another `format!` argument so its
/// braces stay braces: CSS is braces, and escaping every one of them is how a
/// stylesheet ends up with a rule nobody can read.
fn css(dark: bool) -> String {
    let palette = if dark { &DARK } else { &LIGHT };
    format!(
        "@define-color clipnest_surface {surface};\n\
         @define-color clipnest_on_surface {on_surface};\n\
         @define-color clipnest_dim {dim};\n\
         @define-color clipnest_accent {accent};\n\
         @define-color clipnest_on_accent {on_accent};\n\
         @define-color clipnest_hover {hover};\n\
         @define-color clipnest_selected {selected};\n\
         @define-color clipnest_on_selected {on_selected};\n\
         @define-color clipnest_pinned {pinned};\n\
         @define-color clipnest_secret {secret};\n\
         @define-color clipnest_border {border};\n\
         {body}",
        surface = palette.surface,
        on_surface = palette.on_surface,
        dim = palette.dim,
        accent = palette.accent,
        on_accent = palette.on_accent,
        hover = palette.hover,
        selected = palette.selected,
        on_selected = palette.on_selected,
        pinned = palette.pinned,
        secret = palette.secret,
        border = palette.border,
        body = CSS_BODY,
    )
}

/// The part of the stylesheet that does not change with the theme.
const CSS_BODY: &str = "
window.clipnest-window {
  background: transparent;
  color: @clipnest_on_surface;
}
.clipnest-panel {
  background-color: @clipnest_surface;
  border: 1px solid @clipnest_border;
  border-radius: 16px;
}
.clipnest-toolbar { padding: 14px 14px 8px; }
.clipnest-window-title { font-size: 1.24em; font-weight: 750; }
.clipnest-capture { font-size: 0.88em; color: @clipnest_dim; }
.clipnest-capture.paused { color: @clipnest_secret; font-weight: 700; }
.clipnest-toolbar button { min-width: 34px; min-height: 34px; padding: 1px; border-radius: 10px; }
.clipnest-toolbar button.paused { color: @clipnest_accent; background: @clipnest_hover; }
.clipnest-search {
  margin: 4px 14px 10px;
  min-height: 38px;
  border-radius: 11px;
}
.clipnest-tabs {
  margin: 0 12px 8px;
}
.clipnest-tab {
  padding: 3px 8px;
  min-height: 24px;
  border-radius: 10px;
  margin: 0 2px;
}
.clipnest-tab:checked {
  background-color: @clipnest_selected;
  color: @clipnest_on_selected;
}
.clipnest-tab-count {
  opacity: 0.6;
  font-size: 0.78em;
}
.clipnest-tab:checked .clipnest-tab-count {
  opacity: 0.85;
}
.clipnest-list {
  background: transparent;
  color: @clipnest_on_surface;
}
/* Cards, not lines: a row is one entry, so it is drawn as one object. */
.clipnest-list > row {
  background-color: transparent;
  border-radius: 12px;
  margin: 2px 12px;
  padding: 4px 2px;
  border: 1px solid transparent;
}
.clipnest-list > row:hover {
  background-color: @clipnest_hover;
}
.clipnest-list > row:selected {
  background-color: @clipnest_selected;
  border-color: alpha(@clipnest_accent, 0.30);
}
.clipnest-list > row:selected label {
  color: @clipnest_on_selected;
}
/* A pinned entry keeps a tint of the accent, so a section header is not the
   only thing telling the two apart. */
.clipnest-list > row.pinned {
  background-color: @clipnest_pinned;
}
.clipnest-list > row.pinned:selected {
  background-color: @clipnest_selected;
}
.clipnest-heading {
  font-size: 0.78em;
  font-weight: 700;
  letter-spacing: 0.06em;
  opacity: 0.55;
  margin: 8px 16px 2px 16px;
}
.clipnest-kind {
  color: @clipnest_accent;
  background: @clipnest_hover;
  border-radius: 8px;
  min-width: 30px;
  min-height: 30px;
}
.clipnest-kind image {
  -gtk-icon-size: 16px;
}
.clipnest-title {
  font-weight: 600;
}
.clipnest-meta {
  opacity: 0.75;
  font-size: 0.85em;
}
.clipnest-time {
  opacity: 0.55;
  font-size: 0.8em;
}
.clipnest-count {
  opacity: 0.7;
  font-size: 0.75em;
  padding: 0 6px;
  border-radius: 999px;
  background-color: @clipnest_hover;
}
.clipnest-thumb {
  border-radius: 10px;
  background-color: alpha(currentColor, 0.06);
  min-width: 88px;
  min-height: 56px;
}
.clipnest-pin {
  opacity: 0.35;
  min-width: 30px;
  min-height: 30px;
  padding: 0;
}
.clipnest-pin image {
  -gtk-icon-size: 14px;
}
.clipnest-pin.pinned {
  opacity: 1;
  color: @clipnest_accent;
}
.clipnest-secret {
  color: @clipnest_secret;
}
.clipnest-empty-title {
  font-weight: 700;
}
.clipnest-empty-body {
  color: @clipnest_dim;
}
.clipnest-empty {
  padding: 30px 24px;
}
.clipnest-footer {
  padding: 10px 14px 12px;
  border-top: 1px solid @clipnest_border;
}
.clipnest-hint {
  color: @clipnest_dim;
  font-size: 0.82em;
}
.clipnest-keys {
  color: @clipnest_dim;
  font-size: 0.82em;
}
";

/// What one row of the list is.
///
/// The list is not simply the history: it also holds the saved snippets and the
/// headings that separate them, and the order of rows is not the order of
/// entries. Everything that navigates - the arrows, `Alt+1`, the context menu -
/// goes through these, so a heading can never be "selected" into an action and a
/// snippet is never mistaken for the entry at the same position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slice {
    /// A heading: `Snippets`, `Pinned`.
    Heading,
    /// A saved snippet, by index into `Ui::snippets`.
    Snippet(usize),
    /// A history entry, by index into `Ui::items`.
    Item(usize),
}

struct Ui {
    store: Rc<Store>,
    window: adw::ApplicationWindow,
    /// The rounded card inside the window, kept so it can slide while the window
    /// fades: a window cannot be moved by a client on Wayland, a widget can.
    panel: gtk::Box,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    scroller: gtk::ScrolledWindow,
    popover: gtk::PopoverMenu,
    /// The tabs, their toggle and their count badge, in `Tab::ALL` order.
    tabs: Vec<(kind::Tab, gtk::ToggleButton, gtk::Label)>,
    /// The tab in force.
    tab: Cell<kind::Tab>,
    /// The history entries currently shown, in the order they are drawn.
    items: RefCell<Vec<Item>>,
    /// The saved snippets currently shown.
    snippets: RefCell<Vec<Snippet>>,
    /// One entry per list row, headings included, so a row index can be turned
    /// into the thing it stands for.
    slices: RefCell<Vec<Slice>>,
    /// One entry per list row, for images only.
    pictures: RefCell<Vec<Option<gtk::Picture>>>,
    /// One entry per list row, for credentials only: the label and the two ways
    /// of writing it, so the selected row can show its text and the rest cannot.
    masked: RefCell<Vec<Option<Masked>>>,
    /// Decoded thumbnails, keyed by item id and bounded by
    /// `TEXTURE_BUDGET_BYTES` rather than by a row count.
    textures: RefCell<Budgeted<gdk::Texture>>,
    /// Row the context menu was opened on, as a list position.
    menu_target: RefCell<Option<usize>>,
    /// The counts line at the bottom of the panel.
    footer: gtk::Label,
    /// The keys line under it, which changes when nothing can be pasted yet.
    hint: gtk::Label,
    capture_label: gtk::Label,
    pause: gtk::Button,
    revealed: Cell<Option<usize>>,
    dialog_open: Cell<bool>,
    /// The context-menu actions, by name, so the menu can enable and disable
    /// them for the row it was opened on.
    actions: RefCell<HashMap<String, gio::SimpleAction>>,
    /// Bumped on every animation, so a fade that is superseded stops writing to
    /// a window that has moved on.
    animation: Cell<u32>,
    /// Set when the history changed while the panel was hidden. The list is then
    /// rebuilt on the next `show` instead of on every single copy.
    dirty: Cell<bool>,
}

/// A small map with a memory budget, oldest entry dropped first.
///
/// Generic over the payload so the eviction policy can be tested without
/// decoding any image.
#[derive(Debug)]
struct Budgeted<T> {
    entries: HashMap<i64, (T, i64)>,
    order: VecDeque<i64>,
    bytes: i64,
    limit: i64,
}

impl<T> Budgeted<T> {
    fn new(limit: i64) -> Self {
        Budgeted {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            limit,
        }
    }

    /// Looks an entry up and marks it as the most recently used, so scrolling
    /// back and forth over one screenful does not decode anything twice.
    fn get(&mut self, id: i64) -> Option<&T> {
        if !self.entries.contains_key(&id) {
            return None;
        }
        if let Some(position) = self.order.iter().position(|key| *key == id) {
            if position + 1 != self.order.len() {
                self.order.remove(position);
                self.order.push_back(id);
            }
        }
        self.entries.get(&id).map(|(value, _)| value)
    }

    /// Stores an entry, dropping the oldest ones until it fits. Something bigger
    /// than the whole budget is simply not cached - and a previous, smaller
    /// version of it is dropped rather than left behind counting against it.
    fn insert(&mut self, id: i64, value: T, size: i64) {
        self.forget(id);
        if size > self.limit {
            return;
        }
        while self.bytes + size > self.limit {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((_, dropped)) = self.entries.remove(&oldest) {
                self.bytes -= dropped;
            }
        }
        self.entries.insert(id, (value, size));
        self.order.push_back(id);
        self.bytes += size;
    }

    fn forget(&mut self, id: i64) {
        if let Some((_, size)) = self.entries.remove(&id) {
            self.bytes -= size;
            if let Some(position) = self.order.iter().position(|key| *key == id) {
                self.order.remove(position);
            }
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

/// Roughly what a decoded texture costs: four bytes per pixel.
fn decoded_bytes(texture: &gdk::Texture) -> i64 {
    texture.width() as i64 * texture.height() as i64 * 4
}

/// The daemon without its panel. A clipboard change has to be recorded even
/// when nobody has opened the panel yet, so the store lives here and the widgets
/// are built later, the first time they are really needed.
/// Why a clipboard payload was not recorded.
///
/// The extension is told about this instead of a plain "done". A copy that is
/// dropped in silence is the one failure a clipboard manager must not have: the
/// user has no way to tell it apart from a working one, because the only trace
/// was a line on the daemon's stderr, inside the journal, inside a user unit
/// nobody reads. These names cross the bus as they are - they are short, stable
/// and meant to be printed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Longer than `max_text_mb` allows.
    TextTooBig,
    /// Bigger than `max_image_mb` allows.
    ImageTooBig,
    /// GTK could not decode it, so the panel would have nothing to draw and the
    /// dimensions would be unknown.
    Undecodable,
    /// `max_text_mb`/`max_image_mb` is 0 - the documented way of saying "record
    /// none of these", which the extension cannot tell apart from a limit.
    SwitchedOff,
    /// An empty payload, which is what a cancelled copy looks like.
    Empty,
    /// The copy came from an application the user listed in `skip_apps`. Not a
    /// failure: the whole point is that it is not recorded.
    SkippedApp,
    /// SQLite could not save the clipboard entry.
    StorageError,
    CapturePaused,
}

impl Refusal {
    /// Every reason, in the order the counters and the report use.
    const ALL: [Refusal; 8] = [
        Refusal::TextTooBig,
        Refusal::ImageTooBig,
        Refusal::Undecodable,
        Refusal::SwitchedOff,
        Refusal::Empty,
        Refusal::SkippedApp,
        Refusal::StorageError,
        Refusal::CapturePaused,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::TextTooBig => "text-too-big",
            Refusal::ImageTooBig => "image-too-big",
            Refusal::Undecodable => "image-undecodable",
            Refusal::SwitchedOff => "capture-off",
            Refusal::Empty => "empty",
            Refusal::SkippedApp => "skipped-app",
            Refusal::StorageError => "storage-error",
            Refusal::CapturePaused => "capture-paused",
        }
    }
}

/// How many payloads were refused, and why.
///
/// Counted rather than only logged: `clipnest stats` and the settings window are
/// where a refusal becomes visible to the person who can do something about it.
/// Every field is a `Cell` because all of this runs on the GTK main loop, where
/// nothing is ever concurrent and a `&Daemon` is all the handlers have.
struct Refusals {
    counts: [Cell<u64>; Refusal::ALL.len()],
    /// The reasons already written to the journal. One line per reason is
    /// enough - the count is in `stats`, and a screenshot copied over and over
    /// must not turn into a wall of the same sentence.
    logged: RefCell<Vec<&'static str>>,
}

impl Default for Refusals {
    fn default() -> Self {
        Refusals {
            counts: Default::default(),
            logged: RefCell::new(Vec::new()),
        }
    }
}

impl Refusals {
    /// Counts one refusal and answers whether it should also be printed.
    fn record(&self, refusal: Refusal) -> bool {
        let slot = Refusal::ALL
            .iter()
            .position(|reason| *reason == refusal)
            .unwrap_or(0);
        self.counts[slot].set(self.counts[slot].get() + 1);
        let mut logged = self.logged.borrow_mut();
        if logged.contains(&refusal.as_str()) {
            return false;
        }
        logged.push(refusal.as_str());
        true
    }

    fn total(&self) -> u64 {
        self.counts.iter().map(|count| count.get()).sum()
    }

    /// The counters as `[key, count]` pairs, zeroes left out.
    fn breakdown(&self) -> Vec<(String, String)> {
        Refusal::ALL
            .iter()
            .zip(self.counts.iter())
            .filter(|(_, count)| count.get() > 0)
            .map(|(reason, count)| (reason.as_str().to_string(), count.get().to_string()))
            .collect()
    }
}

struct Daemon {
    app: adw::Application,
    store: Rc<Store>,
    panel: RefCell<Option<Rc<Ui>>>,
    /// Payloads the extension sent and we did not keep.
    refusals: Refusals,
    pause_until: Cell<i64>,
}

impl Daemon {
    /// The panel, built on first use. `None` only outside a graphical session,
    /// where there is no display to draw on.
    fn panel(self: &Rc<Self>) -> Option<Rc<Ui>> {
        if let Some(panel) = self.panel.borrow().as_ref() {
            return Some(panel.clone());
        }
        let panel = build_panel(self)?;
        *self.panel.borrow_mut() = Some(panel.clone());
        Some(panel)
    }

    /// The panel if it already exists. Never builds one: asking for the status
    /// must not drag a window into a headless process.
    fn existing_panel(&self) -> Option<Rc<Ui>> {
        self.panel.borrow().as_ref().cloned()
    }

    /// Marks a panel somebody is looking at as out of date.
    ///
    /// A panel that was never opened has nothing to update, and a hidden one has
    /// no reason to be rebuilt yet: copying something while the panel is closed
    /// happens all day long, and there is no point in rebuilding up to 300 rows
    /// every time. The list is rebuilt when the panel is next shown.
    fn refresh_panel(&self) {
        if let Some(panel) = self.existing_panel() {
            if panel.window.is_visible() {
                let selected = selected_pos(&panel).and_then(|pos| item_id_at(&panel, pos));
                refresh(&panel);
                if let Some(position) = selected.and_then(|id| item_position(&panel, id)) {
                    select_pos(&panel, position);
                }
            } else {
                panel.dirty.set(true);
            }
        }
    }

    /// Rebuilds whatever panel exists, visible or not. Used by the `Refresh` call
    /// the CLI makes after writing to the history behind the daemon's back.
    fn refresh_panel_now(&self) {
        if let Some(panel) = self.existing_panel() {
            refresh(&panel);
            panel.dirty.set(false);
        }
    }

    /// Counts a refusal, writes the first one of each kind to the journal, and
    /// hands the reason back so it can travel to whoever asked.
    fn refuse(&self, refusal: Refusal, what: &str) -> Refusal {
        if self.refusals.record(refusal) {
            eprintln!(
                "clipnest: not recording {what}; 'clipnest stats' counts these and \
                 'clipnest config' shows the limits"
            );
        }
        refusal
    }

    fn record_copy(&self, content: &Content) -> Result<(), Refusal> {
        self.store.push(content).map_err(|err| {
            self.refuse(Refusal::StorageError, &format!("a clipboard entry ({err})"))
        })?;
        self.refresh_panel();
        Ok(())
    }

    fn capture_remaining(&self) -> u64 {
        (self.pause_until.get().saturating_sub(now_ms()).max(0) as u64).div_ceil(1000)
    }

    fn refuse_while_paused(&self) -> Result<(), Refusal> {
        if self.capture_remaining() > 0 {
            self.refusals.record(Refusal::CapturePaused);
            return Err(Refusal::CapturePaused);
        }
        Ok(())
    }

    fn set_capture_pause(&self, minutes: u32) -> Result<u64, String> {
        if minutes > MAX_PAUSE_MINUTES {
            return Err(format!("pause must be 0–{MAX_PAUSE_MINUTES} minutes"));
        }
        let until = if minutes == 0 {
            0
        } else {
            now_ms() + i64::from(minutes) * 60_000
        };
        self.store
            .set_capture_pause(until)
            .map_err(|err| err.to_string())?;
        self.pause_until.set(until);
        let remaining = self.capture_remaining();
        if let Some(ui) = self.existing_panel() {
            update_capture_status(&ui, remaining);
        }
        Ok(remaining)
    }

    /// Re-reads the settings file and puts the new limits to work at once.
    ///
    /// Returns what the file now says and every line that could not be
    /// understood, so a caller that just wrote the file can show the same
    /// complaints `clipnest config` would.
    fn reload_config(&self) -> (Vec<(String, String)>, Vec<String>) {
        let loaded = crate::config::Config::load();
        let settings = loaded
            .config
            .rows()
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        // Trimming here is what makes a lowered limit take effect now rather than
        // at the next copy: the daemon may have been running for days.
        match self.store.set_config(loaded.config) {
            Ok(_) => self.refresh_panel(),
            Err(err) => eprintln!("clipnest: cannot apply the new settings: {err}"),
        }
        (settings, loaded.notes)
    }
}

pub fn run() {
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|app| {
        // systemd owns this process, so the daemon must not disappear just
        // because no panel was ever built. `hold` returns a guard that releases
        // the hold when it is dropped, and this hold is meant to last for the
        // whole process lifetime: leak that one guard here, on purpose.
        std::mem::forget(app.hold());
        setup_startup(app);
    });
    app.connect_activate(|_| {
        // Never triggered in normal use: the panel is opened through the
        // Toggle method. Keeps a bare `clipnest daemon` from showing an empty
        // window.
    });
    // Ignore our own CLI arguments so GTK does not try to open them as files.
    app.run_with_args::<&str>(&[]);
}

fn setup_startup(app: &adw::Application) {
    let store = match Store::open_default() {
        Ok(store) => store,
        Err(err) => {
            eprintln!("clipnest: cannot open the history database: {err}");
            std::process::exit(1);
        }
    };

    // The language before anything is written: every message below, and every
    // widget in the panel, reads it when it is drawn.
    i18n::set(i18n::resolve(store.config().language));

    let pause_until = match store.capture_pause_until() {
        Ok(until) => until,
        Err(err) => {
            eprintln!("clipnest: cannot read the capture pause: {err}");
            std::process::exit(1);
        }
    };
    let daemon = Rc::new(Daemon {
        app: app.clone(),
        store: Rc::new(store),
        panel: RefCell::new(None),
        refusals: Refusals::default(),
        pause_until: Cell::new(pause_until),
    });
    register_dbus(&daemon);
}

/// Builds the panel: the only part of the daemon that needs a display.
fn build_panel(daemon: &Rc<Daemon>) -> Option<Rc<Ui>> {
    let display = match gdk::Display::default() {
        Some(display) => display,
        None => {
            eprintln!("clipnest: no graphical display available");
            return None;
        }
    };

    let style = gtk::CssProvider::new();
    style.load_from_data(&css(adw::StyleManager::default().is_dark()));
    gtk::style_context_add_provider_for_display(
        &display,
        &style,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    // One switch for the whole panel: every widget added to this window follows
    // the interface direction, so the search box, the rows and the hint all turn
    // together instead of leaving the layout half-mirrored.
    window_direction();

    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some(t("Search history and snippets")));
    search.add_css_class("clipnest-search");

    let (tabstrip, tabs) = tab_bar();

    let list = gtk::ListBox::new();
    list.add_css_class("clipnest-list");
    list.set_selection_mode(gtk::SelectionMode::Single);

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .child(&list)
        .build();

    // The footer: what is in the list on the left, what the keys do on the
    // right. The permission note is the same label the panel always had, so
    // nothing that used to be said out loud stopped being said.
    let footer = gtk::Label::new(None);
    footer.add_css_class("clipnest-hint");
    footer.set_xalign(0.0);
    footer.set_hexpand(true);

    let hint = gtk::Label::new(None);
    hint.add_css_class("clipnest-keys");
    hint.set_xalign(1.0);
    hint.set_wrap(true);
    hint.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    set_hint(&hint, &daemon.store);

    let status = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    status.add_css_class("clipnest-footer");
    status.append(&footer);
    status.append(&hint);

    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    toolbar.add_css_class("clipnest-toolbar");
    let title_group = gtk::Box::new(gtk::Orientation::Vertical, 2);
    title_group.set_hexpand(true);
    let title = gtk::Label::new(Some(t("Clipboard history")));
    title.set_xalign(0.0);
    title.add_css_class("clipnest-window-title");
    let capture_label = gtk::Label::new(None);
    capture_label.set_xalign(0.0);
    capture_label.add_css_class("clipnest-capture");
    title_group.append(&title);
    title_group.append(&capture_label);
    toolbar.append(&title_group);
    let pause = toolbar_button("media-playback-pause-symbolic", t("Pause capture"));
    let settings = toolbar_button("emblem-system-symbolic", t("Open settings (Ctrl+,)"));
    let close = toolbar_button("window-close-symbolic", t("Close panel (Esc)"));
    toolbar.append(&pause);
    toolbar.append(&settings);
    toolbar.append(&close);

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.add_css_class("clipnest-panel");
    panel.append(&toolbar);
    panel.append(&search);
    panel.append(&tabstrip);
    panel.append(&scroller);
    panel.append(&status);

    let window = adw::ApplicationWindow::builder()
        .application(&daemon.app)
        .title(t("Clipboard history"))
        .decorated(false)
        .resizable(false)
        .default_width(560)
        .default_height(560)
        .content(&panel)
        .build();
    window.add_css_class("clipnest-window");
    window.set_hide_on_close(true);

    let menu = gio::Menu::new();
    menu.append(Some(t("Copy")), Some("win.copy"));
    menu.append(Some(t("Copy as plain text")), Some("win.plain"));
    menu.append(Some(t("Preview")), Some("win.preview"));
    menu.append(Some(t("Toggle credential visibility")), Some("win.reveal"));
    menu.append(Some(t("Save as snippet")), Some("win.snippet"));
    menu.append(Some(t("Pin / unpin")), Some("win.pin"));
    menu.append(Some(t("Delete")), Some("win.delete"));
    let popover = gtk::PopoverMenu::from_model(Some(&menu));

    let ui = Rc::new(Ui {
        store: daemon.store.clone(),
        window: window.clone(),
        panel: panel.clone(),
        search: search.clone(),
        list: list.clone(),
        scroller: scroller.clone(),
        popover,
        tabs,
        tab: Cell::new(Tab::All),
        items: RefCell::new(Vec::new()),
        snippets: RefCell::new(Vec::new()),
        slices: RefCell::new(Vec::new()),
        pictures: RefCell::new(Vec::new()),
        masked: RefCell::new(Vec::new()),
        textures: RefCell::new(Budgeted::new(TEXTURE_BUDGET_BYTES)),
        menu_target: RefCell::new(None),
        actions: RefCell::new(HashMap::new()),
        footer,
        hint,
        capture_label,
        pause: pause.clone(),
        revealed: Cell::new(None),
        dialog_open: Cell::new(false),
        animation: Cell::new(0),
        dirty: Cell::new(false),
    });

    {
        let ui = ui.clone();
        search.connect_search_changed(move |entry| {
            let query = entry.text().to_string();
            rebuild(&ui, &query);
        });
    }

    for (tab, button, _) in &ui.tabs {
        let ui = ui.clone();
        let tab = *tab;
        button.connect_toggled(move |button| {
            // A group turns the others off by itself, so only the one that came
            // on says anything - and only when it is a different tab from the
            // one already shown, or switching tabs by hand would rebuild the
            // list twice.
            if !button.is_active() || ui.tab.get() == tab {
                return;
            }
            ui.tab.set(tab);
            refresh(&ui);
        });
    }

    {
        let ui = ui.clone();
        list.connect_row_activated(move |_, row| activate_pos(&ui, row.index() as usize, false));
    }

    {
        let ui = ui.clone();
        list.connect_selected_rows_changed(move |_| {
            ui.revealed.set(None);
            apply_masking(&ui);
        });
    }

    {
        let daemon = Rc::downgrade(daemon);
        pause.connect_clicked(move |_| {
            if let Some(daemon) = daemon.upgrade() {
                if let Some(ui) = daemon.existing_panel() {
                    let minutes = if daemon.capture_remaining() > 0 {
                        0
                    } else {
                        DEFAULT_PAUSE_MINUTES
                    };
                    if let Err(err) = daemon.set_capture_pause(minutes) {
                        ui.hint.set_text(&err);
                    }
                }
            }
        });
    }
    {
        let weak = Rc::downgrade(&ui);
        settings.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                open_settings(&ui);
            }
        });
    }
    {
        let weak = Rc::downgrade(&ui);
        close.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                hide_panel(&ui);
            }
        });
    }
    update_capture_status(&ui, daemon.capture_remaining());
    {
        let daemon = Rc::downgrade(daemon);
        let _ = glib::timeout_add_seconds_local(1, move || {
            let Some(daemon) = daemon.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if let Some(ui) = daemon.existing_panel().filter(|ui| ui.window.is_visible()) {
                update_capture_status(&ui, daemon.capture_remaining());
            }
            glib::ControlFlow::Continue
        });
    }

    // The theme can change while the daemon runs (`gsettings set …
    // color-scheme prefer-dark`), so the stylesheet is rebuilt rather than
    // loaded once at startup.
    // The clone the daemon keeps is the one that outlives this function: the
    // display holds the provider, so reloading it is what changes the colours.
    adw::StyleManager::default().connect_dark_notify(move |manager| {
        style.load_from_data(&css(manager.is_dark()));
    });

    // Clicking away dismisses the panel, like the Windows clipboard popup.
    {
        let weak = Rc::downgrade(&ui);
        window.connect_notify_local(Some("is-active"), move |window, _| {
            if window.is_visible() && !window.is_active() {
                if let Some(ui) = weak.upgrade() {
                    // A context menu can take focus from its own panel on X11.
                    if !ui.popover.is_visible() && !ui.dialog_open.get() {
                        hide_panel(&ui);
                    }
                } else {
                    window.set_visible(false);
                }
            }
        });
    }

    {
        let ui = ui.clone();
        let keys = gtk::EventControllerKey::new();
        // Capture phase so the arrow keys work while the search entry has focus.
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, state| on_key(&ui, key, state));
        window.add_controller(keys);
    }

    // Thumbnails are decoded only where they are actually on screen.
    {
        let adjustment = scroller.vadjustment();
        let weak = Rc::downgrade(&ui);
        adjustment.connect_value_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                paint_visible_images(&ui);
            }
        });
        let weak = Rc::downgrade(&ui);
        adjustment.connect_changed(move |_| {
            if let Some(ui) = weak.upgrade() {
                paint_visible_images(&ui);
            }
        });
    }

    install_actions(&window, &ui);
    select_tab(&ui, ui.store.config().default_tab);
    rebuild(&ui, "");
    Some(ui)
}

fn toolbar_button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(icon);
    button.add_css_class("flat");
    button.set_tooltip_text(Some(label));
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

fn update_capture_status(ui: &Ui, seconds: u64) {
    let paused = seconds > 0;
    let status = if paused {
        format!(
            "{} · {:02}:{:02}",
            t("Capture paused"),
            seconds / 60,
            seconds % 60
        )
    } else {
        t("Recording clipboard").to_string()
    };
    ui.capture_label.set_text(&status);
    let (icon, label) = if paused {
        ("media-playback-start-symbolic", t("Resume capture"))
    } else {
        ("media-playback-pause-symbolic", t("Pause capture"))
    };
    if ui.pause.icon_name().as_deref() != Some(icon) {
        ui.pause.set_icon_name(icon);
        ui.pause.set_tooltip_text(Some(label));
        ui.pause
            .update_property(&[gtk::accessible::Property::Label(label)]);
        if paused {
            ui.pause.add_css_class("paused");
            ui.capture_label.add_css_class("paused");
        } else {
            ui.pause.remove_css_class("paused");
            ui.capture_label.remove_css_class("paused");
        }
    }
}

fn open_settings(ui: &Rc<Ui>) {
    let launched = std::env::current_exe()
        .map_err(|err| err.to_string())
        .and_then(|exe| {
            gio::Subprocess::newv(
                &[exe.as_os_str(), std::ffi::OsStr::new("settings")],
                gio::SubprocessFlags::NONE,
            )
            .map_err(|err| err.to_string())
        });
    match launched {
        Ok(_) => hide_panel(ui),
        Err(err) => ui.hint.set_text(&err),
    }
}

/// The tab strip: one toggle per tab, each with its own count.
///
/// Returned separately from the panel so the badges can be rewritten on every
/// rebuild: a count that is only right on the first draw is worse than no count.
fn tab_bar() -> (
    gtk::ScrolledWindow,
    Vec<(Tab, gtk::ToggleButton, gtk::Label)>,
) {
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    strip.add_css_class("clipnest-tabs");
    let mut first: Option<gtk::ToggleButton> = None;
    let mut tabs = Vec::new();

    for tab in Tab::ALL {
        let button = gtk::ToggleButton::new();
        button.add_css_class("clipnest-tab");
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        inner.append(&gtk::Label::new(Some(t(tab.label()))));
        let count = gtk::Label::new(Some("0"));
        count.add_css_class("clipnest-tab-count");
        inner.append(&count);
        button.set_child(Some(&inner));
        // One group, so exactly one tab is on at a time without any bookkeeping.
        match &first {
            Some(first) => button.set_group(Some(first)),
            None => first = Some(button.clone()),
        }
        strip.append(&button);
        tabs.push((tab, button, count));
    }

    // The strip can be wider than the panel in a narrow window or a long
    // translation, so it scrolls sideways rather than clipping a tab away.
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&strip)
        .build();
    (scroller, tabs)
}

/// Shows a tab without going through the rebuild the toggle would trigger.
fn select_tab(ui: &Rc<Ui>, tab: Tab) {
    // A tab the user switched off is not somewhere the panel may open on.
    let tab = if tab == Tab::Secrets && !ui.store.config().passwords_tab {
        Tab::All
    } else {
        tab
    };
    ui.tab.set(tab);
    for (candidate, button, _) in &ui.tabs {
        // Setting the state is what turns the others off: they are one group.
        button.set_active(*candidate == tab);
    }
}

/// Cycles the tabs, for the keyboard: the same order they are drawn in.
fn step_tab(ui: &Rc<Ui>, delta: i32) {
    let visible: Vec<Tab> = ui
        .tabs
        .iter()
        .filter(|(_, button, _)| button.is_visible())
        .map(|(tab, _, _)| *tab)
        .collect();
    let Some(index) = visible.iter().position(|tab| *tab == ui.tab.get()) else {
        return;
    };
    let next = (index as i32 + delta).rem_euclid(visible.len() as i32) as usize;
    let tab = visible[next];
    ui.tab.set(tab);
    for (candidate, button, _) in &ui.tabs {
        button.set_active(*candidate == tab);
    }
    refresh(ui);
}

/// One entry of the context menu.
type ActionHandler = fn(&Rc<Ui>, i64);

fn install_actions(window: &adw::ApplicationWindow, ui: &Rc<Ui>) {
    let actions: [(&str, ActionHandler); 7] = [
        ("copy", |ui, id| {
            let _ = copy_item(ui, id, false);
        }),
        ("plain", |ui, id| {
            copy_plain_item(ui, id, false);
        }),
        ("preview", preview_item),
        ("snippet", save_snippet),
        ("reveal", |ui, id| {
            if let Some(position) = item_position(ui, id) {
                reveal_row(ui, position);
            }
        }),
        ("pin", toggle_pin),
        ("delete", delete_item),
    ];

    for (name, handler) in actions {
        let action = gio::SimpleAction::new(name, None);
        ui.actions
            .borrow_mut()
            .insert(name.to_string(), action.clone());
        let ui = ui.clone();
        action.connect_activate(move |_, _| {
            let target = ui.menu_target.borrow_mut().take();
            let Some(position) = target else { return };
            ui.popover.popdown();
            // The menu is opened on a row; the action is about what that row
            // stands for, which for a snippet is a snippet and not an entry.
            let slice = ui.slices.borrow().get(position).copied();
            match slice {
                Some(Slice::Item(index)) => {
                    let id = ui.items.borrow().get(index).map(|item| item.id);
                    if let Some(id) = id {
                        handler(&ui, id);
                    }
                }
                Some(Slice::Snippet(index)) => {
                    if let Some(snippet) = ui.snippets.borrow().get(index) {
                        let snippet = snippet.clone();
                        match name {
                            // A snippet can be copied, but pinning and deleting
                            // history entries are not things it has.
                            "copy" => copy_snippet(&ui, &snippet, false),
                            "plain" => copy_snippet(&ui, &snippet, true),
                            "reveal" => reveal_row(&ui, position),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        });
        window.add_action(&action);
    }
}

fn register_dbus(daemon: &Rc<Daemon>) {
    let node = match gio::DBusNodeInfo::for_xml(IFACE_XML) {
        Ok(node) => node,
        Err(err) => {
            eprintln!("clipnest: bad D-Bus interface description: {err}");
            return;
        }
    };
    let Some(interface) = node.lookup_interface(INTERFACE) else {
        eprintln!("clipnest: {INTERFACE} is missing from the interface description");
        return;
    };

    let connection = match gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) {
        Ok(connection) => connection,
        Err(err) => {
            eprintln!("clipnest: session bus unavailable: {err}");
            return;
        }
    };

    let daemon = daemon.clone();
    let registered = connection
        .register_object(OBJECT_PATH, &interface)
        .method_call(
            move |_conn, _sender, _path, _iface, method, params, invocation| {
                match method {
                    // Both of these answer `(accepted, reason)`. An extension
                    // from an older build ignores the reply and behaves exactly
                    // as it did; a newer one prints the reason instead of
                    // assuming the copy landed.
                    "PushText" => {
                        let outcome = match params.child_value(0).str() {
                            Some(text) => store_text(&daemon, text, ""),
                            None => Err(daemon.refuse(Refusal::Empty, "an unreadable text")),
                        };
                        invocation.return_value(Some(
                            &(outcome.is_ok(), reason_text(&outcome)).to_variant(),
                        ));
                    }
                    "PushTextFrom" => {
                        let application = params.child_value(1).str().unwrap_or("").to_string();
                        let outcome = match params.child_value(0).str() {
                            Some(text) => store_text(&daemon, text, &application),
                            None => Err(daemon.refuse(Refusal::Empty, "an unreadable text")),
                        };
                        invocation.return_value(Some(
                            &(outcome.is_ok(), reason_text(&outcome)).to_variant(),
                        ));
                    }
                    "PushImage" => {
                        let mime = params.child_value(0).str().unwrap_or("").to_string();
                        let data = params.child_value(1).data_as_bytes().to_vec();
                        let outcome = store_image(&daemon, &mime, data, "");
                        invocation.return_value(Some(
                            &(outcome.is_ok(), reason_text(&outcome)).to_variant(),
                        ));
                    }
                    "PushImageFrom" => {
                        let mime = params.child_value(0).str().unwrap_or("").to_string();
                        let data = params.child_value(1).data_as_bytes().to_vec();
                        let application = params.child_value(2).str().unwrap_or("").to_string();
                        let outcome = store_image(&daemon, &mime, data, &application);
                        invocation.return_value(Some(
                            &(outcome.is_ok(), reason_text(&outcome)).to_variant(),
                        ));
                    }
                    "Toggle" => {
                        let token = params.child_value(0).str().unwrap_or("").to_string();
                        // The panel is built here, on first use: this is also the
                        // first moment the daemon needs a display at all.
                        match daemon.panel() {
                            // Only a panel that currently holds keyboard focus is
                            // closed again; otherwise the shortcut re-summons it.
                            Some(ui) if ui.window.is_visible() && ui.window.is_active() => {
                                hide_panel(&ui);
                            }
                            Some(ui) => show(&ui, &token),
                            None => eprintln!("clipnest: no display to open the panel on"),
                        }
                        invocation.return_value(None);
                    }
                    // `List` stays for a CLI from an older build; `Search` is
                    // the same query with a needle in front of it.
                    "List" => {
                        let limit = panel_limit(&params.child_value(0));
                        let items = daemon.store.list("", limit).unwrap_or_default();
                        invocation.return_value(Some(&one(rows_of(&items))));
                    }
                    "Search" => {
                        let needle = params.child_value(0).str().unwrap_or("").to_string();
                        let limit = panel_limit(&params.child_value(1));
                        // The signature is unchanged, and deliberately so: the
                        // ranking got better, the protocol did not move.
                        let items = daemon.store.search(&needle, limit).unwrap_or_default();
                        invocation.return_value(Some(&one(rows_of(&items))));
                    }
                    "GetItem" => {
                        let id = params.child_value(0).get::<u32>().unwrap_or(0) as i64;
                        let reply =
                            match daemon.store.content(id).ok().flatten() {
                                Some(Content::Text(text)) => (
                                    "text".to_string(),
                                    text,
                                    0u32,
                                    0u32,
                                    String::new(),
                                    String::new(),
                                ),
                                Some(Content::Image {
                                    mime,
                                    data,
                                    width,
                                    height,
                                }) => (
                                    "image".to_string(),
                                    String::new(),
                                    width,
                                    height,
                                    mime,
                                    glib::base64_encode(&data).to_string(),
                                ),
                                None => (
                                    "missing".to_string(),
                                    String::new(),
                                    0u32,
                                    0u32,
                                    String::new(),
                                    String::new(),
                                ),
                            };
                        invocation.return_value(Some(&reply.to_variant()));
                    }
                    "Pick" => {
                        let id = params.child_value(0).get::<u32>().unwrap_or(0) as i64;
                        // `clipnest pick` must work without ever building a
                        // panel, so the copying itself stays window-free - and it
                        // stays a plain copy: a command that also typed into
                        // whatever is focused would be a nasty surprise.
                        let copied = match daemon.existing_panel() {
                            Some(ui) => copy_item(&ui, id, false),
                            None => copy_to_clipboard_item(&daemon.store, id),
                        };
                        match copied {
                            Ok(()) => invocation.return_value(None),
                            Err(err) => invocation.return_dbus_error(
                                "dev.clipnest.Daemon.CopyFailed",
                                &err,
                            ),
                        }
                    }
                    // `clipnest paste <n>`: copy an entry *and* put it into the
                    // window the user is working in. This is the same thing a
                    // click on a row does, which is why it is asked for by name.
                    "Paste" => {
                        let id = params.child_value(0).get::<u32>().unwrap_or(0) as i64;
                        match paste_entry(&daemon, id) {
                            Ok(note) => invocation.return_value(Some(&one(note))),
                            Err(err) => invocation.return_dbus_error(
                                "dev.clipnest.Daemon.CopyFailed",
                                &err,
                            ),
                        }
                    }
                    // Asking for the permission is a separate step because it
                    // waits for a human: `clipnest paste-access` triggers this,
                    // then reports what happened.
                    "PreparePaste" => {
                        paste::request_access();
                        invocation.return_value(Some(&one(paste::status().note)));
                    }
                    "PasteStatus" => {
                        let status = paste::status();
                        invocation.return_value(Some(
                            &(
                                status.state.as_str(),
                                status.reason.as_str(),
                                status.note,
                            )
                                .to_variant(),
                        ));
                    }
                    "SetPin" => {
                        let id = params.child_value(0).get::<u32>().unwrap_or(0) as i64;
                        let pinned = params.child_value(1).get::<bool>().unwrap_or(false);
                        daemon.store.set_pinned(id, pinned).ok();
                        daemon.refresh_panel();
                        invocation.return_value(None);
                    }
                    "Delete" => {
                        let id = params.child_value(0).get::<u32>().unwrap_or(0) as i64;
                        // Deleting now hands the freed pages back, and the caller
                        // gets to say how much that was.
                        let freed = daemon.store.delete(id).unwrap_or(0) as u64;
                        daemon.refresh_panel();
                        invocation.return_value(Some(&one(freed)));
                    }
                    "Clear" => {
                        let (removed, freed) = daemon.store.clear().unwrap_or((0, 0));
                        daemon.refresh_panel();
                        invocation.return_value(Some(&(removed as u32, freed as u64).to_variant()));
                    }
                    // The settings the shell extension needs: it has to know how
                    // often to look and how much it may send, and asking is the
                    // only way a settings file can change what it does.
                    "Config" => {
                        invocation.return_value(Some(&one(daemon.store.config().wire())));
                    }
                    // After a `clipnest import` the history changed under us; the
                    // panel has to be told, since nothing went through PushText.
                    "Browse" => {
                        let needle = params.child_value(0).str().unwrap_or("").to_string();
                        let limit = panel_limit(&params.child_value(1));
                        let tab = params
                            .child_value(2)
                            .str()
                            .and_then(Tab::parse)
                            .unwrap_or(Tab::All);
                        let (items, _) = browse(&daemon.store, &needle, limit, tab);
                        invocation.return_value(Some(&one(rows_of(&items))));
                    }
                    "Categories" => {
                        let window = panel_limit(&params.child_value(0));
                        let tally = daemon
                            .store
                            .tally("", window)
                            .unwrap_or_else(|_| kind::Tally::default());
                        let counts: Vec<(String, String)> = Tab::ALL
                            .iter()
                            .map(|tab| (tab.as_str().to_string(), tally.get(*tab).to_string()))
                            .collect();
                        invocation.return_value(Some(&one(counts)));
                    }
                    "Refresh" => {
                        daemon.refresh_panel_now();
                        invocation.return_value(None);
                    }
                    "CaptureStatus" => {
                        invocation.return_value(Some(&one(daemon.capture_remaining())));
                    }
                    "SetCapturePause" => {
                        let minutes = params.child_get::<u32>(0);
                        match daemon.set_capture_pause(minutes) {
                            Ok(remaining) => invocation.return_value(Some(&one(remaining))),
                            Err(err) => invocation.return_dbus_error("dev.clipnest.Daemon.PauseFailed", &err),
                        }
                    }
                    // The settings window and `clipnest reload` come through
                    // here. Without it an edited setting would look saved and
                    // change nothing until the service was restarted, which is
                    // the kind of quiet wrong this project refuses to ship.
                    "Reload" => {
                        let (settings, notes) = daemon.reload_config();
                        invocation.return_value(Some(&(settings, notes).to_variant()));
                    }
                    // Copies that arrived and were not kept, counted per reason.
                    // A method of its own rather than more out-arguments on
                    // `Status`: an older CLI keeps working untouched.
                    "Refusals" => {
                        invocation.return_value(Some(
                            &(daemon.refusals.total() as u32, daemon.refusals.breakdown())
                                .to_variant(),
                        ));
                    }
                    "DiskUsage" => {
                        let database = daemon.store.disk_bytes().max(0) as u64;
                        let reclaimable = daemon.store.reclaimable_bytes().max(0) as u64;
                        invocation.return_value(Some(&(database, reclaimable).to_variant()));
                    }
                    "Vacuum" => {
                        let freed = daemon.store.vacuum().unwrap_or(0) as u64;
                        invocation.return_value(Some(&one(freed)));
                    }
                    "Status" => {
                        let (total, images, pinned) = daemon.store.stats().unwrap_or((0, 0, 0));
                        let db_bytes = daemon.store.disk_bytes().max(0) as u64;
                        let version = env!("CARGO_PKG_VERSION").to_string();
                        // `is_mapped` only becomes true once the compositor has
                        // actually put the panel on screen.
                        let panel = match daemon.existing_panel() {
                            Some(ui) if ui.window.is_mapped() => "open",
                            _ => "closed",
                        };
                        let summary = format!(
                            "clipnest {version}: {total} entries ({images} images, {pinned} pinned), \
                             panel {panel}, db {}",
                            human_bytes(db_bytes as i64)
                        );
                        // The digest of the settings this process is actually
                        // using, so the CLI can say "the file changed, I did
                        // not" instead of letting a stale daemon look current.
                        let settings = daemon.store.config().digest();
                        invocation.return_value(Some(
                            &(
                                summary,
                                version,
                                total as u32,
                                images as u32,
                                pinned as u32,
                                db_bytes,
                                settings,
                            )
                                .to_variant(),
                        ));
                    }
                    other => {
                        eprintln!("clipnest: ignoring unknown D-Bus method {other}");
                        invocation.return_value(None);
                    }
                }
            },
        )
        .build();

    match registered {
        Ok(_) => {
            // The interface exists now, so this is the earliest point at which the
            // name may be published: a caller woken up by it can never be answered
            // by a process that does not serve it yet. systemd's `Type=dbus`
            // watches for exactly this name to call the start successful.
            if let Err(err) = claim_bus_name(&connection) {
                eprintln!("clipnest: cannot take the name {BUS_NAME}: {err}");
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("clipnest: cannot export {INTERFACE}: {err}");
            std::process::exit(1);
        }
    }
}

/// The reason half of a `PushText`/`PushImage` reply: empty when the payload
/// was kept, so the common case needs no branch on the other side.
fn reason_text(outcome: &Result<(), Refusal>) -> String {
    match outcome {
        Ok(()) => String::new(),
        Err(reason) => reason.as_str().to_string(),
    }
}

/// Takes the well-known name on the session bus by hand.
fn claim_bus_name(connection: &gio::DBusConnection) -> Result<(), String> {
    let reply = connection
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            Some(&(BUS_NAME, NAME_FLAG_DO_NOT_QUEUE).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            5000,
            gio::Cancellable::NONE,
        )
        .map_err(|err| err.message().to_string())?;

    let code = reply.child_value(0).get::<u32>().unwrap_or(0);
    if code == NAME_REPLY_PRIMARY_OWNER || code == NAME_REPLY_ALREADY_OWNER {
        Ok(())
    } else {
        Err(format!("the name is already taken (reply {code})"))
    }
}

/// The rows `List` and `Search` marshal back, as `a(ussuub)`. A `Vec` of tuples
/// converts straight into that signature.
type Rows = Vec<(u32, String, String, u32, u32, bool)>;

/// A reply for a method with exactly one out argument.
///
/// D-Bus replies are always tuples, so a single value has to be wrapped even
/// when there is only one of it - and glib refuses the unwrapped variant
/// outright (`g_dbus_method_invocation_return_value_internal: assertion
/// '(parameters == NULL) || g_variant_is_of_type (parameters,
/// G_VARIANT_TYPE_TUPLE)' failed`) rather than sending something the caller can
/// make sense of. The caller then simply times out, which is how this shipped:
/// `Browse` and `Categories` were the two methods in 0.10 that returned a bare
/// array, and *every* `clipnest list --tab` printed
/// "daemon unavailable (Timeout was reached), reading the database directly"
/// while unadorned `list` (which wraps) looked perfectly healthy.
///
/// So single-value replies all go through here, and
/// `a_single_out_argument_is_replied_in_a_one_element_tuple` compares the types
/// produced here against the interface below.
fn one<T: glib::variant::ToVariant>(value: T) -> glib::Variant {
    (value,).to_variant()
}

fn rows_of(items: &[Item]) -> Rows {
    items
        .iter()
        .map(|item| {
            (
                item.id as u32,
                item.kind.as_str().to_string(),
                item.preview(),
                item.width,
                item.height,
                item.pinned,
            )
        })
        .collect()
}

/// How many entries a `List`/`Search` call may ask for.
fn panel_limit(value: &glib::Variant) -> i64 {
    value.get::<u32>().unwrap_or(50).clamp(1, 1000) as i64
}

/// Records one copy of text, or says why it was not recorded.
///
/// The answer is part of the D-Bus reply rather than a line on stderr: the
/// caller is the one that can tell the user, and a refusal the caller cannot see
/// is a copy that disappeared without a trace.
fn store_text(daemon: &Daemon, text: &str, application: &str) -> Result<(), Refusal> {
    daemon.refuse_while_paused()?;
    let config = daemon.store.config();
    if text.is_empty() {
        return Err(daemon.refuse(Refusal::Empty, "an empty text"));
    }
    if config.skips_app(application) {
        return Err(daemon.refuse(Refusal::SkippedApp, &format!("a copy from {application}")));
    }
    if !config.takes_text() {
        return Err(daemon.refuse(Refusal::SwitchedOff, "text capture is off"));
    }
    if text.len() as i64 > config.max_text_bytes {
        return Err(daemon.refuse(
            Refusal::TextTooBig,
            &format!(
                "a {} text (limit {})",
                human_bytes(text.len() as i64),
                human_bytes(config.max_text_bytes)
            ),
        ));
    }
    daemon.record_copy(&Content::Text(text.to_string()))
}

/// Records one copy of an image, or says why it was not recorded.
fn store_image(
    daemon: &Daemon,
    mime: &str,
    data: Vec<u8>,
    application: &str,
) -> Result<(), Refusal> {
    daemon.refuse_while_paused()?;
    let config = daemon.store.config();
    if data.is_empty() {
        return Err(daemon.refuse(Refusal::Empty, "an empty image"));
    }
    if config.skips_app(application) {
        return Err(daemon.refuse(Refusal::SkippedApp, &format!("a copy from {application}")));
    }
    if !config.takes_images() {
        return Err(daemon.refuse(Refusal::SwitchedOff, "image capture is off"));
    }
    if data.len() as i64 > config.max_image_bytes {
        return Err(daemon.refuse(
            Refusal::ImageTooBig,
            &format!(
                "a {} image (limit {})",
                human_bytes(data.len() as i64),
                human_bytes(config.max_image_bytes)
            ),
        ));
    }
    // Decoding once here both validates the payload and gives us the size the
    // panel needs, without re-decoding it on every rebuild.
    let Some((width, height)) = image_size(&data) else {
        return Err(daemon.refuse(
            Refusal::Undecodable,
            &format!("a {mime} image that GTK cannot decode"),
        ));
    };
    let mime = if mime.is_empty() {
        "image/png".to_string()
    } else {
        mime.to_string()
    };
    let image = Content::Image {
        mime,
        data,
        width,
        height,
    };
    daemon.record_copy(&image)
}

/// The size of an encoded image, or `None` when it cannot be decoded.
///
/// Exposed to the crate because `clipnest import` validates backups with the
/// same check the daemon uses on a freshly copied image.
pub(crate) fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    let texture = texture_from_bytes(data)?;
    Some((texture.width() as u32, texture.height() as u32))
}

fn texture_from_bytes(data: &[u8]) -> Option<gdk::Texture> {
    let bytes = glib::Bytes::from(data);
    gdk::Texture::from_bytes(&bytes).ok()
}

fn on_key(ui: &Rc<Ui>, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
    let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
    let alt = state.contains(gdk::ModifierType::ALT_MASK);

    // Alt+1..9 picks one of the first nine entries. Checked before anything else
    // looks at the key, because a digit means nothing else here.
    if alt && !ctrl {
        if let Some(digit) = key.to_unicode().and_then(|ch| ch.to_digit(10)) {
            if (1..=9).contains(&digit) {
                activate_nth(ui, digit as usize - 1);
                return glib::Propagation::Stop;
            }
        }
    }

    // Checked up front so no key-variant guessing is needed for plain letters.
    if ctrl {
        if let Some(letter) = key.to_unicode().map(|ch| ch.to_ascii_lowercase()) {
            match letter {
                'p' if !shift => {
                    pin_selected(ui);
                    return glib::Propagation::Stop;
                }
                'p' => {
                    ui.pause.emit_clicked();
                    return glib::Propagation::Stop;
                }
                's' if !shift => {
                    if let Some(id) = selected_pos(ui).and_then(|pos| item_id_at(ui, pos)) {
                        save_snippet(ui, id);
                    }
                    return glib::Propagation::Stop;
                }
                'r' if !shift => {
                    if let Some(position) = selected_pos(ui) {
                        reveal_row(ui, position);
                    }
                    return glib::Propagation::Stop;
                }
                ',' => {
                    open_settings(ui);
                    return glib::Propagation::Stop;
                }
                // Ctrl+Shift+V: the paste that drops formatting in every other
                // application, so it is the same key here.
                'v' if shift => {
                    if let Some(id) = selected_pos(ui).and_then(|pos| item_id_at(ui, pos)) {
                        copy_plain_item(ui, id, ui.store.config().panel_paste.allows(true));
                    } else if let Some(snippet) =
                        selected_pos(ui).and_then(|pos| snippet_at(ui, pos))
                    {
                        copy_snippet(ui, &snippet, true);
                    }
                    return glib::Propagation::Stop;
                }
                // Ctrl+Tab walks the tabs, like every other application with a
                // tab bar.
                _ => {}
            }
        }
        if matches!(key, gdk::Key::Tab | gdk::Key::ISO_Left_Tab) {
            step_tab(ui, if shift { -1 } else { 1 });
            return glib::Propagation::Stop;
        }
        if key == gdk::Key::Page_Down || key == gdk::Key::Page_Up {
            step_tab(ui, if key == gdk::Key::Page_Down { 1 } else { -1 });
            return glib::Propagation::Stop;
        }
    }

    match key {
        gdk::Key::Escape => {
            if !ui.search.text().is_empty() {
                // The first Escape clears the search, the second closes the
                // panel: throwing away a query someone is looking at is not what
                // closing usually means.
                ui.search.set_text("");
                return glib::Propagation::Stop;
            }
            hide_panel(ui);
            glib::Propagation::Stop
        }
        gdk::Key::Return | gdk::Key::KP_Enter
            if gtk::prelude::GtkWindowExt::focus(&ui.window).is_none_or(|focus| {
                focus.is_ancestor(&ui.search) || focus.is::<gtk::ListBoxRow>()
            }) =>
        {
            if let Some(row) = ui.list.selected_row() {
                activate_pos(ui, row.index() as usize, true);
            }
            glib::Propagation::Stop
        }
        gdk::Key::Delete => {
            delete_selected(ui);
            glib::Propagation::Stop
        }
        gdk::Key::Down => {
            step_selection(ui, 1);
            glib::Propagation::Stop
        }
        gdk::Key::Up => {
            step_selection(ui, -1);
            glib::Propagation::Stop
        }
        gdk::Key::Page_Down => {
            step_selection(ui, 5);
            glib::Propagation::Stop
        }
        gdk::Key::Page_Up => {
            step_selection(ui, -5);
            glib::Propagation::Stop
        }
        gdk::Key::Home => {
            if let Some(position) = first_selectable(ui) {
                select_pos(ui, position);
            }
            glib::Propagation::Stop
        }
        gdk::Key::End => {
            let last = ui.slices.borrow().len();
            if let Some(position) = (0..last)
                .rev()
                .find(|position| is_selectable(ui, *position))
            {
                select_pos(ui, position);
            }
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    }
}

/// The row the selection is on, as a position in the list.
fn selected_pos(ui: &Rc<Ui>) -> Option<usize> {
    Some(ui.list.selected_row()?.index() as usize)
}

/// The history entry id at a list position, if that row is one.
fn item_id_at(ui: &Rc<Ui>, position: usize) -> Option<i64> {
    match ui.slices.borrow().get(position).copied() {
        Some(Slice::Item(index)) => ui.items.borrow().get(index).map(|item| item.id),
        _ => None,
    }
}

fn item_position(ui: &Rc<Ui>, id: i64) -> Option<usize> {
    let index = ui.items.borrow().iter().position(|item| item.id == id)?;
    ui.slices
        .borrow()
        .iter()
        .position(|slice| matches!(slice, Slice::Item(row) if *row == index))
}

/// The snippet at a list position, if that row is one.
fn snippet_at(ui: &Rc<Ui>, position: usize) -> Option<Snippet> {
    match ui.slices.borrow().get(position).copied() {
        Some(Slice::Snippet(index)) => ui.snippets.borrow().get(index).cloned(),
        _ => None,
    }
}

/// Whether a row stands for something that can be acted on.
fn is_selectable(ui: &Rc<Ui>, position: usize) -> bool {
    matches!(
        ui.slices.borrow().get(position),
        Some(Slice::Item(_)) | Some(Slice::Snippet(_))
    )
}

fn pin_selected(ui: &Rc<Ui>) {
    if let Some(id) = selected_pos(ui).and_then(|position| item_id_at(ui, position)) {
        toggle_pin(ui, id);
    }
}

fn delete_selected(ui: &Rc<Ui>) {
    if let Some(id) = selected_pos(ui).and_then(|position| item_id_at(ui, position)) {
        delete_item(ui, id);
    }
}

/// Moves the selection by `delta` rows, skipping the headings.
///
/// A heading is not an entry: landing on one and pressing Enter would have to
/// mean nothing, and a selection that cannot be acted on is a worse answer than
/// moving past it.
fn step_selection(ui: &Rc<Ui>, delta: i32) {
    let count = ui.slices.borrow().len() as i32;
    if count == 0 {
        return;
    }
    let current = ui.list.selected_row().map(|row| row.index()).unwrap_or(0);
    let step = if delta < 0 { -1 } else { 1 };
    let mut position = current;
    for _ in 0..delta.unsigned_abs() {
        let started = position;
        loop {
            position = (position + step).rem_euclid(count);
            // Stopping where it began keeps a list of nothing but headings from
            // spinning forever.
            if is_selectable(ui, position as usize) || position == started {
                break;
            }
        }
    }
    select_pos(ui, position as usize);
}

/// Selects a row without stealing the focus from the search entry.
fn select_pos(ui: &Rc<Ui>, position: usize) {
    let Some(row) = ui.list.row_at_index(position as i32) else {
        return;
    };
    ui.list.select_row(Some(&row));
    row.grab_focus();
    scroll_row_into_view(ui, &row);
    ui.search.grab_focus();
}

/// Selects and picks the `nth` entry, counting rows that stand for something.
///
/// This is what `Alt+1` to `Alt+9` do, so the numbering follows the list the
/// user is looking at rather than the history behind it - a heading does not
/// consume a number.
fn activate_nth(ui: &Rc<Ui>, nth: usize) {
    let position = (0..ui.slices.borrow().len()).find(|position| {
        is_selectable(ui, *position)
            && (0..*position)
                .filter(|before| is_selectable(ui, *before))
                .count()
                == nth
    });
    if let Some(position) = position {
        select_pos(ui, position);
        activate_pos(ui, position, true);
    }
}

fn scroll_row_into_view(ui: &Rc<Ui>, row: &gtk::ListBoxRow) {
    let Some(bounds) = row.compute_bounds(&ui.list) else {
        return;
    };
    let adjustment = ui.scroller.vadjustment();
    let top = bounds.y() as f64;
    let bottom = top + bounds.height() as f64;
    let page = adjustment.page_size();
    if top < adjustment.value() {
        adjustment.set_value(top);
    } else if bottom > adjustment.value() + page {
        adjustment.set_value(bottom - page);
    }
}

/// Picks whatever the row at `position` stands for: an entry from the history,
/// or a saved snippet.
fn activate_pos(ui: &Rc<Ui>, position: usize, keyboard: bool) {
    if let Some(id) = item_id_at(ui, position) {
        let _ = copy_item(ui, id, ui.store.config().panel_paste.allows(keyboard));
        return;
    }
    if let Some(snippet) = snippet_at(ui, position) {
        copy_snippet(ui, &snippet, false);
    }
}

/// Puts a snippet on the clipboard.
///
/// A snippet is deliberately not a history entry: picking one copies it and
/// leaves the history alone, so the texts a user keeps on hand never push the
/// things they actually copied out of the list.
fn copy_snippet(ui: &Rc<Ui>, snippet: &Snippet, plain: bool) {
    let text = if plain {
        kind::plain_text(&snippet.text)
    } else {
        snippet.text.clone()
    };
    match copy_to_clipboard(&Content::Text(text)) {
        Ok(()) => finish_copy(ui, false),
        Err(err) => ui.hint.set_text(&err),
    }
}

/// Closes the panel and, when requested, pastes after it loses focus.
///
/// Shared by every path that pastes, so none of them can forget the order: hide
/// first, or the keys go to our own search box.
fn finish_copy(ui: &Rc<Ui>, paste: bool) {
    ui.animation.set(ui.animation.get() + 1);
    if ui.window.is_visible() {
        // Hidden at once rather than faded: `paste_when_focused` waits for the
        // window to lose the focus, and a 130 ms fade is 130 ms of the wrong
        // window being focused.
        ui.window.set_visible(false);
    }
    if paste {
        if let Some(accel) = ui.store.config().paste_key {
            paste_when_focused(ui, accel);
        }
    }
}

/// Copies the entry as plain text and pastes it when requested.
///
/// Only text has a plain form: an image has no formatting to strip, so the key
/// does nothing to one rather than pretending otherwise.
fn copy_plain_item(ui: &Rc<Ui>, id: i64, paste: bool) {
    let Some(Content::Text(text)) = ui.store.content(id).ok().flatten() else {
        return;
    };
    let plain = kind::plain_text(&text);
    if let Err(err) = copy_to_clipboard(&Content::Text(plain)) {
        ui.hint.set_text(&err);
        return;
    }
    ui.store.touch(id).ok();
    ui.dirty.set(true);
    finish_copy(ui, paste);
}

/// Opens a full-size view of an image entry, or says why there is nothing to
/// show.
///
/// The thumbnail in the list is deliberately small, and "which of these two
/// screenshots is the one I want" is not a question a 88x56 picture answers.
fn preview_item(ui: &Rc<Ui>, id: i64) {
    let Some(Content::Image {
        data,
        width,
        height,
        ..
    }) = ui.store.content(id).ok().flatten()
    else {
        return;
    };
    let Some(texture) = texture_from_bytes(&data) else {
        return;
    };

    let window = adw::Window::builder()
        .transient_for(&ui.window)
        .modal(true)
        .title(format!("{width}\u{00d7}{height}"))
        .default_width(760)
        .default_height(560)
        .build();
    let picture = gtk::Picture::for_paintable(&texture);
    picture.set_content_fit(gtk::ContentFit::Contain);
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .child(&picture)
        .build();
    // Clicking the preview closes it: the one thing a user tries, and the one
    // thing that should not need aiming.
    let click = gtk::GestureClick::new();
    let weak = window.downgrade();
    click.connect_pressed(move |_, _, _, _| {
        if let Some(window) = weak.upgrade() {
            window.close();
        }
    });
    scroller.add_controller(click);
    window.set_content(Some(&scroller));
    present_dialog(ui, &window);
}

fn present_dialog(ui: &Rc<Ui>, window: &impl IsA<gtk::Window>) {
    let window: &gtk::Window = window.as_ref();
    ui.dialog_open.set(true);
    let weak = Rc::downgrade(ui);
    window.connect_destroy(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.dialog_open.set(false);
        }
    });
    window.present();
}

fn save_snippet(ui: &Rc<Ui>, id: i64) {
    let Some(Content::Text(text)) = ui.store.content(id).ok().flatten() else {
        return;
    };
    if text.trim().is_empty() {
        return;
    }
    let dialog = adw::MessageDialog::new(Some(&ui.window), Some(t("Save as snippet")), None);
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(t("Snippet name")));
    entry.set_max_length(60);
    entry.set_activates_default(true);
    dialog.set_extra_child(Some(&entry));
    dialog.add_response("cancel", t("Cancel"));
    dialog.add_response("save", t("Save"));
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    let weak = Rc::downgrade(ui);
    dialog.connect_response(Some("save"), move |_, _| {
        if let Some(ui) = weak.upgrade() {
            match ui.store.snippet_add(&entry.text(), &text) {
                Ok(_) => {
                    ui.search.set_text("");
                    select_tab(&ui, Tab::All);
                    refresh(&ui);
                    ui.hint.set_text(t("Snippet saved"));
                }
                Err(err) => ui.hint.set_text(&err.to_string()),
            }
        }
    });
    present_dialog(ui, &dialog);
}

/// Puts an entry back on the clipboard and marks it as used. Needs no window,
/// so `clipnest pick` and the D-Bus `Pick` call work with the panel closed.
fn copy_to_clipboard_item(store: &Store, id: i64) -> Result<(), String> {
    let content = store
        .content(id)
        .map_err(|err| format!("cannot read entry {id}: {err}"))?
        .ok_or_else(|| format!("there is no entry with id {id}"))?;
    copy_to_clipboard(&content)?;
    store.touch(id).ok();
    Ok(())
}

/// The panel's version of the same thing: it gets out of the way, and when asked
/// for it types the paste shortcut into the window that gets the focus back.
fn copy_item(ui: &Rc<Ui>, id: i64, paste: bool) -> Result<(), String> {
    copy_to_clipboard_item(&ui.store, id).inspect_err(|err| ui.hint.set_text(err))?;
    ui.dirty.set(true);
    finish_copy(ui, paste);
    Ok(())
}

/// `Paste` over D-Bus: the same thing a click does, with an answer for the CLI.
/// The line under the list: the keys, and - when it matters - why picking an
/// entry will only copy it.
fn keys_hint(store: &Store) -> String {
    let keys = t("↑↓ Navigate · Ctrl+Tab Filter · Esc Close");
    let config = store.config();
    let shortcut_set = config.paste_key.is_some();
    let keyboard_paste = shortcut_set && config.panel_paste.allows(true);
    let click_paste = shortcut_set && config.panel_paste.allows(false);
    let ready = paste::status().ready();
    let enter = t(if keyboard_paste && ready {
        "Copy and paste it"
    } else {
        "Copy"
    });
    let mut hint = format!("\u{21b5} {enter}");
    if click_paste && !keyboard_paste && ready {
        hint.push_str(&format!(" \u{00b7} {}", t("Click to paste")));
    }
    if (click_paste || keyboard_paste) && !ready {
        hint.push_str(&format!(
            " \u{00b7} {}",
            t("paste needs permission: clipnest paste-access")
        ));
    }
    format!("{hint} \u{00b7} {keys}")
}

fn paste_entry(daemon: &Daemon, id: i64) -> Result<String, String> {
    let accel = daemon.store.config().paste_key;
    match daemon.existing_panel() {
        Some(ui) => copy_item(&ui, id, true)?,
        None => {
            // No panel to get out of the way, so there is nothing to wait for and
            // the keys can go straight out.
            copy_to_clipboard_item(&daemon.store, id)?;
            if let Some(accel) = accel.clone() {
                paste::request(accel);
            }
        }
    }
    Ok(match accel {
        // Claiming a paste that is still sitting behind a permission dialog
        // would be a lie the user only discovers in their editor, so "ready" is
        // the only state in which the paste is reported as done.
        Some(accel) => {
            let status = paste::status();
            if status.ready() {
                format!("pasting with {}", accel.describe())
            } else {
                format!("copied; {}", status.note)
            }
        }
        None => "copied, but auto-paste is switched off in the settings".to_string(),
    })
}

/// Types the paste shortcut once the panel has really let go of the keyboard.
///
/// Hiding the window is not the same as handing the focus back: the compositor
/// does that a moment later, and typing into that gap would send the keys to the
/// panel on its way out - or to nothing at all. So the window is polled until it
/// is no longer active, plus a short grace period, with a ceiling so a panel that
/// somehow stays focused cannot hold the paste hostage.
fn paste_when_focused(ui: &Rc<Ui>, accel: Accelerator) {
    /// Ticks of 30 ms: 750 ms to lose the focus, 120 ms for the compositor to
    /// give it to the next window.
    const PATIENCE: u32 = 25;
    const GRACE: u32 = 4;

    let mut waited = 0;
    let mut grace = 0;
    let animation = ui.animation.get();
    let weak = Rc::downgrade(ui);
    glib::timeout_add_local(Duration::from_millis(30), move || {
        let Some(ui) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if ui.animation.get() != animation {
            return glib::ControlFlow::Break;
        }
        if ui.window.is_active() {
            waited += 1;
            if waited >= PATIENCE {
                return glib::ControlFlow::Break;
            }
            grace = 0;
            return glib::ControlFlow::Continue;
        }
        grace += 1;
        if grace < GRACE {
            return glib::ControlFlow::Continue;
        }
        paste::request(accel.clone());
        glib::ControlFlow::Break
    });
}

/// The line under the list: the keys, and - when it matters - why picking an
/// entry will only copy it.
fn set_hint(hint: &gtk::Label, store: &Store) {
    hint.set_text(&keys_hint(store));
    // The short line is a summary; the full answer is what the paste thread last
    // said, and that can be long enough not to belong under a 480px list. The
    // reason's own advice is appended so a tooltip says what to do, not only
    // what went wrong.
    let status = paste::status();
    let advice = status.reason.advice();
    let tooltip = match (status.note.is_empty(), advice.is_empty()) {
        (true, true) => None,
        (false, true) => Some(status.note.clone()),
        (true, false) => Some(advice.to_string()),
        (false, false) => Some(format!("{}\n{}", status.note, advice)),
    };
    hint.set_tooltip_text(tooltip.as_deref());
}

fn toggle_pin(ui: &Rc<Ui>, id: i64) {
    ui.store.toggle_pinned(id).ok();
    refresh(ui);
    if let Some(position) = item_position(ui, id) {
        select_pos(ui, position);
    }
}

fn delete_item(ui: &Rc<Ui>, id: i64) {
    let index = ui
        .items
        .borrow()
        .iter()
        .position(|item| item.id == id)
        .unwrap_or(0) as i32;
    ui.store.delete(id).ok();
    refresh(ui);
    let count = ui.items.borrow().len() as i32;
    if count > 0 {
        // The row that took its place, which is the one the eye lands on next.
        let target = index.min(count - 1).max(0) as usize;
        let position = ui.items.borrow().get(target).map(|item| item.id);
        if let Some(position) = position.and_then(|id| item_position(ui, id)) {
            select_pos(ui, position);
        }
    }
}

fn copy_to_clipboard(content: &Content) -> Result<(), String> {
    let display = gdk::Display::default()
        .ok_or_else(|| t("No graphical display is available").to_string())?;
    let value = match content {
        Content::Text(text) if text.contains('\0') => {
            return Err(t("The stored text contains a NUL character").to_string());
        }
        Content::Text(text) => text.to_value(),
        Content::Image { data, .. } => texture_from_bytes(data)
            .ok_or_else(|| t("The stored image can no longer be decoded").to_string())?
            .to_value(),
    };
    let marker =
        gdk::ContentProvider::for_bytes(CLIPNEST_MIMETYPE, &glib::Bytes::from_static(b"1"));
    let provider =
        gdk::ContentProvider::new_union(&[gdk::ContentProvider::for_value(&value), marker]);
    display
        .clipboard()
        .set_content(Some(&provider))
        .map_err(|err| err.to_string())?;
    // Middle-click paste uses the PRIMARY selection on X11 and Wayland alike.
    // Filling it too keeps both ways of pasting pointing at the entry just
    // picked, instead of at whatever was selected before.
    let _ = display.primary_clipboard().set_content(Some(&provider));
    Ok(())
}

fn refresh(ui: &Rc<Ui>) {
    let query = ui.search.text().to_string();
    rebuild(ui, &query);
}

/// The entries a tab shows for a query, best first, with the counts for every
/// tab's badge.
///
/// The panel and `clipnest list --tab` both come through here, so the window and
/// the command line cannot answer the same question differently - which is the
/// whole reason this is one function instead of two similar ones.
///
/// The counts describe the same window the entries came from: a badge can never
/// promise more rows than clicking the tab produces.
pub(crate) fn browse(
    store: &Store,
    needle: &str,
    limit: i64,
    tab: Tab,
) -> (Vec<Item>, kind::Tally) {
    let candidates = store
        .search(needle, candidate_window(limit))
        .unwrap_or_default();
    let mut tally = kind::Tally::default();
    for item in &candidates {
        tally.add(item.category(), item.pinned);
    }
    let items: Vec<Item> = candidates
        .into_iter()
        .filter(|item| tab.shows(item.category(), item.pinned))
        .take(limit.max(1) as usize)
        .collect();
    (items, tally)
}

/// How many entries a rebuild reads before it filters and truncates.
///
/// A tab that shows one kind of entry needs to look past the first screenful to
/// find its own: with `panel_limit` rows the Images tab would be empty whenever
/// the newest 300 copies happened to be text. The window is the same number the
/// badges are counted over, so what a tab shows and what it claims to hold are
/// the same measurement.
fn candidate_window(limit: i64) -> i64 {
    limit.clamp(REBUILD_WINDOW, 4000)
}

fn rebuild(ui: &Rc<Ui>, query: &str) {
    ui.revealed.set(None);
    // The menu belongs to a row in the old list.
    ui.menu_target.borrow_mut().take();
    if ui.popover.parent().is_some() {
        ui.popover.popdown();
        ui.popover.unparent();
    }
    while let Some(child) = ui.list.first_child() {
        ui.list.remove(&child);
    }
    ui.textures.borrow_mut().clear();

    let config = ui.store.config();
    let limit = config.panel_limit;
    if ui.tab.get() == Tab::Secrets && !config.passwords_tab {
        select_tab(ui, Tab::All);
    }
    let tab = ui.tab.get();

    // The same call the CLI makes for `--tab`, so the two answer alike.
    let (mut items, tally) = browse(&ui.store, query, limit, tab);
    update_tabs(ui, &tally, &config);

    let snippets = if matches!(tab, Tab::All | Tab::Pinned) {
        ui.store
            .snippets()
            .unwrap_or_default()
            .into_iter()
            .filter(|snippet| {
                query.trim().is_empty()
                    || search::score(&snippet.label, query).is_some()
                    || search::score(&snippet.text.chars().take(4096).collect::<String>(), query)
                        .is_some()
            })
            .take(if items.is_empty() { limit } else { limit - 1 }.max(0) as usize)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    // Snippets count against the same budget as the entries below them, so the
    // panel does not grow past `panel_limit` rows - but never below one entry.
    items.truncate((limit - snippets.len() as i64).max(1) as usize);

    let mut slices: Vec<Slice> = Vec::new();
    let mut pictures: Vec<Option<gtk::Picture>> = Vec::new();
    let mut masked_rows: Vec<Option<Masked>> = Vec::new();

    if !snippets.is_empty() {
        append_heading(ui, t("Snippets"));
        slices.push(Slice::Heading);
        pictures.push(None);
        masked_rows.push(None);
        for (index, snippet) in snippets.iter().enumerate() {
            let (row, parts) = build_snippet_row(ui, snippet, query, config.mask_secrets);
            ui.list.append(&row);
            slices.push(Slice::Snippet(index));
            pictures.push(parts.picture);
            masked_rows.push(parts.masked);
        }
    }

    // The history is drawn pinned-first, so the heading is where the pinning
    // stops - which is also the only place a reader needs one.
    let mut pinned_heading = false;
    for (index, item) in items.iter().enumerate() {
        if item.pinned && !pinned_heading && tab != Tab::Pinned {
            append_heading(ui, t("Pinned"));
            slices.push(Slice::Heading);
            pictures.push(None);
            masked_rows.push(None);
            pinned_heading = true;
        }
        let (row, parts) = build_row(ui, item, query, config.mask_secrets);
        ui.list.append(&row);
        slices.push(Slice::Item(index));
        pictures.push(parts.picture);
        masked_rows.push(parts.masked);
    }

    if slices.is_empty() {
        append_empty(ui, query, tab);
    }

    *ui.items.borrow_mut() = items;
    *ui.snippets.borrow_mut() = snippets;
    *ui.slices.borrow_mut() = slices;
    *ui.pictures.borrow_mut() = pictures;
    *ui.masked.borrow_mut() = masked_rows;

    set_footer(&ui.footer, &tally, tab, query);

    // The first row that stands for something, which is where a keyboard user
    // expects to be looking when the panel opens.
    if let Some(position) = first_selectable(ui) {
        select_pos(ui, position);
    }
    apply_masking(ui);
    paint_visible_images(ui);
}

fn reveal_row(ui: &Rc<Ui>, position: usize) {
    let reveal = (ui.revealed.get() != Some(position)).then_some(position);
    ui.revealed.set(reveal);
    apply_masking(ui);
}

fn apply_masking(ui: &Rc<Ui>) {
    let revealed = ui.revealed.get();
    let masked = ui.masked.borrow();
    for (position, row) in masked.iter().enumerate() {
        let Some(row) = row else { continue };
        let reveal = revealed == Some(position);
        let wanted = if reveal { &row.shown } else { &row.hidden };
        if row.label.text() != wanted.as_str() {
            row.label.set_markup(wanted);
        }
    }
}

/// A credential row's two renderings, and the label they are written into.
struct Masked {
    label: gtk::Label,
    /// What the entry really says, highlighted by the search.
    shown: String,
    /// The same line with every letter replaced by a dot.
    hidden: String,
}

/// What a built row hands back to the code that keeps rows in step with what
/// they stand for.
#[derive(Default)]
struct RowParts {
    picture: Option<gtk::Picture>,
    masked: Option<Masked>,
}

/// The position of the first row that stands for an entry.
fn first_selectable(ui: &Rc<Ui>) -> Option<usize> {
    (0..ui.slices.borrow().len()).find(|position| is_selectable(ui, *position))
}

/// Rewrites the tab badges, and shows or hides the Passwords tab.
fn update_tabs(ui: &Rc<Ui>, tally: &kind::Tally, config: &crate::config::Config) {
    for (tab, button, count) in &ui.tabs {
        let number = tally.get(*tab);
        count.set_text(&number.to_string());
        // The one tab that can be switched off, because it is the one that
        // gathers credentials together. Off means gone, not empty.
        if *tab == Tab::Secrets {
            button.set_visible(config.passwords_tab);
            button.set_sensitive(config.passwords_tab && number > 0);
        }
    }
}

/// The line under the list: how many entries are in it, and which ones.
fn set_footer(footer: &gtk::Label, tally: &kind::Tally, tab: Tab, query: &str) {
    let mut parts = vec![format!(
        "{} {}",
        tally.get(tab),
        if tally.get(tab) == 1 {
            t("entry")
        } else {
            t("entries")
        }
    )];
    if tally.pinned > 0 {
        parts.push(format!("{} {}", tally.pinned, t("pinned")));
    }
    if tally.images > 0 {
        parts.push(format!("{} {}", tally.images, t("images")));
    }
    if !query.trim().is_empty() {
        parts.push(t("matching your search").to_string());
    }
    footer.set_text(&parts.join("  \u{00b7}  "));
}

/// A heading row. Not selectable: it is a label, not an entry.
fn append_heading(ui: &Rc<Ui>, text: &str) {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("clipnest-heading");
    label.set_xalign(0.0);
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);
    row.set_child(Some(&label));
    ui.list.append(&row);
}

/// What an empty list says: three different things, three different answers.
///
/// "Nothing here" is only true for one of them, and the useful part of the
/// message is the way out of it.
fn append_empty(ui: &Rc<Ui>, query: &str, tab: Tab) {
    let (title, body) = if !query.trim().is_empty() {
        (
            t("No matches"),
            t("Try fewer letters: the search also matches a near miss, and Persian and Arabic spellings are treated as one"),
        )
    } else if tab == Tab::All {
        (
            t("Clipboard history is empty"),
            t("Copy something and it appears here. Press the shortcut again to open this list"),
        )
    } else {
        (
            t("Nothing is in this tab"),
            t("The other tabs may still have entries"),
        )
    };

    let empty = gtk::Box::new(gtk::Orientation::Vertical, 6);
    empty.add_css_class("clipnest-empty");
    let heading = gtk::Label::new(Some(title));
    heading.add_css_class("clipnest-empty-title");
    let message = gtk::Label::new(Some(body));
    message.add_css_class("clipnest-empty-body");
    message.set_wrap(true);
    message.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    message.set_lines(3);
    message.set_justify(gtk::Justification::Center);
    let icon = gtk::Image::from_icon_name(if query.trim().is_empty() {
        "edit-paste-symbolic"
    } else {
        "system-search-symbolic"
    });
    icon.set_pixel_size(36);
    icon.add_css_class("clipnest-kind");
    icon.set_halign(gtk::Align::Center);
    empty.append(&icon);
    empty.append(&heading);
    empty.append(&message);
    if !query.trim().is_empty() || tab != Tab::All {
        let clear = !query.trim().is_empty();
        let button = gtk::Button::with_label(if clear {
            t("Clear search")
        } else {
            t("Show all history")
        });
        button.set_halign(gtk::Align::Center);
        button.add_css_class("pill");
        button.set_margin_top(6);
        let weak = Rc::downgrade(ui);
        button.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                if clear {
                    ui.search.set_text("");
                } else {
                    select_tab(&ui, Tab::All);
                    refresh(&ui);
                }
                ui.search.grab_focus();
            }
        });
        empty.append(&button);
    }

    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);
    row.set_child(Some(&empty));
    ui.list.append(&row);
}

/// The little icon that says what an entry is.
fn kind_icon(category: Category) -> gtk::Image {
    let image = gtk::Image::from_icon_name(category.icon());
    image.add_css_class("clipnest-kind");
    image.set_valign(gtk::Align::Center);
    image.set_tooltip_text(Some(t(category_tooltip(category))));
    image
}

/// The word for a kind, which is both the tooltip and the translation key.
fn category_tooltip(category: Category) -> &'static str {
    match category {
        Category::Text => "text",
        Category::Image => "image",
        Category::Email => "email address",
        Category::Link => "link",
        Category::Secret => "password or token",
    }
}

/// One saved snippet, drawn like an entry but marked as one.
fn build_snippet_row(
    ui: &Rc<Ui>,
    snippet: &Snippet,
    query: &str,
    mask_secrets: bool,
) -> (gtk::ListBoxRow, RowParts) {
    let row = gtk::ListBoxRow::new();
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    content.set_margin_start(8);
    content.set_margin_end(8);

    let icon = gtk::Image::from_icon_name("starred-symbolic");
    icon.add_css_class("clipnest-kind");
    icon.set_valign(gtk::Align::Center);
    icon.set_tooltip_text(Some(t("saved snippet")));
    content.append(&icon);

    let preview = snippet.preview();
    let masked = mask_secrets && kind::classify(false, &preview).is_secret();
    let title = if masked {
        t("Hidden credential")
    } else {
        &snippet.label
    };
    let visible_preview = search::markup(&preview, &search::highlight_ranges(&preview, query));
    let hidden_preview = search::markup(&kind::mask(&preview), &[]);
    let label = gtk::Label::new(None);
    label.set_markup(if masked {
        &hidden_preview
    } else {
        &visible_preview
    });
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let name = gtk::Label::new(None);
    name.set_markup(&search::markup(
        title,
        &search::highlight_ranges(title, query),
    ));
    name.add_css_class("clipnest-title");
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 2);
    body.set_hexpand(true);
    label.add_css_class("clipnest-meta");
    body.append(&name);
    body.append(&label);
    content.append(&body);

    // The position is read from the row itself when the menu is opened, because
    // the list is rebuilt while it is up: an index remembered now would be the
    // wrong row by the time a click arrives.
    let click = gtk::GestureClick::new();
    click.set_button(3);
    {
        let ui = ui.clone();
        let weak = row.downgrade();
        click.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(row) = weak.upgrade() {
                open_menu(&ui, row.index() as usize, x, y);
            }
        });
    }
    row.add_controller(click);
    row.set_tooltip_text(Some(t(
        "A saved snippet: picking it copies it without touching the history",
    )));
    row.set_child(Some(&content));
    (
        row,
        RowParts {
            picture: None,
            masked: masked.then_some(Masked {
                label,
                shown: visible_preview,
                hidden: hidden_preview,
            }),
        },
    )
}

fn build_row(
    ui: &Rc<Ui>,
    item: &Item,
    query: &str,
    mask_secrets: bool,
) -> (gtk::ListBoxRow, RowParts) {
    let row = gtk::ListBoxRow::new();
    let category = item.category();
    if item.pinned {
        row.add_css_class("pinned");
    }

    let content = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    content.set_margin_start(8);
    content.set_margin_end(8);

    content.append(&kind_icon(category));

    let mut picture = None;
    if item.is_image() {
        let thumb = gtk::Picture::new();
        thumb.set_size_request(88, 56);
        thumb.set_content_fit(gtk::ContentFit::Contain);
        thumb.add_css_class("clipnest-thumb");
        content.append(&thumb);
        picture = Some(thumb);
    }

    // The main line. For an image there is no text to look at, so the line says
    // what the picture *is* - dimensions and weight - which is the only thing
    // that tells two screenshots apart before opening one.
    let (title_markup, masked_markup) = if item.is_image() {
        let format = item.mime.as_deref().map(mime_label).unwrap_or(t("image"));
        let line = format!("{format}  {}x{}", item.width, item.height);
        (search::markup(&line, &[]), String::new())
    } else {
        // What matched is shown in bold, so a fuzzy result does not look like a
        // wrong one: the panel is honest about *why* an entry is in the list.
        //
        // The ranges are computed on the text that is actually drawn, not on the
        // stored snippet: `preview` cuts the first line short, so ranges taken
        // from the snippet would bold the wrong characters - or, worse, refuse
        // the whole label as unbalanced markup. An entry kept because of a match
        // past the visible part simply shows no bold, which is true.
        let display = item.preview();
        let marked = search::markup(&display, &search::highlight_ranges(&display, query));
        let hidden = search::markup(&kind::mask(&display), &[]);
        (marked, hidden)
    };
    let masked = mask_secrets && category.is_secret();

    let label = gtk::Label::new(None);
    label.set_markup(if masked {
        &masked_markup
    } else {
        &title_markup
    });
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_lines(2);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.add_css_class("clipnest-title");
    if masked {
        label.add_css_class("clipnest-secret");
    }
    content.append(&label);

    if !item.is_image() && item.uses > 1 {
        // Identical copies fold into one row, so the count is the only trace of
        // the second one - and a row that says "x4" is a different thing from a
        // row that says nothing.
        let count = gtk::Label::new(Some(&format!("\u{00d7}{}", item.uses)));
        count.add_css_class("clipnest-count");
        count.set_valign(gtk::Align::Center);
        count.set_tooltip_text(Some(&format!("{} {}", item.uses, t("copies"))));
        content.append(&count);
    }

    if item.is_image() {
        let meta = gtk::Label::new(Some(&human_bytes(item.bytes)));
        meta.add_css_class("clipnest-meta");
        meta.set_valign(gtk::Align::Center);
        content.append(&meta);
    }

    let time = gtk::Label::new(Some(&relative_time(item.last_used_at)));
    time.add_css_class("clipnest-time");
    time.set_valign(gtk::Align::Center);
    content.append(&time);

    let pin = gtk::Button::new();
    // The same icon either way: whether it is set is said by the colour and the
    // tooltip, and a second glyph would only be a second thing to learn.
    pin.set_icon_name("view-pin-symbolic");
    pin.add_css_class("flat");
    pin.add_css_class("clipnest-pin");
    pin.set_valign(gtk::Align::Center);
    if item.pinned {
        pin.add_css_class("pinned");
        pin.set_tooltip_text(Some(t("Unpin this entry (Ctrl+P)")));
    } else {
        pin.set_tooltip_text(Some(t("Pin this entry (Ctrl+P)")));
    }
    {
        let ui = ui.clone();
        let id = item.id;
        pin.connect_clicked(move |_| toggle_pin(&ui, id));
    }
    content.append(&pin);

    // Right click: copy, copy as plain text, preview, pin or delete. The row is
    // asked for its own position at click time: the list can be rebuilt while a
    // menu is open, and a remembered index would then point at a different row.
    let click = gtk::GestureClick::new();
    click.set_button(3);
    {
        let ui = ui.clone();
        let weak = row.downgrade();
        click.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if let Some(row) = weak.upgrade() {
                open_menu(&ui, row.index() as usize, x, y);
            }
        });
    }
    row.add_controller(click);

    let mut tooltip = format!(
        "{} {}  \u{00b7}  {} {}",
        t("copied"),
        relative_time(item.created_at),
        t("last used"),
        relative_time(item.last_used_at)
    );
    if item.uses > 1 {
        tooltip.push_str(&format!("  \u{00b7}  {} {}", item.uses, t("copies")));
    }
    if masked {
        tooltip.push('\n');
        tooltip.push_str(t("Press Ctrl+R to show or hide this credential"));
    }
    row.set_tooltip_text(Some(&tooltip));
    row.set_child(Some(&content));

    let parts = RowParts {
        picture,
        // Only a masked row needs the pair: everything else is drawn once.
        masked: masked.then(|| Masked {
            label,
            shown: title_markup,
            hidden: masked_markup,
        }),
    };
    (row, parts)
}

/// Turns the whole application right to left when the interface is in a
/// right-to-left language.
///
/// Set once, on the display, rather than per widget: GTK propagates it down, and
/// a half-mirrored panel (an RTL label inside an LTR row) is worse than either
/// direction on its own. Setting it back to the default on an LTR language keeps
/// the two paths identical, so nothing about the LTR layout changes.
fn window_direction() {
    gtk::Widget::set_default_direction(if i18n::is_rtl() {
        gtk::TextDirection::Rtl
    } else {
        gtk::TextDirection::Ltr
    });
}

fn mime_label(mime: &str) -> &str {
    match mime {
        "image/png" => "PNG",
        "image/jpeg" => "JPEG",
        "image/webp" => "WEBP",
        "image/tiff" => "TIFF",
        "image/bmp" => "BMP",
        other => other,
    }
}

fn open_menu(ui: &Rc<Ui>, position: usize, x: f64, y: f64) {
    if !is_selectable(ui, position) {
        return;
    }
    let row = ui.list.row_at_index(position as i32);
    let Some(row) = row else { return };
    // "Preview" and "Pin" only mean something for one kind of row, so they are
    // greyed out rather than hidden: a menu whose items move around is worse than
    // one item that cannot be used yet.
    let is_image = match ui.slices.borrow().get(position).copied() {
        Some(Slice::Item(index)) => ui
            .items
            .borrow()
            .get(index)
            .is_some_and(|item| item.is_image()),
        _ => false,
    };
    let is_history = item_id_at(ui, position).is_some();
    for (name, enabled) in [
        ("preview", is_image),
        ("snippet", is_history && !is_image),
        (
            "reveal",
            ui.masked
                .borrow()
                .get(position)
                .is_some_and(Option::is_some),
        ),
        ("pin", is_history),
        ("delete", is_history),
        ("plain", !is_image),
    ] {
        if let Some(action) = ui_popover_action(ui, name) {
            action.set_enabled(enabled);
        }
    }

    ui.list.select_row(Some(&row));
    if ui.popover.parent().is_some() {
        ui.popover.unparent();
    }
    *ui.menu_target.borrow_mut() = Some(position);
    ui.popover.set_parent(&row);
    ui.popover
        .set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    ui.popover.popup();
}

/// One of the window's own actions, which the context menu is built from.
fn ui_popover_action(ui: &Rc<Ui>, name: &str) -> Option<gio::SimpleAction> {
    ui.actions.borrow().get(name).cloned()
}

/// Decodes (and caches) the thumbnail of an image entry.
fn item_texture(ui: &Rc<Ui>, id: i64) -> Option<gdk::Texture> {
    if let Some(texture) = ui.textures.borrow_mut().get(id) {
        return Some(texture.clone());
    }
    let Some(Content::Image { data, .. }) = ui.store.content(id).ok().flatten() else {
        return None;
    };
    let texture = texture_from_bytes(&data)?;
    let size = decoded_bytes(&texture);
    ui.textures.borrow_mut().insert(id, texture.clone(), size);
    Some(texture)
}

/// Decodes thumbnails for the rows near the viewport and releases the rest, so
/// a long history of screenshots cannot grow the panel without bound.
fn paint_visible_images(ui: &Rc<Ui>) {
    if ui.pictures.borrow().is_empty() {
        return;
    }
    let adjustment = ui.scroller.vadjustment();
    let top = adjustment.value() - VIEWPORT_MARGIN;
    let bottom = adjustment.value() + adjustment.page_size() + VIEWPORT_MARGIN;

    let slices = ui.slices.borrow();
    let items = ui.items.borrow();
    let pictures = ui.pictures.borrow();
    for (position, slice) in slices.iter().enumerate() {
        let Slice::Item(index) = slice else { continue };
        let Some(item) = items.get(*index) else {
            continue;
        };
        let Some(picture) = pictures.get(position).and_then(Option::as_ref) else {
            continue;
        };
        let Some(row) = ui.list.row_at_index(position as i32) else {
            continue;
        };
        let visible = match row.compute_bounds(&ui.list) {
            Some(bounds) => {
                let y = bounds.y() as f64;
                y + bounds.height() as f64 >= top && y <= bottom
            }
            // Not allocated yet: paint rather than show an empty frame.
            None => true,
        };
        if visible {
            if picture.paintable().is_none() {
                if let Some(texture) = item_texture(ui, item.id) {
                    picture.set_paintable(Some(&texture));
                }
            }
        } else if picture.paintable().is_some() {
            picture.set_paintable(None::<&gdk::Texture>);
        }
    }
}

fn relative_time(then_ms: i64) -> String {
    let delta = (now_ms() - then_ms).max(0) / 1000;
    match delta {
        // The units below are single letters, which read the same in either
        // language; only the word is translated.
        0..=59 => t("now").to_string(),
        60..=3599 => format!("{}m", delta / 60),
        3600..=86399 => format!("{}h", delta / 3600),
        86400..=2_591_999 => format!("{}d", delta / 86400),
        _ => format!("{}mo", delta / 2_592_000),
    }
}

/// Where a fade is, as `(opacity, how far the card has to slide)`.
///
/// Split out of the animation so the curve can be tested without a display: an
/// easing that overshoots or reverses is a visible glitch, and the only way to
/// keep it from coming back is to have a test say what it should be.
fn frame(progress: f64) -> (f64, i32) {
    let clamped = progress.clamp(0.0, 1.0);
    // Ease-out cubic: quick to appear, settling at the end. A linear fade reads
    // as slower than it is at the same duration.
    let eased = 1.0 - (1.0 - clamped).powi(3);
    (eased, ((1.0 - eased) * SLIDE_PX as f64).round() as i32)
}

/// Frames in one fade, and how long each lasts. About 130 ms in total: long
/// enough to be seen, short enough not to be waited for.
const FRAMES: u32 = 8;
const FRAME_MS: u64 = 16;
/// How far the card slides while it fades in.
const SLIDE_PX: i32 = 12;

/// Fades the panel in or out, sliding the card a little with it.
///
/// The window is the thing that fades and the card inside it moves: a Wayland
/// client cannot place its own toplevel, so a slide of the window itself is not
/// something to ask for - and a window with a transparent background and a
/// rounded card in it slides perfectly well from the inside.
fn animate(ui: &Rc<Ui>, opening: bool) {
    let token = ui.animation.get() + 1;
    ui.animation.set(token);

    ui.window.set_opacity(if opening { 0.0 } else { 1.0 });
    let weak = Rc::downgrade(ui);
    let mut step = 0u32;
    glib::timeout_add_local(Duration::from_millis(FRAME_MS), move || {
        let Some(ui) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        // A newer animation owns the window now; this one stops silently rather
        // than fighting it for the opacity.
        if ui.animation.get() != token {
            return glib::ControlFlow::Break;
        }
        step += 1;
        let progress = step as f64 / FRAMES as f64;
        let (opacity, offset) = frame(if opening { progress } else { 1.0 - progress });
        ui.window.set_opacity(opacity);
        ui.panel.set_margin_top(offset);
        if step >= FRAMES {
            ui.window.set_opacity(1.0);
            ui.panel.set_margin_top(0);
            if !opening {
                ui.window.set_visible(false);
            }
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    });
}

/// Closes the panel, fading it out first.
///
/// Every path that used to hide the window goes through here - Escape, the
/// shortcut, clicking away - so the closing animation cannot be forgotten in one
/// of them, which is exactly what a half-animated panel looks like.
fn hide_panel(ui: &Rc<Ui>) {
    if !ui.window.is_visible() {
        return;
    }
    animate(ui, false);
}

pub fn human_bytes(bytes: i64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KIB {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{:.0} KiB", value / KIB)
    } else if value < KIB * KIB * KIB {
        format!("{:.1} MiB", value / (KIB * KIB))
    } else {
        format!("{:.2} GiB", value / (KIB * KIB * KIB))
    }
}

fn show(ui: &Rc<Ui>, token: &str) {
    ui.revealed.set(None);
    apply_masking(ui);
    // The permission may have been granted since the panel was last opened.
    set_hint(&ui.hint, &ui.store);
    // Clearing the search box rebuilds the list by itself when there was a query
    // in it; the extra build is only there for copies that arrived while the
    // panel was hidden (see `Daemon::refresh_panel`).
    let had_query = !ui.search.text().is_empty();
    ui.search.set_text("");
    if had_query || ui.dirty.get() {
        refresh(ui);
    }
    ui.dirty.set(false);
    // Opening on the tab the settings file asks for, and on the tab that still
    // exists: the Passwords tab can be switched off between two openings.
    let wanted = ui.store.config().default_tab;
    if wanted != ui.tab.get() {
        select_tab(ui, wanted);
        refresh(ui);
    }
    animate(ui, true);
    // `realize` exists on both WidgetExt and NativeExt, so spell it out.
    gtk::prelude::WidgetExt::realize(&ui.window);
    if let Some(surface) = ui.window.surface() {
        if let Ok(toplevel) = surface.downcast::<gdk::Toplevel>() {
            if !token.is_empty() {
                // Wayland's activation token: without it the compositor would
                // refuse to focus our panel.
                toplevel.set_startup_id(token);
            }
        }
    }
    ui.window.present();
    ui.search.grab_focus();
    // The rows only know where they are once the compositor laid them out.
    let ui = ui.clone();
    glib::idle_add_local_once(move || paint_visible_images(&ui));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumbnail_cache_stays_within_its_budget() {
        let mut cache: Budgeted<i64> = Budgeted::new(100);
        cache.insert(1, 1, 40);
        cache.insert(2, 2, 40);
        assert_eq!(cache.bytes, 80);

        // Looking at 1 made it the most recent, so 2 is the one that goes.
        assert!(cache.get(1).is_some());
        cache.insert(3, 3, 40);
        assert_eq!(cache.bytes, 80);
        assert_eq!(cache.get(1), Some(&1));
        assert!(cache.get(2).is_none());
        assert!(cache.get(3).is_some());

        // Re-inserting an id replaces it instead of counting it twice.
        cache.insert(1, 11, 30);
        assert_eq!(cache.bytes, 70);
        assert_eq!(cache.get(1), Some(&11));

        // Something bigger than the whole budget is not cached at all - better a
        // re-decode than a panel that cannot be used.
        cache.insert(4, 4, 500);
        assert!(cache.get(4).is_none());
        assert_eq!(cache.bytes, 70);

        cache.clear();
        assert_eq!(cache.bytes, 0);
        assert!(cache.get(1).is_none());
    }

    // ------------------------------------------------------------------
    // The palette
    // ------------------------------------------------------------------

    /// A colour as its three channels, from the `#rrggbb` in the palette.
    fn rgb(hex: &str) -> (f64, f64, f64) {
        let value = hex.trim_start_matches('#');
        assert_eq!(value.len(), 6, "'{hex}' is not a #rrggbb colour");
        let channel = |from: usize| {
            u8::from_str_radix(&value[from..from + 2], 16).expect("a hex channel") as f64 / 255.0
        };
        (channel(0), channel(2), channel(4))
    }

    /// Relative luminance, as WCAG defines it.
    fn luminance(hex: &str) -> f64 {
        let (r, g, b) = rgb(hex);
        let linear = |channel: f64| {
            if channel <= 0.03928 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    /// The contrast ratio between two colours: 1.0 is invisible, 21.0 is black
    /// on white.
    fn contrast(one: &str, other: &str) -> f64 {
        let (a, b) = (luminance(one), luminance(other));
        let (lighter, darker) = if a > b { (a, b) } else { (b, a) };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn every_part_of_the_panel_is_readable_in_both_themes() {
        // The palette is written by hand, so it is measured rather than admired:
        // text at 4.5:1 and everything else at 3:1 is the WCAG floor for body
        // text and for large text and icons.
        for (name, palette) in [("light", &LIGHT), ("dark", &DARK)] {
            let pairs = [
                ("body text", palette.on_surface, palette.surface, 4.5),
                ("dim text", palette.dim, palette.surface, 4.5),
                ("selected text", palette.on_selected, palette.selected, 4.5),
                ("text on the accent", palette.on_accent, palette.accent, 4.5),
                // An icon on a surface is a graphical object, not text.
                ("the accent", palette.accent, palette.surface, 3.0),
                ("a credential", palette.secret, palette.surface, 3.0),
                (
                    "a pinned row's text",
                    palette.on_surface,
                    palette.pinned,
                    4.5,
                ),
                (
                    "a hovered row's text",
                    palette.on_surface,
                    palette.hover,
                    4.5,
                ),
            ];
            for (what, foreground, background, floor) in pairs {
                let ratio = contrast(foreground, background);
                assert!(
                    ratio >= floor,
                    "{name}: {what} is {ratio:.2}:1 ({foreground} on {background}), which is below {floor}:1"
                );
            }
        }
    }

    #[test]
    fn the_stylesheet_only_uses_colours_that_are_defined() {
        // GTK falls back to `currentColor` for an undefined `@name`, which is a
        // readably wrong colour in one theme and an invisible one in the other -
        // and nothing warns. This is the check that a rename cannot slip through.
        let light = css(false);
        let dark = css(true);
        let defined = |sheet: &str| -> Vec<String> {
            sheet
                .lines()
                .filter_map(|line| line.trim().strip_prefix("@define-color "))
                .filter_map(|rest| rest.split_whitespace().next())
                .map(str::to_string)
                .collect()
        };
        let light_names = defined(&light);
        let dark_names = defined(&dark);
        assert_eq!(
            light_names, dark_names,
            "the two themes must define the same names"
        );
        assert!(!light_names.is_empty());

        for sheet in [&light, &dark] {
            for name in used_colours(sheet) {
                assert!(
                    light_names.contains(&name),
                    "@{name} is used by the stylesheet but never defined"
                );
            }
        }
        // And every colour in the palette really is in the sheet: a theme that
        // quietly dropped one would be a theme with a fallback colour in it.
        for palette in [&LIGHT, &DARK] {
            for colour in [
                palette.surface,
                palette.on_surface,
                palette.dim,
                palette.accent,
                palette.on_accent,
                palette.hover,
                palette.selected,
                palette.on_selected,
                palette.pinned,
                palette.secret,
                palette.border,
            ] {
                assert!(light.contains(colour) || dark.contains(colour), "{colour}");
            }
        }
    }

    /// Every `@clipnest_…` name the stylesheet refers to, sorted and without
    /// duplicates.
    fn used_colours(sheet: &str) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for (index, _) in sheet.match_indices("@clipnest_") {
            let rest = &sheet[index + 1..];
            let name: String = rest
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    // ------------------------------------------------------------------
    // The animation
    // ------------------------------------------------------------------

    #[test]
    fn the_fade_only_ever_moves_forward() {
        let (start_opacity, start_offset) = frame(0.0);
        assert_eq!(start_opacity, 0.0, "a fade starts invisible");
        assert_eq!(start_offset, SLIDE_PX, "and low, so it rises into place");
        let (end_opacity, end_offset) = frame(1.0);
        assert_eq!(end_opacity, 1.0, "and ends fully drawn");
        assert_eq!(end_offset, 0, "exactly where it belongs");

        // Monotonic in both directions, which is what "eased" has to mean: an
        // opacity that dips, or a card that moves back down, is a visible flicker.
        let mut previous = frame(0.0);
        for step in 1..=FRAMES {
            let current = frame(step as f64 / FRAMES as f64);
            assert!(
                current.0 >= previous.0,
                "opacity went backwards at step {step}"
            );
            assert!(
                current.1 <= previous.1,
                "the card moved the wrong way at step {step}"
            );
            previous = current;
        }
        // Ease-out, not linear: more than half the fade is done halfway through.
        assert!(frame(0.5).0 > 0.5);
        // Values outside the range are clamped rather than extrapolated - a
        // negative opacity is an error in GTK, not a very faint panel.
        assert_eq!(frame(-1.0), frame(0.0));
        assert_eq!(frame(2.0), frame(1.0));
    }

    #[test]
    fn a_rebuild_reads_enough_rows_for_the_tabs_to_mean_something() {
        // A tab that shows one kind of entry has to look past the first page, or
        // "Images" is empty whenever the newest copies happen to be text.
        assert_eq!(candidate_window(50), REBUILD_WINDOW);
        assert_eq!(candidate_window(REBUILD_WINDOW), REBUILD_WINDOW);
        assert_eq!(candidate_window(1000), 1000);
        // And it is bounded, because "read the whole history on every keystroke"
        // is not a feature.
        assert_eq!(candidate_window(100_000), 4000);
        for limit in [1, 20, 300, 500, 4000] {
            assert!(candidate_window(limit) >= limit.min(4000));
        }
    }

    // ------------------------------------------------------------------
    // The wire protocol
    // ------------------------------------------------------------------

    /// The reply type the interface below promises for a method, written as a
    /// type string, e.g. `(a(ussuub))`.
    ///
    /// Read out of `IFACE_XML` rather than written down a second time here, so
    /// this test fails if the *interface* changes without the code following.
    fn promised_reply_type(method: &str) -> String {
        let opening = format!("<method name=\"{method}\">");
        let start = IFACE_XML
            .find(&opening)
            .unwrap_or_else(|| panic!("{method} is not in the interface"));
        let body = &IFACE_XML[start + opening.len()..];
        let body = &body[..body.find("</method>").expect("a method body")];
        let mut types: Vec<String> = Vec::new();
        for (index, _) in body.match_indices("direction=\"out\"") {
            let head = &body[..index];
            let at = head.rfind("type=\"").expect("a type before direction") + 6;
            let rest = &head[at..];
            types.push(rest[..rest.find('"').expect("a closing quote")].to_string());
        }
        format!("({})", types.join(""))
    }

    #[test]
    fn a_single_out_argument_is_replied_in_a_one_element_tuple() {
        // The types here are the ones the handlers actually hand to
        // `return_value`, so a method that grows an out argument without the
        // reply following shows up right here.
        assert_eq!(one(rows_of(&[])).type_().as_str(), "(a(ussuub))");
        assert_eq!(
            one(Vec::<(String, String)>::new()).type_().as_str(),
            "(a(ss))"
        );
        assert_eq!(one(String::new()).type_().as_str(), "(s)");
        assert_eq!(one(0u64).type_().as_str(), "(t)");

        // …and each of those is what the interface promises.
        for method in ["List", "Search", "Browse"] {
            assert_eq!(
                one(rows_of(&[])).type_().as_str(),
                promised_reply_type(method)
            );
        }
        for method in ["Config", "Categories"] {
            assert_eq!(
                one(Vec::<(String, String)>::new()).type_().as_str(),
                promised_reply_type(method)
            );
        }
        for method in ["Paste", "PreparePaste"] {
            assert_eq!(
                one(String::new()).type_().as_str(),
                promised_reply_type(method)
            );
        }
        for method in ["Delete", "Vacuum"] {
            assert_eq!(one(0u64).type_().as_str(), promised_reply_type(method));
        }
    }

    #[test]
    fn an_unwrapped_reply_is_the_bug_this_guards_against() {
        // Exactly what 0.10.0 shipped for `Browse`: the value without the tuple.
        // glib rejects it with a critical, the caller times out, and a command
        // that wraps - `list` without `--tab` - goes on looking healthy.
        let bare = rows_of(&[]).to_variant();
        assert_eq!(bare.type_().as_str(), "a(ussuub)");
        assert_ne!(bare.type_().as_str(), promised_reply_type("Browse"));
        assert!(bare.type_().as_str() != promised_reply_type("List"));
    }

    #[test]
    fn no_reply_hands_glib_a_bare_variant() {
        // The failure this guards cannot be seen by the compiler and does not
        // show up where the mistake is: glib logs a critical and the caller
        // times out. So the rule is checked against the source itself - every
        // reply is either a tuple `&(…)` or one value through `one(…)`.
        //
        // The needle is assembled rather than written out, because written out
        // it would also match this test and the test would fail on itself.
        let needle = concat!("return_value", "(Some(&");
        let source: String = include_str!("app.rs")
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        // The one handler whose reply is a bare variable: `GetItem` answers six
        // separate out arguments, so its reply really is a tuple - the type is
        // checked in `a_reply_with_several_arguments_is_one_tuple_of_all_of_them`
        // rather than guessed at here. Exactly one is allowed, so a second one
        // cannot quietly join it.
        let allowed_bare = "reply.to_variant()";
        let mut replies = 0;
        let mut allowed = 0;
        for (index, _) in source.match_indices(needle) {
            let rest = &source[index + needle.len()..];
            if rest.starts_with('(') || rest.starts_with("one(") {
                replies += 1;
                continue;
            }
            if rest.starts_with(allowed_bare) {
                allowed += 1;
                continue;
            }
            panic!(
                "a reply that is not a tuple, so the caller would time out: {}",
                &source[index..(index + 80).min(source.len())]
            );
        }
        assert_eq!(allowed, 1, "the documented bare reply moved");
        // And if the handlers are ever renamed this test should be revisited
        // rather than quietly passing on nothing.
        assert!(replies > 10, "only {replies} replies were found to check");
    }

    #[test]
    fn a_reply_with_several_arguments_is_one_tuple_of_all_of_them() {
        // The other half of the rule: two out arguments are still one tuple, so
        // a method that *lost* an argument would be caught too.
        let settings: Vec<(String, String)> = Vec::new();
        let notes: Vec<String> = Vec::new();
        assert_eq!(
            (settings, notes).to_variant().type_().as_str(),
            promised_reply_type("Reload")
        );
        assert_eq!(
            (0u64, 0u64).to_variant().type_().as_str(),
            promised_reply_type("DiskUsage")
        );
        assert_eq!(
            (true, String::new()).to_variant().type_().as_str(),
            promised_reply_type("PushText")
        );
        assert_eq!(
            (String::new(), String::new(), String::new())
                .to_variant()
                .type_()
                .as_str(),
            promised_reply_type("PasteStatus")
        );
        assert_eq!(
            (
                String::new(),
                String::new(),
                0u32,
                0u32,
                String::new(),
                String::new(),
            )
                .to_variant()
                .type_()
                .as_str(),
            promised_reply_type("GetItem")
        );
    }

    #[test]
    fn a_skipped_application_is_its_own_reason_on_the_wire() {
        // The privacy list is only useful if the daemon can say *why* a copy was
        // dropped. `skipped-app` is what travels to the extension and what
        // `clipnest stats` prints, so it has to be there, and every reason has
        // to have a name of its own - a second variant quietly reusing one would
        // make two different refusals read the same in the report.
        let names: Vec<&str> = Refusal::ALL.iter().map(|reason| reason.as_str()).collect();
        assert!(names.contains(&"skipped-app"), "{names:?}");
        assert!(names.iter().all(|name| !name.is_empty()), "{names:?}");
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(
            unique.len(),
            names.len(),
            "two reasons share a name: {names:?}"
        );

        // The calls that carry it really do carry it: the skip list is matched
        // against the application name, and it only arrives if the interface
        // declares it. Each is its older twin plus one `s` argument, which is
        // what keeps an extension from a previous build working unchanged.
        let arguments = |method: &str| -> Vec<String> {
            let opening = format!("<method name=\"{method}\">");
            let start = IFACE_XML
                .find(&opening)
                .unwrap_or_else(|| panic!("{method} is not in the interface"));
            let body = &IFACE_XML[start + opening.len()..];
            let body = &body[..body.find("</method>").expect("a method body")];
            // Only the `direction="in"` arguments: the reply arguments have
            // names too, and `reason` is not the application.
            body.match_indices("direction=\"in\"")
                .map(|(index, _)| {
                    let head = &body[..index];
                    let at = head.rfind("name=\"").expect("a name before the direction") + 6;
                    let rest = &head[at..];
                    rest[..rest.find('"').expect("a closing quote")].to_string()
                })
                .collect()
        };
        for (with_app, without) in [("PushTextFrom", "PushText"), ("PushImageFrom", "PushImage")] {
            let mut newer = arguments(with_app);
            let older = arguments(without);
            assert_eq!(
                newer.pop().as_deref(),
                Some("application"),
                "{with_app} must end in the application name, as {without} does not"
            );
            assert_eq!(newer, older, "{with_app} is {without} plus one argument");
        }
    }

    #[test]
    fn a_refusal_is_counted_once_and_reported_by_name() {
        let refusals = Refusals::default();
        assert_eq!(refusals.total(), 0);
        assert!(refusals.breakdown().is_empty());
        // The first of each kind is worth a journal line, and only the first:
        // a screenshot copied over and over must not become a wall of text.
        assert!(refusals.record(Refusal::SkippedApp));
        assert!(!refusals.record(Refusal::SkippedApp));
        assert!(refusals.record(Refusal::TextTooBig));
        assert_eq!(refusals.total(), 3);
        // Zeroes are left out, and the order is the order of `Refusal::ALL`.
        assert_eq!(
            refusals.breakdown(),
            vec![
                ("text-too-big".to_string(), "1".to_string()),
                ("skipped-app".to_string(), "2".to_string()),
            ]
        );
    }

    #[test]
    fn forgetting_an_entry_gives_its_budget_back() {
        let mut cache: Budgeted<i64> = Budgeted::new(100);
        cache.insert(1, 1, 60);
        cache.insert(2, 2, 30);
        assert_eq!(cache.bytes, 90);
        cache.forget(1);
        assert_eq!(cache.bytes, 30);
        assert!(cache.get(1).is_none());
        // Forgetting something that was never there is harmless.
        cache.forget(99);
        assert_eq!(cache.bytes, 30);
    }
}
