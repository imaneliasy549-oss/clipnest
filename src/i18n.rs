//! The interface in more than one language.
//!
//! Deliberately small, and deliberately not gettext: a `.mo` file needs a build
//! step, a domain name and a `gettext-domain` in the extension's metadata, and
//! what this project needs is a few dozen sentences in a second language.
//!
//! The key *is* the English text, the way `gettext` treats its untranslated
//! string. That is the property worth having: a string nobody has translated yet
//! still reads as correct English instead of showing a key name, and adding a
//! language cannot leave a hole in the interface - only an untranslated sentence.
//!
//! What is translated: the panel, the settings window, and the lines the CLI
//! prints about itself (`stats`, `reload`, `settings`). Diagnostics that stay
//! English are named as such in the README rather than half-translated here.

use std::sync::atomic::{AtomicU8, Ordering};

/// How the interface is written, once the settings and the environment have had
/// their say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Fa,
}

impl Lang {
    /// The value this language is written as in the settings file.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Fa => "fa",
        }
    }

    /// Whether the interface is laid out right to left.
    pub fn is_rtl(self) -> bool {
        matches!(self, Lang::Fa)
    }

    /// Reads a settings value: a language name, or `auto` to ask the environment.
    ///
    /// `None` means "not a language this build knows", which the caller reports
    /// rather than silently accepting: a typo that turns into English looks
    /// exactly like a translation that did not work.
    pub fn parse(value: &str) -> Option<Option<Lang>> {
        let value = value.trim().to_ascii_lowercase();
        match value.as_str() {
            "" | "auto" | "system" | "default" => Some(None),
            "en" | "en_us" | "en_gb" | "english" => Some(Some(Lang::En)),
            "fa" | "fa_ir" | "persian" | "farsi" | "فارسی" => Some(Some(Lang::Fa)),
            _ => None,
        }
    }

    /// What the environment asks for.
    ///
    /// `LC_ALL` wins over `LC_MESSAGES`, which wins over `LANG` - the order the
    /// POSIX locale rules specify, and the reason a single `LANG=fa_IR.UTF-8` is
    /// usually the only thing a user sets.
    pub fn from_env() -> Lang {
        for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(value) = std::env::var(key) {
                if let Some(lang) = Self::from_locale(&value) {
                    return lang;
                }
            }
        }
        Lang::En
    }

    /// The language of a POSIX locale name, if it is one we know.
    pub fn from_locale(locale: &str) -> Option<Lang> {
        let name = locale
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let language = name.split(['_', '-']).next().unwrap_or("");
        match language {
            "fa" => Some(Lang::Fa),
            "en" => Some(Lang::En),
            _ => None,
        }
    }
}

/// The language in force. An `AtomicU8` rather than a `OnceLock` so the tests can
/// set it and put it back: a process-wide value that can only be written once
/// makes every test that depends on it depend on the order they run in.
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(
        match lang {
            Lang::En => 0,
            Lang::Fa => 1,
        },
        Ordering::Relaxed,
    );
}

pub fn current() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::Fa,
        _ => Lang::En,
    }
}

/// Whether the interface in force is right to left.
pub fn is_rtl() -> bool {
    current().is_rtl()
}

/// Works out the language from the settings first, then the environment.
///
/// `settings` is `None` for `language = auto` and for a settings file that does
/// not exist at all; either way the locale is the better answer.
pub fn resolve(settings: Option<Lang>) -> Lang {
    settings.unwrap_or_else(Lang::from_env)
}

