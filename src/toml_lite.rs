//! Small TOML reader for zDesk's configuration.
//!
//! The widget only needs tables, strings, numbers, booleans and arrays, so a
//! focused reader replaces the `toml` + `serde` stack and keeps the always-on
//! executable small. It accepts the TOML written by hand and by the Settings
//! application (`toml_edit`), including comments, quoted and dotted keys,
//! multi-line arrays, inline tables and every string form. Dates and arrays of
//! tables are reported as unsupported because no zDesk setting uses them.

#[derive(Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Array(Vec<Value>),
    Table(Table),
}

impl Value {
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Str(_) => "text",
            Value::Int(_) => "an integer",
            Value::Float(_) => "a decimal number",
            Value::Bool(_) => "true/false",
            Value::Array(_) => "an array",
            Value::Table(_) => "a table",
        }
    }
}

/// Keys keep their file order; zDesk tables are small, so a vector is the
/// most compact map.
#[derive(Debug, Default, PartialEq)]
pub struct Table {
    pub entries: Vec<(String, Value)>,
    // Header written explicitly as `[name]` (a second one is an error).
    explicit: bool,
}

impl Table {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.entries
            .iter_mut()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }
}

pub fn parse(source: &str) -> Result<Table, String> {
    let mut parser = Parser {
        bytes: source.as_bytes(),
        source,
        pos: 0,
        line: 1,
    };
    parser
        .document()
        .map_err(|message| format!("line {}: {message}", parser.line))
}

struct Parser<'a> {
    bytes: &'a [u8],
    source: &'a str,
    pos: usize,
    line: usize,
}

