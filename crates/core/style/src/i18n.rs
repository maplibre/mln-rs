// The block tables cover the Basic Multilingual Plane: a character beyond it
// is in none of them.

use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

/// Whether `chr` falls inside any inclusive BMP `(first, last)` range in a
/// sorted, non-overlapping table.
fn in_u16_ranges(chr: char, ranges: &[(u16, u16)]) -> bool {
    let Ok(code) = u16::try_from(u32::from(chr)) else {
        return false;
    };
    let idx = ranges.partition_point(|&(_, last)| last < code);
    ranges.get(idx).is_some_and(|&(first, _)| code >= first)
}

/// The vertical form of each punctuation character, sorted by key.
static VERTICAL_PUNCTUATION: [(u16, u16); 83] = [
    (0x0021, 0xFE15), // ! ︕
    (0x0023, 0xFF03), // # ＃
    (0x0024, 0xFF04), // $ ＄
    (0x0025, 0xFF05), // % ％
    (0x0026, 0xFF06), // & ＆
    (0x0028, 0xFE35), // ( ︵
    (0x0029, 0xFE36), // ) ︶
    (0x002A, 0xFF0A), // * ＊
    (0x002B, 0xFF0B), // + ＋
    (0x002C, 0xFE10), // , ︐
    (0x002D, 0xFE32), // - ︲
    (0x002E, 0x30FB), // . ・
    (0x002F, 0xFF0F), // / ／
    (0x003A, 0xFE13), // : ︓
    (0x003B, 0xFE14), // ; ︔
    (0x003C, 0xFE3F), // < ︿
    (0x003D, 0xFF1D), // = ＝
    (0x003E, 0xFE40), // > ﹀
    (0x003F, 0xFE16), // ? ︖
    (0x0040, 0xFF20), // @ ＠
    (0x005B, 0xFE47), // [ ﹇
    (0x005C, 0xFF3C), // \ ＼
    (0x005D, 0xFE48), // ] ﹈
    (0x005E, 0xFF3E), // ^ ＾
    (0x005F, 0xFE33), // _ ︳
    (0x0060, 0xFF40), // ` ｀
    (0x007B, 0xFE37), // { ︷
    (0x007C, 0x2015), // | ―
    (0x007D, 0xFE38), // } ︸
    (0x007E, 0xFF5E), // ~ ～
    (0x00A2, 0xFFE0), // ¢ ￠
    (0x00A3, 0xFFE1), // £ ￡
    (0x00A5, 0xFFE5), // ¥ ￥
    (0x00A6, 0xFFE4), // ¦ ￤
    (0x00AC, 0xFFE2), // ¬ ￢
    (0x00AF, 0xFFE3), // ¯ ￣
    (0x2013, 0xFE32), // – ︲
    (0x2014, 0xFE31), // — ︱
    (0x2018, 0xFE43), // ‘ ﹃
    (0x2019, 0xFE44), // ’ ﹄
    (0x201C, 0xFE41), // “ ﹁
    (0x201D, 0xFE42), // ” ﹂
    (0x2026, 0xFE19), // … ︙
    (0x2027, 0x30FB), // ‧ ・
    (0x20A9, 0xFFE6), // ₩ ￦
    (0x3001, 0xFE11), // 、 ︑
    (0x3002, 0xFE12), // 。 ︒
    (0x3008, 0xFE3F), // 〈 ︿
    (0x3009, 0xFE40), // 〉 ﹀
    (0x300A, 0xFE3D), // 《 ︽
    (0x300B, 0xFE3E), // 》 ︾
    (0x300C, 0xFE41), // 「 ﹁
    (0x300D, 0xFE42), // 」 ﹂
    (0x300E, 0xFE43), // 『 ﹃
    (0x300F, 0xFE44), // 』 ﹄
    (0x3010, 0xFE3B), // 【 ︻
    (0x3011, 0xFE3C), // 】 ︼
    (0x3014, 0xFE39), // 〔 ︹
    (0x3015, 0xFE3A), // 〕 ︺
    (0x3016, 0xFE17), // 〖 ︗
    (0x3017, 0xFE18), // 〗 ︘
    (0xFF01, 0xFE15), // ！ ︕
    (0xFF08, 0xFE35), // （ ︵
    (0xFF09, 0xFE36), // ） ︶
    (0xFF0C, 0xFE10), // ， ︐
    (0xFF0D, 0xFE32), // － ︲
    (0xFF0E, 0x30FB), // ． ・
    (0xFF1A, 0xFE13), // ： ︓
    (0xFF1B, 0xFE14), // ； ︔
    (0xFF1C, 0xFE3F), // ＜ ︿
    (0xFF1E, 0xFE40), // ＞ ﹀
    (0xFF1F, 0xFE16), // ？ ︖
    (0xFF3B, 0xFE47), // ［ ﹇
    (0xFF3D, 0xFE48), // ］ ﹈
    (0xFF3F, 0xFE33), // ＿ ︳
    (0xFF5B, 0xFE37), // ｛ ︷
    (0xFF5C, 0x2015), // ｜ ―
    (0xFF5D, 0xFE38), // ｝ ︸
    (0xFF5F, 0xFE35), // ｟ ︵
    (0xFF60, 0xFE36), // ｠ ︶
    (0xFF61, 0xFE12), // ｡ ︒
    (0xFF62, 0xFE41), // ｢ ﹁
    (0xFF63, 0xFE42), // ｣ ﹂
];

