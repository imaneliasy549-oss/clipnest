//! User settings, read from `~/.config/clipnest/config.ini`.
//!
//! The file is deliberately a flat list of `key = value` lines: a value is a
//! number or a word (a shortcut, a tab, `on`/`off`, a list of application names),
//! `#` and `;` start comments, and a line that cannot be understood is reported
//! rather than ignored. Keeping the parser this small is what makes it possible
//! to test completely - and it has to be tested, because a typo here silently
//! changes how much history ClipNest keeps.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::i18n::Lang;
use crate::kind::Tab;
use crate::paste::Accelerator;

/// How many unpinned entries we keep around.
pub const DEFAULT_MAX_ITEMS: i64 = 300;
/// Total size all unpinned images may occupy.
pub const DEFAULT_IMAGE_BUDGET_MB: i64 = 128;
/// Longer texts are refused; 0 stops text from being recorded at all.
pub const DEFAULT_MAX_TEXT_MB: i64 = 1;
/// Bigger images are refused; 0 stops images from being recorded at all.
pub const DEFAULT_MAX_IMAGE_MB: i64 = 8;
/// How many rows the panel loads at once.
pub const DEFAULT_PANEL_LIMIT: i64 = 300;
/// How often the shell extension looks at the clipboard.
pub const DEFAULT_POLL_INTERVAL_MS: u32 = 400;
/// Entries unused for longer than this are dropped; 0 keeps them forever.
pub const DEFAULT_MAX_AGE_DAYS: i64 = 0;
/// The shortcut typed into the focused window after an entry is picked. This is
/// the one setting whose value is not a number, and `none` turns auto-paste off
/// while leaving the copy in place.
pub const DEFAULT_PASTE_KEY: &str = "<Control>v";

pub const BYTES_PER_MB: i64 = 1024 * 1024;

/// The subset of settings the daemon hands to the shell extension over D-Bus.
///
/// The extension drops oversized payloads and starts the read before sending
/// them, so it needs these numbers too. It has to ask for them at runtime: with
/// its own compiled-in copy, raising `max_image_mb` in the config would silently
/// have no effect, because the extension would keep refusing the big images
/// before the daemon ever saw them.
pub const WIRE_KEYS: [&str; 3] = ["poll_interval_ms", "max_text_bytes", "max_image_bytes"];

/// The settings whose value is a number, in the order they are documented.
const NUMBER_KEYS: [&str; 7] = [
    "max_items",
    "image_budget_mb",
    "max_text_mb",
    "max_image_mb",
    "panel_limit",
    "poll_interval_ms",
    "max_age_days",
];
/// The settings whose value is text. Kept apart from the numbers so a value can
/// be checked against what it actually means, instead of parsed as an integer
/// and quietly rejected.
const TEXT_KEYS: [&str; 7] = [
    "paste_key",
    "panel_paste",
    "language",
    "default_tab",
    "passwords_tab",
    "mask_secrets",
    "skip_apps",
];

/// Every setting the file may hold. Used for the message a typo gets.
fn known_keys() -> Vec<&'static str> {
    NUMBER_KEYS
        .iter()
        .chain(TEXT_KEYS.iter())
        .copied()
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelPaste {
    #[default]
    All,
    Copy,
    Keyboard,
    Click,
}

impl PanelPaste {
    pub const ALL: [Self; 4] = [Self::All, Self::Copy, Self::Keyboard, Self::Click];

    fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str().eq_ignore_ascii_case(value))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Copy => "copy",
            Self::Keyboard => "keyboard",
            Self::Click => "click",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Keyboard and click",
            Self::Copy => "Copy only",
            Self::Keyboard => "Keyboard only",
            Self::Click => "Click only",
        }
    }

    pub fn allows(self, keyboard: bool) -> bool {
        match self {
            Self::All => true,
            Self::Copy => false,
            Self::Keyboard => keyboard,
            Self::Click => !keyboard,
        }
    }
}

