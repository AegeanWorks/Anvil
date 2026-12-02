//! Minimal, dependency-free JSON reader for programmer-facing specs and metrics.
//! Pure: no I/O, no clock, no environment. I/O lives in the shell.

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// Integer literals are kept exact: FNV-style hashes exceed f64 precision.
    Int(i128),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut p = Parser { bytes: text.as_bytes(), pos: 0 };
        p.ws();
        let value = p.value()?;
        p.ws();
        if p.pos != p.bytes.len() {
            return Err(format!("Why: unexpected trailing bytes at offset {}. Fix: provide one JSON value.", p.pos));
        }
        Ok(value)
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self { Json::Str(s) => Some(s), _ => None }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self { Json::Bool(b) => Some(*b), _ => None }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Int(n) => Some(*n as f64),
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Int(n) if *n >= 0 && *n <= u64::MAX as i128 => Some(*n as u64),
            Json::Num(n) if n.is_finite() && n.fract() == 0.0 && *n >= 0.0 => Some(*n as u64),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self { Json::Arr(items) => Some(items), _ => None }
    }

    /// Deterministic text form for passing parsed values across an I/O edge.
    /// Pure: the caller decides where the text goes.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        self.write_text(&mut out);
        out
    }

    fn write_text(&self, out: &mut String) {
        use std::fmt::Write;
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
            Json::Int(value) => { let _ = write!(out, "{value}"); }
            Json::Num(value) => { let _ = write!(out, "{value:?}"); }
            Json::Str(value) => write_string(out, value),
            Json::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    item.write_text(out);
                }
                out.push(']');
            }
            Json::Obj(entries) => {
                out.push('{');
                for (i, (key, value)) in entries.iter().enumerate() {
                    if i > 0 { out.push(','); }
                    write_string(out, key);
                    out.push(':');
                    value.write_text(out);
                }
                out.push('}');
            }
        }
    }
}

/// Append the deterministic text of `value` into `out` without allocating a
/// fresh `String`. Byte-identical to `value.to_text()`, but reuses the caller's
/// buffer so batch serializers can stream many values into one allocation.
pub fn append_text(out: &mut String, value: &Json) {
    value.write_text(out);
}

/// Quote `text` as a JSON string literal, byte-identical to
/// `Json::Str(text.to_string()).to_text()`. Pure: writes into a fresh buffer
/// using the shared writer, which bulk-copies unescaped runs instead of
/// pushing one character at a time.
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    write_string(&mut out, text);
    out
}

/// Append `value` to `out` as a JSON string literal without allocating a
/// fresh `String`. Byte-identical to appending `quote(value)`, using the same
/// shared writer. The existing contents of `out` are preserved.
pub fn append_quoted(out: &mut String, value: &str) {
    write_string(out, value);
}

