//! TODO / FIXME / BUG / HACK / XXX / NOTE comments of the workspace (the TODOS panel).

use std::path::PathBuf;

pub const TAGS: &[&str] = &["TODO", "FIXME", "BUG", "HACK", "XXX", "NOTE"];
const COMMENT_STARTS: &[&str] = &["//", "/*", "<!--", "@*", "#", "--"];
const MAX_FILE_SIZE: u64 = 4 * 1024 * 1024;
const MAX_ITEMS: usize = 5000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    /// 0-based line.
    pub line: usize,
    /// Column of the tag, in chars.
    pub col: usize,
    pub tag: &'static str,
    /// What follows the tag (its colon and comment closers dropped).
    pub text: String,
}

/// The tagged comments of one file: a tag right after a comment marker (`// TODO: x`, `/* FIXME */`,
/// `# BUG`), upper case and as a whole word, so `todo` in code or a string's middle doesn't count.
pub fn scan(text: &str) -> Vec<Todo> {
    let mut out = Vec::new();
    for (line_no, line) in text.lines().enumerate() {
        // A block comment's continuation line (` * TODO`) counts too; a `*` elsewhere is multiplication.
        let leading_star = line.trim_start().starts_with('*').then(|| (line.len() - line.trim_start().len(), 1));
        let mut markers: Vec<(usize, usize)> = COMMENT_STARTS.iter().flat_map(|m| line.match_indices(m).map(|(i, _)| (i, m.len()))).chain(leading_star).collect();
        markers.sort_unstable();
        let Some((body, tag)) = markers.into_iter().find_map(|(at, len)| {
            let body = line[at + len..].trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '/' | '!' | '-' | '#'));
            let tag = TAGS.iter().find(|t| body.starts_with(*t) && !body[t.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))?;
            Some((body, *tag))
        }) else {
            continue;
        };
        let tag_at = line.len() - body.len();
        let text = body[tag.len()..]
            .trim_start_matches(|c: char| c == ':' || c.is_whitespace())
            .trim_end()
            .trim_end_matches("*/")
            .trim_end_matches("-->")
            .trim_end_matches("*@")
            .trim_end()
            .to_owned();
        out.push(Todo { line: line_no, col: line[..tag_at].chars().count(), tag, text });
    }
    out
}

/// Every tagged comment in `files`, sorted by path (meant for a background thread).
pub fn scan_files(files: &[PathBuf]) -> Vec<(PathBuf, Todo)> {
    let mut files: Vec<&PathBuf> = files.iter().collect();
    files.sort();
    let mut out = Vec::new();
    for path in files {
        if std::fs::metadata(path).map(|m| m.len() > MAX_FILE_SIZE).unwrap_or(true) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        out.extend(scan(&text).into_iter().map(|t| (path.clone(), t)));
        if out.len() >= MAX_ITEMS {
            out.truncate(MAX_ITEMS);
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(text: &str) -> Vec<(usize, &'static str, String)> {
        scan(text).into_iter().map(|t| (t.line, t.tag, t.text)).collect()
    }

    #[test]
    fn finds_tags_after_comment_markers() {
        let src = "var a = 1; // TODO: rename\n/* FIXME broken */\n# BUG(123) crashes\n<!-- HACK: css -->\n   * NOTE keep\n@* XXX razor *@\n";
        assert_eq!(
            tags(src),
            vec![
                (0, "TODO", "rename".into()),
                (1, "FIXME", "broken".into()),
                (2, "BUG", "(123) crashes".into()),
                (3, "HACK", "css".into()),
                (4, "NOTE", "keep".into()),
                (5, "XXX", "razor".into()),
            ]
        );
        assert_eq!(scan("x // TODO: y")[0].col, 5);
        assert_eq!(tags("a = b * c; // TODO: later"), vec![(0, "TODO", "later".into())]);
    }

    #[test]
    fn ignores_code_lower_case_and_longer_words() {
        assert!(tags("var TODO = 1;\n// todo lower\n// TODOS list\n// BUGGY\nlet s = \"TODO\";\n// see the TODO below").is_empty());
    }
}