fn vertical_punctuation_get(chr: char) -> Option<char> {
    let code = u16::try_from(u32::from(chr)).ok()?;
    let i = VERTICAL_PUNCTUATION.binary_search_by_key(&code, |&(k, _)| k).ok()?;
    char::from_u32(u32::from(VERTICAL_PUNCTUATION[i].1))
}

fn vertical_punctuation_contains(chr: char) -> bool {
    vertical_punctuation_get(chr).is_some()
}

/// Whether letter spacing applies to `chr` (it doesn't to Arabic).
#[must_use]
pub(crate) fn char_allows_letter_spacing(chr: char) -> bool {
    !is_char_in_complex_shaping_script(chr)
}

/// Returns whether the given string can be displayed with letter-spacing.
/// False for Arabic scripts, where letter-spacing will break ligatures.
#[must_use]
pub fn allows_letter_spacing(string: &[char]) -> bool {
    string.iter().all(|&c| char_allows_letter_spacing(c))
}

static FIXED_WIDTH_RANGES: [(u16, u16); 17] = [
    (0x02EA, 0x02EB), // Bopomofo tone marks
    (0x1100, 0x11FF), // Hangul Jamo
    (0x2E80, 0x2FDF), // CJK Radicals Supplement, Kangxi Radicals
    (0x3000, 0x30FF), // CJK Symbols & Punctuation, Hiragana, Katakana
    (0x3105, 0x312F), // Bopomofo
    (0x3131, 0x318E), // Hangul Compatibility Jamo
    (0x31A0, 0x4DBF), // Bopomofo Extended through CJK Unified Ideographs Ext A
    (0x4E00, 0xA48C), // CJK Unified Ideographs and Yi Syllables
    (0xA490, 0xA4C6), // Yi Radicals
    (0xA960, 0xA97C), // Hangul Jamo Extended-A
    (0xAC00, 0xD7C6), // Hangul Syllables and Hangul Jamo Extended-B
    (0xD7CB, 0xD7FB), // Hangul Jamo Extended-B
    (0xF900, 0xFA6D), // CJK Compatibility Ideographs
    (0xFA70, 0xFAD9), // CJK Compatibility Ideographs
    (0xFE10, 0xFE1F), // Vertical Forms
    (0xFE30, 0xFE4F), // CJK Compatibility Forms
    (0xFF00, 0xFFEF), // Halfwidth and Fullwidth Forms
];

/// Conservative set of characters expected to have relatively fixed sizes
/// and advances.
#[must_use]
pub fn allows_fixed_width_glyph_generation(chr: char) -> bool {
    // Ranges in the BMP alone: glyph PBFs, and so the glyphs generated in
    // their place, cover only the BMP.
    in_u16_ranges(chr, &FIXED_WIDTH_RANGES)
}

