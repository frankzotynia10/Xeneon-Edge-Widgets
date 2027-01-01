// Reading the JSON lines that the App launcher's helper sends. Writing JSON is in text.rs.
// Pure: nothing here calls Windows, and no input makes it panic.

/// A JSON value. Numbers, true, false and null are checked but not kept: no command has one that counts.
#[derive(Debug, PartialEq, Clone)]
pub enum Json {
    Text(String),
    List(Vec<Json>),
    /// In the order they came. A name can be there more than once.
    Object(Vec<(String, Json)>),
    Other,
}

/// Values inside values go no deeper than this. Every level takes some of the stack, which ends the process when it
/// runs out.
const DEEPEST: usize = 64;

impl Json {
    /// One JSON value, with nothing but white space around it. Err says what is wrong with it.
    pub fn parse(text: &str) -> Result<Json, String> {
        let mut reader = Reader { text, at: 0 };
        let value = reader.value(0)?;
        reader.skip_space();
        match reader.peek() {
            None => Ok(value),
            Some(_) => Err(reader.unexpected()),
        }
    }

    /// The value of this name in an object, whatever the case of the name, as in PowerShell. Of several, the last.
    pub fn get(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields
                .iter()
                .rev()
                .find(|(field, _)| field.eq_ignore_ascii_case(name))
                .map(|(_, value)| value),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }
}

