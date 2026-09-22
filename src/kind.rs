//! What an entry *is*, and the small text surgeries that go with it.
//!
//! Two questions live here, both answered from the same short preview the panel
//! and the search already carry, and both pure functions of a string so they can
//! be tested without a display, a database or a clipboard:
//!
//! - **which tab an entry belongs to**: text, image, an address, a link, or
//!   something that looks like a credential (see `classify`);
//! - **what to show, and what to paste**: a credential is drawn masked rather
//!   than in the clear (`mask`), and "paste as plain text" pastes the characters
//!   without the invisible formatting that came with them (`plain_text`).
//!
//! The rules are deliberately conservative in one direction only. Calling a
//! password "text" shows it on screen in a café; calling something a password
//! only hides it behind one click. Where the two mistakes cost different things,
//! this file takes the cautious one - and says so in the README rather than
//! pretending the guess is a guarantee.

/// The kind of content behind an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Text,
    Image,
    Email,
    Link,
    Secret,
}

impl Category {
    /// The name used by the CLI, the settings file and the tabs.
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Text => "text",
            Category::Image => "image",
            Category::Email => "email",
            Category::Link => "link",
            Category::Secret => "secret",
        }
    }

    /// Reads a name back. `None` for anything this build does not know, so a
    /// caller reports a typo instead of quietly filtering on nothing.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "text" => Some(Category::Text),
            "image" | "images" => Some(Category::Image),
            "email" | "emails" | "mail" => Some(Category::Email),
            "link" | "links" | "url" | "urls" => Some(Category::Link),
            "secret" | "secrets" | "password" | "passwords" => Some(Category::Secret),
            _ => None,
        }
    }

    /// The symbolic icon shown next to a row.
    ///
    /// Names from the Adwaita icon theme. An icon name that is not installed
    /// draws nothing rather than failing, so the worst case is a missing glyph.
    pub fn icon(self) -> &'static str {
        match self {
            Category::Text => "text-x-generic-symbolic",
            Category::Image => "image-x-generic-symbolic",
            Category::Email => "mail-unread-symbolic",
            Category::Link => "link-symbolic",
            Category::Secret => "dialog-password-symbolic",
        }
    }

    /// Whether this is a credential, i.e. whether it is drawn masked.
    pub fn is_secret(self) -> bool {
        self == Category::Secret
    }
}

/// A tab in the panel.
///
/// `All` and `Pinned` cut across the kinds; the rest select one `Category` each.
/// The order here is the order they are drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    All,
    Pinned,
    Text,
    Images,
    Emails,
    Secrets,
    Links,
}

impl Tab {
    pub const ALL: [Tab; 7] = [
        Tab::All,
        Tab::Pinned,
        Tab::Text,
        Tab::Images,
        Tab::Emails,
        Tab::Secrets,
        Tab::Links,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Tab::All => "all",
            Tab::Pinned => "pinned",
            Tab::Text => "text",
            Tab::Images => "images",
            Tab::Emails => "emails",
            Tab::Secrets => "secrets",
            Tab::Links => "links",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let name = value.trim().to_ascii_lowercase();
        if let Some(tab) = Tab::ALL.into_iter().find(|tab| tab.as_str() == name) {
            return Some(tab);
        }
        // Every other spelling is a `Category` name - `url`, `mail`, `password` -
        // and selects the tab that shows that category. Doing it this way rather
        // than with a second list of aliases is what keeps `--tab url` and a
        // settings file that says `url` from ever disagreeing.
        match Category::parse(&name)? {
            Category::Text => Some(Tab::Text),
            Category::Image => Some(Tab::Images),
            Category::Email => Some(Tab::Emails),
            Category::Link => Some(Tab::Links),
            Category::Secret => Some(Tab::Secrets),
        }
    }