fn write_string(out: &mut String, value: &str) {
    out.push('"');
    // Walk bytes instead of chars: the escaped set is all ASCII, so a
    // multibyte UTF-8 sequence never matches and every match lands on a
    // char boundary. Plain strings take one bulk append; escaped strings take
    // one pass with no UTF-8 decode and no second pre-scan.
    let bytes = value.as_bytes();
    let mut plain = 0;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte != b'"' && byte != b'\\' && byte >= 0x20 {
            at += 1;
            continue;
        }
        out.push_str(&value[plain..at]);
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            other => out.push_str(&format!("\\u{:04x}", other)),
        }
        at += 1;
        plain = at;
    }
    out.push_str(&value[plain..]);
    out.push('"');
}
struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\n' | b'\r' | b'\t')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn eat(&mut self, expected: u8) -> Result<(), String> {
        if self.peek() == Some(expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("Why: expected '{}' at offset {}. Fix: check the JSON syntax.", expected as char, self.pos))
        }
    }

    fn literal(&mut self, word: &[u8], value: Json) -> Result<Json, String> {
        if self.bytes.get(self.pos..self.pos + word.len()) == Some(word) {
            self.pos += word.len();
            Ok(value)
        } else {
            Err(format!("Why: invalid literal at offset {}. Fix: use true/false/null.", self.pos))
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.ws();
        match self.peek() {
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => self.string().map(Json::Str),
            Some(b't') => self.literal(b"true", Json::Bool(true)),
            Some(b'f') => self.literal(b"false", Json::Bool(false)),
            Some(b'n') => self.literal(b"null", Json::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.number(),
            _ => Err(format!("Why: unexpected byte at offset {}. Fix: provide valid JSON.", self.pos)),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.eat(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let rest = &self.bytes[self.pos..];
            let run = rest.iter().position(|&b| b == b'"' || b == b'\\' || b < 0x20);
            let Some(run) = run else {
                return Err("Why: unterminated JSON string. Fix: add the closing quote.".into());
            };
            out.extend_from_slice(&rest[..run]); // UTF-8 bytes are preserved and decoded at close
            self.pos += run + 1;
            match rest[run] {
                b'"' => {
                    // SAFETY: self.bytes is text.as_bytes() from the &str
                    // passed to Json::parse, the only Parser constructor.
                    // out is filled only with (1) runs rest[..run] cut just
                    // before an ASCII delimiter (", \, or a byte < 0x20);
                    // such a delimiter cannot be a UTF-8 continuation byte,
                    // so every run ends on a char boundary of the source
                    // &str and is a whole number of valid UTF-8 scalars, and
                    // (2) bytes from the escape arms: the simple arms push
                    // single ASCII bytes, and the \u arm pushes
                    // ch.encode_utf8(buf) for a decoded scalar, which is by
                    // construction a valid UTF-8 encoding of that scalar.
                    // No multi-byte source sequence is ever split and every
                    // appended byte sequence is valid UTF-8, so out is valid
                    // UTF-8 here. Non-UTF-8 input is impossible because the
                    // public API is &str.
                    return Ok(unsafe { String::from_utf8_unchecked(out) });
                }
                b'\\' => {
                    let esc = self.peek().ok_or_else(|| "Why: dangling escape in JSON string.".to_string())?;
                    self.pos += 1;
                    match esc {
                        b'"' | b'\\' | b'/' => out.push(esc),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let cp = self.hex4()?;
                            // Surrogates: a high surrogate must be paired with
                            // a low surrogate in the immediately following
                            // \uXXXX (RFC 8259); a lone surrogate is refused,
                            // and every unpaired value decodes directly.
                            let scalar = if (0xD800..0xDC00).contains(&cp) {
                                if self.peek() != Some(b'\\') {
                                    return Err("Why: lone high surrogate in \\u escape. Fix: pair D800-DBFF with a DC00-DFFF escape.".into());
                                }
                                self.pos += 1;
                                if self.peek() != Some(b'u') {
                                    return Err("Why: lone high surrogate in \\u escape. Fix: pair D800-DBFF with a DC00-DFFF escape.".into());
                                }
                                self.pos += 1;
                                let low = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&low) {
                                    return Err("Why: invalid low surrogate in \\u escape. Fix: pair D800-DBFF with a DC00-DFFF escape.".into());
                                }
                                0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00)
                            } else if (0xDC00..0xE000).contains(&cp) {
                                return Err("Why: lone low surrogate in \\u escape. Fix: encode the scalar directly.".into());
                            } else {
                                cp
                            };
                            // Unreachable as an error: scalar is a non-surrogate
                            // value <= 0x10FFFF, every one of which is a char.
                            let ch = char::from_u32(scalar)
                                .ok_or_else(|| "Why: invalid code point in \\u escape.".to_string())?;
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return Err(format!("Why: unsupported JSON escape \\{}. Fix: use a simple escape.", esc as char)),
                    }
                }
                _ => return Err("Why: control byte in JSON string. Fix: escape it.".into()),
            }
        }
    }
    /// Read exactly four hex digits of a \u escape and advance past them.
    fn hex4(&mut self) -> Result<u32, String> {
        let mut value: u32 = 0;
        for _ in 0..4 {
            let byte = self
                .peek()
                .ok_or_else(|| "Why: truncated \\u escape in JSON string.".to_string())?;
            let digit = match byte {
                b'0'..=b'9' => (byte - b'0') as u32,
                b'a'..=b'f' => (byte - b'a' + 10) as u32,
                b'A'..=b'F' => (byte - b'A' + 10) as u32,
                _ => {
                    return Err(format!(
                        "Why: invalid hex digit '{}' in \\u escape. Fix: use four hex digits.",
                        byte as char
                    ))
                }
            };
            value = value * 16 + digit;
            self.pos += 1;
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')) {
            self.pos += 1;
        }
        // SAFETY: self.bytes is text.as_bytes() for the &str passed to
        // Json::parse, the only Parser constructor. start and pos are char
        // boundaries: value() enters number() only after ws() skipped ASCII
        // whitespace, and the loop above consumes only ASCII bytes (-, +,
        // ., e, E, 0..=9). The slice is therefore valid UTF-8; Json::parse
        // accepts &str only, so it can never be non-UTF-8 and re-validation
        // is redundant.
        let text = unsafe { std::str::from_utf8_unchecked(&self.bytes[start..self.pos]) };
        let integer = !text.contains(['.', 'e', 'E']);
        if integer {
            if let Ok(n) = text.parse::<i128>() {
                return Ok(Json::Int(n));
            }
        }
        text.parse::<f64>().map(Json::Num).map_err(|_| format!("Why: invalid number {text:?}. Fix: use a JSON number."))
    }

    fn array(&mut self) -> Result<Json, String> {
        self.eat(b'[')?;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            items.push(self.value()?);
            self.ws();
            match self.peek() {
                Some(b',') => { self.pos += 1; }
                Some(b']') => { self.pos += 1; return Ok(Json::Arr(items)); }
                _ => return Err(format!("Why: expected ',' or ']' at offset {}. Fix: check the array.", self.pos)),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.eat(b'{')?;
        let mut entries = Vec::new();
        self.ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Obj(entries));
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            self.eat(b':')?;
            let value = self.value()?;
            entries.push((key, value));
            self.ws();
            match self.peek() {
                Some(b',') => { self.pos += 1; }
                Some(b'}') => { self.pos += 1; return Ok(Json::Obj(entries)); }
                _ => return Err(format!("Why: expected ',' or '}}' at offset {}. Fix: check the object.", self.pos)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{append_quoted, append_text, quote, Json};

    fn append_quoted_string(text: &str) -> String {
        let mut out = String::new();
        append_quoted(&mut out, text);
        out
    }

    /// The former shell-local escaper, retained only as an equivalence oracle.
    /// It must stay byte-for-byte identical to `quote` for every `&str`.
    fn legacy_quote(text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 2);
        out.push('"');
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }

    /// Literal copy of the pre-fast-path writer. Kept as a parity oracle:
    /// quote and append_quoted must stay byte-identical to this for every str.
    fn write_string_old(out: &mut String, value: &str) {
        out.push('"');
        let mut plain = 0;
        for (at, c) in value.char_indices() {
            let escape = match c {
                '"' => "\\\"",
                '\\' => "\\\\",
                '\n' => "\\n",
                '\r' => "\\r",
                '\t' => "\\t",
                c if (c as u32) < 0x20 => {
                    out.push_str(&value[plain..at]);
                    out.push_str(&format!("\\u{:04x}", c as u32));
                    plain = at + 1;
                    continue;
                }
                _ => continue,
            };
            out.push_str(&value[plain..at]);
            out.push_str(escape);
            plain = at + c.len_utf8();
        }
        out.push_str(&value[plain..]);
        out.push('"');
    }

    fn quote_old(text: &str) -> String {
        let mut out = String::new();
        write_string_old(&mut out, text);
        out
    }

    /// Broad corpus: empty, every ASCII scalar (all C0 controls, quote,
    /// backslash, DEL), UTF-8 length boundaries, a long escape-free run, and
    /// escapes adjacent to multibyte scalars.
    fn parity_corpus() -> Vec<String> {
        let mut cases = vec![String::new()];
        for n in 0..=0x7fu32 {
            cases.push(char::from_u32(n).unwrap().to_string());
        }
        for n in [0x80u32, 0x7ff, 0x800, 0xd7ff, 0xe000, 0xffff, 0x10000, 0x10ffff] {
            cases.push(char::from_u32(n).unwrap().to_string());
        }
        let mut long_plain = String::new();
        for i in 0..512 {
            long_plain.push(char::from_u32(0x4e00 + (i % 0x1000)).unwrap());
        }
        cases.push(long_plain);
        cases.push("\"\\".into());
        cases.push("é\"漢\\🙂".into());
        cases.push("\u{0}abc\u{1f}".into());
        cases.push("a\"b\\c\nd\re\tf\u{0}g\u{1f}hé漢🙂i".into());
        cases.push("\u{7f}\u{80}\u{9f}".into());
        cases.push("\"\\\"\\\"\\\\".into());
        cases
    }

    #[test]
    fn fast_path_parity_against_literal_old_writer() {
        for text in parity_corpus() {
            assert_eq!(quote(&text), quote_old(&text), "quote divergence for {text:?}");
            assert_eq!(append_quoted_string(&text), quote_old(&text), "append_quoted divergence for {text:?}");
            let mut prefixed = String::from("PREFIX>");
            append_quoted(&mut prefixed, &text);
            assert_eq!(prefixed, format!("PREFIX>{}", quote_old(&text)), "prefixed divergence for {text:?}");
        }
    }

    #[test]
    fn fast_path_preserves_prefix_and_repeated_appends() {
        let text = "escape-free é漢🙂 run without any quote, slash or control";
        let expected = quote_old(text);
        let mut out = String::from("A>");
        append_quoted(&mut out, text);
        append_quoted(&mut out, text);
        assert_eq!(out, format!("A>{expected}{expected}"));
    }

    #[test]
    fn quote_pins_every_escape_class() {
        let input = "\"\\\n\r\t\u{0}\u{1f}é漢🙂";
        let expected = "\"\\\"\\\\\\n\\r\\t\\u0000\\u001fé漢🙂\"";
        assert_eq!(quote(input), expected);
        assert_eq!(quote(""), "\"\"");
    }

    #[test]
    fn quote_pins_all_control_bytes() {
        const EXPECTED: [&str; 32] = [
            "\\u0000", "\\u0001", "\\u0002", "\\u0003",
            "\\u0004", "\\u0005", "\\u0006", "\\u0007",
            "\\u0008", "\\t", "\\n", "\\u000b",
            "\\u000c", "\\r", "\\u000e", "\\u000f",
            "\\u0010", "\\u0011", "\\u0012", "\\u0013",
            "\\u0014", "\\u0015", "\\u0016", "\\u0017",
            "\\u0018", "\\u0019", "\\u001a", "\\u001b",
            "\\u001c", "\\u001d", "\\u001e", "\\u001f",
        ];
        for (byte, expected) in EXPECTED.iter().enumerate() {
            let c = char::from_u32(byte as u32).unwrap();
            assert_eq!(quote(&c.to_string()), format!("\"{expected}\""), "control byte {byte:#04x}");
        }
    }

    #[test]
    fn quote_matches_legacy_escaper() {
        // Every ASCII scalar plus representative 2/3/4-byte UTF-8 boundaries.
        let mut sample = String::new();
        for n in 0..=0x7fu32 {
            sample.push(char::from_u32(n).unwrap());
        }
        for n in [0x80, 0x7ff, 0x800, 0xd7ff, 0xe000, 0xffff, 0x10000, 0x10ffff] {
            sample.push(char::from_u32(n).unwrap());
        }
        assert_eq!(quote(&sample), legacy_quote(&sample));
        for n in 0..=0x1fu32 {
            let c = char::from_u32(n).unwrap();
            assert_eq!(quote(&c.to_string()), legacy_quote(&c.to_string()));
        }
    }

    #[test]
    fn append_text_matches_to_text_for_all_variants() {
        let variants = vec![
            Json::Null,
            Json::Bool(true),
            Json::Bool(false),
            Json::Int(0),
            Json::Int(-42),
            Json::Int(i128::MAX),
            Json::Num(1.5),
            Json::Num(-0.25),
            Json::Num(f64::MAX),
            Json::Str(String::new()),
            Json::Str("\"\\\n\r\t\u{0}\u{1f}é漢🙂".into()),
            Json::Arr(vec![]),
            Json::Arr(vec![Json::Int(1), Json::Str("x".into())]),
            Json::Obj(vec![]),
            Json::Obj(vec![
                ("k\"".into(), Json::Bool(false)),
                ("ünïcødé".into(), Json::Arr(vec![Json::Null])),
            ]),
        ];
        for value in &variants {
            let expected = value.to_text();
            let mut out = String::new();
            append_text(&mut out, value);
            assert_eq!(out, expected, "{value:?}");
            // appends rather than replacing: any existing prefix survives.
            let mut prefixed = String::from("PREFIX>");
            append_text(&mut prefixed, value);
            assert_eq!(prefixed, format!("PREFIX>{expected}"), "{value:?}");
        }
    }

    #[test]
    fn quote_round_trips_through_parse() {
        let original = "quote\" backslash\\ newline\n carriage\r tab\t unicode é漢🙂";
        let quoted = quote(original);
        let parsed = Json::parse(&quoted).expect("quote() must emit parseable JSON");
        assert_eq!(parsed, Json::Str(original.to_string()));
        assert_eq!(quoted, Json::Str(original.to_string()).to_text());
    }

    #[test]
    fn append_quoted_matches_quote_for_every_escape_class() {
        let input = "\"\\\n\r\t\u{0}\u{1f}é漢🙂";
        assert_eq!(append_quoted_string(input), quote(input));

        // Every ASCII scalar plus representative 2/3/4-byte UTF-8 boundaries.
        let mut sample = String::new();
        for n in 0..=0x7fu32 {
            sample.push(char::from_u32(n).unwrap());
        }
        for n in [0x80, 0x7ff, 0x800, 0xd7ff, 0xe000, 0xffff, 0x10000, 0x10ffff] {
            sample.push(char::from_u32(n).unwrap());
        }
        assert_eq!(append_quoted_string(&sample), quote(&sample));

        for n in 0..=0x1fu32 {
            let s = char::from_u32(n).unwrap().to_string();
            assert_eq!(append_quoted_string(&s), quote(&s), "control byte {n:#04x}");
        }
        assert_eq!(append_quoted_string(""), quote(""));
    }

    #[test]
    fn append_quoted_appends_without_clearing_prefix() {
        let input = "\"\\\n\r\t\u{0}é漢🙂";
        let quoted = quote(input);
        let mut out = String::from("PREFIX>");
        append_quoted(&mut out, input);
        assert_eq!(out, format!("PREFIX>{quoted}"));
        // A second append preserves the first quoted value.
        append_quoted(&mut out, input);
        assert_eq!(out, format!("PREFIX>{quoted}{quoted}"));
    }

    // ---- Speed wave 20: unchecked UTF-8 decode of &str-backed parser input ----

    /// Fully safe, independent reference decoder for a JSON string literal
    /// (both quotes included). It walks Unicode scalars and pushes into a
    /// String, so UTF-8 validity holds by construction.
    fn safe_string_oracle(literal: &str) -> Result<String, String> {
        let mut chars = literal.chars();
        if chars.next() != Some('"') {
            return Err("expected opening quote".into());
        }
        let mut out = String::new();
        loop {
            let c = chars.next().ok_or_else(|| "unterminated JSON string".to_string())?;
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let esc = chars.next().ok_or_else(|| "dangling escape".to_string())?;
                    match esc {
                        '"' | '\\' | '/' => out.push(esc),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        _ => return Err(format!("unsupported escape \\{esc}")),
                    }
                }
                c if (c as u32) < 0x20 => return Err("control byte in JSON string".into()),
                c => out.push(c),
            }
        }
    }

    /// Empty, plain ASCII, all eight supported escapes, raw multibyte UTF-8
    /// at length boundaries, and escapes adjacent to multibyte scalars.
    fn string_literal_corpus() -> Vec<&'static str> {
        vec![
            r#""""#,
            r#""abc""#,
            r#""é""#,
            r#""漢""#,
            r#""🙂""#,
            r#""é漢🙂""#,
            r#""\"""#,
            r#""\\""#,
            r#""\/""#,
            r#""\b""#,
            r#""\f""#,
            r#""\n""#,
            r#""\r""#,
            r#""\t""#,
            r#""a\"b\\c\/d\be\ff\ng\rh\tié漢🙂j""#,
            "\"\u{0080}\u{07ff}\u{0800}\u{d7ff}\u{e000}\u{ffff}\u{10000}\u{10ffff}\"",
            r#""é\"漢\\🙂\n""#,
        ]
    }

    #[test]
    fn string_decode_matches_safe_oracle_byte_for_byte() {
        for literal in string_literal_corpus() {
            let oracle = safe_string_oracle(literal).expect("oracle must accept corpus literal");
            let parsed = Json::parse(literal).expect("parser must accept corpus literal");
            let decoded = parsed.as_str().expect("value must be Json::Str");
            assert_eq!(decoded.as_bytes(), oracle.as_bytes(), "byte divergence for {literal:?}");
            assert_eq!(parsed, Json::Str(oracle), "value divergence for {literal:?}");
        }
    }

    #[test]
    fn string_decode_pins_empty_escapes_and_unicode() {
        assert_eq!(Json::parse(r#""""#).unwrap(), Json::Str(String::new()));
        assert_eq!(Json::parse(r#""é漢🙂""#).unwrap(), Json::Str("é漢🙂".into()));
        assert_eq!(Json::parse(r#""\"""#).unwrap(), Json::Str("\"".into()));
        assert_eq!(Json::parse(r#""\\""#).unwrap(), Json::Str("\\".into()));
        assert_eq!(Json::parse(r#""\/""#).unwrap(), Json::Str("/".into()));
        assert_eq!(Json::parse(r#""\b""#).unwrap(), Json::Str("\u{0008}".into()));
        assert_eq!(Json::parse(r#""\f""#).unwrap(), Json::Str("\u{000c}".into()));
        assert_eq!(Json::parse(r#""\n""#).unwrap(), Json::Str("\n".into()));
        assert_eq!(Json::parse(r#""\r""#).unwrap(), Json::Str("\r".into()));
        assert_eq!(Json::parse(r#""\t""#).unwrap(), Json::Str("\t".into()));
        assert_eq!(
            Json::parse(r#""a\"b\\c\/d\be\ff\ng\rh\tié漢🙂j""#).unwrap().as_str().unwrap().as_bytes(),
            "a\"b\\c/d\u{0008}e\u{000c}f\ng\rh\tié漢🙂j".as_bytes()
        );
    }

    #[test]
    fn string_decode_rejects_every_raw_control_byte() {
        for byte in 0u8..0x20 {
            let literal = String::from_utf8(vec![b'"', b'a', byte, b'b', b'"']).unwrap();
            assert_eq!(
                Json::parse(&literal),
                Err("Why: control byte in JSON string. Fix: escape it.".into()),
                "raw control byte {byte:#04x} must be rejected"
            );
        }
        assert_eq!(
            Json::parse("\"a\u{7f}b\""),
            Ok(Json::Str("a\u{7f}b".into())),
            "DEL (0x7f) is a legal JSON string byte"
        );
    }

    #[test]
    fn string_decode_parses_unicode_escapes() {
        assert_eq!(Json::parse(r#""\u0041""#).unwrap(), Json::Str("A".into()));
        assert_eq!(Json::parse(r#""\u00e9""#).unwrap(), Json::Str("é".into()));
        assert_eq!(Json::parse(r#""\u6f22""#).unwrap(), Json::Str("漢".into()));
        assert_eq!(
            Json::parse(r#""\ud83d\ude00""#).unwrap(),
            Json::Str("😀".into())
        );
        assert_eq!(
            Json::parse(r#""a\u0041b\u00e9c""#).unwrap(),
            Json::Str("aAbéc".into())
        );
    }

    #[test]
    fn string_decode_rejects_broken_unicode_escapes() {
        assert_eq!(
            Json::parse(r#""\u12""#),
            Err("Why: invalid hex digit '\"' in \\u escape. Fix: use four hex digits.".into())
        );
        assert_eq!(
            Json::parse(r#""\u00g0""#),
            Err("Why: invalid hex digit 'g' in \\u escape. Fix: use four hex digits.".into())
        );
        assert_eq!(
            Json::parse(r#""\ud83d""#),
            Err("Why: lone high surrogate in \\u escape. Fix: pair D800-DBFF with a DC00-DFFF escape.".into())
        );
        assert_eq!(
            Json::parse(r#""\ud83dx"#),
            Err("Why: lone high surrogate in \\u escape. Fix: pair D800-DBFF with a DC00-DFFF escape.".into())
        );
        assert_eq!(
            Json::parse(r#""\ude00""#),
            Err("Why: lone low surrogate in \\u escape. Fix: encode the scalar directly.".into())
        );
        assert_eq!(
            Json::parse(r#""\ud83d\ue000""#),
            Err("Why: invalid low surrogate in \\u escape. Fix: pair D800-DBFF with a DC00-DFFF escape.".into())
        );
    }

    #[test]
    fn string_decode_error_strings_are_precise() {
        assert_eq!(
            Json::parse("\"abc"),
            Err("Why: unterminated JSON string. Fix: add the closing quote.".into())
        );
        assert_eq!(
            Json::parse("\"abc\\"),
            Err("Why: dangling escape in JSON string.".into())
        );
        assert_eq!(
            Json::parse(r#""\q""#),
            Err("Why: unsupported JSON escape \\q. Fix: use a simple escape.".into())
        );
        // \u is supported since the gate met non-ASCII model output (wave125);
        // its decoding and error cases are pinned by the dedicated tests above.
        assert_eq!(
            Json::parse("\"\\u"),
            Err("Why: truncated \\u escape in JSON string.".into())
        );
    }

    #[test]
    fn number_decode_matches_safe_oracle_and_pins_variants() {
        let cases = vec![
            ("0", Json::Int(0)),
            ("-42", Json::Int(-42)),
            ("170141183460469231731687303715884105727", Json::Int(i128::MAX)),
            ("1.5", Json::Num(1.5)),
            ("-0.25", Json::Num(-0.25)),
            ("1e3", Json::Num(1000.0)),
            ("1E-3", Json::Num(0.001)),
            ("1e+3", Json::Num(1000.0)),
        ];
        for (text, expected) in cases {
            // Safe oracle: the original std::str::from_utf8 decode of the
            // exact byte span the unchecked path now decodes.
            let safe = std::str::from_utf8(text.as_bytes()).expect("ASCII digits are valid UTF-8");
            assert_eq!(safe.as_bytes(), text.as_bytes());
            assert_eq!(Json::parse(text).unwrap(), expected, "number divergence for {text:?}");
        }
        assert_eq!(
            Json::parse("1.2.3"),
            Err("Why: invalid number \"1.2.3\". Fix: use a JSON number.".into())
        );
    }

    #[test]
    fn document_parse_is_byte_identical_to_safe_oracle() {
        let literal = r#"{"k\"é":"v\\漢🙂\n","n":-42,"f":1.5,"a":["","\t"]}"#;
        let parsed = Json::parse(literal).expect("document must parse");
        let Json::Obj(entries) = &parsed else { panic!("expected object") };
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].0.as_bytes(), safe_string_oracle(r#""k\"é""#).unwrap().as_bytes());
        assert_eq!(entries[0].1.as_str().unwrap().as_bytes(), safe_string_oracle(r#""v\\漢🙂\n""#).unwrap().as_bytes());
        assert_eq!(entries[1].1, Json::Int(-42));
        assert_eq!(entries[2].1, Json::Num(1.5));
        let Json::Arr(items) = &entries[3].1 else { panic!("expected array") };
        assert!(items[0].as_str().unwrap().is_empty());
        assert_eq!(items[1].as_str().unwrap().as_bytes(), safe_string_oracle(r#""\t""#).unwrap().as_bytes());
        assert_eq!(parsed.to_text().as_str(), literal);
    }
}
