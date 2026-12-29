use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

const MAX_DEPTH: usize = 512;

impl Json {
    pub fn parse(text: &str) -> Result<Json, String> {
        let mut parser = Parser::new(text);
        let value = parser.parse_value(0)?;
        parser.skip_ws();
        if parser.pos != parser.bytes.len() {
            return Err(parser.err("trailing characters after JSON value"));
        }
        Ok(value)
    }

    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(map) => map.get(key),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Num(n) => {
                if n.is_finite()
                    && n.fract() == 0.0
                    && *n >= (i64::MIN as f64)
                    && *n < 9223372036854775808.0
                {
                    Some(*n as i64)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, Json>> {
        match self {
            Json::Obj(map) => Some(map),
            _ => None,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(b) => *b,
            Json::Num(n) => *n != 0.0 && !n.is_nan(),
            Json::Str(s) => !s.is_empty(),
            Json::Arr(items) => !items.is_empty(),
            Json::Obj(map) => !map.is_empty(),
        }
    }

    pub fn py_repr(&self) -> String {
        match self {
            Json::Null => "None".to_string(),
            Json::Bool(true) => "True".to_string(),
            Json::Bool(false) => "False".to_string(),
            Json::Num(n) => format_number(*n),
            Json::Str(s) => py_repr_str(s),
            Json::Arr(items) => {
                let mut out = String::from("[");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&item.py_repr());
                }
                out.push(']');
                out
            }
            Json::Obj(map) => {
                let mut out = String::from("{");
                for (i, (key, value)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&py_repr_str(key));
                    out.push_str(": ");
                    out.push_str(&value.py_repr());
                }
                out.push('}');
                out
            }
        }
    }

    pub fn py_str(&self) -> String {
        match self {
            Json::Str(s) => s.clone(),
            _ => self.py_repr(),
        }
    }

    pub fn js_literal(&self) -> String {
        self.to_json()
    }

    pub fn str(s: &str) -> Json {
        Json::Str(s.to_string())
    }

    pub fn from_bool(b: bool) -> Json {
        Json::Bool(b)
    }

    pub fn from_i64(n: i64) -> Json {
        Json::Num(n as f64)
    }

    pub fn from_f64(n: f64) -> Json {
        Json::Num(n)
    }

    pub fn arr(items: Vec<Json>) -> Json {
        Json::Arr(items)
    }

    pub fn obj(items: Vec<(&str, Json)>) -> Json {
        let map: BTreeMap<String, Json> = items
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect();
        Json::Obj(map)
    }

    fn write_json(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(true) => out.push_str("true"),
            Json::Bool(false) => out.push_str("false"),
            Json::Num(n) => {
                if n.is_finite() {
                    out.push_str(&format_number(*n));
                } else {
                    out.push_str("null");
                }
            }
            Json::Str(s) => write_json_string(s, out),
            Json::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_json(out);
                }
                out.push(']');
            }
            Json::Obj(map) => {
                out.push('{');
                for (i, (key, value)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_json_string(key, out);
                    out.push(':');
                    value.write_json(out);
                }
                out.push('}');
            }
        }
    }
}

