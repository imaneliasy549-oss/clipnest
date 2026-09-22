//! Finding an entry in the history.
//!
//! Why this is here rather than in SQL: the text people search for and the text
//! that was stored are frequently not written with the same code points. Persian
//! is typed with `ی` (U+06CC) or `ي` (U+064A), `ک` (U+06A9) or `ك` (U+0643),
//! with or without the short vowels, and often with a zero-width non-joiner where
//! a space would be. `LIKE` compares code points, so `کتاب` does not find `كتاب`
//! - and the search that fails is the one a user assumes is working.
//!
//! So matching happens on a folded copy of both sides, in one place, with no
//! database column and no migration: the fold is cheap enough to run over the
//! window of candidates `Store::search` hands it. Everything in this file is a
//! pure function over strings, which is why it can be tested completely.

/// The lowest score a literal match can have, and the highest a scattered one can
/// reach (see `FUZZY_FLOOR` plus its two bounded terms, which add up to less).
///
/// The two kinds live in disjoint bands on purpose. That is the one property the
/// ordering rests on: without it, the penalty for a match buried in a long entry
/// could push a real match below a guess.
pub const LITERAL_FLOOR: i32 = 500;
/// Where scattered matches start. They reach at most 400, never `LITERAL_FLOOR`.
pub const FUZZY_FLOOR: i32 = 100;
/// How much of a match's length is worth counting; long needles are all equally
/// specific, and letting this grow without a ceiling would break the bands.
const COUNTED_CHARS: usize = 40;

/// How much a match is worth. Higher is better; `None` is "no match at all".
///
/// The numbers are arbitrary; their *order* is not. A literal substring beats a
/// scattered one, and among matches of the same kind an earlier one beats a later
/// one. Those are what make the list feel predictable, and they are the
/// properties the tests pin down rather than the exact arithmetic.
pub fn score(haystack: &str, needle: &str) -> Option<i32> {
    let hay = normalize(haystack);
    let needle = normalize(needle);
    if needle.is_empty() {
        return None;
    }
    let hay_chars: Vec<char> = hay.chars().collect();
    let needle_chars: Vec<char> = needle.chars().collect();
    let counted = needle_chars.len().min(COUNTED_CHARS) as i32;

    if let Some(start) = find(&hay_chars, &needle_chars) {
        // A whole word is what was meant far more often than the middle of one
        // (`mid` should not rank `admin` above `mid`), and being buried deep in a
        // long entry costs something, but can never cost the band.
        // A space for "the start of the entry", which is never alphanumeric.
        let boundary = if start == 0 {
            ' '
        } else {
            hay_chars[start - 1]
        };
        let word_bonus = if !boundary.is_alphanumeric() { 40 } else { 0 };
        // Four terms, each bounded and each added rather than subtracted, so the
        // result cannot leave the band no matter what the entry looks like.
        let quality = (counted * 5).min(200);
        let near_the_start = 200 - (start as i32).min(200);
        let not_buried = 60 - ((hay_chars.len() / 8) as i32).min(60);
        return Some(LITERAL_FLOOR + quality + word_bonus + near_the_start + not_buried);
    }

    // Not a substring: everything typed may still be there in order, scattered.
    // This is what turns a half-remembered phrase into a hit.
    let mut position = 0usize;
    let mut gaps = 0usize;
    let mut touches = false;
    for wanted in &needle_chars {
        match hay_chars[position..].iter().position(|ch| ch == wanted) {
            Some(offset) => {
                gaps += offset;
                position += offset + 1;
                // Two matched characters next to each other: almost every real
                // hit has at least one such pair, and almost every false one has
                // none.
                touches |= offset == 0 && position > 1;
            }
            None => return None,
        }
    }
    if !touches {
        return None;
    }
    let quality = (counted * 5).min(150);
    let drag = (gaps as i32).min(120) + ((hay_chars.len() / 16) as i32).min(30);
    Some(FUZZY_FLOOR + quality + (150 - drag))
}

