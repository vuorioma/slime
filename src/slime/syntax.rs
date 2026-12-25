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
    let mut stack = vec![('\0', 0, Vec::<Form>::new())];
    for (index, text) in source.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = index + 1;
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

/// Each word, string and bracket of a source that parses, and where it is.
fn tokens(source: &str) -> impl Iterator<Item = (Range<usize>, &str)> {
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
    // In the list, a parameter with a default is a name and a form in
    // brackets: the list is at depth 1, and they are at depth 2.
    let (mut depth, mut name) = (0, None);
    let mut from = None;
    for (place, token) in tokens {
        let closes = matches!(token, ")" | "]");
        depth -= closes as usize;
        if depth == 0 && closes {
            break;
        }
        if depth == 1 && closes {
            name = None;
        }
        if depth == 2 {
            match name {
                None => name = Some(token),
                Some(name) => {
                    let start = from.take().unwrap_or(place.start);
                    if matches!(token, "(" | "[") {
                        from = Some(start);
                    } else {
                        found.push((name, start..place.end));
                    }
                }
            }
        }
        depth += matches!(token, "(" | "[") as usize;
    }
    found
}