/// Returns whether the whole 256-codepoint glyph range that starts at
/// `range_start` can be generated locally. Use this for range-level decisions
/// because some ranges are mixed. Code points past U+FFFF wrap around, and
/// surrogates can't be generated.
#[must_use]
pub fn glyph_range_is_entirely_locally_generated(range_start: u16) -> bool {
    // Some ranges (notably 0xFF00, where Halfwidth/Fullwidth Forms ends at
    // 0xFFEF and the Specials block continues to 0xFFFD) mix locally-rendered
    // and non-local codepoints, so it is not safe to infer the whole range
    // from the first codepoint alone.
    const GLYPHS_PER_RANGE: u16 = 256;
    (0..GLYPHS_PER_RANGE).all(|offset| {
        char::from_u32(u32::from(range_start) + u32::from(offset)).is_some_and(allows_fixed_width_glyph_generation)
    })
}

// The following tables come from Unicode 12.0.0 Blocks.txt and
// VerticalOrientation.txt (`U` / `Tu` upright vs neutral).

static UPRIGHT_RANGES: [(u16, u16); 27] = [
    (0x02EA, 0x02EB),
    (0x1100, 0x11FF),
    (0x1400, 0x167F),
    (0x18B0, 0x18FF),
    (0x2E80, 0x2FDF),
    (0x2FF0, 0x3007),
    (0x3012, 0x3013),
    (0x3020, 0x302F),
    (0x3031, 0x30FB),
    (0x30FD, 0xA4CF),
    (0xA960, 0xA97F),
    (0xAC00, 0xD7FF),
    (0xF900, 0xFAFF),
    (0xFE10, 0xFE1F),
    (0xFE30, 0xFE48),
    (0xFE50, 0xFE57),
    (0xFE5F, 0xFE62),
    (0xFE67, 0xFE6F),
    (0xFF00, 0xFF07),
    (0xFF0A, 0xFF0C),
    (0xFF0E, 0xFF19),
    (0xFF1F, 0xFF3A),
    (0xFF3C, 0xFF3C),
    (0xFF3E, 0xFF3E),
    (0xFF40, 0xFF5A),
    (0xFFE0, 0xFFE2),
    (0xFFE4, 0xFFE7),
];

static NEUTRAL_RANGES: [(u16, u16); 38] = [
    (0x00A7, 0x00A7),
    (0x00A9, 0x00A9),
    (0x00AE, 0x00AE),
    (0x00B1, 0x00B1),
    (0x00BC, 0x00BE),
    (0x00D7, 0x00D7),
    (0x00F7, 0x00F7),
    (0x2016, 0x2016),
    (0x2020, 0x2021),
    (0x2030, 0x2031),
    (0x203B, 0x203C),
    (0x2042, 0x2042),
    (0x2047, 0x2049),
    (0x2051, 0x2051),
    (0x2100, 0x218F),
    (0x221E, 0x221E),
    (0x2234, 0x2235),
    (0x2300, 0x2307),
    (0x230C, 0x231F),
    (0x2324, 0x2328),
    (0x232B, 0x232B),
    (0x237D, 0x239A),
    (0x23BE, 0x23CD),
    (0x23CF, 0x23CF),
    (0x23D1, 0x23DB),
    (0x23E2, 0x24FF),
    (0x25A0, 0x25FF),
    (0x2700, 0x2767),
    (0x2776, 0x2793),
    (0x2B12, 0x2B2F),
    (0x2B50, 0x2B59),
    (0x2BB8, 0x2BEB),
    (0x3000, 0x303F),
    (0x30A0, 0x30FF),
    (0xE000, 0xF8FF),
    (0xFE30, 0xFE6F),
    (0xFF00, 0xFFEF),
    (0xFFFC, 0xFFFD),
];

/// Returns true if the given Unicode codepoint identifies a character with
/// upright orientation.
///
/// A character has upright orientation if it is drawn upright (unrotated)
/// whether the line is oriented horizontally or vertically, even if both
/// adjacent characters can be rotated. For example, a Chinese character is
/// always drawn upright. An uprightly oriented character causes an adjacent
/// “neutral” character to be drawn upright as well.
#[must_use]
pub fn has_upright_vertical_orientation(chr: char) -> bool {
    in_u16_ranges(chr, &UPRIGHT_RANGES)
}