/// The effective settings. Sizes are kept in bytes because that is what every
/// caller compares against; the file and the CLI speak megabytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub max_items: i64,
    pub image_budget_bytes: i64,
    pub max_text_bytes: i64,
    pub max_image_bytes: i64,
    pub panel_limit: i64,
    pub poll_interval_ms: u32,
    pub max_age_days: i64,
    /// The shortcut auto-paste types, or `None` when it is switched off.
    pub paste_key: Option<Accelerator>,
    /// Which panel activations paste after copying.
    pub panel_paste: PanelPaste,
    /// The language to write the interface in; `None` follows the locale.
    pub language: Option<Lang>,
    /// The tab the panel opens on.
    pub default_tab: Tab,
    /// Whether the Passwords tab is offered at all. Off is a privacy choice: the
    /// entries stay in the history, but nothing gathers them in one place.
    pub passwords_tab: bool,
    /// Whether a credential is drawn masked until it is selected.
    pub mask_secrets: bool,
    /// Applications whose copies are never recorded, lowercased. A password
    /// manager is the reason this exists; the list is the user's to write.
    pub skip_apps: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            max_items: DEFAULT_MAX_ITEMS,
            image_budget_bytes: DEFAULT_IMAGE_BUDGET_MB * BYTES_PER_MB,
            max_text_bytes: DEFAULT_MAX_TEXT_MB * BYTES_PER_MB,
            max_image_bytes: DEFAULT_MAX_IMAGE_MB * BYTES_PER_MB,
            panel_limit: DEFAULT_PANEL_LIMIT,
            poll_interval_ms: DEFAULT_POLL_INTERVAL_MS,
            max_age_days: DEFAULT_MAX_AGE_DAYS,
            // Ctrl+V, the shortcut every desktop pastes with. A binding that did
            // not parse would silently disable the feature, so it would be a bug
            // in this constant - `the_default_shortcut_parses` fails for it.
            paste_key: Accelerator::parse(DEFAULT_PASTE_KEY).ok(),
            panel_paste: PanelPaste::default(),
            // `auto`: the locale decides, which is right for everyone who has
            // already set one, and is overridable for everyone who has not.
            language: None,
            default_tab: Tab::All,
            passwords_tab: true,
            mask_secrets: true,
            skip_apps: Vec::new(),
        }
    }
}

/// A config file as it was found on disk.
#[derive(Debug)]
pub struct Loaded {
    pub config: Config,
    pub path: PathBuf,
    /// Whether the file was actually read; `false` means the defaults are in use.
    pub found: bool,
    /// Lines that could not be understood, plus read errors.
    pub notes: Vec<String>,
}