/// The score for a match that is known to be there but lies outside the text we
/// have.
///
/// `Store::search` gets one set of rows from the database's own `LIKE`, which
/// sees the whole entry, and another from the preview. A literal match past the
/// preview cannot be scored by position - there is nothing to look at - but it is
/// still a literal match, so it keeps its band and stays above every scattered
/// one.
pub fn hidden_literal_score(needle: &str) -> i32 {
    LITERAL_FLOOR + (normalize(needle).chars().count().min(COUNTED_CHARS) as i32 * 5)
}

/// The characters of `text` that a match covers, as ranges of char indices.
///
/// Char indices rather than byte offsets because `markup` walks chars, and
/// because a byte offset into a Persian sentence is a number nobody can check by
/// looking at it.
pub fn highlight_ranges(text: &str, needle: &str) -> Vec<(usize, usize)> {
    let (folded, map) = normalize_mapped(text);
    let folded_needle = normalize(needle);
    if folded_needle.is_empty() || folded.is_empty() {
        return Vec::new();
    }
    let hay: Vec<char> = folded.chars().collect();
    let wanted: Vec<char> = folded_needle.chars().collect();

    let positions: Vec<usize> = match find(&hay, &wanted) {
        Some(start) => (start..start + wanted.len()).collect(),
        None => subsequence_positions(&hay, &wanted),
    };
    if positions.is_empty() {
        return Vec::new();
    }
    // Back from folded indices to the original ones: the folded copy has no
    // harakat and no non-joiners in it, so the two index spaces drift apart.
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for position in positions {
        let Some(&original) = map.get(position) else {
            continue;
        };
        // Adjacent characters belong to the same run, so a word is highlighted
        // as a word instead of as a row of one-character spans.
        match ranges.last_mut() {
            Some((_, end)) if *end == original => *end = original + 1,
            _ => ranges.push((original, original + 1)),
        }
    }
    ranges
}

/// `text` with the matched ranges made bold, as Pango markup.
///
/// Bold rather than a colour: the panel takes its colours from the user's theme,
/// and a hard-coded highlight would be unreadable in half of them. The text is
/// escaped first, so a copied `<b>` is a copied `<b>` and not markup.
pub fn markup(text: &str, ranges: &[(usize, usize)]) -> String {
    if ranges.is_empty() {
        return escape(text);
    }
    let mut out = String::with_capacity(text.len() + 16);
    let mut open = false;
    for (index, character) in text.chars().enumerate() {
        let starts = ranges.iter().any(|(start, _)| *start == index);
        let ends = ranges.iter().any(|(_, end)| *end == index);
        if ends && open {
            out.push_str("</b>");
            open = false;
        }
        if starts && !open {
            out.push_str("<b>");
            open = true;
        }
        push_escaped(&mut out, character);
    }
    if open {
        out.push_str("</b>");
    }
    out
}

/// The comparison form of a string.
///
/// Latin letters are folded to lower case; Persian and Arabic are folded onto
/// one spelling each; the marks that carry pronunciation but not meaning are
/// dropped; digits are folded to ASCII. Whitespace collapses to single spaces so
/// that a line break in a copied paragraph does not break a search for two words
/// that were next to each other on screen.
pub fn normalize(text: &str) -> String {
    normalize_mapped(text).0
}

/// `normalize`, and for every character of the result the index it had in the
/// input. The two are built together because the second is only correct if it is
/// produced by the same pass as the first.
fn normalize_mapped(text: &str) -> (String, Vec<usize>) {
    let mut folded = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len());
    let mut last_was_space = false;
    for (index, character) in text.chars().enumerate() {
        let Some(character) = fold(character) else {
            continue;
        };
        for produced in character.to_lowercase() {
            if produced.is_whitespace() {
                // Leading spaces are dropped by the same rule: a trailing space
                // would otherwise be part of every comparison.
                if folded.is_empty() || last_was_space {
                    continue;
                }
                last_was_space = true;
                folded.push(' ');
                map.push(index);
                continue;
            }
            last_was_space = false;
            folded.push(produced);
            map.push(index);
        }
    }
    while folded.ends_with(' ') {
        folded.pop();
        map.pop();
    }
    (folded, map)
}