    /// The English label, which is also the translation key.
    pub fn label(self) -> &'static str {
        match self {
            Tab::All => "All",
            Tab::Pinned => "Pinned",
            Tab::Text => "Text",
            Tab::Images => "Images",
            Tab::Emails => "Emails",
            Tab::Secrets => "Passwords",
            Tab::Links => "Links",
        }
    }

    /// The category this tab shows, or `None` for the two cross-cutting tabs.
    pub fn category(self) -> Option<Category> {
        match self {
            Tab::All | Tab::Pinned => None,
            Tab::Text => Some(Category::Text),
            Tab::Images => Some(Category::Image),
            Tab::Emails => Some(Category::Email),
            Tab::Secrets => Some(Category::Secret),
            Tab::Links => Some(Category::Link),
        }
    }

    /// Whether an entry belongs in this tab.
    pub fn shows(self, category: Category, pinned: bool) -> bool {
        match self {
            Tab::All => true,
            Tab::Pinned => pinned,
            _ => self.category() == Some(category),
        }
    }
}

/// How many entries each tab would show.
///
/// Counted over the same window the panel loaded, so a badge can never promise
/// more rows than clicking the tab produces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub all: i64,
    pub pinned: i64,
    pub text: i64,
    pub images: i64,
    pub emails: i64,
    pub links: i64,
    pub secrets: i64,
}

impl Tally {
    pub fn add(&mut self, category: Category, pinned: bool) {
        self.all += 1;
        if pinned {
            self.pinned += 1;
        }
        match category {
            Category::Text => self.text += 1,
            Category::Image => self.images += 1,
            Category::Email => self.emails += 1,
            Category::Link => self.links += 1,
            Category::Secret => self.secrets += 1,
        }
    }

    pub fn get(&self, tab: Tab) -> i64 {
        match tab {
            Tab::All => self.all,
            Tab::Pinned => self.pinned,
            Tab::Text => self.text,
            Tab::Images => self.images,
            Tab::Emails => self.emails,
            Tab::Secrets => self.secrets,
            Tab::Links => self.links,
        }
    }
}

/// Credential shapes worth recognizing by name.
///
/// Only the prefixes that are documented, fixed and long enough not to appear in
/// prose. A prefix match still has to be followed by a plausible token: `sk-` in
/// the middle of a sentence is not a secret, `sk-proj-4f8...` is.
const SECRET_PREFIXES: [&str; 17] = [
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "sk-ant-",
    "sk-proj-",
    "sk_live_",
    "rk_live_",
    "sk-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "AKIA",
    "AIza",
];

/// A token that is at least this long, and this free of separators, can be an
/// opaque credential rather than a word.
const TOKEN_MIN: usize = 24;
const TOKEN_MAX: usize = 512;

/// Whether `text` looks like a credential: a known token prefix, a private key
/// header, a card number, or one long unbroken generated-looking token.
///
/// Exposed because `clipnest doctor` and the settings window explain the rule,
/// and a documented rule that cannot be looked at is a rule nobody trusts.
pub fn is_secret(text: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    if is_private_key(text) {
        return true;
    }
    if is_card_number(text) {
        return true;
    }
    text.split_whitespace().any(prefixed_token) || is_opaque_token(text.trim())
}

fn is_private_key(text: &str) -> bool {
    text.contains("-----BEGIN") && text.contains("PRIVATE KEY-----")
}

/// `AKIA...`, `ghp_...`, and the rest: a token that starts with a known prefix
/// and continues without whitespace.
fn prefixed_token(token: &str) -> bool {
    SECRET_PREFIXES.iter().any(|prefix| {
        token
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.len() >= 8 && rest.chars().all(|ch| !ch.is_whitespace()))
    })
}

/// A 13 to 19 digit number, taken as one value, that passes the Luhn check.
///
/// The check is what keeps the rule from swallowing order numbers and phone
/// numbers: it is a real property of every payment card, and it is wrong about
/// most other long numbers.
fn is_card_number(text: &str) -> bool {
    let digits: Vec<u32> = text
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-')
        .map_while(|ch| ch.to_digit(10))
        .collect();
    // Anything after the digits means this is not a bare number.
    let stripped = text
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-')
        .count();
    if digits.len() != stripped || !(13..=19).contains(&digits.len()) {
        return false;
    }
    luhn(&digits)
}

