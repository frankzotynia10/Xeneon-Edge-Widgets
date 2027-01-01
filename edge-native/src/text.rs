// Hand-written text helpers: JSON strings, base64 and seconds with two decimals for the media bridge's output, and
// upper and lower case the way .NET's ordinal comparisons see it for the Deck's key sender.
// Pure: nothing here calls Windows.

/// Appends `text` to `out` as a JSON string, quotes included. `"`, `\` and control characters are escaped, and so
/// are the two Unicode line separators (Node's readline would split the line on them). The rest goes out as it is.
pub fn push_json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || c == '\u{2028}' || c == '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Standard base64 with padding.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let digit = |n: u32| ALPHABET[(n & 63) as usize] as char;
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b1 = chunk.get(1).copied();
        let b2 = chunk.get(2).copied();
        let n = u32::from(chunk[0]) << 16
            | u32::from(b1.unwrap_or(0)) << 8
            | u32::from(b2.unwrap_or(0));
        out.push(digit(n >> 18));
        out.push(digit(n >> 12));
        out.push(if b1.is_some() { digit(n >> 6) } else { '=' });
        out.push(if b2.is_some() { digit(n) } else { '=' });
    }
    out
}

/// A time in Windows' 100 ns ticks as seconds rounded to 2 decimals, written the short way: 30.5, not 30.50.
/// A tie goes to the even neighbour, like [math]::Round in smtc.ps1.
pub fn seconds(ticks: i64) -> String {
    const TICKS_PER_HUNDREDTH: i128 = 100_000;
    let ticks = i128::from(ticks);
    let (floor, rest) = (
        ticks.div_euclid(TICKS_PER_HUNDREDTH),
        ticks.rem_euclid(TICKS_PER_HUNDREDTH),
    );
    let half = TICKS_PER_HUNDREDTH / 2;
    let hundredths = if rest > half || (rest == half && floor % 2 != 0) {
        floor + 1
    } else {
        floor
    };
    let sign = if hundredths < 0 { "-" } else { "" };
    let (whole, part) = (
        hundredths.unsigned_abs() / 100,
        hundredths.unsigned_abs() % 100,
    );
    match part {
        0 => format!("{sign}{whole}"),
        part if part % 10 == 0 => format!("{sign}{whole}.{}", part / 10),
        part => format!("{sign}{whole}.{part:02}"),
    }
}

