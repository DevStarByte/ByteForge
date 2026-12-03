//! Completion for the markup of Razor files (`.razor`, `.cshtml`), which no language server gives:
//! HTML elements and the app's components after `<`, the closing tag after `</`, attributes inside a tag
//! (the element's own, global ones, Blazor's `@onclick`/`@bind`…, a component's `[Parameter]`s), and
//! directives and code blocks after an `@` that starts a line. C# (in `@code`, `@(…)`, `@name`) is the
//! language server's.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use bf_lsp::{CompletionItem, CompletionKind};

/// A component of the app: a `.razor` file's name and its `[Parameter]` properties.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Component {
    pub name: String,
    pub parameters: Vec<String>,
}

/// Where the caret is in the markup.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Spot {
    /// After `<`: an element or component name.
    TagName,
    /// After `</`: the element left open.
    ClosingTag(String),
    /// Inside the start tag of `tag`, where an attribute goes.
    Attribute { tag: String },
    /// After an `@` that starts a line.
    Directive,
}

/// What to complete at the end of `before` (the text up to the caret), and the byte offset in it where
/// the typed word starts (the completion replaces `start..caret`). None in C# and in text.
pub(crate) fn spot(before: &str) -> Option<(Spot, usize)> {
    if in_code_block(before) {
        return None;
    }
    let bytes = before.as_bytes();
    let mut start = before.len();
    while start > 0 && is_name_byte(bytes[start - 1]) {
        start -= 1;
    }
    let prev = start.checked_sub(1).map(|i| bytes[i]);
    match prev {
        Some(b'<') => Some((Spot::TagName, start)),
        Some(b'/') if start >= 2 && bytes[start - 2] == b'<' => open_element(&before[..start - 2]).map(|name| (Spot::ClosingTag(name), start)),
        Some(b'@') => {
            let at = start - 1;
            if let Some(tag) = start_tag(&before[..at]) {
                // A directive attribute: `@onclick`, `@bind-Value` (the completion replaces the `@` too).
                return Some((Spot::Attribute { tag }, at));
            }
            let line_start = before[..at].rfind('\n').map_or(0, |i| i + 1);
            before[line_start..at].trim().is_empty().then_some((Spot::Directive, start))
        }
        Some(b' ' | b'\t' | b'\n' | b'\r') => start_tag(&before[..start]).map(|tag| (Spot::Attribute { tag }, start)),
        _ => None,
    }
}

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.')
}

/// The name of the start tag the end of `text` is inside of, where an attribute can go (not inside a
/// quoted value).
fn start_tag(text: &str) -> Option<String> {
    let open = text.rfind('<')?;
    let inside = &text[open + 1..];
    if inside.contains('>') {
        return None;
    }
    let name_len = inside.bytes().take_while(|&b| is_name_byte(b)).count();
    if name_len == 0 || !inside.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    // Inside a quoted value the quotes so far are unbalanced.
    let rest = &inside[name_len..];
    if rest.matches('"').count() % 2 == 1 || rest.matches('\'').count() % 2 == 1 {
        return None;
    }
    Some(inside[..name_len].to_owned())
}

/// The innermost element `text` leaves open (void and self-closing elements don't stay open).
fn open_element(text: &str) -> Option<String> {
    let mut stack: Vec<String> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while let Some(j) = text[i..].find('<') {
        let at = i + j;
        let closing = bytes.get(at + 1) == Some(&b'/');
        let name_start = at + if closing { 2 } else { 1 };
        let name_len = text[name_start..].bytes().take_while(|&b| is_name_byte(b)).count();
        i = name_start;
        if name_len == 0 || !bytes[name_start].is_ascii_alphabetic() {
            continue;
        }
        let name = &text[name_start..name_start + name_len];
        let end = text[name_start..].find('>').map(|k| name_start + k);
        if closing {
            if let Some(pos) = stack.iter().rposition(|n| n.eq_ignore_ascii_case(name)) {
                stack.truncate(pos);
            }
        } else if !VOID.contains(&name.to_ascii_lowercase().as_str()) && end.is_none_or(|e| bytes[e - 1] != b'/') {
            stack.push(name.to_owned());
        }
        if let Some(e) = end {
            i = e + 1;
        }
    }
    stack.pop()
}