fn format_number(n: f64) -> String {
    format!("{}", n)
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn js_string(s: &str) -> String {
    let mut out = String::new();
    write_json_string(s, &mut out);
    out
}

pub fn py_repr_str(s: &str) -> String {
    let mut out = String::new();
    out.push('\'');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

pub fn py_str_any(v: &Json) -> String {
    v.py_str()
}

pub fn json_equal(a: &Json, b: &Json) -> bool {
    match (a, b) {
        (Json::Null, Json::Null) => true,
        (Json::Bool(x), Json::Bool(y)) => x == y,
        (Json::Num(x), Json::Num(y)) => x == y,
        (Json::Str(x), Json::Str(y)) => x == y,
        (Json::Arr(x), Json::Arr(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(l, r)| json_equal(l, r))
        }
        (Json::Obj(x), Json::Obj(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y.iter())
                    .all(|((lk, lv), (rk, rv))| lk == rk && json_equal(lv, rv))
        }
        _ => false,
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn err(&self, message: &str) -> String {
        format!("JSON parse error at byte {}: {}", self.pos, message)
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b' ' || b == b'\t' || b == b'\n' || b == b'\r' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<Json, String> {
        self.skip_ws();
        match self.peek() {
            None => Err(self.err("unexpected end of input")),
            Some(b'{') => self.parse_object(depth + 1),
            Some(b'[') => self.parse_array(depth + 1),
            Some(b'"') => self.parse_string().map(Json::Str),
            Some(b't') => self.parse_literal("true", Json::Bool(true)),
            Some(b'f') => self.parse_literal("false", Json::Bool(false)),
            Some(b'n') => self.parse_literal("null", Json::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            Some(_) => Err(self.err("unexpected character")),
        }
    }

    fn parse_literal(&mut self, literal: &str, value: Json) -> Result<Json, String> {
        let bytes = literal.as_bytes();
        if self.bytes.len() - self.pos < bytes.len() {
            return Err(self.err("invalid literal"));
        }
        if &self.bytes[self.pos..self.pos + bytes.len()] != bytes {
            return Err(self.err("invalid literal"));
        }
        self.pos += bytes.len();
        Ok(value)
    }

    fn parse_object(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err(self.err("maximum nesting depth exceeded"));
        }
        self.pos += 1;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Json::Obj(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.err("expected string key in object"));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(self.err("expected ':' after object key"));
            }
            self.pos += 1;
            let value = self.parse_value(depth)?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err("expected ',' or '}' in object")),
            }
        }
        Ok(Json::Obj(map))
    }

    fn parse_array(&mut self, depth: usize) -> Result<Json, String> {
        if depth > MAX_DEPTH {
            return Err(self.err("maximum nesting depth exceeded"));
        }
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            let value = self.parse_value(depth)?;
            items.push(value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err("expected ',' or ']' in array")),
            }
        }
        Ok(Json::Arr(items))
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.err("leading zeros are not allowed"));
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.err("invalid number")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("expected digit after decimal point"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e') | Some(b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("expected digit in exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| self.err("invalid UTF-8 in number"))?;
        let number: f64 = slice
            .parse()
            .map_err(|_| self.err("invalid number"))?;
        if !number.is_finite() {
            return Err(self.err("number out of range"));
        }
        Ok(Json::Num(number))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut out: Vec<u8> = Vec::new();
        loop {
            let byte = match self.peek() {
                Some(byte) => byte,
                None => return Err(self.err("unterminated string")),
            };
            match byte {
                b'"' => {
                    self.pos += 1;
                    return String::from_utf8(out)
                        .map_err(|_| self.err("invalid UTF-8 in string"));
                }
                b'\\' => {
                    self.pos += 1;
                    let escape = match self.peek() {
                        Some(byte) => byte,
                        None => return Err(self.err("unterminated escape sequence")),
                    };
                    self.pos += 1;
                    match escape {
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        b'/' => out.push(b'/'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let ch = if (0xD800..=0xDBFF).contains(&code) {
                                if self.peek() != Some(b'\\')
                                    || self.bytes.get(self.pos + 1) != Some(&b'u')
                                {
                                    return Err(self.err("unpaired high surrogate"));
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err(self.err("invalid low surrogate"));
                                }
                                let scalar = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                                char::from_u32(scalar)
                                    .ok_or_else(|| self.err("invalid unicode scalar value"))?
                            } else if (0xDC00..=0xDFFF).contains(&code) {
                                return Err(self.err("unpaired low surrogate"));
                            } else {
                                char::from_u32(code)
                                    .ok_or_else(|| self.err("invalid unicode scalar value"))?
                            };
                            let mut buf = [0u8; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                        }
                        _ => return Err(self.err("invalid escape sequence")),
                    }
                }
                0x00..=0x1f => {
                    return Err(self.err("unescaped control character in string"));
                }
                _ => {
                    out.push(byte);
                    self.pos += 1;
                }
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        if self.bytes.len() - self.pos < 4 {
            return Err(self.err("incomplete \\u escape"));
        }
        let mut value: u32 = 0;
        for _ in 0..4 {
            let byte = self.bytes[self.pos];
            let digit = match byte {
                b'0'..=b'9' => (byte - b'0') as u32,
                b'a'..=b'f' => (byte - b'a' + 10) as u32,
                b'A'..=b'F' => (byte - b'A' + 10) as u32,
                _ => return Err(self.err("invalid hex digit in \\u escape")),
            };
            value = value * 16 + digit;
            self.pos += 1;
        }
        Ok(value)
    }
}

#[cfg(test)]
mod json_tests {
    use super::*;

    #[test]
    fn parse_primitives() {
        assert_eq!(Json::parse("null").unwrap(), Json::Null);
        assert_eq!(Json::parse("true").unwrap(), Json::Bool(true));
        assert_eq!(Json::parse("false").unwrap(), Json::Bool(false));
        assert_eq!(Json::parse("0").unwrap(), Json::Num(0.0));
        assert_eq!(Json::parse("-12.5").unwrap(), Json::Num(-12.5));
        assert_eq!(Json::parse("1e3").unwrap(), Json::Num(1000.0));
        assert_eq!(Json::parse("1.5E-2").unwrap(), Json::Num(0.015));
        assert_eq!(Json::parse(" 42 \n").unwrap(), Json::Num(42.0));
        assert_eq!(Json::parse("\"hi\"").unwrap(), Json::Str("hi".to_string()));
        assert_eq!(Json::parse("[]").unwrap(), Json::Arr(vec![]));
        assert_eq!(
            Json::parse("{}").unwrap(),
            Json::Obj(BTreeMap::new())
        );
    }

    #[test]
    fn parse_string_escapes() {
        let value = Json::parse(r#""a\"b\\c\/d\n\r\t\b\f""#).unwrap();
        assert_eq!(
            value.as_str().unwrap(),
            "a\"b\\c/d\n\r\t\u{08}\u{0c}"
        );
        let value = Json::parse(r#""\u0041\u00e9\u3042""#).unwrap();
        assert_eq!(value.as_str().unwrap(), "A\u{00e9}\u{3042}");
        let value = Json::parse(r#""\ud83d\ude00""#).unwrap();
        assert_eq!(value.as_str().unwrap(), "\u{1f600}");
        let value = Json::parse("\"héllo 日本語\"".into()).unwrap();
        assert_eq!(value.as_str().unwrap(), "héllo 日本語");
    }

    #[test]
    fn parse_string_errors() {
        assert!(Json::parse("\"\\ud83d\"").is_err());
        assert!(Json::parse("\"\\ude00\"").is_err());
        assert!(Json::parse("\"\\ud83d\\u0041\"").is_err());
        assert!(Json::parse("\"\\x41\"").is_err());
        assert!(Json::parse("\"abc").is_err());
        assert!(Json::parse("\"line\nbreak\"").is_err());
        assert!(Json::parse("\"\\u12\"").is_err());
    }

    #[test]
    fn parse_nested_and_roundtrip() {
        let text = r#"{"z":[1,2,{"k":"v"}],"a":{"b":null,"c":[true,false]}}"#;
        let value = Json::parse(text).unwrap();
        assert_eq!(
            value.get("a").unwrap().get("b").unwrap(),
            &Json::Null
        );
        assert_eq!(
            value.get("z").unwrap().as_array().unwrap()[0],
            Json::Num(1.0)
        );
        let compact = value.to_json();
        assert_eq!(compact, r#"{"a":{"b":null,"c":[true,false]},"z":[1,2,{"k":"v"}]}"#);
        assert!(json_equal(&value, &Json::parse(&compact).unwrap()));
    }

    #[test]
    fn parse_numbers_reject_malformed() {
        for bad in ["01", "-01", "1.", ".5", "1e", "1e+", "--1", "+1", "NaN", "Infinity", "1e999"] {
            assert!(Json::parse(bad).is_err(), "expected error for {}", bad);
        }
    }

    #[test]
    fn parse_rejects_trailing_and_malformed() {
        assert!(Json::parse("1 2").is_err());
        assert!(Json::parse("{} {}").is_err());
        assert!(Json::parse("[1,]").is_err());
        assert!(Json::parse("{\"a\":1,}").is_err());
        assert!(Json::parse("{\"a\" 1}").is_err());
        assert!(Json::parse("{a:1}").is_err());
        assert!(Json::parse("").is_err());
        assert!(Json::parse("tru").is_err());
    }

    #[test]
    fn parse_depth_limit() {
        let ok = format!("{}1{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(Json::parse(&ok).is_ok());
        let too_deep = format!("{}1{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert!(Json::parse(&too_deep).is_err());
    }

    #[test]
    fn parse_duplicate_keys_last_wins() {
        let value = Json::parse(r#"{"a":1,"a":2}"#).unwrap();
        assert_eq!(value.get("a"), Some(&Json::Num(2.0)));
    }

    #[test]
    fn serialize_and_escape() {
        let value = Json::obj(vec![
            ("quote", Json::str("a\"b")),
            ("slash", Json::str("a\\b")),
            ("ctrl", Json::str("a\n\r\t\u{08}\u{0c}\u{01}b")),
        ]);
        assert_eq!(
            value.to_json(),
            r#"{"ctrl":"a\n\r\t\b\f\u0001b","quote":"a\"b","slash":"a\\b"}"#
        );
        assert_eq!(Json::Null.to_json(), "null");
        assert_eq!(Json::Bool(true).to_json(), "true");
        assert_eq!(Json::from_i64(2).to_json(), "2");
        assert_eq!(Json::from_f64(1.5).to_json(), "1.5");
        assert_eq!(Json::arr(vec![Json::Null, Json::str("x")]).to_json(), r#"[null,"x"]"#);
        assert_eq!(Json::from_f64(f64::NAN).to_json(), "null");
        assert_eq!(value.js_literal(), value.to_json());
        assert_eq!(js_string("a\"b\n"), r#""a\"b\n""#);
    }

    #[test]
    fn accessors() {
        let value = Json::parse(r#"{"s":"x","b":true,"n":2,"f":2.5,"a":[1],"o":{"k":1}}"#).unwrap();
        assert_eq!(value.get("s").unwrap().as_str(), Some("x"));
        assert_eq!(value.get("b").unwrap().as_bool(), Some(true));
        assert_eq!(value.get("n").unwrap().as_i64(), Some(2));
        assert_eq!(value.get("n").unwrap().as_f64(), Some(2.0));
        assert_eq!(value.get("f").unwrap().as_i64(), None);
        assert_eq!(value.get("f").unwrap().as_f64(), Some(2.5));
        assert_eq!(value.get("a").unwrap().as_array().unwrap().len(), 1);
        assert_eq!(value.get("o").unwrap().as_object().unwrap().len(), 1);
        assert_eq!(value.get("missing"), None);
        assert_eq!(Json::Null.get("x"), None);
        assert_eq!(Json::from_i64(-3).as_i64(), Some(-3));
        assert_eq!(Json::from_f64(1e30).as_i64(), None);
    }

    #[test]
    fn truthiness() {
        assert!(!Json::Null.truthy());
        assert!(!Json::Bool(false).truthy());
        assert!(Json::Bool(true).truthy());
        assert!(!Json::from_i64(0).truthy());
        assert!(!Json::from_f64(-0.0).truthy());
        assert!(Json::from_i64(1).truthy());
        assert!(!Json::from_f64(f64::NAN).truthy());
        assert!(!Json::str("").truthy());
        assert!(Json::str("0").truthy());
        assert!(!Json::arr(vec![]).truthy());
        assert!(Json::arr(vec![Json::Null]).truthy());
        assert!(!Json::obj(vec![]).truthy());
        assert!(Json::obj(vec![("a", Json::Null)]).truthy());
    }

    #[test]
    fn py_repr_basics() {
        assert_eq!(Json::Null.py_repr(), "None");
        assert_eq!(Json::Bool(true).py_repr(), "True");
        assert_eq!(Json::Bool(false).py_repr(), "False");
        assert_eq!(Json::from_f64(2.0).py_repr(), "2");
        assert_eq!(Json::from_i64(305).py_repr(), "305");
        assert_eq!(Json::from_f64(1.5).py_repr(), "1.5");
        assert_eq!(Json::str("it's").py_repr(), "'it\\'s'");
        assert_eq!(Json::str("a\nb\tc\\d").py_repr(), "'a\\nb\\tc\\\\d'");
        assert_eq!(Json::str("\u{01}\u{7f}").py_repr(), "'\\x01\\x7f'");
        let value = Json::parse(r#"{"a":2,"b":"x"}"#).unwrap();
        assert_eq!(value.py_repr(), "{'a': 2, 'b': 'x'}");
        let arr = Json::arr(vec![Json::Null, Json::Bool(true), Json::str("x")]);
        assert_eq!(arr.py_repr(), "[None, True, 'x']");
        assert_eq!(py_repr_str("plain"), "'plain'");
        assert_eq!(Json::str("raw text").py_str(), "raw text");
        assert_eq!(py_str_any(&Json::from_i64(2)), "2");
        assert_eq!(arr.py_str(), arr.py_repr());
    }

    #[test]
    fn numeric_json_equal() {
        let a = Json::parse(r#"{"x":[1,2.0,3.5],"s":"k"}"#).unwrap();
        let b = Json::parse(r#"{"s":"k","x":[1.0,2,3.5]}"#).unwrap();
        assert!(json_equal(&a, &b));
        let c = Json::parse(r#"{"x":[1,2.0,3.5],"s":"j"}"#).unwrap();
        assert!(!json_equal(&a, &c));
        assert!(!json_equal(&Json::Num(2.0), &Json::Bool(true)));
        assert!(json_equal(&Json::Null, &Json::Null));
        assert!(!json_equal(&Json::arr(vec![Json::Num(1.0)]), &Json::arr(vec![Json::Num(2.0)])));
    }

    #[test]
    fn constructors() {
        let obj = Json::obj(vec![("b", Json::from_i64(1)), ("a", Json::from_bool(true))]);
        assert_eq!(obj.to_json(), r#"{"a":true,"b":1}"#);
        assert_eq!(Json::str("hi").as_str(), Some("hi"));
        assert_eq!(Json::arr(vec![Json::from_f64(0.5)]).as_array().unwrap().len(), 1);
        let keys: Vec<&str> = obj.as_object().unwrap().keys().map(|s| s.as_str()).collect();
        assert_eq!(keys, vec!["a", "b"]);
    }
}