struct Reader<'a> {
    text: &'a str,
    /// In bytes, and always at the start of a character.
    at: usize,
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        self.text.get(self.at..).unwrap_or("")
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn skip_space(&mut self) {
        while let Some(' ' | '\t' | '\r' | '\n') = self.peek() {
            self.at += 1;
        }
    }

    fn unexpected(&self) -> String {
        match self.peek() {
            Some(c) => format!("invalid JSON: unexpected {c:?} at byte {}", self.at),
            None => "invalid JSON: it stops too early".into(),
        }
    }

    /// Takes `expected`, or fails.
    fn take(&mut self, expected: &str) -> Result<(), String> {
        if !self.rest().starts_with(expected) {
            return Err(self.unexpected());
        }
        self.at += expected.len();
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Json, String> {
        if depth > DEEPEST {
            return Err("invalid JSON: too many values inside each other".into());
        }
        self.skip_space();
        match self.peek() {
            Some('"') => self.string().map(Json::Text),
            Some('[') => self.list(depth),
            Some('{') => self.object(depth),
            Some('t') => self.take("true").map(|()| Json::Other),
            Some('f') => self.take("false").map(|()| Json::Other),
            Some('n') => self.take("null").map(|()| Json::Other),
            Some('-' | '0'..='9') => self.number(),
            _ => Err(self.unexpected()),
        }
    }

    fn list(&mut self, depth: usize) -> Result<Json, String> {
        self.take("[")?;
        let mut values = Vec::new();
        self.skip_space();
        if self.peek() == Some(']') {
            self.at += 1;
            return Ok(Json::List(values));
        }
        loop {
            values.push(self.value(depth + 1)?);
            self.skip_space();
            if self.peek() != Some(',') {
                self.take("]")?;
                return Ok(Json::List(values));
            }
            self.at += 1;
        }
    }

    fn object(&mut self, depth: usize) -> Result<Json, String> {
        self.take("{")?;
        let mut fields = Vec::new();
        self.skip_space();
        if self.peek() == Some('}') {
            self.at += 1;
            return Ok(Json::Object(fields));
        }
        loop {
            self.skip_space();
            let name = self.string()?;
            self.skip_space();
            self.take(":")?;
            fields.push((name, self.value(depth + 1)?));
            self.skip_space();
            if self.peek() != Some(',') {
                self.take("}")?;
                return Ok(Json::Object(fields));
            }
            self.at += 1;
        }
    }

    fn digits(&mut self) -> Result<(), String> {
        let count = self.rest().bytes().take_while(u8::is_ascii_digit).count();
        if count == 0 {
            return Err(self.unexpected());
        }
        self.at += count;
        Ok(())
    }

    fn number(&mut self) -> Result<Json, String> {
        if self.peek() == Some('-') {
            self.at += 1;
        }
        self.digits()?;
        if self.peek() == Some('.') {
            self.at += 1;
            self.digits()?;
        }
        if let Some('e' | 'E') = self.peek() {
            self.at += 1;
            if let Some('+' | '-') = self.peek() {
                self.at += 1;
            }
            self.digits()?;
        }
        Ok(Json::Other)
    }

    fn string(&mut self) -> Result<String, String> {
        self.take("\"")?;
        let mut text = String::new();
        loop {
            match self.peek() {
                Some('"') => {
                    self.at += 1;
                    return Ok(text);
                }
                Some('\\') => {
                    self.at += 1;
                    text.push(self.escaped()?);
                }
                Some(c) if c >= ' ' => {
                    self.at += c.len_utf8();
                    text.push(c);
                }
                _ => return Err(self.unexpected()),
            }
        }
    }

    /// What comes after a backslash.
    fn escaped(&mut self) -> Result<char, String> {
        let plain = match self.peek() {
            Some(c @ ('"' | '\\' | '/')) => c,
            Some('b') => '\u{8}',
            Some('f') => '\u{c}',
            Some('n') => '\n',
            Some('r') => '\r',
            Some('t') => '\t',
            Some('u') => {
                self.at += 1;
                return self.code_point();
            }
            _ => return Err(self.unexpected()),
        };
        self.next();
        Ok(plain)
    }

    /// The character of one \uXXXX, or of two that belong together. Half of a pair becomes U+FFFD.
    fn code_point(&mut self) -> Result<char, String> {
        let first = self.hex4()?;
        if (0xD800..0xDC00).contains(&first) && self.rest().starts_with("\\u") {
            let before = self.at;
            self.at += 2;
            let second = self.hex4()?;
            if (0xDC00..0xE000).contains(&second) {
                let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                return Ok(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER));
            }
            self.at = before;
        }
        Ok(char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER))
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut code = 0;
        for _ in 0..4 {
            let Some(digit) = self.peek().and_then(|c| c.to_digit(16)) else {
                return Err(self.unexpected());
            };
            self.at += 1;
            code = code * 16 + digit;
        }
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::push_json_string;

    fn text(text: &str) -> Json {
        Json::Text(text.into())
    }

    #[test]
    fn what_the_helper_sends_is_read() {
        let line = Json::parse(r#"{"cmd":"icon","id":"a b\\c!App","out":"C:\\x\\1.png"}"#).unwrap();
        assert_eq!(line.get("cmd"), Some(&text("icon")));
        assert_eq!(line.get("id").and_then(Json::text), Some(r"a b\c!App"));
        assert_eq!(line.get("out").and_then(Json::text), Some(r"C:\x\1.png"));
        assert_eq!(line.get("ids"), None);
        let line = Json::parse("{\"cmd\":\"watch\",\"ids\":[\"a\",\"b\"]}\r").unwrap();
        assert_eq!(
            line.get("ids"),
            Some(&Json::List(vec![text("a"), text("b")]))
        );
    }

    #[test]
    fn names_are_found_in_any_case_and_the_last_one_counts() {
        let line = Json::parse(r#"{"CMD":"a","Id":1}"#).unwrap();
        assert_eq!(line.get("cmd"), Some(&text("a")));
        assert_eq!(line.get("ID"), Some(&Json::Other));
        let twice = Json::parse(r#"{"cmd":"a","cmd":"b"}"#).unwrap();
        assert_eq!(twice.get("cmd"), Some(&text("b")));
        assert_eq!(Json::parse(r#"["cmd"]"#).unwrap().get("cmd"), None);
    }

    #[test]
    fn every_kind_of_value_is_read() {
        for other in [
            "0", "-1", "12.5", "1e3", "1E-3", "-0.1e+2", "true", "false", "null",
        ] {
            assert_eq!(Json::parse(other), Ok(Json::Other), "{other}");
        }
        assert_eq!(Json::parse(" [ ] "), Ok(Json::List(vec![])));
        assert_eq!(Json::parse("{ }"), Ok(Json::Object(vec![])));
        assert_eq!(
            Json::parse(r#" [ 1 , [ "x" ] , { "a" : null } ] "#),
            Ok(Json::List(vec![
                Json::Other,
                Json::List(vec![text("x")]),
                Json::Object(vec![("a".into(), Json::Other)])
            ]))
        );
    }

    #[test]
    fn escapes_become_their_characters() {
        assert_eq!(
            Json::parse(r#""\"\\\/\b\f\n\r\tA\u00e9\u65e5""#),
            Ok(text("\"\\/\u{8}\u{c}\n\r\tAé日"))
        );
        assert_eq!(Json::parse(r#""\ud83c\udfb5""#), Ok(text("🎵")));
        // Half a pair has no character of its own.
        for (half, read) in [
            (r#""\ud83c""#, "\u{fffd}"),
            (r#""\udfb5x""#, "\u{fffd}x"),
            (r#""\ud83cx""#, "\u{fffd}x"),
            (r#""\ud83cA""#, "\u{fffd}A"),
            (r#""\ud83c\ud83c\udfb5""#, "\u{fffd}🎵"),
        ] {
            assert_eq!(Json::parse(half), Ok(text(read)), "{half}");
        }
    }

    #[test]
    fn what_was_written_is_read_back() {
        for original in [
            "",
            "Müsli – 日本語 🎵",
            "a\"b\\c/d",
            "\u{0}\u{1f}\u{7f}\u{85}\u{2028}",
            r"{6D809377-6AF0-444B-8957-A3773F02200E}\A B\c.exe",
        ] {
            let mut written = String::new();
            push_json_string(&mut written, original);
            assert_eq!(Json::parse(&written), Ok(text(original)), "{written}");
        }
    }

    #[test]
    fn anything_else_is_refused_and_never_panics() {
        for bad in [
            "",
            " ",
            "hello",
            "{",
            "}",
            "[",
            "[1,",
            "[1,]",
            "[1 2]",
            "{\"a\"",
            "{\"a\":",
            "{\"a\":1",
            "{\"a\":1,}",
            "{a:1}",
            "{'a':1}",
            "{1:1}",
            "\"",
            "\"a",
            "\"\\",
            "\"\\x\"",
            "\"\\u12\"",
            "\"\\u12é4\"",
            "\"\\ud83c\\u\"",
            "\"a\tb\"",
            "tru",
            "nul",
            "-",
            "1.",
            ".5",
            "1e",
            "+1",
            "1 1",
            "{} {}",
            "é",
            "\u{feff}{}",
        ] {
            let read = Json::parse(bad);
            assert!(
                matches!(&read, Err(why) if why.starts_with("invalid JSON: ")),
                "{bad:?}: {read:?}"
            );
        }
        // Every beginning of a good line, and every line with one byte taken out.
        let good = r#"{"cmd":"watch","ids":["é\u00e9\ud83c\udfb5",-1.5e3,null],"x":{"y":[true]}}"#;
        assert!(Json::parse(good).is_ok());
        for (at, c) in good.char_indices() {
            assert!(Json::parse(&good[..at]).is_err(), "{}", &good[..at]);
            let _ = Json::parse(&format!("{}{}", &good[..at], &good[at + c.len_utf8()..]));
        }
    }

    #[test]
    fn values_inside_values_end_somewhere() {
        let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));
        assert!(Json::parse(&nested(DEEPEST)).is_ok());
        assert!(Json::parse(&nested(1_000_000)).is_err());
        assert!(Json::parse(&"[".repeat(1_000_000)).is_err());
        assert!(Json::parse(&"{\"a\":".repeat(1_000_000)).is_err());
    }
}
