use cosmic_text::{Attrs, Family, Stretch};
pub use cosmic_text::{Style, Weight};
use std::borrow::Cow;

/// Font attributes of a label.
pub fn label_attrs(text: &str, flo: &FontAndLayoutOptions) -> Attrs<'static> {
    // TODO: a mixed Latin and Greek label switches its Latin part too.
    let attrs = if flo.with_label(text).greek {
        Attrs::new()
            .family(Family::Name("Noto Sans"))
            .stretch(if flo.narrow {
                Stretch::Condensed
            } else {
                Stretch::Normal
            })
    } else {
        Attrs::new().family(Family::Name(if flo.narrow {
            "PT Sans Narrow"
        } else {
            "PT Sans"
        }))
    };

    attrs
        .weight(flo.weight)
        .style(flo.style)
        .letter_spacing((flo.letter_spacing / flo.size.max(0.0001)) as f32)
}

/// Label text as drawn.
pub fn label_text<'a>(text: &'a str, flo: &FontAndLayoutOptions) -> Cow<'a, str> {
    if flo.uppercase {
        Cow::Owned(uppercase_label(text))
    } else {
        Cow::Borrowed(text)
    }
}

/// Identifies a label's shaping: its text and the options [`label_attrs`], [`label_text`] and
/// the metrics read. `max_width` is left out, so only unwrapped labels may share keys.
#[derive(PartialEq, Eq, Hash)]
pub struct ShapeKey {
    text: String,
    size: u64,
    letter_spacing: u64,
    narrow: bool,
    uppercase: bool,
    greek: bool,
    style: Style,
    weight: Weight,
}

impl FontAndLayoutOptions {
    /// These options with [`Self::greek`] set if `text` as drawn needs it. Uppercasing
    /// counts: PT Sans has π and µ but not Π and Μ.
    pub fn with_label(self, text: &str) -> Self {
        Self {
            greek: self.greek || label_text(text, &self).chars().any(needs_greek_font),
            ..self
        }
    }
}

impl ShapeKey {
    pub fn new(text: &str, flo: &FontAndLayoutOptions) -> Self {
        Self {
            text: text.to_owned(),
            size: flo.size.to_bits(),
            letter_spacing: flo.letter_spacing.to_bits(),
            narrow: flo.narrow,
            uppercase: flo.uppercase,
            greek: flo.greek,
            style: flo.style,
            weight: flo.weight,
        }
    }
}

#[derive(Copy, Clone, Debug)]
pub struct FontAndLayoutOptions {
    pub letter_spacing: f64,
    pub max_width: f64,
    pub narrow: bool,
    pub size: f64,
    pub style: Style,
    pub uppercase: bool,
    pub weight: Weight,
    /// Set in Noto Sans, not PT Sans. PT Sans has no Greek alphabet but does have π and Δ
    /// as symbols, so a Greek label would mix those with a fallback's letters. Set for a
    /// whole label, so that the pieces it is drawn in agree.
    pub greek: bool,
}

const fn is_greek(c: char) -> bool {
    matches!(c, '\u{0370}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}')
}

/// A Greek letter PT Sans lacks; it has Δ, Ω, μ and π as symbols.
fn needs_greek_font(c: char) -> bool {
    is_greek(c) && c.is_alphabetic() && !matches!(c, 'Δ' | 'Ω' | 'μ' | 'π')
}

/// Lowercase base of a Greek vowel with tonos, or `None`.
const fn tonos_base(c: char) -> Option<char> {
    Some(match c {
        'ά' | 'Ά' => 'α',
        'έ' | 'Έ' => 'ε',
        'ή' | 'Ή' => 'η',
        'ί' | 'Ί' => 'ι',
        'ό' | 'Ό' => 'ο',
        'ύ' | 'Ύ' => 'υ',
        'ώ' | 'Ώ' => 'ω',
        _ => return None,
    })
}