type Step<T> = Result<T, String>;

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn starts_with(&self, text: &str) -> bool {
        self.bytes[self.pos..].starts_with(text.as_bytes())
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        if byte == b'\n' {
            self.line += 1;
        }
        Some(byte)
    }

    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    fn skip_comment(&mut self) {
        if self.peek() == Some(b'#') {
            while !matches!(self.peek(), None | Some(b'\n')) {
                self.pos += 1;
            }
        }
    }

    /// Whitespace, newlines and comments between statements or array items.
    fn skip_blank(&mut self) {
        loop {
            self.skip_spaces();
            self.skip_comment();
            match self.peek() {
                Some(b'\n') => {
                    self.bump();
                }
                Some(b'\r') if self.peek_at(1) == Some(b'\n') => {
                    self.pos += 1;
                }
                _ => return,
            }
        }
    }

    fn end_of_line(&mut self) -> Step<()> {
        self.skip_spaces();
        self.skip_comment();
        if self.peek() == Some(b'\r') {
            self.pos += 1;
        }
        match self.peek() {
            None => Ok(()),
            Some(b'\n') => {
                self.bump();
                Ok(())
            }
            Some(_) => Err("expected the end of the line".into()),
        }
    }

    fn document(&mut self) -> Step<Table> {
        let mut root = Table::default();
        let mut current: Vec<String> = Vec::new();
        loop {
            self.skip_blank();
            match self.peek() {
                None => return Ok(root),
                Some(b'[') => {
                    self.pos += 1;
                    if self.peek() == Some(b'[') {
                        return Err("arrays of tables are not supported".into());
                    }
                    self.skip_spaces();
                    let path = self.key_path()?;
                    self.skip_spaces();
                    if self.bump() != Some(b']') {
                        return Err("expected ']' after the table name".into());
                    }
                    self.end_of_line()?;
                    let table = descend(&mut root, &path)?;
                    if table.explicit {
                        return Err(format!("table [{}] is defined twice", path.join(".")));
                    }
                    table.explicit = true;
                    current = path;
                }
                Some(_) => {
                    let table = descend(&mut root, &current)?;
                    self.key_value(table)?;
                    self.end_of_line()?;
                }
            }
        }
    }

    fn key_value(&mut self, table: &mut Table) -> Step<()> {
        let path = self.key_path()?;
        self.skip_spaces();
        if self.bump() != Some(b'=') {
            return Err("expected '=' after the key".into());
        }
        self.skip_spaces();
        let value = self.value()?;
        let (last, parents) = path.split_last().ok_or("expected a key")?;
        let target = descend(table, parents)?;
        if target.get(last).is_some() {
            return Err(format!("key '{last}' is defined twice"));
        }
        target.entries.push((last.clone(), value));
        Ok(())
    }

    fn key_path(&mut self) -> Step<Vec<String>> {
        let mut path = vec![self.key()?];
        loop {
            self.skip_spaces();
            if self.peek() != Some(b'.') {
                return Ok(path);
            }
            self.pos += 1;
            self.skip_spaces();
            path.push(self.key()?);
        }
    }

    fn key(&mut self) -> Step<String> {
        match self.peek() {
            Some(b'"') => {
                self.pos += 1;
                self.basic_string()
            }
            Some(b'\'') => {
                self.pos += 1;
                self.literal_string()
            }
            _ => {
                let start = self.pos;
                while matches!(
                    self.peek(),
                    Some(b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-')
                ) {
                    self.pos += 1;
                }
                if start == self.pos {
                    return Err("expected a key".into());
                }
                Ok(self.source[start..self.pos].to_owned())
            }
        }
    }

    fn value(&mut self) -> Step<Value> {
        match self.peek() {
            Some(b'"') if self.starts_with("\"\"\"") => {
                self.pos += 3;
                self.multiline_basic().map(Value::Str)
            }
            Some(b'"') => {
                self.pos += 1;
                self.basic_string().map(Value::Str)
            }
            Some(b'\'') if self.starts_with("'''") => {
                self.pos += 3;
                self.multiline_literal().map(Value::Str)
            }
            Some(b'\'') => {
                self.pos += 1;
                self.literal_string().map(Value::Str)
            }
            Some(b'[') => {
                self.pos += 1;
                self.array()
            }
            Some(b'{') => {
                self.pos += 1;
                self.inline_table()
            }
            Some(b't') if self.starts_with("true") => {
                self.pos += 4;
                Ok(Value::Bool(true))
            }
            Some(b'f') if self.starts_with("false") => {
                self.pos += 5;
                Ok(Value::Bool(false))
            }
            Some(_) => self.number(),
            None => Err("expected a value".into()),
        }
    }

    fn array(&mut self) -> Step<Value> {
        let mut items = Vec::new();
        loop {
            self.skip_blank();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(Value::Array(items));
            }
            items.push(self.value()?);
            self.skip_blank();
            match self.bump() {
                Some(b',') => {}
                Some(b']') => return Ok(Value::Array(items)),
                _ => return Err("expected ',' or ']' in the array".into()),
            }
        }
    }

    fn inline_table(&mut self) -> Step<Value> {
        let mut table = Table::default();
        self.skip_spaces();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Table(table));
        }
        loop {
            self.skip_spaces();
            self.key_value(&mut table)?;
            self.skip_spaces();
            match self.bump() {
                Some(b',') => {}
                Some(b'}') => return Ok(Value::Table(table)),
                _ => return Err("expected ',' or '}' in the inline table".into()),
            }
        }
    }

    fn number(&mut self) -> Step<Value> {
        let start = self.pos;
        while matches!(
            self.peek(),
            Some(b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'+' | b'-' | b'.' | b':')
        ) {
            self.pos += 1;
        }
        let raw = &self.source[start..self.pos];
        if raw.is_empty() {
            return Err("expected a value".into());
        }
        if raw.contains(':') || (raw.len() >= 10 && raw.as_bytes()[4] == b'-') {
            return Err("dates and times are not supported".into());
        }
        let invalid = || format!("invalid number '{raw}'");
        if raw.starts_with('_') || raw.ends_with('_') || raw.contains("__") {
            return Err(invalid());
        }
        let clean = raw.replace('_', "");
        let (sign, digits) = match clean.as_bytes()[0] {
            b'+' => (1, &clean[1..]),
            b'-' => (-1, &clean[1..]),
            _ => (1, clean.as_str()),
        };
        match digits {
            "inf" => return Ok(Value::Float(f64::INFINITY * f64::from(sign))),
            "nan" => return Ok(Value::Float(f64::NAN)),
            _ => {}
        }
        for (prefix, radix) in [("0x", 16), ("0o", 8), ("0b", 2)] {
            if let Some(rest) = clean.strip_prefix(prefix) {
                return i64::from_str_radix(rest, radix)
                    .map(Value::Int)
                    .map_err(|_| invalid());
            }
        }
        if !digits.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(invalid());
        }
        if digits.contains(['.', 'e', 'E']) {
            // TOML requires digits on both sides of the decimal point.
            if let Some((whole, fraction)) = digits.split_once('.') {
                if whole.is_empty() || !fraction.starts_with(|c: char| c.is_ascii_digit()) {
                    return Err(invalid());
                }
            }
            clean
                .parse::<f64>()
                .map(Value::Float)
                .map_err(|_| invalid())
        } else {
            if digits.len() > 1 && digits.starts_with('0') {
                return Err(invalid());
            }
            clean.parse::<i64>().map(Value::Int).map_err(|_| invalid())
        }
    }

    fn basic_string(&mut self) -> Step<String> {
        let mut out = String::new();
        loop {
            match self.peek() {
                None | Some(b'\n') => return Err("unterminated string".into()),
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    self.escape(&mut out)?;
                }
                Some(_) => self.copy_char(&mut out)?,
            }
        }
    }

    fn multiline_basic(&mut self) -> Step<String> {
        let mut out = String::new();
        self.skip_first_newline();
        loop {
            if self.starts_with("\"\"\"") {
                self.pos += 3;
                // Up to two quotes directly before the delimiter belong to the text.
                for _ in 0..2 {
                    if self.peek() == Some(b'"') {
                        self.pos += 1;
                        out.push('"');
                    }
                }
                return Ok(out);
            }
            match self.peek() {
                None => return Err("unterminated multi-line string".into()),
                Some(b'\\') => {
                    self.pos += 1;
                    let mut probe = self.pos;
                    while matches!(self.bytes.get(probe), Some(b' ' | b'\t' | b'\r')) {
                        probe += 1;
                    }
                    if self.bytes.get(probe) == Some(&b'\n') {
                        // Line-ending backslash trims the newline and indentation.
                        self.pos = probe;
                        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
                            self.bump();
                        }
                    } else {
                        self.escape(&mut out)?;
                    }
                }
                Some(b'\n') => {
                    self.bump();
                    out.push('\n');
                }
                Some(_) => self.copy_char(&mut out)?,
            }
        }
    }

    fn literal_string(&mut self) -> Step<String> {
        let start = self.pos;
        loop {
            match self.peek() {
                None | Some(b'\n') => return Err("unterminated string".into()),
                Some(b'\'') => {
                    let text = self.source[start..self.pos].to_owned();
                    self.pos += 1;
                    return Ok(text);
                }
                Some(_) => self.pos += 1,
            }
        }
    }

    fn multiline_literal(&mut self) -> Step<String> {
        self.skip_first_newline();
        let start = self.pos;
        loop {
            if self.starts_with("'''") {
                let mut end = self.pos;
                self.pos += 3;
                for _ in 0..2 {
                    if self.peek() == Some(b'\'') {
                        self.pos += 1;
                        end += 1;
                    }
                }
                return Ok(self.source[start..end].to_owned());
            }
            if self.bump().is_none() {
                return Err("unterminated multi-line string".into());
            }
        }
    }

    fn skip_first_newline(&mut self) {
        if self.starts_with("\r\n") {
            self.pos += 1;
        }
        if self.peek() == Some(b'\n') {
            self.bump();
        }
    }

    /// Copies one complete UTF-8 character; the source is a valid `str`.
    fn copy_char(&mut self, out: &mut String) -> Step<()> {
        let character = self.source[self.pos..]
            .chars()
            .next()
            .ok_or("unterminated string")?;
        self.pos += character.len_utf8();
        out.push(character);
        Ok(())
    }

    fn escape(&mut self, out: &mut String) -> Step<()> {
        let escaped = match self.bump() {
            Some(b'"') => '"',
            Some(b'\\') => '\\',
            Some(b'n') => '\n',
            Some(b't') => '\t',
            Some(b'r') => '\r',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{c}',
            Some(b'e') => '\u{1b}',
            Some(b'u') => self.unicode(4)?,
            Some(b'U') => self.unicode(8)?,
            _ => return Err("invalid escape sequence in string".into()),
        };
        out.push(escaped);
        Ok(())
    }

    fn unicode(&mut self, digits: usize) -> Step<char> {
        let hex = self
            .source
            .get(self.pos..self.pos + digits)
            .ok_or("incomplete unicode escape")?;
        self.pos += digits;
        u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| "invalid unicode escape".into())
    }
}

