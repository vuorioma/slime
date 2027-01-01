use super::Result;
use std::ops::Range;

pub struct Form {
    pub line: usize,
    pub expr: Expr,
}

pub enum Expr {
    /// A name or a number, and what it is as a number if it is one.
    Atom(String, Option<f32>),
    Text(String),
    Call(Vec<Form>),
    Vector(Vec<Form>),
}
impl Form {
    pub fn atom(&self) -> Result<&str> {
        if let Expr::Atom(s, _) = &self.expr {
            Ok(s)
        } else {
            Err("expected a name".into())
        }
    }
    pub fn name(&self) -> Result<&str> {
        let s = self.atom()?;
        if matches!(s, "true" | "false") {
            return Err(format!("{s} is a value and cannot name anything else"));
        }
        if !s.starts_with(|c: char| c.is_alphabetic() || c == '_')
            || !s.chars().all(|c| c.is_alphanumeric() || "_-".contains(c))
        {
            return Err(format!("invalid name '{s}'"));
        }
        Ok(s)
    }
    pub fn vector(&self) -> Result<&[Form]> {
        if let Expr::Vector(v) = &self.expr {
            Ok(v)
        } else {
            Err("expected [...]".into())
        }
    }
    pub fn call(&self) -> Result<(&str, &[Form])> {
        if let Expr::Call(items) = &self.expr {
            if let Some((head, args)) = items.split_first() {
                return Ok((head.atom()?, args));
            }
        }
        Err("expected a nonempty call".into())
    }
    /// Whether it says the same, on whatever line.
    pub fn same(&self, other: &Form) -> bool {
        match (&self.expr, &other.expr) {
            (Expr::Atom(a, _), Expr::Atom(b, _)) | (Expr::Text(a), Expr::Text(b)) => a == b,
            (Expr::Call(a), Expr::Call(b)) | (Expr::Vector(a), Expr::Vector(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same(b))
            }
            _ => false,
        }
    }
    /// Calls `found` with every word in it that could be a name.
    pub fn words<'a>(&'a self, found: &mut impl FnMut(&'a str)) {
        match &self.expr {
            Expr::Atom(s, _) => {
                if s.starts_with(|c: char| c.is_alphabetic() || c == '_') {
                    found(s)
                }
            }
            Expr::Text(_) => {}
            Expr::Call(items) | Expr::Vector(items) => items.iter().for_each(|x| x.words(found)),
        }
    }
    /// The form at this address, if it is this one or in it.
    pub fn at(&self, address: usize) -> Option<&Form> {
        if std::ptr::from_ref(self) as usize == address {
            return Some(self);
        }
        match &self.expr {
            Expr::Call(items) | Expr::Vector(items) => items.iter().find_map(|x| x.at(address)),
            _ => None,
        }
    }
    /// What a definition is called, and what it is the name of: the value of
    /// a def or the body of a defn.
    pub fn definition(&self) -> Option<(&str, &Form)> {
        match self.call().ok()? {
            ("def", [name, value]) => Some((name.atom().ok()?, value)),
            ("defn", [name, _, body]) => Some((name.atom().ok()?, body)),
            _ => None,
        }
    }
}

fn string_literal(chars: &mut impl Iterator<Item = char>, line: usize) -> Result<String> {
    let mut text = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Ok(text),
            '\\' => text.push(match chars.next() {
                Some(c @ ('"' | '\\')) => c,
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                _ => return Err(format!("line {line}: invalid string escape")),
            }),
            _ => text.push(c),
        }
    }
    Err(format!("line {line}: unterminated string"))
}

// A frame per delimiter avoids recursing on malformed source.
pub fn parse(source: &str) -> Result<Vec<Form>> {
    parse_from(1, source)
}

/// The same for a part of a file that starts on this line.
pub fn parse_from(first: usize, source: &str) -> Result<Vec<Form>> {
    let mut stack = vec![('\0', 0, Vec::<Form>::new())];
    for (index, text) in source.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = index + first;
        let mut chars = text.chars().peekable();
        while let Some(token) = chars.next() {
            let form = match token {
                ';' => break,
                c if c.is_whitespace() || c == ',' => continue,
                '"' => Form {
                    line,
                    expr: Expr::Text(string_literal(&mut chars, line)?),
                },
                '(' | '[' => {
                    if stack.len() > 256 {
                        return Err(format!("line {line}: syntax nesting limit exceeded"));
                    }
                    stack.push((if token == '(' { ')' } else { ']' }, line, Vec::new()));
                    continue;
                }
                ')' | ']' => {
                    let (end, start, items) = stack.pop().unwrap();
                    if token != end {
                        return Err(format!("line {line}: unexpected '{token}'"));
                    }
                    Form {
                        line: start,
                        expr: if end == ')' {
                            Expr::Call(items)
                        } else {
                            Expr::Vector(items)
                        },
                    }
                }
                _ => {
                    let mut word = token.to_string();
                    while let Some(c) =
                        chars.next_if(|&c| !c.is_whitespace() && !"()[],;\"".contains(c))
                    {
                        word.push(c);
                    }
                    let number = word.parse().ok();
                    Form {
                        line,
                        expr: Expr::Atom(word, number),
                    }
                }
            };
            stack.last_mut().unwrap().2.push(form);
        }
    }
    let (end, line, forms) = stack.pop().unwrap();
    if end != '\0' {
        return Err(format!("line {line}: missing '{end}'"));
    }
    Ok(forms)
}