impl Config {
    /// `$XDG_CONFIG_HOME/clipnest/config.ini`, defaulting to `~/.config`.
    pub fn path() -> PathBuf {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| {
                let mut home =
                    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into()));
                home.push(".config");
                home
            });
        base.join("clipnest/config.ini")
    }

    pub fn load() -> Loaded {
        Self::load_from(&Self::path())
    }

    /// Reads a config file. This never fails: a missing file means the defaults,
    /// and a line that makes no sense leaves its setting at the default while
    /// saying so in `notes`.
    pub fn load_from(path: &Path) -> Loaded {
        let defaults = Config::default();
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let (config, notes) = Config::parse(&text);
                Loaded {
                    config,
                    path: path.to_path_buf(),
                    found: true,
                    notes,
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Loaded {
                config: defaults,
                path: path.to_path_buf(),
                found: false,
                notes: Vec::new(),
            },
            Err(err) => Loaded {
                config: defaults,
                path: path.to_path_buf(),
                found: false,
                notes: vec![format!("cannot read {}: {err}", path.display())],
            },
        }
    }

    /// Parses the text of a settings file. Unusable lines become notes.
    pub fn parse(text: &str) -> (Config, Vec<String>) {
        let mut config = Config::default();
        let mut notes = Vec::new();

        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let line_number = index + 1;
            let Some((key, value)) = line.split_once('=') else {
                notes.push(format!(
                    "line {line_number}: '{line}' is not a 'key = value' setting"
                ));
                continue;
            };
            // A trailing comment, as in `max_items = 300    # keep less`.
            let value = value.split('#').next().unwrap_or("").trim();
            let key = key.trim().to_ascii_lowercase();
            if !NUMBER_KEYS.contains(&key.as_str()) && !TEXT_KEYS.contains(&key.as_str()) {
                notes.push(format!(
                    "line {line_number}: unknown setting '{key}' (known: {})",
                    known_keys().join(", ")
                ));
                continue;
            }

            if key == "language" {
                // `auto` (or an empty value) means "ask the environment"; an
                // unknown name is reported rather than quietly turned into
                // English, because a typo then looks like a broken translation.
                config.language = match Lang::parse(value) {
                    Some(language) => language,
                    None => {
                        notes.push(format!(
                            "line {line_number}: '{value}' is not a language this build knows \
                             (auto, en, fa), language keeps its default"
                        ));
                        continue;
                    }
                };
                continue;
            }

            if key == "paste_key" {
                // Empty, `none` and `off` all mean "copy without pasting", which
                // is easier to write than a binding nobody can guess.
                let spelled = value.to_ascii_lowercase();
                config.paste_key =
                    if spelled.is_empty() || matches!(spelled.as_str(), "none" | "off" | "no") {
                        None
                    } else {
                        match Accelerator::parse(value) {
                            Ok(accelerator) => Some(accelerator),
                            Err(err) => {
                                notes.push(format!(
                                    "line {line_number}: {err}, paste_key keeps its default"
                                ));
                                continue;
                            }
                        }
                    };
                continue;
            }

            if key == "panel_paste" {
                match PanelPaste::parse(value) {
                    Some(mode) => config.panel_paste = mode,
                    None => notes.push(format!(
                        "line {line_number}: '{value}' is not a panel_paste mode (all, copy, keyboard, click)"
                    )),
                }
                continue;
            }

            if key == "default_tab" {
                config.default_tab = match Tab::parse(value) {
                    Some(tab) => tab,
                    None => {
                        notes.push(format!(
                            "line {line_number}: '{value}' is not a tab this build knows ({}), \
                             default_tab keeps its default",
                            Tab::ALL
                                .iter()
                                .map(|tab| tab.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                        continue;
                    }
                };
                continue;
            }

            if matches!(key.as_str(), "passwords_tab" | "mask_secrets") {
                let slot = if key == "passwords_tab" {
                    &mut config.passwords_tab
                } else {
                    &mut config.mask_secrets
                };
                match toggle(value) {
                    Some(wanted) => *slot = wanted,
                    None => notes.push(format!(
                        "line {line_number}: '{value}' is not on or off, {key} keeps its default"
                    )),
                }
                continue;
            }

            if key == "skip_apps" {
                // A list rather than one value. Separators are the ones people
                // actually type: commas, semicolons and whitespace all work, and
                // an empty value means "skip nothing".
                config.skip_apps = app_list(value);
                continue;
            }

            let Ok(number) = value.parse::<i64>() else {
                notes.push(format!(
                    "line {line_number}: '{value}' is not a number, {key} keeps its default"
                ));
                continue;
            };

            match key.as_str() {
                "max_items" => {
                    config.max_items = bounded(&key, number, 1, 100_000, &mut notes);
                }
                "image_budget_mb" => {
                    let mb = bounded(&key, number, 0, 1_000_000, &mut notes);
                    config.image_budget_bytes = mb * BYTES_PER_MB;
                }
                "max_text_mb" => {
                    let mb = bounded(&key, number, 0, 64, &mut notes);
                    config.max_text_bytes = mb * BYTES_PER_MB;
                }
                "max_image_mb" => {
                    let mb = bounded(&key, number, 0, 1024, &mut notes);
                    config.max_image_bytes = mb * BYTES_PER_MB;
                }
                "panel_limit" => {
                    config.panel_limit = bounded(&key, number, 1, 1000, &mut notes);
                }
                "poll_interval_ms" => {
                    config.poll_interval_ms = bounded(&key, number, 100, 10_000, &mut notes) as u32;
                }
                "max_age_days" => {
                    config.max_age_days = bounded(&key, number, 0, 3650, &mut notes);
                }
                other => {
                    // Unreachable: `KEYS` was checked above. Kept so adding a key
                    // to one list and forgetting the other cannot go unnoticed.
                    notes.push(format!("line {line_number}: '{other}' is not handled"));
                }
            }
        }

        (config, notes)
    }

    /// The values `clipnest config` prints, in the order they are documented.
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        vec![
            ("max_items", self.max_items.to_string()),
            (
                "image_budget_mb",
                (self.image_budget_bytes / BYTES_PER_MB).to_string(),
            ),
            (
                "max_text_mb",
                (self.max_text_bytes / BYTES_PER_MB).to_string(),
            ),
            (
                "max_image_mb",
                (self.max_image_bytes / BYTES_PER_MB).to_string(),
            ),
            ("panel_limit", self.panel_limit.to_string()),
            ("poll_interval_ms", self.poll_interval_ms.to_string()),
            ("max_age_days", self.max_age_days.to_string()),
            (
                "paste_key",
                self.paste_key
                    .as_ref()
                    .map(Accelerator::describe)
                    .unwrap_or_else(|| "off".to_string()),
            ),
            ("panel_paste", self.panel_paste.as_str().to_string()),
            (
                "language",
                self.language
                    .map(|language| language.code().to_string())
                    .unwrap_or_else(|| "auto".to_string()),
            ),
            ("default_tab", self.default_tab.as_str().to_string()),
            ("passwords_tab", on_off(self.passwords_tab)),
            ("mask_secrets", on_off(self.mask_secrets)),
            (
                "skip_apps",
                self.skip_apps
                    .iter()
                    .map(|app| app.as_str())
                    .collect::<Vec<_>>()
                    .join(","),
            ),
        ]
    }

    /// Whether an application's copies are ignored.
    ///
    /// Matched against the name the compositor reports, case-insensitively, as a
    /// substring on either side: `keepass` answers for `org.keepassxc.KeePassXC`,
    /// which is what that field actually looks like on GNOME.
    pub fn skips_app(&self, app: &str) -> bool {
        if self.skip_apps.is_empty() || app.trim().is_empty() {
            return false;
        }
        let app = app.trim().to_ascii_lowercase();
        self.skip_apps
            .iter()
            .any(|skip| app.contains(skip.as_str()) || skip.contains(&app))
    }

    /// Writes these settings to `path`, keeping everything else in the file.
    ///
    /// The file belongs to whoever owns it, not to this program: comments, blank
    /// lines, the order of the keys, and even lines this version does not know
    /// are all left exactly where they are, and only the values of the settings
    /// above are replaced - in place, keeping a trailing comment. A key the file
    /// did not have is appended once.
    ///
    /// The write is atomic: a temporary file in the same directory, then a
    /// rename. A crash or a full disk must not be able to leave a half-written
    /// settings file, because the next start would read it.
    ///
    /// Returns the complaints the written file still has. That is how a typo
    /// somebody made by hand reaches the window instead of staying invisible
    /// until they run `clipnest config`.
    pub fn save_preserving(&self, path: &Path) -> Result<Vec<String>, String> {
        let existing = std::fs::read_to_string(path).unwrap_or_default();
        let known = self.rows();
        let mut written = String::with_capacity(existing.len() + 128);
        let mut replaced: Vec<String> = Vec::new();

        for line in existing.lines() {
            let trimmed = line.trim();
            let setting = trimmed
                .split_once('=')
                .map(|(key, _)| key.trim().to_ascii_lowercase());
            let known_value = setting
                .as_ref()
                .and_then(|name| known.iter().find(|(key, _)| key == name));
            match known_value {
                // A setting this build knows: replace its value, and keep the
                // comment that followed the old one.
                Some((name, value)) => {
                    let comment = trimmed
                        .split_once('#')
                        .map(|(_, comment)| comment.trim())
                        .filter(|comment| !comment.is_empty());
                    written.push_str(name);
                    written.push_str(" = ");
                    written.push_str(value);
                    if let Some(comment) = comment {
                        written.push_str("    # ");
                        written.push_str(comment);
                    }
                    written.push('\n');
                    replaced.push((*name).to_string());
                }
                // Comments, blank lines, and lines this build cannot read are
                // carried across byte for byte. Dropping somebody's comment
                // because a settings window was opened would be rude, and
                // dropping an unknown line would silently undo it.
                None => {
                    written.push_str(line);
                    written.push('\n');
                }
            }
        }

        for (key, value) in &known {
            if replaced.iter().any(|name| name == key) {
                continue;
            }
            written.push_str(&format!("{key} = {value}\n"));
        }

        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
        }
        let temporary = path.with_extension("ini.tmp");
        std::fs::write(&temporary, written.as_bytes())
            .map_err(|err| format!("cannot write {}: {err}", temporary.display()))?;
        std::fs::rename(&temporary, path).map_err(|err| {
            let _ = std::fs::remove_file(&temporary);
            format!("cannot replace {}: {err}", path.display())
        })?;

        // What was written, read back the way the daemon will read it. A writer
        // that produces a file the parser complains about is a bug this catches
        // at the moment it happens rather than at the next start.
        Ok(Config::parse(&written).1)
    }

    /// A short fingerprint of every setting in force.
    ///
    /// The daemon reports its own on `Status`, and the CLI compares it with the
    /// file's. That is what tells "the file says 30" apart from "the running
    /// daemon is doing 30": without it, an edited file looks applied while the
    /// service keeps using what it read at startup, and nothing says so.
    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        for (key, value) in self.rows() {
            hasher.update(key.as_bytes());
            hasher.update(b"=");
            hasher.update(value.as_bytes());
            hasher.update(b";");
        }
        hasher
            .finalize()
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The values the shell extension asks for over D-Bus, with `WIRE_KEYS` as
    /// the list of names so the two can never drift apart.
    pub fn wire(&self) -> Vec<(&'static str, String)> {
        WIRE_KEYS
            .iter()
            .map(|key| (*key, self.wire_value(key).to_string()))
            .collect()
    }

    /// One setting as the extension needs it: sizes in bytes, the interval in
    /// milliseconds.
    pub fn wire_value(&self, key: &str) -> i64 {
        match key {
            "poll_interval_ms" => self.poll_interval_ms as i64,
            "max_text_bytes" => self.max_text_bytes,
            "max_image_bytes" => self.max_image_bytes,
            _ => 0,
        }
    }

    /// Whether text is recorded at all.
    pub fn takes_text(&self) -> bool {
        self.max_text_bytes > 0
    }

    /// Whether images are recorded at all.
    pub fn takes_images(&self) -> bool {
        self.max_image_bytes > 0
    }

    /// The file `clipnest config` suggests when there is nothing on disk yet.
    pub fn example() -> String {
        let config = Config::default();
        format!(
            "# ClipNest settings. Every line is 'key = value'; '#' starts a comment.
# Delete a line to go back to the default. Values are megabytes where the name
# says so, and 0 turns that kind of capture off completely.

# How many unpinned entries to keep. Pinned ones are never trimmed.
max_items = {max_items}
# Total size all unpinned images may occupy. Oldest images go first.
image_budget_mb = {image_budget}
# Largest single text / image accepted. A huge copy would bloat the database.
max_text_mb = {text}
max_image_mb = {image}
# How many rows the panel loads at once.
panel_limit = {panel}
# How often the shell extension looks at the clipboard, in milliseconds.
poll_interval_ms = {poll}
# Drop entries nothing has used for this many days; 0 keeps them forever.
max_age_days = {age}
# What auto-paste types into the window you came from, after picking an entry.
# Write `none` to only copy, and leave the pasting to you.
paste_key = {paste}
# What pastes after copying in the panel: all, copy, keyboard or click.
panel_paste = all
# The language of the panel, the settings window and the CLI: auto, en or fa.
# `auto` follows the locale (LANG / LC_ALL), which is right for most people.
language = auto
# The tab the panel opens on: all, pinned, text, images, emails, secrets, links.
default_tab = all
# Offer the Passwords tab at all. Off still keeps the entries in the history,
# it only stops gathering every credential into one list.
passwords_tab = on
# Draw credentials masked until they are selected.
mask_secrets = on
# Applications whose copies are never recorded, separated by commas. A password
# manager belongs here. Matched against the name GNOME reports for the window,
# case-insensitively, so `keepass` also covers `org.keepassxc.KeePassXC`.
skip_apps =
",
            max_items = config.max_items,
            image_budget = config.image_budget_bytes / BYTES_PER_MB,
            text = config.max_text_bytes / BYTES_PER_MB,
            image = config.max_image_bytes / BYTES_PER_MB,
            panel = config.panel_limit,
            poll = config.poll_interval_ms,
            age = config.max_age_days,
            paste = config
                .paste_key
                .as_ref()
                .map(Accelerator::describe)
                .unwrap_or_else(|| DEFAULT_PASTE_KEY.to_string()),
        )
    }
}