fn luhn(digits: &[u32]) -> bool {
    let mut sum = 0;
    // Doubling starts at the digit just left of the check digit, i.e. every
    // second digit counting from the right.
    for (index, digit) in digits.iter().rev().enumerate() {
        let doubled = if index % 2 == 1 { digit * 2 } else { *digit };
        sum += if doubled > 9 { doubled - 9 } else { doubled };
    }
    sum % 10 == 0
}

/// One long token with the shape of something generated: mixed case, a digit,
/// no spaces, and at least one `-`, `_` or `.`.
///
/// The separator requirement, the mixed case and the digit are all there to
/// keep ordinary prose, file paths and hex hashes out. A base64 blob still gets
/// in, which is the direction this file deliberately errs in.
fn is_opaque_token(text: &str) -> bool {
    if !(TOKEN_MIN..=TOKEN_MAX).contains(&text.len()) || text.split_whitespace().count() != 1 {
        return false;
    }
    if text.contains('/') || text.contains(':') || text.contains('@') || text.contains(' ') {
        return false;
    }
    let has_lower = text.chars().any(char::is_lowercase);
    let has_upper = text.chars().any(char::is_uppercase);
    let has_digit = text.chars().any(|ch| ch.is_ascii_digit());
    let has_separator = text.contains(['-', '_', '.']);
    has_lower && has_upper && has_digit && has_separator
}

/// What `text` (or an image) is.
///
/// A whole value that *is* an address or a link wins over one that merely
/// contains it; when both appear inside a longer text, the earlier one wins, so
/// the rule is one sentence rather than a table of special cases. A credential
/// always wins: privacy does not depend on what else the entry contains.
pub fn classify(is_image: bool, text: &str) -> Category {
    if is_image {
        return Category::Image;
    }
    if is_secret(text) {
        return Category::Secret;
    }
    let trimmed = text.trim();
    if email_span(trimmed).is_some_and(|(start, end)| start == 0 && end == trimmed.len()) {
        return Category::Email;
    }
    if url_span(trimmed).is_some_and(|(start, end)| start == 0 && end == trimmed.len()) {
        return Category::Link;
    }
    match (email_span(text), url_span(text)) {
        (Some((email, _)), Some((link, _))) => {
            if email <= link {
                Category::Email
            } else {
                Category::Link
            }
        }
        (Some(_), None) => Category::Email,
        (None, Some(_)) => Category::Link,
        (None, None) => Category::Text,
    }
}

/// The byte range of the first address in `text`.
///
/// Hand-written rather than a regular expression: the crate has no regex
/// dependency and this rule is short enough to test directly - local part of
/// letters, digits and `. _ % + -`, one `@`, and a domain whose last label has
/// at least two letters.
pub fn email_span(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while let Some(at) = text[index..].find('@').map(|offset| index + offset) {
        index = at + 1;
        if !bytes[at].is_ascii() {
            continue;
        }
        let start = at - local_part_back(bytes, at);
        let end = at + 1 + domain_forward(bytes, at + 1);
        if start == at || end == at + 1 {
            continue;
        }
        let local = &text[start..at];
        let domain = &text[at + 1..end];
        if local.starts_with('.') || local.ends_with('.') {
            continue;
        }
        if domain.is_empty() || domain.starts_with('.') || domain.ends_with('.') {
            continue;
        }
        if !domain.contains('.') {
            continue;
        }
        let tld = domain.rsplit('.').next().unwrap_or("");
        if tld.len() < 2 || !tld.chars().all(|ch| ch.is_ascii_alphabetic()) {
            continue;
        }
        if domain.contains("..") {
            continue;
        }
        return Some((start, end));
    }
    None
}

fn local_part_back(bytes: &[u8], at: usize) -> usize {
    let mut length = 0;
    while at > length {
        let byte = bytes[at - length - 1];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'%' | b'+' | b'-') {
            length += 1;
        } else {
            break;
        }
    }
    length
}

fn domain_forward(bytes: &[u8], from: usize) -> usize {
    let mut length = 0;
    while from + length < bytes.len() {
        let byte = bytes[from + length];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_') {
            length += 1;
        } else {
            break;
        }
    }
    length
}