/// Where each outermost (...) of a source is, and the line it starts on. This
/// takes a fraction of the time of parsing. None if there is anything else
/// between them, or a bracket or a quote is left open.
pub fn pieces(source: &str) -> Option<Vec<(Range<usize>, usize)>> {
    let bytes = source.as_bytes();
    let mut found = Vec::new();
    let mut at = source.len() - source.trim_start_matches('\u{feff}').len();
    let (mut depth, mut line, mut start) = (0usize, 1, (0, 1));
    while let Some(byte) = bytes.get(at) {
        match byte {
            b'\n' => line += 1,
            b';' => {
                // The end of the line is counted next.
                at += source[at..].find('\n').unwrap_or(source.len() - at);
                continue;
            }
            b'(' | b'[' => {
                if depth == 0 {
                    if *byte == b'[' {
                        return None;
                    }
                    start = (at, line);
                }
                depth += 1;
            }
            b')' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    found.push((start.0..at + 1, start.1));
                }
            }
            b' ' | b'\t' | b'\r' | b',' => {}
            _ if depth == 0 => return None,
            // A string ends on the line it starts on.
            b'"' => loop {
                at += 1;
                match bytes.get(at)? {
                    b'"' => break,
                    b'\\' => at += 1,
                    b'\n' => return None,
                    _ => {}
                }
            },
            _ => {}
        }
        at += 1;
    }
    (depth == 0).then_some(found)
}

/// The name that the text of a definition gives.
pub fn title(text: &str) -> Option<&str> {
    let mut words = tokens(text).map(|(_, word)| word);
    let head = [words.next()?, words.next()?];
    matches!(head, ["(", "def" | "defn"]).then(|| words.next())?
}

/// Each word, string and bracket of a source that parses, and where it is.
pub fn tokens(source: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
    let mut at = 0;
    std::iter::from_fn(move || loop {
        let rest = &source[at..];
        let first = rest.chars().next()?;
        let size = match first {
            ';' => {
                at += rest.find('\n').unwrap_or(rest.len());
                continue;
            }
            c if c.is_whitespace() || c == ',' || c == '\u{feff}' => {
                at += c.len_utf8();
                continue;
            }
            '"' => {
                let mut escaped = false;
                let end = rest[1..].find(|c| {
                    let ends = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    ends
                });
                end.map_or(rest.len(), |end| end + 2)
            }
            '(' | ')' | '[' | ']' => 1,
            _ => rest
                .find(|c: char| c.is_whitespace() || "()[],;\"".contains(c))
                .unwrap_or(rest.len()),
        };
        let place = at..at + size;
        at = place.end;
        return Some((place, &rest[..size]));
    })
}

/// Where the defaults of a function's parameters are in the source. Forms
/// keep only their line, since a large file has millions of them.
pub fn defaults<'a>(source: &'a str, function: &str) -> Vec<(&'a str, Range<usize>)> {
    let mut tokens = tokens(source);
    let mut last = [""; 3];
    let start = ["(", "defn", function];
    while last != start {
        let Some((_, token)) = tokens.next() else {
            return Vec::new();
        };
        last = [last[1], last[2], token];
    }
    let mut found = Vec::new();
    // In the list, a parameter with a default is in brackets of its own: the
    // list is at depth 1, and its name and what follows are at depth 2.
    let (mut depth, mut name) = (0, None);
    // What a :range says is not a default.
    let (mut from, mut key) = (None, "");
    for (place, token) in tokens {
        let closes = matches!(token, ")" | "]");
        depth -= closes as usize;
        if depth == 0 && closes {
            break;
        }
        if depth == 1 && closes {
            (name, key) = (None, "");
        }
        if depth == 2 {
            match name {
                None => name = Some(token),
                Some(_) if token.starts_with(':') => key = token,
                Some(name) => {
                    let start = from.take().unwrap_or(place.start);
                    if matches!(token, "(" | "[") {
                        from = Some(start);
                    } else if key == ":default" {
                        found.push((name, start..place.end));
                    }
                }
            }
        }
        depth += matches!(token, "(" | "[") as usize;
    }
    found
}