/// Returns true if the given Unicode codepoint identifies a character with
/// neutral orientation.
///
/// A character has neutral orientation if it may be drawn rotated or
/// unrotated when the line is oriented vertically, depending on the
/// orientation of the adjacent characters. For example, along a verticlly
/// oriented line, the vulgar fraction ½ is drawn upright among Chinese
/// characters but rotated among Latin letters. A neutrally oriented character
/// does not influence whether an adjacent character is drawn upright or
/// rotated.
#[must_use]
pub(crate) fn has_neutral_vertical_orientation(chr: char) -> bool {
    in_u16_ranges(chr, &NEUTRAL_RANGES)
}

/// Returns true if the given Unicode codepoint identifies a character with
/// rotated orientation.
///
/// A character has rotated orientation if it is drawn rotated when the line
/// is oriented vertically, even if both adjacent characters are upright. For
/// example, a Latin letter is drawn rotated along a vertical line. A rotated
/// character causes an adjacent “neutral” character to be drawn rotated as
/// well.
#[must_use]
pub(crate) fn has_rotated_vertical_orientation(chr: char) -> bool {
    !(has_upright_vertical_orientation(chr) || has_neutral_vertical_orientation(chr))
}

/// Returns a copy of the given string with punctuation characters replaced
/// with their vertical forms wherever applicable.
///
/// Replaces "horizontal" with "vertical" punctuation in place. Does not
/// re-order or change length of string (`TaggedString::verticalizePunctuation`
/// depends on this behavior). A NUL neighbor counts as no neighbor.
#[must_use]
pub fn verticalize_punctuation_str(input: &[char]) -> Vec<char> {
    // A neighbor allows the replacement unless it is rotated and has no
    // vertical form of its own.
    let allows = |neighbor: Option<&char>| {
        neighbor.is_none_or(|&c| c == '\0' || !has_rotated_vertical_orientation(c) || vertical_punctuation_contains(c))
    };
    let mut out = Vec::with_capacity(input.len());
    for (i, &c) in input.iter().enumerate() {
        let mapped = verticalize_punctuation(c)
            .filter(|_| allows(input.get(i + 1)) && allows(i.checked_sub(1).and_then(|p| input.get(p))))
            .unwrap_or(c);
        out.push(mapped);
    }
    out
}

/// Returns the form of the given character appropriate for vertical text:
/// the character’s specialized vertical form, if it has one.
#[must_use]
pub fn verticalize_punctuation(chr: char) -> Option<char> {
    vertical_punctuation_get(chr)
}

/// Whether `chr` is in a supported script: not one of the common scripts
/// that need complex shaping (Indic, Sinhala, Tibetan, Myanmar, Khmer).
#[must_use]
pub fn char_in_supported_script(chr: char) -> bool {
    // This is a rough heuristic: whether we "can render" a script
    // actually depends on the properties of the font being used
    // and whether differences from the ideal rendering are considered
    // semantically significant.

    // These blocks cover common scripts that require
    // complex text shaping, based on unicode script metadata:
    // http://www.unicode.org/repos/cldr/trunk/common/properties/scriptMetadata.txt
    // where "Web Rank <= 32" "Shaping Required = YES"
    !matches!(chr, '\u{0900}'..='\u{0DFF}' | '\u{0F00}'..='\u{109F}' | '\u{1780}'..='\u{17FF}')
}

/// Whether every character of `input` is in a supported script.
pub fn is_string_in_supported_script(input: &str) -> bool {
    input.chars().all(char_in_supported_script)
}

#[must_use]
pub fn is_char_in_complex_shaping_script(chr: char) -> bool {
    matches!(
        chr,
        '\u{0600}'..='\u{06FF}'
            | '\u{0750}'..='\u{077F}'
            | '\u{08A0}'..='\u{08FF}'
            | '\u{FB50}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFF}'
    )
}

#[must_use]
pub fn is_whitespace(chr: char) -> bool {
    chr == '\u{0020}'
        || chr == '\u{0009}'
        || chr == '\u{000A}'
        || chr == '\u{000B}'
        || chr == '\u{000C}'
        || chr == '\u{000D}'
}

