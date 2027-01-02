//! Keeps the language reference in docs/SKILL.md the same as docs/index.html,
//! which is the one to edit. `cargo test` writes the second half of the skill
//! again when the page has changed, and fails that once to say so.
use std::path::Path;

/// What comes after this line in SKILL.md is made here.
const START: &str =
    "<!-- From here on made from docs/index.html by cargo test. Edit that page instead. -->\n";

/// The text between two marks, and what comes after the second.
fn between<'a>(text: &'a str, from: &str, to: &str) -> Option<(&'a str, &'a str)> {
    text.split_once(from)?.1.split_once(to)
}

/// Lines of code on one line each: one that starts with a space goes on from
/// the line before.
fn joined(code: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in code.split("<br>") {
        match lines.last_mut() {
            Some(last) if line.starts_with(' ') => *last += &format!(" {}", line.trim()),
            _ => lines.push(line.trim().into()),
        }
    }
    lines.join("`; `")
}

/// A piece of the page as Markdown on one line. `or` goes where it breaks a line.
fn markdown(html: &str, or: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some((before, after)) = rest.split_once("<code>") {
        let (code, after) = after.split_once("</code>").expect("an open <code>");
        assert!(!code.contains('`'), "a backtick in {code}");
        text += &format!("{before}`{}`", joined(code));
        rest = after;
    }
    text += rest;
    let text = text
        .replace("<br>", or)
        .replace("<p>", " ")
        .replace("</p>", "");
    let words: Vec<_> = text.split_whitespace().collect();
    let text = words.join(" ");
    assert!(
        !["<t", "</", "<a", "<b", "<i", "<s", "<u", "<p"]
            .iter()
            .any(|tag| text.contains(tag)),
        "src/skill.rs does not know a tag in: {text}"
    );
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The cells of a row of a table. The page leaves out the closing tags.
fn cells(row: &str) -> Vec<&str> {
    let row = row.split("</table>").next().unwrap();
    let row = row.split("<tbody>").next().unwrap();
    let (_, row) = row.split_once("<th").expect("a row without a name");
    let (_, row) = row.split_once('>').unwrap();
    row.split("<td>").map(str::trim).collect()
}

fn reference(page: &str) -> String {
    let (body, _) = between(page, "<main>", "</main>").expect("a page without <main>");
    let mut text = String::new();
    for section in body.split("<h2 ").skip(1) {
        let (title, section) = between(section, ">", "</h2>").unwrap();
        text += &format!("\n## {title}\n");
        let (intro, _) = section.split_once("<table").unwrap();
        let intro = intro.split("<h3>").next().unwrap();
        if !intro.trim().is_empty() {
            text += &format!("\n{}\n", markdown(intro, " "));
        }
        let mut listing = false;
        // A heading comes before the table of its group, so after the last
        // row of the one before.
        let groups = section.split("<h3>").enumerate();
        let rows = groups.flat_map(|(i, group)| {
            let (title, rows) = match group.split_once("</h3>") {
                Some((title, rows)) if i > 0 => (Some(title), rows),
                _ => (None, group),
            };
            let rows = rows.split("<tr").skip(1).map(|row| (None, row));
            title.map(|title| (Some(title), "")).into_iter().chain(rows)
        });
        for (title, row) in rows {
            if let Some(title) = title {
                text += &format!("\n### {title}\n\n");
                listing = true;
                continue;
            }
            let cells = cells(row);
            // The heads of the columns.
            if cells.len() == 1 {
                continue;
            }
            if !listing {
                text += "\n";
                listing = true;
            }
            text += &match cells[..] {
                [form, meaning] => {
                    format!("- {}: {}\n", markdown(form, " "), markdown(meaning, " "))
                }
                [name, arguments, returns, example, meaning] => {
                    let name = match markdown(name, " ") {
                        more if more.is_empty() => "  - ".into(),
                        name => format!("- **{}** ", name.replace("`; `", " ")),
                    };
                    let returns = match markdown(returns, "; ") {
                        none if none.is_empty() => none,
                        returns => format!(" → {returns}"),
                    };
                    format!(
                        "{name}{}{returns}. {} E.g. {}\n",
                        markdown(arguments, "; "),
                        markdown(meaning, " "),
                        markdown(example, "; ")
                    )
                }
                _ => panic!("a row with {} cells: {row}", cells.len()),
            };
        }
    }
    text
}

#[test]
fn the_skill_has_the_language_page() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    // Git may have given either file other line ends.
    let read = |name| {
        std::fs::read_to_string(docs.join(name))
            .unwrap()
            .replace("\r\n", "\n")
    };
    let (page, skill) = (read("index.html"), read("SKILL.md"));
    let (own, made) = skill.split_once(START).expect("SKILL.md without its mark");
    let now = reference(&page);
    // Each row with cells is one entry.
    let rows = page.split("<tr").skip(1).filter(|row| row.contains("<td>"));
    let entries = now
        .lines()
        .filter(|line| line.trim_start().starts_with("- "));
    assert_eq!(entries.count(), rows.count());
    if made != now {
        std::fs::write(docs.join("SKILL.md"), format!("{own}{START}{now}")).unwrap();
        panic!("docs/SKILL.md was not the same as docs/index.html. It is now: run the tests again");
    }
}