/// The translation of `key`, or `key` itself when there is none.
///
/// Taking the English text as the key is what keeps this honest: the fallback is
/// always a sentence, never an identifier.
pub fn t(key: &'static str) -> &'static str {
    t_for(current(), key)
}

/// The translation of `key` in a specific language. Used by the tests, and by
/// anything that has to be translated before the process-wide value is set.
pub fn t_for(lang: Lang, key: &'static str) -> &'static str {
    match lang {
        Lang::En => key,
        Lang::Fa => match PERSIAN.iter().find(|(english, _)| *english == key) {
            Some((_, persian)) => persian,
            None => key,
        },
    }
}

/// Persian, keyed by the English sentence.
///
/// Left-to-right words that must not be mirrored (command names, file names,
/// `max_items`) stay in Latin script inside the sentence: a translated command
/// that no longer runs is not a translation.
const PERSIAN: &[(&str, &str)] = &[
    // ---- the panel -------------------------------------------------------
    ("Clipboard history", "تاریخچهٔ کلیپ‌بورد"),
    ("Search the history", "جست‌وجو در تاریخچه"),
    ("Search history and snippets", "جست‌وجو در تاریخچه و متن‌های آماده"),
    ("Recording clipboard", "ثبت کلیپ‌بورد فعال است"),
    ("Capture paused", "ثبت کلیپ‌بورد متوقف است"),
    ("Pause capture", "توقف ثبت کلیپ‌بورد"),
    ("Resume capture", "ازسرگیری ثبت کلیپ‌بورد"),
    ("Open settings (Ctrl+,)", "باز کردن تنظیمات (Ctrl+,)"),
    ("Close panel (Esc)", "بستن پنل (Esc)"),
    ("Save as snippet", "ذخیره به‌عنوان متن آماده"),
    ("Snippet name", "نام متن آماده"),
    ("Snippet saved", "متن آماده ذخیره شد"),
    ("Toggle credential visibility", "نمایش یا پوشاندن اعتبارنامه"),
    ("Hidden credential", "اعتبارنامهٔ پوشانده‌شده"),
    ("Press Ctrl+R to show or hide this credential", "با Ctrl+R اعتبارنامه را نمایش بده یا بپوشان"),
    ("Mask credentials", "پوشاندن اعتبارنامه‌ها"),
    ("Use Ctrl+R in the panel to reveal a credential", "برای نمایش اعتبارنامه در پنل Ctrl+R را بزن"),
    ("↑↓ Navigate · Ctrl+Tab Filter · Esc Close", "↑↓ پیمایش · Ctrl+Tab فیلتر · Esc بستن"),
    ("Clear search", "پاک کردن جست‌وجو"),
    ("Show all history", "نمایش همهٔ تاریخچه"),
    ("Clipboard history is empty", "تاریخچهٔ کلیپ‌بورد خالی است"),
    ("No matches", "چیزی پیدا نشد"),
    ("Copy", "کپی"),
    ("Copy and paste it", "کپی و پیست"),
    ("Click to paste", "کلیک برای پیست"),
    ("No graphical display is available", "نمایشگر گرافیکی در دسترس نیست"),
    ("The stored text contains a NUL character", "متن ذخیره‌شده نویسهٔ NUL دارد"),
    ("The stored image can no longer be decoded", "تصویر ذخیره‌شده قابل خواندن نیست"),
    ("Pin this entry (Ctrl+P)", "پین کردن این مورد (Ctrl+P)"),
    ("Unpin this entry (Ctrl+P)", "برداشتن پین این مورد (Ctrl+P)"),
    ("Delete this entry (Delete)", "حذف این مورد (Delete)"),
    ("image", "تصویر"),
    ("copied", "کپی‌شده"),
    ("last used", "آخرین استفاده"),
    (
        "Press Ctrl+P to pin, Delete to remove, Esc to close",
        "Ctrl+P برای پین، Delete برای حذف، Esc برای بستن",
    ),
    (
        "Auto-paste is off; picking an entry only copies it",
        "پیست خودکار خاموش است؛ انتخاب هر مورد فقط آن را کپی می‌کند",
    ),
    ("now", "اکنون"),
    ("Pin / unpin", "پین / برداشتن پین"),
    ("Delete", "حذف"),
    // ---- the tabs and what a row is -------------------------------------
    ("All", "همه"),
    ("Pinned", "پین‌شده"),
    ("Text", "متن"),
    ("Images", "تصویرها"),
    ("Emails", "ایمیل‌ها"),
    ("Passwords", "گذرواژه‌ها"),
    ("Links", "پیوندها"),
    ("Snippets", "متن‌های آماده"),
    ("saved snippet", "متن آماده"),
    ("text", "متن"),
    ("email address", "نشانی ایمیل"),
    ("link", "پیوند"),
    ("password or token", "گذرواژه یا توکن"),
    ("copies", "کپی"),
    ("entry", "مورد"),
    ("matching your search", "مطابق جست‌وجو"),
    (
        "A saved snippet: picking it copies it without touching the history",
        "متن آماده: با انتخاب آن کپی می‌شود و تاریخچه دست نمی‌خورد",
    ),
    (
        "Try fewer letters: the search also matches a near miss, and Persian and Arabic spellings are treated as one",
        "حروف کمتری امتحان کنید: جست‌وجو نزدیک‌ترین‌ها را هم می‌گیرد و شکل فارسی و عربی یکسان دیده می‌شود",
    ),
    (
        "Copies from the applications you listed as private are never recorded",
        "کپی‌های برنامه‌هایی که خصوصی علامت زده‌اید هرگز ثبت نمی‌شوند",
    ),
    (
        "Copy something and it appears here. Press the shortcut again to open this list",
        "چیزی کپی کنید تا اینجا بیاید. برای باز کردن این فهرست میانبر را دوباره بزنید",
    ),
    ("Nothing is in this tab", "در این سربرگ چیزی نیست"),
    ("The other tabs may still have entries", "ممکن است سربرگ‌های دیگر مورد داشته باشند"),
    ("Select this row to show it", "برای دیدن آن این ردیف را انتخاب کنید"),
    (
        "Ctrl+P pin · Ctrl+Shift+V plain · Alt+1-9 pick · Ctrl+Tab tabs · Esc close",
        "Ctrl+P پین · Ctrl+Shift+V متن ساده · Alt+1-9 انتخاب · Ctrl+Tab سربرگ‌ها · Esc بستن",
    ),
    (
        "paste needs permission: clipnest paste-access",
        "پیست نیاز به اجازه دارد: clipnest paste-access",
    ),
    // ---- the settings window --------------------------------------------
    ("Settings", "تنظیمات"),
    ("Status", "وضعیت"),
    ("History", "تاریخچه"),
    ("Entries to keep", "تعداد موردهای نگه‌داشته‌شده"),
    (
        "Unpinned entries older than this are removed",
        "موردهای بدون پین قدیمی‌تر از این حذف می‌شوند",
    ),
    (
        "Pinned entries are never removed",
        "موردهای پین‌شده هرگز حذف نمی‌شوند",
    ),
    ("Image budget (MB)", "سقف حجم تصویرها (مگابایت)"),
    (
        "Total size all images may take; 0 keeps none",
        "حجم کل تصویرها؛ صفر یعنی هیچ تصویری نگه داشته نشود",
    ),
    ("Largest text (MB)", "بزرگ‌ترین متن (مگابایت)"),
    ("Largest image (MB)", "بزرگ‌ترین تصویر (مگابایت)"),
    (
        "A bigger copy is not recorded at all",
        "کپی بزرگ‌تر از این ثبت نمی‌شود",
    ),
    (
        "0 turns this kind of capture off",
        "صفر این نوع ضبط را کامل خاموش می‌کند",
    ),
    ("Rows the panel loads", "تعداد ردیف‌های پنل"),
    (
        "How often the shell looks at the clipboard (ms)",
        "فاصلهٔ بررسی کلیپ‌بورد توسط پوسته (میلی‌ثانیه)",
    ),
    ("Keep entries for (days)", "نگه‌داشتن موردها (روز)"),
    ("0 keeps them forever", "صفر یعنی همیشه نگه داشته شوند"),
    ("Auto-paste shortcut", "میانبر پیست خودکار"),
    ("Auto-paste from the panel", "پیست خودکار از پنل"),
    ("Keyboard and click", "صفحه‌کلید و کلیک"),
    ("Copy only", "فقط کپی"),
    ("Keyboard only", "فقط صفحه‌کلید"),
    ("Click only", "فقط کلیک"),
    (
        "What is typed into the window you came from",
        "آنچه در پنجرهٔ قبلی تایپ می‌شود",
    ),
    // ---- the panel page and the privacy page ----------------------------
    ("Panel", "پنل"),
    ("Privacy", "حریم خصوصی"),
    (
        "How the clipboard list looks and behaves when you open it",
        "شکل و رفتار فهرست کلیپ‌بورد وقتی بازش می‌کنید",
    ),
    (
        "Nothing leaves this machine; these decide what is kept at all",
        "هیچ‌چیز از این دستگاه بیرون نمی‌رود؛ این‌ها تعیین می‌کنند چه چیزی نگه داشته شود",
    ),
    ("Tab the panel opens on", "سربرگی که پنل با آن باز می‌شود"),
    (
        "Offer the Passwords tab",
        "نمایش سربرگ گذرواژه‌ها",
    ),
    (
        "Groups everything that looks like a credential in one place",
        "هر چیزی که شبیه گذرواژه باشد را یک‌جا جمع می‌کند",
    ),
    (
        "Hide credentials until selected",
        "پنهان کردن گذرواژه‌ها تا وقتی انتخاب شوند",
    ),
    (
        "A password is drawn as dots until you pick it",
        "گذرواژه تا وقتی انتخاب نشود به شکل نقطه نشان داده می‌شود",
    ),
    (
        "Never record copies from these applications",
        "هرگز کپی‌های این برنامه‌ها ثبت نشود",
    ),
    (
        "Separated by commas. Matched against the name GNOME reports for the window",
        "با کاما جدا کنید. با نامی که گنوم برای پنجره گزارش می‌کند مقایسه می‌شود",
    ),
    ("Panel shortcut", "میانبر پنل"),
    ("Change", "تغییر"),
    ("Cancel", "انصراف"),
    ("not set", "تعیین نشده"),
    ("Press the keys", "کلیدها را بزنید"),
    ("Press the keys you want", "کلیدهای دلخواه را بزنید"),
    ("Esc cancels", "Esc لغو می‌کند"),
    ("also triggers", "این را هم فعال می‌کند:"),
    (
        "Registered in GNOME · applied immediately, not by Apply",
        "در گنوم ثبت می‌شود · بی‌درنگ اعمال می‌شود، نه با دکمهٔ اعمال",
    ),
    (
        "that key has no name to register",
        "آن کلید نامی برای ثبت ندارد",
    ),
    ("Copy as plain text", "کپی به‌صورت متن ساده"),
    ("Preview", "پیش‌نمایش"),
    // ---- the CLI lines the snippet command prints -----------------------
    ("saved", "ذخیره شد"),
    ("already saved; its label was updated", "از قبل ذخیره شده بود؛ برچسبش به‌روز شد"),
    ("no snippets yet", "هنوز متن آماده‌ای ذخیره نشده"),
    ("by kind", "بر اساس نوع"),
    ("Language", "زبان"),
    ("Reset this setting", "بازگرداندن این تنظیم"),
    ("Reset everything", "بازگرداندن همه"),
    ("Apply", "اعمال"),
    ("Reload", "بازخوانی"),
    ("Saved", "ذخیره شد"),
    ("auto (follow the system)", "خودکار (پیروی از سیستم)"),
    (
        "the daemon is using them now",
        "دیمن اکنون از آن‌ها استفاده می‌کند",
    ),
    ("these lines were ignored", "این خط‌ها نادیده گرفته شدند"),
    (
        "cannot write the settings file",
        "نوشتن فایل تنظیمات ممکن نشد",
    ),
    (
        "the settings file has lines that could not be understood",
        "فایل تنظیمات خط‌هایی دارد که فهمیده نشدند",
    ),
    (
        "the daemon is still using the older settings",
        "دیمن هنوز از تنظیمات قدیمی استفاده می‌کند",
    ),
    ("not running", "اجرا نمی‌شود"),
    (
        "a permission dialog may appear; allowing it makes picking paste",
        "ممکن است پنجرهٔ اجازه باز شود؛ با اجازه دادن، انتخاب هر مورد پیست می‌کند",
    ),
    (
        "the extension is not enabled; run 'clipnest setup'",
        "اکستنشن فعال نیست؛ 'clipnest setup' را اجرا کنید",
    ),
    (
        "the session is running an older extension; log out and back in",
        "سشن نسخهٔ قدیمی اکستنشن را اجرا می‌کند؛ یک‌بار خارج و دوباره وارد شوید",
    ),
    (
        "raise max_text_mb or max_image_mb",
        "max_text_mb یا max_image_mb را بالا ببرید",
    ),
    ("Daemon", "دیمن"),
    ("Database", "پایگاه‌داده"),
    ("Auto-paste permission", "اجازهٔ پیست خودکار"),
    ("Extension", "اکستنشن"),
    ("Refused copies", "کپی‌های رد‌شده"),
    ("Ask for permission", "درخواست اجازه"),
    ("Install the extension", "نصب اکستنشن"),
    ("Restart the daemon", "راه‌اندازی دوبارهٔ دیمن"),
    ("Open the settings file", "باز کردن فایل تنظیمات"),
    (
        "The settings file is the same file 'clipnest config' prints",
        "همان فایلی که 'clipnest config' چاپ می‌کند",
    ),
    (
        "the daemon is not running, so these are saved for its next start",
        "دیمن اجرا نمی‌شود؛ این تنظیمات برای شروع بعدی ذخیره شدند",
    ),
    // ---- the CLI lines about itself -------------------------------------
    ("entries", "موردها"),
    ("images", "تصویرها"),
    ("pinned", "پین‌شده"),
    ("database", "پایگاه‌داده"),
    ("refused", "رد‌شده"),
    ("reclaimable", "قابل‌آزادسازی"),
    ("settings", "تنظیمات"),
    (
        "the daemon is now using:",
        "دیمن اکنون از این‌ها استفاده می‌کند:",
    ),
    (
        "no display, so the settings window cannot open",
        "نمایشگری نیست، پس پنجرهٔ تنظیمات باز نمی‌شود",
    ),
    ("daemon", "دیمن"),
    (
        "not running (read from the database)",
        "اجرا نمی‌شود (از پایگاه‌داده خوانده شد)",
    ),
    ("file", "فایل"),
    (
        "(not found, using the defaults)",
        "(پیدا نشد؛ پیش‌فرض‌ها به کار می‌روند)",
    ),
    ("problems:", "مشکل‌ها:"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_translated_sentence_says_something() {
        for (english, persian) in PERSIAN {
            assert!(
                !english.trim().is_empty(),
                "an empty key would match anything"
            );
            assert!(
                !persian.trim().is_empty(),
                "'{english}' is translated to nothing, which would blank the interface"
            );
        }
    }

    #[test]
    fn no_key_is_translated_twice() {
        // A duplicate key makes which translation wins depend on the order of the
        // table, which is exactly the kind of thing nobody notices until a label
        // disagrees with itself.
        let mut keys: Vec<&str> = PERSIAN.iter().map(|(english, _)| *english).collect();
        keys.sort_unstable();
        let before = keys.len();
        keys.dedup();
        assert_eq!(before, keys.len(), "a key appears twice in the table");
    }

    #[test]
    fn persian_is_not_a_copy_of_the_english() {
        // A row where the two sides match is either a sentence that needs no
        // translation or a table that was never filled in; both should be checked
        // rather than shipped.
        for (english, persian) in PERSIAN {
            assert_ne!(english, persian, "'{english}' was left untranslated");
        }
    }

    #[test]
    fn english_is_never_translated() {
        assert_eq!(t_for(Lang::En, "Settings"), "Settings");
        assert_eq!(
            t_for(Lang::En, "a sentence nobody wrote"),
            "a sentence nobody wrote"
        );
    }

    #[test]
    fn an_unknown_key_falls_back_to_itself() {
        // The property the whole design rests on: a string added tomorrow reads
        // as English in every language instead of showing a key name.
        assert_eq!(t_for(Lang::Fa, "Settings"), "تنظیمات");
        assert_eq!(
            t_for(Lang::Fa, "a sentence nobody wrote"),
            "a sentence nobody wrote"
        );
    }

    #[test]
    fn a_language_can_be_written_in_the_settings_file() {
        assert_eq!(Lang::parse("auto"), Some(None));
        assert_eq!(Lang::parse(" fa "), Some(Some(Lang::Fa)));
        assert_eq!(Lang::parse("EN"), Some(Some(Lang::En)));
        assert_eq!(Lang::parse("farsi"), Some(Some(Lang::Fa)));
        // Not a language we know: reported, not silently turned into English.
        assert_eq!(Lang::parse("klingon"), None);
    }

    #[test]
    fn the_locale_decides_the_language() {
        assert_eq!(Lang::from_locale("fa_IR.UTF-8"), Some(Lang::Fa));
        assert_eq!(Lang::from_locale("fa"), Some(Lang::Fa));
        assert_eq!(Lang::from_locale("en_GB.UTF-8@euro"), Some(Lang::En));
        assert_eq!(Lang::from_locale("C"), None);
        assert_eq!(Lang::from_locale("de_DE.UTF-8"), None);
    }

    #[test]
    fn the_settings_file_beats_the_environment() {
        // `resolve` is what the panel and the CLI call, and the order matters: a
        // user on an English session who asked for Persian must get Persian.
        assert_eq!(resolve(Some(Lang::Fa)), Lang::Fa);
        assert_eq!(resolve(Some(Lang::En)), Lang::En);
        // `auto` (or no file at all) leaves it to the locale.
        assert_eq!(resolve(None), Lang::from_env());
    }

    #[test]
    fn only_persian_is_right_to_left() {
        assert!(Lang::Fa.is_rtl());
        assert!(!Lang::En.is_rtl());
        set(Lang::Fa);
        assert!(is_rtl());
        assert_eq!(t("Saved"), "ذخیره شد");
        // Put it back, so a later test does not inherit this one's state.
        set(Lang::En);
        assert!(!is_rtl());
        assert_eq!(t("Saved"), "Saved");
        assert_eq!(current(), Lang::En);
    }

    #[test]
    fn the_codes_round_trip() {
        for lang in [Lang::En, Lang::Fa] {
            assert_eq!(Lang::parse(lang.code()), Some(Some(lang)));
        }
    }
}