/// One character in its comparison form, or `None` when it is dropped.
fn fold(character: char) -> Option<char> {
    Some(match character {
        // The alef family, which is written five ways and means one thing.
        '\u{0622}' | '\u{0623}' | '\u{0625}' | '\u{0671}' => '\u{0627}',
        // Persian yeh vs Arabic yeh vs alef maksura.
        '\u{064A}' | '\u{0649}' => '\u{06CC}',
        // Persian kaf vs Arabic kaf.
        '\u{0643}' => '\u{06A9}',
        // Teh marbuta, which Persian writes as a heh.
        '\u{0629}' => '\u{0647}',
        // Hamza carriers fold onto their base letter.
        '\u{0624}' => '\u{0648}',
        '\u{0626}' => '\u{06CC}',
        // Arabic-Indic and Eastern Arabic-Indic digits.
        '\u{0660}'..='\u{0669}' => (b'0' + (character as u32 - 0x0660) as u8) as char,
        '\u{06F0}'..='\u{06F9}' => (b'0' + (character as u32 - 0x06F0) as u8) as char,
        // Harakat, superscript alef, and the kashida that only stretches a word.
        '\u{064B}'..='\u{0652}' | '\u{0653}'..='\u{0655}' | '\u{0670}' | '\u{0640}' => return None,
        // Zero-width characters: a non-joiner in the middle of a word, a
        // zero-width space where a space was meant, a byte order mark.
        '\u{200B}'..='\u{200D}' | '\u{FEFF}' => return None,
        other => other,
    })
}

/// Where `needle` first occurs in `hay`, if it does.
fn find(hay: &[char], needle: &[char]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).find(|start| hay[*start..*start + needle.len()] == *needle)
}

/// The positions of the characters of `needle` inside `hay`, in order, with as
/// little skipping as possible between them.
///
/// Empty unless at least one pair of the characters found is adjacent, which is
/// the same rule `score` applies to a scattered match - the two have to agree or
/// the panel would bold a match the search had already rejected.
fn subsequence_positions(hay: &[char], needle: &[char]) -> Vec<usize> {
    let mut positions = Vec::with_capacity(needle.len());
    let mut cursor = 0usize;
    for wanted in needle {
        let Some(offset) = hay[cursor..].iter().position(|ch| ch == wanted) else {
            return Vec::new();
        };
        cursor += offset;
        positions.push(cursor);
        cursor += 1;
    }
    let touches = positions.windows(2).any(|pair| pair[1] == pair[0] + 1);
    if !touches {
        return Vec::new();
    }
    positions
}

/// The five characters XML and Pango markup reserve.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        push_escaped(&mut out, character);
    }
    out
}