/// A character in upper case, one character for one: what .NET compares by when it ignores case without a language
/// (StringComparison.OrdinalIgnoreCase) and what ToUpperInvariant gives. A character whose upper case is more than
/// one character (the German sharp s) stays as it is.
pub fn upper(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// A character in lower case, one character for one, as ToLowerInvariant gives it.
pub fn lower(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// Whether two texts are the same when upper and lower case do not count.
pub fn same_ignoring_case(a: &str, b: &str) -> bool {
    a.chars().map(upper).eq(b.chars().map(upper))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> String {
        let mut out = String::new();
        push_json_string(&mut out, text);
        out
    }

    #[test]
    fn case_is_ignored_one_character_for_one() {
        assert!(same_ignoring_case("Discord", "discord"));
        assert!(same_ignoring_case("WOW", "wow"));
        assert!(same_ignoring_case("Éclair", "éCLAIR"));
        assert!(same_ignoring_case("", ""));
        assert!(!same_ignoring_case("Discord", "Discord2"));
        assert!(!same_ignoring_case("Discord", "Discor"));
        assert!(!same_ignoring_case("a b", "a_b"));
        // One character never becomes two: a sharp s is not "SS".
        assert!(!same_ignoring_case("straße", "STRASSE"));
        assert!(same_ignoring_case("straße", "STRAßE"));
        assert_eq!("c2B3ß".chars().map(upper).collect::<String>(), "C2B3ß");
        assert_eq!("C2B3F1".chars().map(lower).collect::<String>(), "c2b3f1");
    }

    #[test]
    fn plain_text_is_only_quoted() {
        assert_eq!(json(""), r#""""#);
        assert_eq!(json("Second Song"), r#""Second Song""#);
        assert_eq!(json("a/b <c> & 'd'"), r#""a/b <c> & 'd'""#);
    }

    #[test]
    fn quotes_and_backslashes_are_escaped() {
        assert_eq!(json(r#"First "Song""#), r#""First \"Song\"""#);
        assert_eq!(json(r"C:\Music\a.m4a"), r#""C:\\Music\\a.m4a""#);
        assert_eq!(json(r#"\""#), r#""\\\"""#);
    }

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(json("a\nb\rc\td"), r#""a\nb\rc\td""#);
        assert_eq!(
            json("\u{0}\u{1}\u{8}\u{c}\u{1f}"),
            r#""\u0000\u0001\u0008\u000c\u001f""#
        );
        assert_eq!(json("\u{7f}\u{85}\u{9f}"), r#""\u007f\u0085\u009f""#);
    }

    #[test]
    fn a_line_separator_never_goes_out_raw() {
        assert_eq!(json("a\u{2028}b\u{2029}c"), r#""a\u2028b\u2029c""#);
        for text in [
            "one\ntwo",
            "one\r\ntwo",
            "one\u{2028}two",
            "one\u{2029}two",
            "one\u{b}two",
        ] {
            let line = json(text);
            assert!(
                !line.contains(['\n', '\r', '\u{2028}', '\u{2029}', '\u{b}']),
                "{line:?}"
            );
        }
    }

    #[test]
    fn other_characters_go_out_as_utf8() {
        assert_eq!(
            json("naïve – Björk 日本語 🎵"),
            "\"naïve – Björk 日本語 🎵\""
        );
        assert_eq!(json("Artist — Album"), "\"Artist — Album\"");
    }

    #[test]
    fn base64_of_the_rfc_4648_examples() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), encoded, "{plain:?}");
        }
    }

    #[test]
    fn base64_uses_the_whole_alphabet() {
        assert_eq!(base64(&[0xff, 0xd8, 0xff, 0xe0]), "/9j/4A==");
        assert_eq!(base64(&[0xfb, 0xef, 0xbe]), "++++");
        assert_eq!(base64(&[0x00, 0x00, 0x00]), "AAAA");
        let all: Vec<u8> = (0..=255).collect();
        let encoded = base64(&all);
        assert_eq!(encoded.len(), 344);
        assert!(encoded.starts_with("AAECAwQFBgcICQoLDA0ODxAR"));
        assert!(encoded.ends_with("+fr7/P3+/w=="));
    }

    #[test]
    fn seconds_are_written_the_short_way() {
        assert_eq!(seconds(0), "0");
        assert_eq!(seconds(10_000_000), "1");
        assert_eq!(seconds(305_000_000), "30.5");
        assert_eq!(seconds(12_340_000), "1.23");
        assert_eq!(seconds(12_300_000), "1.23");
        assert_eq!(seconds(600_500_000), "60.05");
        assert_eq!(seconds(2_400_000_000), "240");
    }

    #[test]
    fn seconds_are_rounded_to_two_decimals() {
        assert_eq!(seconds(1_234_567), "0.12");
        assert_eq!(seconds(1_250_001), "0.13");
        assert_eq!(seconds(49_999), "0");
        assert_eq!(seconds(9_999_999), "1");
        assert_eq!(seconds(1_799_960_000), "180");
    }

    #[test]
    fn a_tie_goes_to_the_even_neighbour() {
        assert_eq!(seconds(50_000), "0");
        assert_eq!(seconds(150_000), "0.02");
        assert_eq!(seconds(250_000), "0.02");
        assert_eq!(seconds(350_000), "0.04");
        assert_eq!(seconds(-50_000), "0");
        assert_eq!(seconds(-150_000), "-0.02");
    }

    #[test]
    fn negative_and_huge_times_do_not_overflow() {
        assert_eq!(seconds(-5_000_000), "-0.5");
        assert_eq!(seconds(-12_340_000), "-1.23");
        assert_eq!(seconds(i64::MAX), "922337203685.48");
        assert_eq!(seconds(i64::MIN), "-922337203685.48");
    }
}