/// Whether the end of `text` is inside an `@code { … }` or `@functions { … }` block (C#).
fn in_code_block(text: &str) -> bool {
    let mut from = 0;
    while let Some(j) = text[from..].find('@') {
        let at = from + j;
        from = at + 1;
        let rest = &text[at + 1..];
        let keyword = ["code", "functions"].into_iter().find(|k| rest.starts_with(k) && !rest[k.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'));
        let Some(keyword) = keyword else { continue };
        let after = &rest[keyword.len()..];
        let Some(brace) = after.find(|c: char| !c.is_whitespace()).filter(|&k| after[k..].starts_with('{')) else { continue };
        let body_start = at + 1 + keyword.len() + brace + 1;
        match block_end(&text[body_start..]) {
            None => return true,
            Some(len) => from = body_start + len,
        }
    }
    false
}

/// The length of a C# block body up to and including its closing `}`, skipping strings, chars and
/// comments; None when `body` ends inside it.
fn block_end(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut depth = 1;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => i = body[i..].find('\n').map_or(bytes.len(), |k| i + k),
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = body[i + 2..].find("*/").map_or(bytes.len(), |k| i + 2 + k + 1),
            q @ (b'"' | b'\'') => {
                i += 1;
                while i < bytes.len() && bytes[i] != q && bytes[i] != b'\n' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The items for `spot`, with the app's `components`.
pub(crate) fn items(spot: &Spot, components: &[Component]) -> Vec<CompletionItem> {
    match spot {
        Spot::TagName => {
            let mut out: Vec<CompletionItem> = components.iter().map(|c| item(&c.name, &c.name, CompletionKind::Class, "component", false, "0")).collect();
            out.extend(ELEMENTS.iter().map(|(name, _)| item(name, name, CompletionKind::Property, "element", false, "1")));
            out
        }
        Spot::ClosingTag(name) => vec![item(name, &format!("{name}>"), CompletionKind::Property, "close the element", false, "0")],
        Spot::Attribute { tag } => {
            if let Some(component) = components.iter().find(|c| c.name == *tag) {
                let mut out: Vec<CompletionItem> = component.parameters.iter().map(|p| item(p, &format!("{p}=\"$1\""), CompletionKind::Property, "parameter", true, "0")).collect();
                out.extend(["@ref", "@key", "@attributes", "@rendermode"].iter().map(|d| directive_attribute(d)));
                return out;
            }
            let lower = tag.to_ascii_lowercase();
            let own = ELEMENTS.iter().find(|(name, _)| *name == lower).map_or(&[][..], |(_, attrs)| *attrs);
            let mut out: Vec<CompletionItem> = own.iter().map(|a| attribute(a, "0")).collect();
            out.extend(GLOBAL_ATTRIBUTES.iter().filter(|a| !own.contains(a)).map(|a| attribute(a, "1")));
            out.extend(DIRECTIVE_ATTRIBUTES.iter().map(|d| directive_attribute(d)));
            out
        }
        Spot::Directive => DIRECTIVES.iter().map(|(label, body, detail)| item(label, body, CompletionKind::Keyword, detail, body.contains('$'), "0")).collect(),
    }
}

fn item(label: &str, insert: &str, kind: CompletionKind, detail: &str, snippet: bool, group: &str) -> CompletionItem {
    CompletionItem {
        label: label.to_owned(),
        insert_text: insert.to_owned(),
        filter_text: label.to_owned(),
        sort_text: format!("{group}{label}"),
        kind,
        detail: Some(detail.to_owned()),
        text_edit_range: None,
        snippet,
    }
}

fn attribute(name: &str, group: &str) -> CompletionItem {
    if BOOLEAN_ATTRIBUTES.contains(&name) {
        item(name, name, CompletionKind::Property, "attribute", false, group)
    } else {
        item(name, &format!("{name}=\"$1\""), CompletionKind::Property, "attribute", true, group)
    }
}

fn directive_attribute(name: &str) -> CompletionItem {
    item(name, &format!("{name}=\"$1\""), CompletionKind::Event, "Blazor", true, "2")
}

/// A project's component list, with where and when it was read.
type CachedComponents = (PathBuf, Instant, Arc<Vec<Component>>);

/// The components of the project `file` belongs to: each `.razor` file, with the `[Parameter]`
/// properties of its `@code` and of its code-behind (`Name.razor.cs`). Reads files: off the UI thread.
pub(crate) fn components(file: &Path) -> Arc<Vec<Component>> {
    // Asked again with every completion in the markup: a project's list is kept for a few seconds.
    static CACHE: Mutex<Option<CachedComponents>> = Mutex::new(None);
    let project = crate::workbench::razor::project_dir(file);
    if let Some((dir, at, list)) = &*CACHE.lock()
        && *dir == project
        && at.elapsed() < Duration::from_secs(5)
    {
        return list.clone();
    }
    let list = Arc::new(scan(&project));
    *CACHE.lock() = Some((project, Instant::now(), list.clone()));
    list
}

fn scan(project: &Path) -> Vec<Component> {
    let mut files: HashMap<String, PathBuf> = HashMap::new();
    crate::workbench::razor::collect_razor(project, 0, &mut files);
    let mut out: Vec<Component> = files
        .into_iter()
        .filter(|(name, _)| name.starts_with(|c: char| c.is_ascii_uppercase()) && !name.starts_with('_'))
        .map(|(name, path)| {
            let mut source = std::fs::read_to_string(&path).unwrap_or_default();
            let mut behind = path.into_os_string();
            behind.push(".cs");
            source.push_str(&std::fs::read_to_string(behind).unwrap_or_default());
            Component { name, parameters: parameters(&source) }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The names of the `[Parameter]` (and `[CascadingParameter]`, `[EditorRequired]`…) properties in C#.
pub(crate) fn parameters(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(j) = source[from..].find("Parameter") {
        let at = from + j;
        from = at + "Parameter".len();
        // The attribute list `[…Parameter…]` this is in.
        let Some(open) = source[..at].rfind('[') else { continue };
        if source[open..at].contains(']') || !source[from..].trim_start().starts_with([']', ',', '(']) {
            continue;
        }
        let Some(close) = source[from..].find(']').map(|k| from + k) else { continue };
        // `public Type Name { get; set; }`: the name is the word before the `{`.
        let rest = &source[close + 1..];
        let Some(brace) = rest.find(['{', ';', '(']).filter(|&k| rest.as_bytes()[k] == b'{') else { continue };
        // Past further attributes on the same property: `[Parameter] [EditorRequired] public …`.
        let decl = rest[..brace].rsplit(']').next().unwrap_or_default().trim_end();
        if let Some(name) = decl.rsplit(|c: char| c.is_whitespace()).next().filter(|n| n.starts_with(|c: char| c.is_alphabetic() || c == '_') && n.chars().all(|c| c.is_alphanumeric() || c == '_'))
            && !out.iter().any(|o| o == name)
        {
            out.push(name.to_owned());
        }
    }
    out
}

const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"];

const BOOLEAN_ATTRIBUTES: &[&str] = &["disabled", "checked", "readonly", "required", "hidden", "autofocus", "multiple", "selected", "novalidate", "open", "defer", "async", "controls", "autoplay", "loop", "muted", "inert"];

const GLOBAL_ATTRIBUTES: &[&str] = &["class", "id", "style", "title", "role", "tabindex", "hidden", "lang", "dir", "draggable", "contenteditable", "spellcheck", "translate", "accesskey", "inert", "aria-label", "aria-hidden", "aria-describedby", "aria-labelledby", "aria-expanded", "aria-current", "data-"];

/// Blazor's directive attributes on elements: events, binding and the rest.
const DIRECTIVE_ATTRIBUTES: &[&str] = &[
    "@onclick", "@ondblclick", "@onchange", "@oninput", "@onsubmit", "@onfocus", "@onblur", "@onkeydown", "@onkeyup", "@onkeypress",
    "@onmousedown", "@onmouseup", "@onmouseover", "@onmouseout", "@onmousemove", "@oncontextmenu", "@onwheel", "@onscroll",
    "@ondrag", "@ondragstart", "@ondragend", "@ondragover", "@ondrop", "@onpointerdown", "@onpointerup", "@ontouchstart", "@ontouchend",
    "@onclick:preventDefault", "@onclick:stopPropagation", "@onsubmit:preventDefault",
    "@bind", "@bind:event", "@bind:format", "@bind:after", "@bind:get", "@bind:set", "@bind-value", "@ref", "@key", "@attributes", "@formname",
];

/// Directives and code blocks after an `@` that starts a line: (label, snippet body, description).
const DIRECTIVES: &[(&str, &str, &str)] = &[
    ("page", "page \"/$1\"", "the component's route"),
    ("using", "using $1", "import a namespace"),
    ("inject", "inject ${1:Type} ${2:Name}", "a service from dependency injection"),
    ("code", "code {\n    $0\n}", "the component's C# members"),
    ("inherits", "inherits $1", "the base class"),
    ("implements", "implements $1", "an interface"),
    ("layout", "layout $1", "the layout component"),
    ("attribute", "attribute [$1]", "a class attribute"),
    ("namespace", "namespace $1", "the component's namespace"),
    ("typeparam", "typeparam ${1:TItem}", "a generic type parameter"),
    ("rendermode", "rendermode ${1:InteractiveServer}", "where the component runs"),
    ("preservewhitespace", "preservewhitespace ${1:true}", "keep whitespace in the markup"),
    ("if", "if (${1:condition})\n{\n    $0\n}", "markup on a condition"),
    ("foreach", "foreach (var ${1:item} in ${2:items})\n{\n    $0\n}", "markup for each item"),
    ("for", "for (var ${1:i} = 0; $1 < ${2:count}; $1++)\n{\n    $0\n}", "a counted loop"),
    ("while", "while (${1:condition})\n{\n    $0\n}", "a loop"),
    ("switch", "switch (${1:value})\n{\n    case $2:\n        $0\n        break;\n}", "markup by value"),
    ("try", "try\n{\n    $0\n}\ncatch (Exception ex)\n{\n}", "catch errors while rendering"),
    ("{", "{\n    $0\n}", "a C# block"),
];

/// HTML elements and their own attributes.
const ELEMENTS: &[(&str, &[&str])] = &[
    ("a", &["href", "target", "rel", "download", "hreflang", "type"]),
    ("abbr", &[]),
    ("article", &[]),
    ("aside", &[]),
    ("audio", &["src", "controls", "autoplay", "loop", "muted", "preload"]),
    ("b", &[]),
    ("blockquote", &["cite"]),
    ("body", &[]),
    ("br", &[]),
    ("button", &["type", "disabled", "name", "value", "form", "autofocus"]),
    ("canvas", &["width", "height"]),
    ("caption", &[]),
    ("code", &[]),
    ("col", &["span"]),
    ("colgroup", &["span"]),
    ("datalist", &[]),
    ("dd", &[]),
    ("details", &["open"]),
    ("dialog", &["open"]),
    ("div", &[]),
    ("dl", &[]),
    ("dt", &[]),
    ("em", &[]),
    ("fieldset", &["disabled", "name"]),
    ("figcaption", &[]),
    ("figure", &[]),
    ("footer", &[]),
    ("form", &["action", "method", "enctype", "novalidate", "target", "autocomplete"]),
    ("h1", &[]),
    ("h2", &[]),
    ("h3", &[]),
    ("h4", &[]),
    ("h5", &[]),
    ("h6", &[]),
    ("head", &[]),
    ("header", &[]),
    ("hr", &[]),
    ("i", &[]),
    ("iframe", &["src", "width", "height", "allow", "loading", "sandbox"]),
    ("img", &["src", "alt", "width", "height", "loading", "srcset", "sizes"]),
    ("input", &["type", "name", "value", "placeholder", "disabled", "readonly", "required", "checked", "min", "max", "step", "pattern", "maxlength", "minlength", "autocomplete", "autofocus", "multiple", "accept", "list", "form"]),
    ("label", &["for"]),
    ("legend", &[]),
    ("li", &["value"]),
    ("link", &["rel", "href", "type", "media"]),
    ("main", &[]),
    ("mark", &[]),
    ("meta", &["name", "content", "charset"]),
    ("nav", &[]),
    ("noscript", &[]),
    ("ol", &["start", "reversed", "type"]),
    ("optgroup", &["label", "disabled"]),
    ("option", &["value", "selected", "disabled", "label"]),
    ("output", &["for", "name"]),
    ("p", &[]),
    ("picture", &[]),
    ("pre", &[]),
    ("progress", &["value", "max"]),
    ("script", &["src", "type", "defer", "async"]),
    ("section", &[]),
    ("select", &["name", "disabled", "required", "multiple", "size"]),
    ("small", &[]),
    ("source", &["src", "type", "srcset", "media"]),
    ("span", &[]),
    ("strong", &[]),
    ("style", &[]),
    ("sub", &[]),
    ("summary", &[]),
    ("sup", &[]),
    ("svg", &["width", "height", "viewBox", "fill", "xmlns"]),
    ("table", &[]),
    ("tbody", &[]),
    ("td", &["colspan", "rowspan", "headers"]),
    ("template", &[]),
    ("textarea", &["name", "rows", "cols", "placeholder", "disabled", "readonly", "required", "maxlength", "wrap"]),
    ("tfoot", &[]),
    ("th", &["colspan", "rowspan", "scope", "headers"]),
    ("thead", &[]),
    ("time", &["datetime"]),
    ("title", &[]),
    ("tr", &[]),
    ("u", &[]),
    ("ul", &[]),
    ("video", &["src", "controls", "autoplay", "loop", "muted", "poster", "width", "height", "preload"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The spot at the `|` in `text`, and the word typed there.
    fn at(text: &str) -> Option<(Spot, String)> {
        let caret = text.find('|').unwrap();
        let before = &text[..caret];
        spot(before).map(|(s, start)| (s, before[start..].to_owned()))
    }

    #[test]
    fn tag_names_after_a_less_than() {
        assert_eq!(at("<p>Hi</p>\n<|"), Some((Spot::TagName, "".into())));
        assert_eq!(at("<p>Hi</p>\n<di|"), Some((Spot::TagName, "di".into())));
        assert_eq!(at("<p>Grüße</p>\n<Coun|"), Some((Spot::TagName, "Coun".into())), "non-ASCII before the caret");
    }

    #[test]
    fn closing_tags_close_the_open_element() {
        assert_eq!(at("<div>\n  <p>a</p>\n  <br>\n  <img src=\"x\" />\n</|"), Some((Spot::ClosingTag("div".into()), "".into())));
        assert_eq!(at("<ul><li>a</li><li>b</|"), Some((Spot::ClosingTag("li".into()), "".into())));
        assert_eq!(at("<p></p></|"), None, "nothing open");
    }

    #[test]
    fn attributes_inside_a_start_tag() {
        assert_eq!(at("<input |"), Some((Spot::Attribute { tag: "input".into() }, "".into())));
        assert_eq!(at("<input type=\"text\" pla|"), Some((Spot::Attribute { tag: "input".into() }, "pla".into())));
        assert_eq!(at("<button @onc|"), Some((Spot::Attribute { tag: "button".into() }, "@onc".into())), "directive attributes take the @");
        assert_eq!(at("<Counter\n    Inc|"), Some((Spot::Attribute { tag: "Counter".into() }, "Inc".into())), "over lines");
        assert_eq!(at("<input value=\"a b|"), None, "inside a quoted value");
        assert_eq!(at("<p>some text|"), None, "text");
        assert_eq!(at("<p>some text |"), None, "text after a space");
    }

    #[test]
    fn directives_after_an_at_starting_a_line() {
        assert_eq!(at("@|"), Some((Spot::Directive, "".into())));
        assert_eq!(at("<p></p>\n  @pa|"), Some((Spot::Directive, "pa".into())));
        assert_eq!(at("<p>Count: @cur|"), None, "an expression is C#");
    }

    #[test]
    fn nothing_inside_code_blocks() {
        assert_eq!(at("<p></p>\n@code {\n    List<|"), None);
        assert_eq!(at("@code {\n    string s = \"}\"; // }\n    if (a < b) { }\n    <|"), None, "braces in strings and comments");
        assert_eq!(at("@code {\n    int x;\n}\n<|"), Some((Spot::TagName, "".into())), "after the block");
        assert_eq!(at("@functions{\n    <|"), None);
    }

    #[test]
    fn items_for_each_spot() {
        let components = vec![Component { name: "Counter".into(), parameters: vec!["IncrementAmount".into()] }];
        let labels = |s: &Spot| items(s, &components).into_iter().map(|i| i.label).collect::<Vec<_>>();
        let tags = labels(&Spot::TagName);
        assert!(tags.contains(&"Counter".into()) && tags.contains(&"div".into()));
        let input = items(&Spot::Attribute { tag: "input".into() }, &components);
        let placeholder = input.iter().find(|i| i.label == "placeholder").unwrap();
        assert_eq!((placeholder.insert_text.as_str(), placeholder.snippet), ("placeholder=\"$1\"", true));
        assert_eq!(input.iter().find(|i| i.label == "disabled").unwrap().insert_text, "disabled", "boolean attributes have no value");
        assert!(input.iter().any(|i| i.label == "@bind") && input.iter().any(|i| i.label == "class"));
        let counter = labels(&Spot::Attribute { tag: "Counter".into() });
        assert!(counter.contains(&"IncrementAmount".into()) && !counter.contains(&"class".into()), "{counter:?}");
        assert_eq!(items(&Spot::ClosingTag("div".into()), &components)[0].insert_text, "div>");
        assert!(labels(&Spot::Directive).contains(&"code".into()));
    }

    #[test]
    fn parameters_of_a_component() {
        let source = "@code {\n    [Parameter] public int IncrementAmount { get; set; } = 1;\n    [Parameter, EditorRequired] public string Title { get; set; } = \"\";\n    [Parameter]\n    public RenderFragment? ChildContent { get; set; }\n    [CascadingParameter] public Theme? Theme { get; set; }\n    private int count;\n    [Parameter(CaptureUnmatchedValues = true)] public Dictionary<string, object>? Extra { get; set; }\n}\n";
        assert_eq!(parameters(source), ["IncrementAmount", "Title", "ChildContent", "Theme", "Extra"]);
    }
}