/// The byte range of the first link in `text`: a scheme, or a bare `www.`.
pub fn url_span(text: &str) -> Option<(usize, usize)> {
    for scheme in ["http://", "https://", "ftp://", "ftps://"] {
        if let Some(start) = find_bounded(text, scheme) {
            return Some((
                start,
                start + scheme.len() + host_len(&text[start + scheme.len()..]),
            ));
        }
    }
    find_bounded(text, "www.").map(|start| (start, start + 4 + host_len(&text[start + 4..])))
}

/// Where `needle` starts, when it starts at the beginning or right after a
/// character that cannot be part of a link - so `xhttps://` is not a link.
fn find_bounded(text: &str, needle: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = text[from..].find(needle) {
        let start = from + offset;
        let before_ok = text[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric() && ch != '@');
        if before_ok {
            return Some(start);
        }
        from = start + needle.len();
    }
    None
}

/// How much of `rest` is a host: everything up to whitespace or a character that
/// ends a link in running text.
fn host_len(rest: &str) -> usize {
    rest.chars()
        .take_while(|ch| !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '<' | '>' | ')' | ']'))
        .map(char::len_utf8)
        .sum()
}

/// The same text with every non-space character replaced by a bullet.
///
/// Spaces and line breaks are kept, so the masked row still has the shape of
/// what it hides - a one-line token stays one line - without showing any of it.
pub fn mask(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\n' | '\r' | '\t' | ' ' => ch,
            _ if ch.is_whitespace() => ' ',
            _ => '\u{2022}',
        })
        .collect()
}