/// Walk to (creating as needed) the table at `path` below `table`.
fn descend<'t>(mut table: &'t mut Table, path: &[String]) -> Step<&'t mut Table> {
    for segment in path {
        if table.get(segment).is_none() {
            table
                .entries
                .push((segment.clone(), Value::Table(Table::default())));
        }
        table = match table.get_mut(segment) {
            Some(Value::Table(child)) => child,
            _ => return Err(format!("'{segment}' is a value, not a table")),
        };
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compare with the reference `toml` crate (a dev-dependency only).
    fn assert_same(ours: &Table, reference: &toml::Table) {
        assert_eq!(ours.entries.len(), reference.len(), "{ours:?}");
        for (key, value) in &ours.entries {
            let expected = reference
                .get(key)
                .unwrap_or_else(|| panic!("missing {key}"));
            assert_value(value, expected, key);
        }
    }

    fn assert_value(ours: &Value, expected: &toml::Value, key: &str) {
        match (ours, expected) {
            (Value::Str(a), toml::Value::String(b)) => assert_eq!(a, b, "{key}"),
            (Value::Int(a), toml::Value::Integer(b)) => assert_eq!(a, b, "{key}"),
            (Value::Float(a), toml::Value::Float(b)) => {
                assert!(a == b || (a.is_nan() && b.is_nan()), "{key}")
            }
            (Value::Bool(a), toml::Value::Boolean(b)) => assert_eq!(a, b, "{key}"),
            (Value::Array(a), toml::Value::Array(b)) => {
                assert_eq!(a.len(), b.len(), "{key}");
                for (left, right) in a.iter().zip(b) {
                    assert_value(left, right, key);
                }
            }
            (Value::Table(a), toml::Value::Table(b)) => assert_same(a, b),
            _ => panic!("type mismatch for {key}: {ours:?} vs {expected:?}"),
        }
    }

    fn check(source: &str) {
        let reference: toml::Table = toml::from_str(source).expect("reference parse");
        assert_same(&parse(source).expect("zDesk parse"), &reference);
    }

    #[test]
    fn shipped_configurations_match_the_reference_parser() {
        check(include_str!("../config/default.toml"));
        check(include_str!("../config/v0.1.toml"));
    }

    #[test]
    fn handles_toml_written_by_people_and_by_toml_edit() {
        check(
            "# comment\r\n[a]\r\nx = 1 # trailing\r\ny = -2_000\nz = +3.5e2\n\
             s = \"tab\\t \\\"q\\\" \\u00e9 \\U0001F600 °C\"\nl = 'C:\\path'\n\
             arr = [\n  \"x\", # first\n  'y',\n]\nnested = [[1, 2], [3]]\n\
             inline = { k = 1, \"q k\" = 'v' }\nflag = true\nno = false\n\
             hex = 0xff\noct = 0o17\nbin = 0b101\nf = 1_000.5\ne = 5e-1\n\
             ml = \"\"\"\nline1\\\n   line2\"\"\"\nml2 = '''\nraw\\n'''\n\
             [b.c]\nk = 'v'\n[b]\nd.e = 1\n\"quoted key\" = 2\n",
        );
    }

    #[test]
    fn rejects_invalid_or_ambiguous_documents() {
        for source in [
            "[a]\n[a]\n",
            "x = 1\nx = 2\n",
            "x = 1 y = 2\n",
            "x = \"open\n",
            "x = 01\n",
            "x = .5\n",
            "x = 1.\n",
            "x = [1, 2\n",
            "x = 1\n[x]\n",
            "[[a]]\n",
            "d = 2026-11-01\n",
            "x = \"\\q\"\n",
            "= 1\n",
        ] {
            assert!(parse(source).is_err(), "accepted: {source:?}");
        }
    }

    #[test]
    fn errors_report_the_line_number() {
        let error = parse("a = 1\n\nb = nope\n").unwrap_err();
        assert!(error.starts_with("line 3:"), "{error}");
    }
}