#[must_use]
pub fn is_digit(chr: char) -> bool {
    chr.general_category() == GeneralCategory::DecimalNumber
}

#[must_use]
pub fn is_uppercase(chr: char) -> bool {
    chr.general_category() == GeneralCategory::UppercaseLetter
}

/// `(U_GET_GC_MASK(chr) & (U_GC_P_MASK | U_GC_S_MASK)) != 0`
/// (platform/default).
#[must_use]
pub fn is_punctuation_or_symbol(chr: char) -> bool {
    matches!(chr.general_category_group(), GeneralCategoryGroup::Punctuation | GeneralCategoryGroup::Symbol)
}

/// Whether `chr` has the Unicode `Variation_Selector` property, so it selects
/// a variant of the character before it.
#[must_use]
pub fn is_variation_selector(chr: char) -> bool {
    matches!(chr, '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// Whether `chr` is drawn on its own rather than in a run that the device's
/// fonts shape: a space, dash, slash or parenthesis that a line may break
/// beside, or CJK text, which may break between any two characters or stand
/// upright in vertical text. Such a character loses no shaping drawn one at a
/// time.
#[must_use]
pub fn breaks_or_stands_upright(chr: char) -> bool {
    matches!(
        chr,
        '\n' | ' ' | '&' | '(' | ')' | '+' | '-' | '/' | '\u{AD}' | '\u{B7}'
            | '\u{200B}' | '\u{2010}' | '\u{2013}' | '\u{2027}'
            // CJK radicals through CJK Unified Ideographs, Yi, CJK
            // Compatibility Ideographs, Vertical Forms, CJK Compatibility
            // Forms, and Halfwidth and Fullwidth Forms.
            | '\u{2E80}'..='\u{A4CF}' | '\u{F900}'..='\u{FAFF}' | '\u{FE10}'..='\u{FE1F}'
            | '\u{FE30}'..='\u{FE4F}' | '\u{FF00}'..='\u{FFEF}'
    ) || has_upright_vertical_orientation(chr)
}

/// Whether `chr` belongs with the character before it, so that the font
/// that draws that one draws it too: a mark, or a joiner or non-joiner.
#[must_use]
pub fn extends_previous(chr: char) -> bool {
    chr.general_category_group() == GeneralCategoryGroup::Mark || matches!(chr, '\u{200C}' | '\u{200D}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertical_punctuation_maps_through_a_sorted_table() {
        assert!(VERTICAL_PUNCTUATION.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(verticalize_punctuation('('), Some('\u{FE35}'));
        assert_eq!(verticalize_punctuation('\u{FF63}'), Some('\u{FE42}'));
        assert_eq!(verticalize_punctuation('a'), None);
    }

    #[test]
    fn general_categories_cover_every_plane() {
        assert!(is_digit('7'));
        assert!(is_digit('٣'));
        assert!(!is_digit('A'));
        assert!(is_uppercase('A'));
        assert!(is_uppercase('М'));
        assert!(!is_uppercase('a'));
        assert!(is_punctuation_or_symbol('-'));
        assert!(is_punctuation_or_symbol('$'));
        assert!(!is_punctuation_or_symbol('a'));
        assert!(!is_punctuation_or_symbol('\u{FFFF}'));
        // Characters beyond the BMP have categories too.
        assert!(is_digit('\u{1D7CE}')); // MATHEMATICAL BOLD DIGIT ZERO
        assert!(is_uppercase('\u{10400}')); // DESERET CAPITAL LETTER LONG I
        assert!(is_punctuation_or_symbol('\u{1F600}'));
    }

    #[test]
    fn verticalizes_punctuation_between_upright_neighbors() {
        let s = |s: &str| s.chars().collect::<Vec<char>>();
        assert_eq!(verticalize_punctuation_str(&s("中(中)")), s("中\u{FE35}中\u{FE36}"));
        // A rotated neighbor keeps it horizontal.
        assert_eq!(verticalize_punctuation_str(&s("a(b")), s("a(b"));
        assert_eq!(verticalize_punctuation_str(&s("(")), s("\u{FE35}"));
    }
}