/// Uppercase `text` for display, leaving Georgian untouched and setting Greek without
/// tonos.
///
/// Georgian is a unicameral script: `str::to_uppercase` maps Mkhedruli
/// (U+10D0–U+10FF) to Mtavruli (Georgian Extended, U+1C90–U+1CBF), a titling
/// style our bundled fonts don't cover — so the result renders as tofu. Since
/// uppercasing Georgian is typographically wrong anyway, keep those letters as
/// is and uppercase everything else normally.
// TODO: polytonic letters (U+1F00–U+1FFF) and NFD marks other than one U+0301 keep
// their accents.
pub fn uppercase_label(text: &str) -> String {
    let mut out = String::with_capacity(text.len());

    // The previous Greek letter, lowercase and unaccented, and whether it bore a tonos.
    let mut prev: Option<(char, bool)> = None;

    for c in text.chars() {
        if ('\u{10D0}'..='\u{10FF}').contains(&c) {
            out.push(c);
            prev = None;
            continue;
        }

        if c == '\u{0301}'
            && let Some((_, accented)) = prev.as_mut()
        {
            *accented = true;
            continue;
        }

        let (base, accented) = match (tonos_base(c), c) {
            (Some(base), _) => (base, true),
            // Dialytika and tonos: Rust uppercases these to a letter with both marks.
            (None, 'ΐ') => ('ϊ', false),
            (None, 'ΰ') => ('ϋ', false),
            (None, _) => (c, false),
        };

        let lower = base.to_lowercase().next().unwrap_or(base);

        // A tonos keeping two vowels apart becomes a dialytika in caps: Κάιρο → ΚΑΪΡΟ.
        let base = match (prev, lower) {
            (Some(('α' | 'ε' | 'ο' | 'υ', true)), 'ι') => 'ϊ',
            (Some(('α' | 'ε' | 'η' | 'ο', true)), 'υ') => 'ϋ',
            _ => base,
        };

        out.extend(base.to_uppercase());

        prev = is_greek(c).then_some((lower, accented));
    }

    out
}

impl Default for FontAndLayoutOptions {
    fn default() -> Self {
        Self {
            letter_spacing: 0.0,
            max_width: 100.0,
            narrow: false,
            size: 12.0,
            style: Style::Normal,
            uppercase: false,
            weight: Weight::NORMAL,
            greek: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greek_caps_drop_tonos() {
        assert_eq!(uppercase_label("Δερμάτι"), "ΔΕΡΜΑΤΙ");
        assert_eq!(uppercase_label("Ευρώπη"), "ΕΥΡΩΠΗ");
        assert_eq!(uppercase_label("Ταΰγετος"), "ΤΑΫΓΕΤΟΣ");
        assert_eq!(uppercase_label("Αθη\u{0301}να"), "ΑΘΗΝΑ");
    }

    #[test]
    fn greek_caps_keep_hiatus() {
        assert_eq!(uppercase_label("Κάιρο"), "ΚΑΪΡΟ");
        assert_eq!(uppercase_label("ρολόι"), "ΡΟΛΟΪ");
        assert_eq!(uppercase_label("Κα\u{0301}ιρο"), "ΚΑΪΡΟ");
        assert_eq!(uppercase_label("Παλαιά"), "ΠΑΛΑΙΑ");
    }

    #[test]
    fn non_greek_caps() {
        assert_eq!(uppercase_label("Cafe\u{0301}"), "CAFE\u{0301}");
        assert_eq!(uppercase_label("Žilina"), "ŽILINA");
        assert_eq!(uppercase_label("თბილისი"), "თბილისი");
    }

    #[test]
    fn greek_font_only_for_greek_letters() {
        let flo = FontAndLayoutOptions::default();
        let caps = FontAndLayoutOptions {
            uppercase: true,
            ..flo
        };

        assert!(flo.with_label("Δερμάτι").greek);
        assert!(!flo.with_label("Bod Δ 3π;").greek);
        assert!(!flo.with_label("a\u{037E}").greek);
        assert!(caps.with_label("Lake π").greek);
    }
}