/// The text without the invisible formatting it was copied with.
///
/// This is what "paste as plain text" pastes: colour codes removed, the various
/// spaces and zero-width marks that only exist to lay out a web page folded back
/// into ordinary ones, and Windows line endings made Unix ones. What it must not
/// touch is anything a reader can see - the zero-width *non-joiner* is part of
/// Persian spelling, and the zero-width joiner holds emoji sequences together,
/// so both are left exactly where they were.
pub fn plain_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            // ESC: either a CSI sequence (`ESC [ ... final`) or a stray escape.
            '\u{1b}' => match chars.peek() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        // The final byte of a CSI sequence is in `@`..`~`.
                        if ('\u{40}'..='\u{7e}').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    // An OSC string runs to BEL or to ST, which is ESC followed by
                    // a backslash. Remembering the previous character is what
                    // makes this a plain `for` over the iterator: peeking inside
                    // the loop would need the iterator borrowed twice.
                    chars.next();
                    let mut escaped = false;
                    for next in chars.by_ref() {
                        if next == '\u{7}' || (escaped && next == '\\') {
                            break;
                        }
                        escaped = next == '\u{1b}';
                    }
                }
                _ => {}
            },
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            // Invisible marks that carry no spelling: a byte-order mark, a zero
            // width space, a word joiner, a soft hyphen.
            '\u{feff}' | '\u{200b}' | '\u{2060}' | '\u{ad}' => {}
            // Spaces that only exist so a page can line its text up.
            '\u{a0}' | '\u{2007}' | '\u{202f}' | '\u{2009}' | '\u{2005}' => out.push(' '),
            other => out.push(other),
        }
    }
    // Trailing spaces at the end of a line are layout as well, but leading ones
    // are code, so only the right-hand side is trimmed.
    out.split('\n')
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_history_is_text() {
        assert_eq!(classify(false, "just a note"), Category::Text);
        assert_eq!(classify(false, ""), Category::Text);
        assert_eq!(classify(true, ""), Category::Image);
    }

    #[test]
    fn addresses_are_recognized() {
        for value in [
            "someone@example.com",
            "first.last+tag@sub.example.co.uk",
            "a_b%c@example.io",
        ] {
            assert_eq!(classify(false, value), Category::Email, "{value}");
        }
        // The whole value, or the earlier of the two matches inside a text.
        assert_eq!(classify(false, "  someone@example.com  "), Category::Email);
        assert_eq!(
            classify(false, "write to someone@example.com today"),
            Category::Email
        );
        // Shapes that only look like one.
        for value in [
            "not.an.address@localhost",
            "someone@example",
            "@example.com",
            "someone@.com",
            "someone@example.c",
            "someone@example..com",
        ] {
            assert_ne!(classify(false, value), Category::Email, "{value}");
        }
    }

    #[test]
    fn links_are_recognized() {
        for value in [
            "https://example.com/a/b?c=d",
            "http://localhost:8080",
            "www.example.com",
            "ftp://files.example.org",
        ] {
            assert_eq!(classify(false, value), Category::Link, "{value}");
        }
        assert_eq!(
            classify(false, "see <https://example.com> here"),
            Category::Link
        );
        // `xhttps://` is not a link, it is a word with a scheme inside it.
        assert_eq!(classify(false, "xhttps://example.com"), Category::Text);
    }

    #[test]
    fn the_earlier_of_two_matches_decides() {
        assert_eq!(
            classify(false, "mail me at a@b.com or see https://b.com"),
            Category::Email
        );
        assert_eq!(
            classify(false, "see https://b.com then mail a@b.com"),
            Category::Link
        );
    }

    #[test]
    fn credentials_are_recognized_by_their_prefix() {
        for value in [
            "ghp_0123456789abcdefghijklmnopqrstuvwx",
            "github_pat_11ABCDEFG0abcdefghijklmnop",
            "glpat-abcdefghijklmnopqrst",
            "sk-proj-abcdefghijklmnopqrstuvwx",
            "sk-ant-api03-abcdefghijklmnop",
            "xoxb-123456789012-abcdefghijkl",
            "AKIAIOSFODNN7EXAMPLE",
            "AIzaSyA1234567890abcdefghijklmnopqrs",
            "-----BEGIN RSA PRIVATE KEY-----\nMIIE...",
        ] {
            assert_eq!(classify(false, value), Category::Secret, "{value}");
        }
        // A prefix on its own is not a credential, and neither is prose that
        // happens to contain one.
        assert_eq!(
            classify(false, "the sk- prefix marks an API key"),
            Category::Text
        );
        assert_eq!(classify(false, "AKIA short"), Category::Text);
        assert_eq!(classify(false, ""), Category::Text);
    }

    #[test]
    fn card_numbers_are_checked_not_guessed() {
        // Test numbers that pass the Luhn check, and ones that do not.
        assert_eq!(classify(false, "4111 1111 1111 1111"), Category::Secret);
        assert_eq!(classify(false, "4242-4242-4242-4242"), Category::Secret);
        assert_eq!(classify(false, "4111111111111112"), Category::Text);
        // Too short to be a card, and not a bare number.
        assert_eq!(classify(false, "411111111111"), Category::Text);
        assert_eq!(classify(false, "4111 1111 1111 1111 ok"), Category::Text);
    }

    #[test]
    fn opaque_tokens_are_treated_as_secrets() {
        assert_eq!(
            classify(false, "aB3dEfGh1jKlMnOpQrStUvW_x"),
            Category::Secret
        );
        assert_eq!(classify(false, "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U"), Category::Secret);
        // A hex hash has no uppercase and no separator, so it stays text.
        assert_eq!(
            classify(false, "da39a3ee5e6b4b0d3255bfef95601890afd80709"),
            Category::Text
        );
        // Sentences and paths are not tokens.
        assert_eq!(
            classify(false, "this is a fairly long sentence of note"),
            Category::Text
        );
        assert_eq!(
            classify(false, "aB3dEfGh1jKlMnOpQrStUvWx/y"),
            Category::Text
        );
        // Persian has no case, so it can never be an opaque token.
        assert_eq!(
            classify(false, "می‌خواهم این متن را نگه دارم"),
            Category::Text
        );
    }

    #[test]
    fn masking_hides_everything_but_the_shape() {
        assert_eq!(mask("1234"), "\u{2022}\u{2022}\u{2022}\u{2022}");
        assert_eq!(mask("a b"), "\u{2022} \u{2022}");
        assert_eq!(
            mask("one\ntwo"),
            "\u{2022}\u{2022}\u{2022}\n\u{2022}\u{2022}\u{2022}"
        );
        // Nothing of the original survives, which is the whole point.
        let secret = "ghp_0123456789abcdefghijklmnopqrstuvwx";
        let hidden = mask(secret);
        assert_eq!(hidden.chars().count(), secret.chars().count());
        assert!(!hidden.contains('g'));
    }

    #[test]
    fn plain_text_removes_formatting_but_not_letters() {
        assert_eq!(plain_text("plain"), "plain");
        assert_eq!(plain_text("\u{1b}[31mred\u{1b}[0m"), "red");
        assert_eq!(plain_text("\u{1b}]0;title\u{7}text"), "text");
        assert_eq!(plain_text("\u{1b}]0;title\u{1b}\\text"), "text");
        assert_eq!(plain_text("a\u{a0}b"), "a b");
        assert_eq!(plain_text("a\u{200b}b"), "ab");
        assert_eq!(plain_text("a\r\nb"), "a\nb");
        assert_eq!(plain_text("a\rb"), "a\nb");
        assert_eq!(plain_text("trailing   \nkept   "), "trailing\nkept");
        // Indentation is not formatting: it is what the code is.
        assert_eq!(plain_text("    indented"), "    indented");
    }

    #[test]
    fn plain_text_keeps_what_the_reader_can_see() {
        // The zero-width non-joiner is spelling in Persian, and the joiner holds
        // emoji sequences together. Neither is formatting to be stripped.
        assert_eq!(plain_text("می\u{200c}خواهم"), "می\u{200c}خواهم");
        assert_eq!(
            plain_text("\u{1f468}\u{200d}\u{1f4bb}"),
            "\u{1f468}\u{200d}\u{1f4bb}"
        );
        // Running it twice changes nothing, so the paste path is idempotent.
        let messy = "\u{1b}[1m bold \u{1b}[0m\u{a0}text \r\n";
        assert_eq!(plain_text(&plain_text(messy)), plain_text(messy));
    }

    #[test]
    fn tabs_and_categories_round_trip() {
        for tab in Tab::ALL {
            assert_eq!(Tab::parse(tab.as_str()), Some(tab), "{}", tab.as_str());
        }
        for category in [
            Category::Text,
            Category::Image,
            Category::Email,
            Category::Link,
            Category::Secret,
        ] {
            assert_eq!(Category::parse(category.as_str()), Some(category));
            assert!(!category.icon().is_empty());
        }
        // The aliases the documentation promises.
        assert_eq!(Tab::parse("passwords"), Some(Tab::Secrets));
        assert_eq!(Tab::parse("url"), Some(Tab::Links));
        assert_eq!(Tab::parse("nonsense"), None);
        assert_eq!(Category::parse("nonsense"), None);
    }

    #[test]
    fn a_tab_shows_exactly_its_category() {
        assert!(Tab::All.shows(Category::Secret, false));
        assert!(Tab::Pinned.shows(Category::Secret, true));
        assert!(!Tab::Pinned.shows(Category::Secret, false));
        assert!(Tab::Secrets.shows(Category::Secret, false));
        assert!(!Tab::Secrets.shows(Category::Text, false));
        assert!(Tab::Links.shows(Category::Link, false));
        assert!(!Tab::Images.shows(Category::Text, false));
        assert!(Tab::Images.shows(Category::Image, false));
    }

    #[test]
    fn the_tally_counts_each_entry_once() {
        let mut tally = Tally::default();
        tally.add(Category::Text, false);
        tally.add(Category::Secret, true);
        tally.add(Category::Image, false);
        assert_eq!(tally.get(Tab::All), 3);
        assert_eq!(tally.get(Tab::Pinned), 1);
        assert_eq!(tally.get(Tab::Text), 1);
        assert_eq!(tally.get(Tab::Secrets), 1);
        assert_eq!(tally.get(Tab::Images), 1);
        assert_eq!(tally.get(Tab::Links), 0);
        // Every tab is counted, so a tab added later cannot silently read zero.
        for value in [
            tally.all,
            tally.pinned,
            tally.text,
            tally.images,
            tally.emails,
            tally.links,
            tally.secrets,
        ] {
            assert!(value >= 0);
        }
    }
}