fn push_escaped(out: &mut String, character: char) {
    match character {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&apos;"),
        other => out.push(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_persian_spellings_of_a_letter_are_one_letter() {
        // The whole reason this module exists: the same word typed on two
        // keyboards, or pasted from a document written with an Arabic layout.
        assert_eq!(normalize("کتاب"), normalize("كتاب"));
        assert_eq!(normalize("ایران"), normalize("ايران"));
        assert_eq!(normalize("مى‌رود"), normalize("میرود"));
        assert!(score("کتاب من", "كتاب").is_some());
        assert!(score("سلام دنيا", "دنیا").is_some());
    }

    #[test]
    fn marks_that_carry_no_meaning_are_dropped() {
        assert_eq!(normalize("کِتَاب"), normalize("کتاب"));
        assert_eq!(normalize("مُحَمَّد"), normalize("محمد"));
        assert_eq!(normalize("کـتاب"), normalize("کتاب"));
        assert_eq!(normalize("مي‌روم"), normalize("ميروم"));
        // A zero-width space where a space was meant is not a difference.
        assert_eq!(normalize("دو\u{200b}کلمه"), normalize("دوکلمه"));
    }

    #[test]
    fn digits_are_folded_to_ascii() {
        assert_eq!(normalize("۱۲۳"), "123");
        assert_eq!(normalize("١٢٣"), "123");
        assert!(score("شمارهٔ ۱۲۳", "123").is_some());
    }

    #[test]
    fn whitespace_and_case_are_folded() {
        assert_eq!(normalize("Hello   World"), "hello world");
        assert_eq!(normalize("  padded  "), "padded");
        assert_eq!(normalize("line\nbreak"), "line break");
        // A paragraph copied with a hard wrap still matches what was read on
        // screen: the fold happens on both sides of the comparison.
        assert!(score("تاب\nپ", "تاب پ").is_some());
    }

    #[test]
    fn a_literal_match_beats_a_scattered_one() {
        let literal = score("clipboard history for GNOME", "clipboard").unwrap();
        // A scattered needle, but one that has a pair of adjacent characters -
        // see `a_scattered_match_needs_one_adjacent_pair` for why that matters.
        let scattered = score("clipboard history for GNOME", "cl hgn").unwrap();
        assert!(
            literal > scattered,
            "a substring ({literal}) must outrank a subsequence ({scattered})"
        );
    }

    #[test]
    fn the_two_kinds_of_match_never_swap_places() {
        // The worst literal match there can be: buried at the end of a long entry.
        let worst_literal = score(&format!("{}tail", "x".repeat(900)), "tail").unwrap();
        assert!(
            worst_literal >= LITERAL_FLOOR,
            "{worst_literal} fell out of its band"
        );
        // Scattered matches, tight and very loose, plus the empty-ish edge: none
        // of them may reach the literal band, in any entry.
        for (hay, needle) in [
            ("ta i l", "tail"),
            ("ta i l in a sentence much longer than the needle", "tail"),
            ("cl ip board", "clip"),
            ("cl ip and cl op and cl ap", "clip"),
        ] {
            let scattered = score(hay, needle).unwrap();
            assert!(
                scattered < LITERAL_FLOOR,
                "{hay:?}: scattered {scattered} reached the literal band"
            );
        }
        // A literal match known to be outside the preview keeps the literal band:
        // above every guess, below a match whose position we could see.
        let hidden = hidden_literal_score("tail");
        assert!(hidden >= LITERAL_FLOOR);
        assert!(hidden < score("tail here", "tail").unwrap());
        assert!(hidden > score("ta i l", "tail").unwrap());
    }

    #[test]
    fn a_scattered_match_needs_one_adjacent_pair() {
        // The rule that keeps the list readable. Without it, typing `کتاب`
        // matched `کارت گرافیک … بنچمارک`: every letter was in there somewhere,
        // in order, and none of them together. Found by running it on a real
        // history, which is the only way this kind of noise shows up.
        assert_eq!(score("کارت گرافیک انویدیا بنچمارک", "کتاب"), None);
        assert_eq!(score("book title", "kt"), None);
        // A pair that really is together passes: `cl` in "clipboard".
        assert!(score("clipboard history", "clh").is_some());
        // And a needle of a single character has no pair to ask for.
        assert!(score("clipboard", "c").is_some());
        // Highlighting follows the same rule, or the panel would bold a match
        // the search had already thrown away.
        assert!(highlight_ranges("کارت گرافیک انویدیا بنچمارک", "کتاب").is_empty());
        assert!(!highlight_ranges("clipboard history", "clh").is_empty());
    }

    #[test]
    fn an_earlier_and_shorter_match_ranks_higher() {
        let early = score("history first, then history again", "history").unwrap();
        let late = score(
            "a long entry about nothing in particular, history",
            "history",
        )
        .unwrap();
        assert!(early > late, "the earlier match should win");
    }

    #[test]
    fn a_whole_word_beats_the_middle_of_one() {
        let word = score("run mid now", "mid").unwrap();
        // The same three letters, starting even earlier, but inside a word.
        let inside = score("amidst", "mid").unwrap();
        assert!(
            word > inside,
            "a word boundary should be worth something: {word} vs {inside}"
        );
    }

    #[test]
    fn nothing_to_find_is_not_a_match() {
        assert_eq!(score("hello", "xyz"), None);
        assert_eq!(score("hello", ""), None);
        assert_eq!(score("", "hello"), None);
        assert!(score("سلام", "خداحافظ").is_none());
    }

    #[test]
    fn highlight_ranges_point_at_the_original_text() {
        let text = "سلام دنیا و کتاب";
        let ranges = highlight_ranges(text, "دنیا");
        assert_eq!(ranges, vec![(5, 9)]);
        // Char indices, not byte offsets: the same range is what a person would
        // count by looking at the sentence.
        let chars: Vec<char> = text.chars().collect();
        let matched: String = chars[ranges[0].0..ranges[0].1].iter().collect();
        assert_eq!(matched, "دنیا");
    }
    #[test]
    fn highlight_ranges_survive_the_folding() {
        // The searched word is written without the marks the stored one has, so
        // the indices in the folded copy are not the ones in the original: the
        // ranges have to be mapped back, and the marks in between end up outside
        // them (which is why the result is several ranges and not one).
        let text = "کِتَاب من";
        let chars: Vec<char> = text.chars().collect();
        let matched: String = highlight_ranges(text, "کتاب")
            .into_iter()
            .flat_map(|(start, end)| chars[start..end].to_vec())
            .collect();
        assert!(
            matched.starts_with('ک'),
            "{matched:?} should start at the word"
        );
        assert!(matched.ends_with('ب'), "{matched:?} should end at the word");
        // And nothing beyond the word, which is what a bad mapping would show.
        assert!(!matched.contains('م'), "{matched:?} reached past the word");
    }
    #[test]
    fn highlight_ranges_join_adjacent_characters() {
        // A fuzzy match on every character of a word must come out as one range,
        // otherwise the panel would wrap each letter in its own bold span.
        let ranges = highlight_ranges("clipboard", "clip");
        assert_eq!(ranges, vec![(0, 4)]);
        // `cl` next to each other, then a `d` far away: the pair is one span and
        // the stray character is another.
        let scattered = highlight_ranges("clipboard", "cld");
        assert_eq!(scattered, vec![(0, 2), (8, 9)]);
    }

    #[test]
    fn no_match_highlights_nothing() {
        assert!(highlight_ranges("سلام", "خداحافظ").is_empty());
        assert!(highlight_ranges("سلام", "").is_empty());
    }

    #[test]
    fn markup_marks_the_match_and_escapes_the_rest() {
        let marked = markup("a <b> & c", &[(0, 1)]);
        assert_eq!(marked, "<b>a</b> &lt;b&gt; &amp; c");
        // The copied markup is text, not markup: no tag was invented.
        assert_eq!(markup("<script>", &[]), "&lt;script&gt;");
    }

    #[test]
    fn markup_is_always_well_formed() {
        // Unbalanced tags make GTK refuse the whole label, which would show an
        // empty row - a search result that looks like a lost entry.
        for ranges in [
            vec![(0, 1)],
            vec![(1, 3), (5, 6)],
            vec![(0, 4), (4, 6)],
            vec![(0, 99)],
            vec![],
        ] {
            let rendered = markup("some text", &ranges);
            let opens = rendered.matches("<b>").count();
            let closes = rendered.matches("</b>").count();
            assert_eq!(opens, closes, "{rendered:?} has unbalanced tags");
        }
    }

    #[test]
    fn a_long_entry_does_not_overflow_the_score() {
        let long = "x".repeat(1_000_000);
        assert!(score(&long, "x").is_some());
        assert!(score(&format!("{long}y"), "y").is_some());
    }
}
