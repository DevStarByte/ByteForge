//! Godot's text values (the right side of `key = value` in `.tscn` / `.tres`): read into [`Value`] for the
//! designer, written back the way Godot writes them.

/// A value as Godot writes it in a scene.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Num(f64),
    Bool(bool),
    Null,
    Str(String),
    /// `&"name"`.
    StringName(String),
    /// `^"path"` or `NodePath("path")`.
    NodePath(String),
    /// `Vector2(1, 2)`, `ExtResource("1_x")`, `PackedVector2Array(...)`: the name and its arguments.
    Call(String, Vec<Value>),
    Array(Vec<Value>),
    /// `{ ... }`, kept as written.
    Dict(String),
}

impl Value {
    pub fn parse(text: &str) -> Option<Value> {
        let mut p = Parser { s: text.as_bytes(), i: 0 };
        let v = p.value()?;
        p.ws();
        (p.i == p.s.len()).then_some(v)
    }

    pub fn num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            Value::Bool(b) => Some(*b as u8 as f64),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Value::Str(s) | Value::StringName(s) | Value::NodePath(s) => Some(s),
            _ => None,
        }
    }

    /// The numbers of a call (`Vector2(1, 2)` → [1, 2]) or an array of numbers.
    pub fn nums(&self) -> Option<Vec<f64>> {
        match self {
            Value::Call(_, args) | Value::Array(args) => args.iter().map(Value::num).collect(),
            _ => None,
        }
    }

    /// The call's name (`Vector2`), if it is one.
    pub fn call_name(&self) -> Option<&str> {
        match self {
            Value::Call(n, _) => Some(n),
            _ => None,
        }
    }

    /// The id of `ExtResource("id")` / `SubResource("id")`, with whether it is external.
    pub fn resource(&self) -> Option<(bool, &str)> {
        match self {
            Value::Call(n, args) if n == "ExtResource" || n == "SubResource" => Some((n == "ExtResource", args.first()?.str()?)),
            _ => None,
        }
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn string(&mut self) -> Option<String> {
        if self.s.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = Vec::new();
        while let Some(&c) = self.s.get(self.i) {
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    out.push(match e {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'r' => b'\r',
                        other => other,
                    });
                }
                _ => out.push(c),
            }
        }
        None
    }

    fn list(&mut self, close: u8) -> Option<Vec<Value>> {
        let mut items = Vec::new();
        if self.eat(close) {
            return Some(items);
        }
        loop {
            items.push(self.value()?);
            if self.eat(close) {
                return Some(items);
            }
            if !self.eat(b',') {
                return None;
            }
            // A trailing comma.
            if self.eat(close) {
                return Some(items);
            }
        }
    }

    fn value(&mut self) -> Option<Value> {
        self.ws();
        let c = *self.s.get(self.i)?;
        match c {
            b'"' => self.string().map(Value::Str),
            b'&' => {
                self.i += 1;
                self.string().map(Value::StringName)
            }
            b'^' => {
                self.i += 1;
                self.string().map(Value::NodePath)
            }
            b'[' => {
                self.i += 1;
                self.list(b']').map(Value::Array)
            }
            b'{' => {
                let start = self.i;
                let mut depth = 0;
                let mut in_str = false;
                while let Some(&c) = self.s.get(self.i) {
                    self.i += 1;
                    match c {
                        b'\\' if in_str => self.i += 1,
                        b'"' => in_str = !in_str,
                        b'{' | b'[' | b'(' if !in_str => depth += 1,
                        b'}' | b']' | b')' if !in_str => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(Value::Dict(String::from_utf8_lossy(&self.s[start..self.i]).into_owned()));
                            }
                        }
                        _ => {}
                    }
                }
                None
            }
            b'-' | b'+' | b'.' | b'0'..=b'9' => {
                let start = self.i;
                self.i += 1;
                while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || matches!(self.s[self.i], b'.' | b'-' | b'+')) {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.s[start..self.i]).ok()?;
                match t {
                    "inf" | "+inf" => Some(Value::Num(f64::INFINITY)),
                    "-inf" => Some(Value::Num(f64::NEG_INFINITY)),
                    _ => t.parse().ok().map(Value::Num),
                }
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = self.i;
                while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
                    self.i += 1;
                }
                let word = std::str::from_utf8(&self.s[start..self.i]).ok()?.to_owned();
                match word.as_str() {
                    "true" => return Some(Value::Bool(true)),
                    "false" => return Some(Value::Bool(false)),
                    "null" => return Some(Value::Null),
                    "inf" => return Some(Value::Num(f64::INFINITY)),
                    "nan" => return Some(Value::Num(f64::NAN)),
                    _ => {}
                }
                if !self.eat(b'(') {
                    return None;
                }
                // `Array[int]([1, 2])` and `Dictionary[...]`: typed collections keep their contents.
                let args = self.list(b')')?;
                if word == "NodePath" {
                    return Some(Value::NodePath(args.first().and_then(Value::str).unwrap_or_default().to_owned()));
                }
                Some(Value::Call(word, args))
            }
            _ => None,
        }
    }
}

/// A number the way Godot writes it in vectors: integers without a fraction, others with up to 4 decimals.
pub fn fmt_num(n: f64) -> String {
    let r = (n * 10000.0).round() / 10000.0;
    if r == r.trunc() && r.abs() < 1e15 {
        format!("{}", r as i64)
    } else {
        let s = format!("{r:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// A float property's value as Godot writes it (`1.0`, `0.25`).
pub fn fmt_float(n: f64) -> String {
    let s = fmt_num(n);
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("nan") { s } else { format!("{s}.0") }
}

pub fn fmt_vec2(x: f64, y: f64) -> String {
    format!("Vector2({}, {})", fmt_num(x), fmt_num(y))
}

pub fn fmt_vec3(x: f64, y: f64, z: f64) -> String {
    format!("Vector3({}, {}, {})", fmt_num(x), fmt_num(y), fmt_num(z))
}

/// A Godot string literal.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `Color(r, g, b, a)` (0..1 floats) as 0xRRGGBBAA.
pub fn color_rgba(v: &Value) -> Option<u32> {
    if v.call_name() != Some("Color") {
        return None;
    }
    let n = v.nums()?;
    let c = |i: usize, d: f64| (n.get(i).copied().unwrap_or(d).clamp(0.0, 1.0) * 255.0).round() as u32;
    Some((c(0, 0.0) << 24) | (c(1, 0.0) << 16) | (c(2, 0.0) << 8) | c(3, 1.0))
}

/// The bytes of a `PackedByteArray(...)`: base64 (Godot 4.3+) or a list of numbers.
pub fn packed_bytes(v: &Value) -> Option<Vec<u8>> {
    let Value::Call(name, args) = v else { return None };
    if name != "PackedByteArray" {
        return None;
    }
    match args.as_slice() {
        [Value::Str(b64)] => base64(b64),
        _ => args.iter().map(|a| a.num().map(|n| n as u8)).collect(),
    }
}

fn base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}