/// `on` / `off` for a setting written in the file, and in `clipnest config`.
fn on_off(value: bool) -> String {
    if value { "on" } else { "off" }.to_string()
}

/// The values a toggle accepts. The spellings a person would write without
/// looking anything up, and nothing else - a typo has to be a complaint, not a
/// silent `false`.
fn toggle(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" | "enable" | "enabled" => Some(true),
        "off" | "false" | "no" | "0" | "disable" | "disabled" => Some(false),
        _ => None,
    }
}

/// The application names in a `skip_apps` value: lowercased, trimmed, without
/// duplicates or empties, so `KeePassXC, keepassxc` is one entry rather than two.
///
/// Public because the settings window takes the same input from a text field: a
/// second implementation there could silently accept a spelling this one drops.
pub fn app_list(value: &str) -> Vec<String> {
    let mut apps: Vec<String> = Vec::new();
    for part in value.split([',', ';', '|']) {
        for word in part.split_whitespace() {
            let name = word.trim().to_ascii_lowercase();
            if !name.is_empty() && !apps.contains(&name) {
                apps.push(name);
            }
        }
    }
    apps
}

/// A value outside its sensible range is clamped, and the file is told about it.
fn bounded(key: &str, value: i64, low: i64, high: i64, notes: &mut Vec<String>) -> i64 {
    if value < low || value > high {
        notes.push(format!(
            "{key} = {value} is outside {low}..={high}; using {}",
            value.clamp(low, high)
        ));
        return value.clamp(low, high);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_file_changes_nothing() {
        let (config, notes) = Config::parse("");
        assert_eq!(config, Config::default());
        assert!(notes.is_empty());
    }

    #[test]
    fn reads_every_setting() {
        let (config, notes) = Config::parse(
            "
            # a comment
            ; another comment
            max_items = 12
            image_budget_mb=64
            max_text_mb = 2
            max_image_mb = 32
            panel_limit = 50
            poll_interval_ms = 250
            max_age_days = 7
            paste_key = <Super>v
            ",
        );
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(config.max_items, 12);
        assert_eq!(config.image_budget_bytes, 64 * BYTES_PER_MB);
        assert_eq!(config.max_text_bytes, 2 * BYTES_PER_MB);
        assert_eq!(config.max_image_bytes, 32 * BYTES_PER_MB);
        assert_eq!(config.panel_limit, 50);
        assert_eq!(config.poll_interval_ms, 250);
        assert_eq!(config.max_age_days, 7);
        assert_eq!(
            config.paste_key.as_ref().map(Accelerator::describe),
            Some("<super>v".to_string())
        );
    }

    #[test]
    fn the_default_shortcut_parses() {
        // Auto-paste is on unless the file says otherwise, and a constant that
        // did not parse would switch it off without a word to anybody.
        let key = Config::default().paste_key;
        assert_eq!(
            key.as_ref().map(Accelerator::describe),
            Some("<ctrl>v".to_string())
        );
    }

    #[test]
    fn pasting_can_be_switched_off_in_words() {
        for spelling in [
            "paste_key = none",
            "paste_key = off",
            "paste_key = NO",
            "paste_key =",
        ] {
            let (config, notes) = Config::parse(&format!("{spelling}\n"));
            assert!(notes.is_empty(), "{spelling}: {notes:?}");
            assert!(
                config.paste_key.is_none(),
                "{spelling} should disable pasting"
            );
        }
    }

    #[test]
    fn a_shortcut_that_cannot_be_typed_is_reported() {
        // The value is checked with the same grammar the keybinding command uses,
        // so a typo is named instead of leaving auto-paste quietly wrong.
        let (config, notes) = Config::parse("paste_key = Control+v\npaste_key = <Bogus>v\n");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains("missing its brackets"), "{notes:?}");
        assert!(notes[0].contains("keeps its default"));
        assert_eq!(config.paste_key, Config::default().paste_key);
    }

    #[test]
    fn tolerates_spacing_case_and_trailing_comments() {
        let (config, notes) = Config::parse("  MAX_ITEMS\t=\t9   # keep less\n\n");
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(config.max_items, 9);
    }

    #[test]
    fn reports_what_it_cannot_understand() {
        let (config, notes) = Config::parse(
            "max_items = 5
             minimum = 3
             max_text_mb = lots
             poll_interval_ms = 20
             this line has no equals sign",
        );
        // The good line still applies.
        assert_eq!(config.max_items, 5);
        assert_eq!(notes.len(), 4, "{notes:?}");
        assert!(notes[0].contains("unknown setting 'minimum'") && notes[0].contains("max_items"));
        assert!(
            notes[1].contains("'lots' is not a number") && notes[1].contains("keeps its default")
        );
        // Out of range is clamped rather than dropped.
        assert!(notes[2].contains("outside 100..=10000"), "{:?}", notes[2]);
        assert_eq!(config.poll_interval_ms, 100);
        assert!(notes[3].contains("is not a 'key = value' setting"));
        // The unreadable setting kept its default.
        assert_eq!(config.max_text_bytes, Config::default().max_text_bytes);
    }

    #[test]
    fn zero_turns_capture_off() {
        let (config, notes) =
            Config::parse("max_image_mb = 0\nmax_text_mb = 0\nimage_budget_mb = 0\n");
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!config.takes_images());
        assert!(!config.takes_text());
        assert_eq!(config.image_budget_bytes, 0);
    }

    #[test]
    fn the_suggested_file_means_the_defaults() {
        // `clipnest config` prints this when there is no file yet, so it has to
        // be a valid file that changes nothing.
        let (config, notes) = Config::parse(&Config::example());
        assert_eq!(config, Config::default());
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn panel_paste_selects_which_actions_paste() {
        for (value, keyboard, click) in [
            ("all", true, true),
            ("copy", false, false),
            ("keyboard", true, false),
            ("click", false, true),
        ] {
            let (config, notes) = Config::parse(&format!("panel_paste = {value}"));
            assert!(notes.is_empty());
            assert_eq!(config.panel_paste.allows(true), keyboard, "{value}");
            assert_eq!(config.panel_paste.allows(false), click, "{value}");
        }
        let (config, notes) = Config::parse("panel_paste = invalid");
        assert_eq!(config.panel_paste, PanelPaste::All);
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn prints_the_same_numbers_it_handed_out() {
        let config = Config {
            max_items: 7,
            image_budget_bytes: 9 * BYTES_PER_MB,
            max_text_bytes: 2 * BYTES_PER_MB,
            max_image_bytes: 3 * BYTES_PER_MB,
            panel_limit: 11,
            poll_interval_ms: 900,
            max_age_days: 4,
            paste_key: None,
            panel_paste: PanelPaste::Copy,
            language: None,
            default_tab: Tab::Secrets,
            passwords_tab: false,
            mask_secrets: false,
            skip_apps: vec!["keepassxc".to_string()],
        };
        let rows = config.rows();
        // Every setting is listed, and the ones the file spells out are all here.
        assert_eq!(rows.len(), NUMBER_KEYS.len() + TEXT_KEYS.len());
        for key in known_keys() {
            assert!(
                rows.iter().any(|(name, _)| *name == key),
                "{key} is missing"
            );
        }
        assert_eq!(rows[0], ("max_items", "7".to_string()));
        assert_eq!(rows[1], ("image_budget_mb", "9".to_string()));
        assert_eq!(rows[6], ("max_age_days", "4".to_string()));
        // A shortcut that is switched off is printed as such, not as an empty
        // space that looks like a missing value.
        assert_eq!(
            rows.iter().find(|(key, _)| *key == "paste_key"),
            Some(&("paste_key", "off".to_string()))
        );

        // The extension gets bytes, under the names it asks for.
        let wire = config.wire();
        assert_eq!(
            wire.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            WIRE_KEYS.to_vec()
        );
        assert_eq!(wire[1].1, (2 * BYTES_PER_MB).to_string());
        assert_eq!(config.wire_value("poll_interval_ms"), 900);
        assert_eq!(config.wire_value("nonsense"), 0);
    }

    #[test]
    fn a_missing_file_is_the_defaults() {
        let path = std::env::temp_dir().join(format!(
            "clipnest-config-absent-{}-{}.ini",
            std::process::id(),
            crate::db::now_ms()
        ));
        let _ = std::fs::remove_file(&path);
        let loaded = Config::load_from(&path);
        assert!(!loaded.found);
        assert!(loaded.notes.is_empty());
        assert_eq!(loaded.config, Config::default());
        assert_eq!(loaded.path, path);
    }

    #[test]
    fn a_file_on_disk_is_read() {
        let path = std::env::temp_dir().join(format!(
            "clipnest-config-{}-{}.ini",
            std::process::id(),
            crate::db::now_ms()
        ));
        std::fs::write(&path, "max_items = 42\noops\n").unwrap();
        let loaded = Config::load_from(&path);
        assert!(loaded.found);
        assert_eq!(loaded.config.max_items, 42);
        assert_eq!(loaded.notes.len(), 1);
        let _ = std::fs::remove_file(&path);
    }

    /// A path nothing else in this run will use.
    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "clipnest-save-{name}-{}-{}.ini",
            std::process::id(),
            crate::db::now_ms()
        ))
    }

    #[test]
    fn saving_keeps_the_comments_and_the_lines_it_does_not_know() {
        let path = scratch("comments");
        std::fs::write(
            &path,
            "# how many entries I keep\nmax_items = 42\n\nmax_age_days = 7\ncustom_thing = 1\n",
        )
        .unwrap();

        let config = Config {
            max_items: 120,
            ..Config::default()
        };
        let notes = config.save_preserving(&path).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert!(written.contains("# how many entries I keep"), "{written}");
        assert!(written.contains("max_items = 120"), "{written}");
        assert!(written.contains("custom_thing = 1"), "{written}");
        // The line the parser cannot read is still reported, not hidden by the
        // fact that the write itself worked.
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("custom_thing"));
    }

    #[test]
    fn saving_keeps_a_trailing_comment_on_the_same_line() {
        let path = scratch("trailing");
        std::fs::write(&path, "max_items = 42    # keep it small\n").unwrap();

        let config = Config {
            max_items: 7,
            ..Config::default()
        };
        config.save_preserving(&path).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert!(
            written.contains("max_items = 7    # keep it small"),
            "{written}"
        );
        // And the value really is the new one, not the commented-out old one.
        let (parsed, notes) = Config::parse(&written);
        assert_eq!(parsed.max_items, 7);
        assert!(notes.is_empty());
    }

    #[test]
    fn saving_a_missing_file_writes_every_setting_once() {
        let path = scratch("fresh");
        let _ = std::fs::remove_file(&path);

        let config = Config {
            max_items: 55,
            ..Config::default()
        };
        config.save_preserving(&path).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        for (key, value) in config.rows() {
            assert_eq!(
                written.matches(&format!("{key} = ")).count(),
                1,
                "{key} should appear exactly once in:\n{written}"
            );
            assert!(
                written.contains(&format!("{key} = {value}")),
                "{key}: {written}"
            );
        }
        let (parsed, notes) = Config::parse(&written);
        assert_eq!(parsed, config);
        assert!(notes.is_empty());
    }

    #[test]
    fn saving_twice_is_the_same_as_saving_once() {
        // The settings window writes on every Apply. A writer that appended the
        // same key again each time would grow the file for no reason, and the
        // last line wins in the parser - which is a silent way to lose an edit.
        let path = scratch("twice");
        std::fs::write(&path, "# a header\nmax_items = 42\n").unwrap();
        let config = Config {
            max_items: 99,
            ..Config::default()
        };
        config.save_preserving(&path).unwrap();
        let once = std::fs::read_to_string(&path).unwrap();
        config.save_preserving(&path).unwrap();
        let twice = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(&path);

        assert_eq!(once, twice);
        assert_eq!(twice.matches("max_items = ").count(), 1);
    }

    #[test]
    fn every_setting_round_trips_through_the_file() {
        let path = scratch("round-trip");
        let _ = std::fs::remove_file(&path);
        let config = Config {
            max_items: 7,
            image_budget_bytes: 3 * BYTES_PER_MB,
            max_text_bytes: 2 * BYTES_PER_MB,
            max_image_bytes: 4 * BYTES_PER_MB,
            panel_limit: 33,
            poll_interval_ms: 700,
            max_age_days: 14,
            paste_key: Accelerator::parse("<Super>v").ok(),
            panel_paste: PanelPaste::Click,
            language: Some(crate::i18n::Lang::Fa),
            default_tab: Tab::Links,
            passwords_tab: false,
            mask_secrets: false,
            skip_apps: vec!["keepassxc".to_string(), "1password".to_string()],
        };
        config.save_preserving(&path).unwrap();
        let loaded = Config::load_from(&path);
        let _ = std::fs::remove_file(&path);

        assert_eq!(loaded.config, config, "notes: {:?}", loaded.notes);
        assert!(loaded.notes.is_empty());
    }

    #[test]
    fn the_language_is_settable_and_reported() {
        let (config, notes) = Config::parse("language = fa\n");
        assert!(notes.is_empty());
        assert_eq!(config.language, Some(crate::i18n::Lang::Fa));
        assert_eq!(
            config
                .rows()
                .iter()
                .find(|(key, _)| *key == "language")
                .unwrap()
                .1,
            "fa"
        );

        // `auto` is a real value and means the locale decides.
        let (auto, notes) = Config::parse("language = auto\n");
        assert!(notes.is_empty());
        assert_eq!(auto.language, None);

        // A language this build does not know is reported, not silently kept:
        // otherwise a typo looks exactly like a translation that failed.
        let (_, notes) = Config::parse("language = klingon\n");
        assert_eq!(notes.len(), 1, "{notes:?}");
    }

    #[test]
    fn the_digest_follows_the_values() {
        // The daemon reports this and the CLI compares it with the file's, so it
        // has to change when a setting changes and stay equal otherwise.
        let base = Config::default();
        assert_eq!(base.digest(), Config::default().digest());
        assert_eq!(base.digest(), Config::parse("").0.digest());
        assert_ne!(
            base.digest(),
            Config {
                max_items: base.max_items + 1,
                ..base.clone()
            }
            .digest()
        );
        assert_ne!(
            base.digest(),
            Config {
                paste_key: None,
                ..base.clone()
            }
            .digest()
        );
        assert_ne!(
            base.digest(),
            Config {
                language: Some(crate::i18n::Lang::Fa),
                ..base.clone()
            }
            .digest()
        );
        // Every setting that changes what the panel shows is part of the
        // fingerprint, so a tab or a skip list edited by hand is noticed too.
        for changed in [
            Config {
                default_tab: Tab::Images,
                ..base.clone()
            },
            Config {
                passwords_tab: false,
                ..base.clone()
            },
            Config {
                mask_secrets: false,
                ..base.clone()
            },
            Config {
                skip_apps: vec!["keepassxc".to_string()],
                ..base.clone()
            },
        ] {
            assert_ne!(base.digest(), changed.digest());
        }
    }

    #[test]
    fn the_panel_settings_are_read_from_the_file() {
        let (config, notes) = Config::parse(
            "default_tab = secrets\n\
             passwords_tab = off\n\
             mask_secrets = no\n\
             skip_apps = KeePassXC, bitwarden; 1password\n",
        );
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(config.default_tab, Tab::Secrets);
        assert!(!config.passwords_tab);
        assert!(!config.mask_secrets);
        assert_eq!(
            config.skip_apps,
            vec!["keepassxc", "bitwarden", "1password"]
        );
    }

    #[test]
    fn the_tab_setting_accepts_the_names_it_prints() {
        for tab in Tab::ALL {
            let (config, notes) = Config::parse(&format!("default_tab = {}\n", tab.as_str()));
            assert!(notes.is_empty(), "{notes:?}");
            assert_eq!(config.default_tab, tab);
        }
        // The aliases the CLI accepts too, so the two cannot disagree.
        let (config, _) = Config::parse("default_tab = urls\n");
        assert_eq!(config.default_tab, Tab::Links);
        // A typo is reported and the default is kept, rather than silently
        // opening the panel on the wrong tab.
        let (config, notes) = Config::parse("default_tab = nonsense\n");
        assert_eq!(config.default_tab, Tab::All);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("default_tab"), "{notes:?}");
    }

    #[test]
    fn a_toggle_has_to_say_something_it_means() {
        for (written, expected) in [
            ("on", true),
            ("yes", true),
            ("true", true),
            ("1", true),
            ("off", false),
            ("no", false),
            ("false", false),
            ("0", false),
            ("OFF", false),
            ("  Yes  ", true),
        ] {
            let (config, notes) = Config::parse(&format!("mask_secrets = {written}\n"));
            assert!(notes.is_empty(), "{written}: {notes:?}");
            assert_eq!(config.mask_secrets, expected, "{written}");
        }
        // Not a word we know: the default stands and the file is told.
        let (config, notes) = Config::parse("mask_secrets = maybe\n");
        assert!(config.mask_secrets);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("not on or off"), "{notes:?}");
    }

    #[test]
    fn the_skip_list_is_normalized_and_matched_loosely() {
        let (config, notes) = Config::parse("skip_apps =  KeePassXC ,keepassxc,  BItwarden \n");
        assert!(notes.is_empty(), "{notes:?}");
        // Case-folded and de-duplicated, so the same app written twice is one.
        assert_eq!(config.skip_apps, vec!["keepassxc", "bitwarden"]);
        // A short name in the list answers for the long name GNOME reports.
        assert!(config.skips_app("org.keepassxc.KeePassXC"));
        assert!(config.skips_app("Bitwarden"));
        assert!(!config.skips_app("org.gnome.TextEditor"));
        assert!(!config.skips_app(""));

        // An empty list skips nothing, and an empty value is an empty list.
        let (config, _) = Config::parse("skip_apps =\n");
        assert!(config.skip_apps.is_empty());
        assert!(!config.skips_app("keepassxc"));
        let defaults = Config::default();
        assert!(!defaults.skips_app("anything"));
    }

    #[test]
    fn the_skip_list_cannot_smuggle_in_a_partial_name() {
        // The other direction of the same rule: a full name in the list answers
        // for a short one from the compositor, which is the usual way round.
        let (config, _) = Config::parse("skip_apps = org.keepassxc.KeePassXC\n");
        assert!(config.skips_app("keepassxc"));
        // And it is still a substring rule, not a wildcard: an unrelated name
        // that merely shares a prefix is left alone.
        assert!(!config.skips_app("org.keepassxc.SomethingElse"));
    }
}
