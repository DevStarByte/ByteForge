//! Godot 4 scenes (`.tscn`) for the scene designer: the sections of the file and the node tree they make,
//! read with where everything is, and edits that change only the text they touch (the rest of the file stays
//! byte for byte, as Godot wrote it). Nodes are found by their index in [`Scene::nodes`] (file order).

mod catalog;
mod layout;
mod raster;
mod values;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub use catalog::*;
pub use layout::*;
pub use raster::*;
pub use values::*;

/// `key = value` in a section; the value is kept as written (it may span lines).
#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub key: String,
    pub value: String,
    /// The whole line(s), with the line break.
    pub range: Range<usize>,
}

/// `[tag attr=value ...]` and the properties under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub tag: String,
    /// Attributes as written (`name`, `"Player"` with its quotes).
    pub attrs: Vec<(String, String)>,
    pub props: Vec<Prop>,
    /// From the `[` to where the next section starts (blank lines included).
    pub range: Range<usize>,
    /// Just after the header line's break.
    pub header_end: usize,
}

impl Section {
    /// An attribute's raw text (`"Player"`, `ExtResource("1")`).
    pub fn attr_raw(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    /// An attribute as a string (quotes removed).
    pub fn attr(&self, key: &str) -> Option<String> {
        let raw = self.attr_raw(key)?;
        match Value::parse(raw)? {
            Value::Str(s) | Value::StringName(s) | Value::NodePath(s) => Some(s),
            _ => Some(raw.to_owned()),
        }
    }

    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props.iter().find(|p| p.key == key).map(|p| p.value.as_str())
    }

    pub fn value(&self, key: &str) -> Option<Value> {
        Value::parse(self.prop(key)?)
    }

    /// Where the props end (new ones go here).
    fn props_end(&self) -> usize {
        self.props.last().map_or(self.header_end, |p| p.range.end)
    }
}

/// A node of the scene tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Its `[node]` section in [`Scene::sections`].
    pub section: usize,
    pub name: String,
    /// `type="..."` (none on instanced scenes and on nodes of an inherited scene).
    pub ty: Option<String>,
    /// The id of `instance=ExtResource("id")`.
    pub instance: Option<String>,
    /// Its path from the root as Godot writes `parent=` for its children: `.` for the root, `A/B` below it.
    pub path: String,
    /// Its parent in [`Scene::nodes`] (none for the root, and for a node whose parent isn't in the file).
    pub parent: Option<usize>,
    pub depth: usize,
}

#[derive(Clone, Debug)]
pub struct Scene {
    pub text: String,
    pub sections: Vec<Section>,
    pub nodes: Vec<Node>,
}

/// One change to the text: replace `range` with `text`.
type Edit = (Range<usize>, String);

fn apply(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by(|a, b| b.0.start.cmp(&a.0.start).then(b.0.end.cmp(&a.0.end)));
    let mut out = text.to_owned();
    for (r, t) in edits {
        out.replace_range(r, &t);
    }
    out
}

/// The end of a value starting at `i` (brackets and strings may carry it over lines): the index of the line
/// break that ends it, or the text's end.
fn value_end(s: &[u8], mut i: usize) -> usize {
    let mut depth = 0i32;
    let mut in_str = false;
    while i < s.len() {
        let c = s[i];
        if in_str {
            match c {
                b'\\' => i += 1,
                b'"' => in_str = false,
                _ => {}
            }
        } else {
            match c {
                b'"' => in_str = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                b'\n' if depth <= 0 => return i,
                _ => {}
            }
        }
        i += 1;
    }
    s.len()
}

fn line_end(s: &[u8], i: usize) -> usize {
    s[i..].iter().position(|&c| c == b'\n').map_or(s.len(), |p| i + p + 1)
}

/// The attributes inside a section header (`name="A" type="B" instance=ExtResource("1")`).
fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let ks = i;
        while i < b.len() && b[i] != b'=' && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            break;
        }
        let key = s[ks..i].to_owned();
        i += 1;
        let vs = i;
        let mut depth = 0;
        let mut in_str = false;
        while i < b.len() {
            let c = b[i];
            if in_str {
                if c == b'\\' {
                    i += 1;
                } else if c == b'"' {
                    in_str = false;
                }
            } else if c == b'"' {
                in_str = true;
            } else if c == b'(' || c == b'[' {
                depth += 1;
            } else if c == b')' || c == b']' {
                depth -= 1;
            } else if c.is_ascii_whitespace() && depth == 0 {
                break;
            }
            i += 1;
        }
        out.push((key, s[vs..i].to_owned()));
    }
    out
}

/// The end of a header starting at `[` (the matching `]`, strings skipped).
fn header_close(s: &[u8], start: usize) -> Option<usize> {
    let mut in_str = false;
    let mut depth = 0;
    let mut i = start;
    while i < s.len() {
        let c = s[i];
        if in_str {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
        } else {
            match c {
                b'"' => in_str = true,
                b'[' | b'(' => depth += 1,
                b')' => depth -= 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                b'\n' => return None,
                _ => {}
            }
        }
        i += 1;
    }
    None
}

impl Scene {
    pub fn parse(text: &str) -> Result<Scene, String> {
        let s = text.as_bytes();
        let mut sections: Vec<Section> = Vec::new();
        let mut i = 0;
        let mut line = 1;
        while i < s.len() {
            let end = line_end(s, i);
            let trimmed = text[i..end].trim();
            if trimmed.is_empty() || trimmed.starts_with(';') {
                i = end;
                line += 1;
                continue;
            }
            if s[i] == b'[' {
                let close = header_close(s, i).ok_or_else(|| format!("line {line}: the section header isn't closed with ]"))?;
                let inner = &text[i + 1..close];
                let (tag, rest) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
                if let Some(prev) = sections.last_mut() {
                    prev.range.end = i;
                }
                let header_end = line_end(s, close);
                sections.push(Section { tag: tag.to_owned(), attrs: parse_attrs(rest), props: Vec::new(), range: i..s.len(), header_end });
                i = header_end;
                line += 1;
                continue;
            }
            let Some(section) = sections.last_mut() else {
                return Err(format!("line {line}: \"{}\" comes before the first [section]", trimmed.chars().take(40).collect::<String>()));
            };
            let Some(eq) = text[i..end].find('=') else {
                return Err(format!("line {line}: expected key = value, found \"{}\"", trimmed.chars().take(40).collect::<String>()));
            };
            let key = text[i..i + eq].trim().to_owned();
            let vstart = i + eq + 1;
            let vend = value_end(s, vstart);
            let value = text[vstart..vend].trim().to_owned();
            line += text[i..vend].matches('\n').count() + 1;
            let next = if vend < s.len() { vend + 1 } else { vend };
            section.props.push(Prop { key, value, range: i..next });
            i = next;
        }
        match sections.first() {
            Some(first) if first.tag == "gd_scene" => {}
            Some(first) => return Err(format!("this is a [{}] file, not a scene ([gd_scene])", first.tag)),
            None => return Err("the file is empty".into()),
        }
        let mut nodes: Vec<Node> = Vec::new();
        for (ix, sec) in sections.iter().enumerate().filter(|(_, s)| s.tag == "node") {
            let name = sec.attr("name").unwrap_or_default();
            let parent_path = sec.attr("parent");
            let (path, parent, depth) = match &parent_path {
                None => (".".to_owned(), None, 0),
                Some(p) => {
                    let path = if p == "." { name.clone() } else { format!("{p}/{name}") };
                    let parent = nodes.iter().position(|n| n.path == *p);
                    (path, parent, parent.map_or(1, |q| nodes[q].depth + 1))
                }
            };
            let instance = sec.attr_raw("instance").and_then(Value::parse).and_then(|v| v.resource().map(|(_, id)| id.to_owned()));
            nodes.push(Node { section: ix, name, ty: sec.attr("type"), instance, path, parent, depth });
        }
        if nodes.is_empty() {
            return Err("the scene has no nodes".into());
        }
        Ok(Scene { text: text.to_owned(), sections, nodes })
    }

    pub fn section(&self, node: usize) -> &Section {
        &self.sections[self.nodes[node].section]
    }

    pub fn prop(&self, node: usize, key: &str) -> Option<&str> {
        self.section(node).prop(key)
    }

    pub fn value(&self, node: usize, key: &str) -> Option<Value> {
        self.section(node).value(key)
    }

    pub fn children(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes.iter().enumerate().filter(move |(_, n)| n.parent == Some(node)).map(|(i, _)| i)
    }

    /// The node and everything under it, in file order.
    pub fn subtree(&self, node: usize) -> Vec<usize> {
        let mut out = vec![node];
        let mut i = 0;
        while i < out.len() {
            let n = out[i];
            out.extend(self.children(n));
            i += 1;
        }
        out.sort_unstable();
        out
    }

    /// Whether `node` is `ancestor` or under it.
    pub fn is_within(&self, node: usize, ancestor: usize) -> bool {
        let mut at = Some(node);
        while let Some(n) = at {
            if n == ancestor {
                return true;
            }
            at = self.nodes[n].parent;
        }
        false
    }

    /// The node at a line of the text (0-based), for following the code's caret.
    pub fn at_line(&self, line: usize) -> Option<usize> {
        let offset = self.text.split_inclusive('\n').take(line).map(str::len).sum::<usize>();
        self.nodes.iter().rposition(|n| self.sections[n.section].range.start <= offset && offset < self.sections[n.section].range.end.max(self.sections[n.section].range.start + 1))
    }

    /// The 0-based line a node's header is on.
    pub fn line_of(&self, node: usize) -> usize {
        self.text[..self.section(node).range.start].matches('\n').count()
    }

    pub fn ext_resource(&self, id: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.tag == "ext_resource" && s.attr("id").as_deref() == Some(id))
    }

    pub fn sub_resource(&self, id: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.tag == "sub_resource" && s.attr("id").as_deref() == Some(id))
    }

    /// The `res://` path of an `ExtResource("id")` value.
    pub fn ext_path(&self, v: &Value) -> Option<String> {
        match v.resource()? {
            (true, id) => self.ext_resource(id)?.attr("path"),
            _ => None,
        }
    }

    /// The `res://` path of the scene a node instances.
    pub fn instance_path(&self, node: usize) -> Option<String> {
        self.ext_resource(self.nodes[node].instance.as_deref()?)?.attr("path")
    }

    /// The node's script (`res://...`), if it has one.
    pub fn script_path(&self, node: usize) -> Option<String> {
        self.ext_path(&self.value(node, "script")?)
    }

    /// The label of a node in the tree: its name, and its type or the scene it instances.
    pub fn type_label(&self, node: usize) -> String {
        let n = &self.nodes[node];
        match (&n.ty, self.instance_path(node)) {
            (Some(t), _) => t.clone(),
            (None, Some(p)) => p.rsplit('/').next().unwrap_or(&p).to_owned(),
            (None, None) => String::new(),
        }
    }

    fn sibling_names(&self, parent: Option<usize>, except: Option<usize>) -> HashSet<String> {
        self.nodes.iter().enumerate().filter(|(i, n)| n.parent == parent && Some(*i) != except).map(|(_, n)| n.name.clone()).collect()
    }

    /// `name`, or `name2`, `name3`... when a sibling already has it (as Godot names duplicates).
    pub fn unique_name(&self, parent: Option<usize>, name: &str, except: Option<usize>) -> String {
        let taken = self.sibling_names(parent, except);
        if !taken.contains(name) {
            return name.to_owned();
        }
        let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let base = if base.is_empty() { name } else { base };
        (2..).map(|n| format!("{base}{n}")).find(|c| !taken.contains(c)).unwrap_or_default()
    }

    // ───────────── edits (each returns the new text) ─────────────

    /// Sets (`Some`) or removes (`None`) properties of a section, keeping their place; new ones go last.
    pub fn set_section_props(&self, section: usize, changes: &[(&str, Option<String>)]) -> String {
        let sec = &self.sections[section];
        let mut edits = Vec::new();
        let mut added = String::new();
        for (key, value) in changes {
            match (sec.props.iter().find(|p| p.key == *key), value) {
                (Some(p), Some(v)) => edits.push((p.range.clone(), format!("{key} = {v}\n"))),
                (Some(p), None) => edits.push((p.range.clone(), String::new())),
                (None, Some(v)) => added.push_str(&format!("{key} = {v}\n")),
                (None, None) => {}
            }
        }
        if !added.is_empty() {
            let at = sec.props_end();
            // The last line of the file without a break.
            if at > 0 && !self.text[..at].ends_with('\n') {
                added.insert(0, '\n');
            }
            edits.push((at..at, added));
        }
        apply(&self.text, edits)
    }

    pub fn set_props(&self, node: usize, changes: &[(&str, Option<String>)]) -> String {
        self.set_section_props(self.nodes[node].section, changes)
    }

    /// The header of a section with `key` set to `raw` (or removed).
    fn header_with(&self, section: usize, key: &str, raw: Option<&str>) -> Edit {
        let sec = &self.sections[section];
        let mut attrs = sec.attrs.clone();
        match (attrs.iter().position(|(k, _)| k == key), raw) {
            (Some(i), Some(v)) => attrs[i].1 = v.to_owned(),
            (Some(i), None) => {
                attrs.remove(i);
            }
            (None, Some(v)) => attrs.push((key.to_owned(), v.to_owned())),
            (None, None) => {}
        }
        let close = header_close(self.text.as_bytes(), sec.range.start).unwrap_or(sec.range.start);
        (sec.range.start..close + 1, header_text(&sec.tag, &attrs))
    }

    /// Edits that move a subtree's paths from `old` to `new` (its descendants' `parent=`, connections and
    /// `[editable]`), except the sections in `skip`.
    fn repath(&self, old: &str, new: &str, skip: &HashSet<usize>) -> Vec<Edit> {
        let moved = |p: &str| -> Option<String> {
            if p == old {
                Some(new.to_owned())
            } else {
                p.strip_prefix(old).filter(|r| r.starts_with('/')).map(|r| format!("{new}{r}"))
            }
        };
        let mut edits = Vec::new();
        for (ix, sec) in self.sections.iter().enumerate() {
            if skip.contains(&ix) {
                continue;
            }
            let keys: &[&str] = match sec.tag.as_str() {
                "node" => &["parent"],
                "connection" => &["from", "to"],
                "editable" => &["path"],
                _ => &[],
            };
            let mut attrs = sec.attrs.clone();
            let mut changed = false;
            for key in keys {
                if let Some(p) = sec.attr(key)
                    && let Some(n) = moved(&p)
                    && let Some(a) = attrs.iter_mut().find(|(k, _)| k == key)
                {
                    a.1 = quote(&n);
                    changed = true;
                }
            }
            if changed {
                let close = header_close(self.text.as_bytes(), sec.range.start).unwrap_or(sec.range.start);
                edits.push((sec.range.start..close + 1, header_text(&sec.tag, &attrs)));
            }
        }
        edits
    }

    pub fn rename(&self, node: usize, name: &str) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() || name.contains(['.', ':', '@', '/', '"', '%']) {
            return Err(format!("\"{name}\" isn't a valid node name (it can't be empty or have . : @ / \" %)."));
        }
        let n = &self.nodes[node];
        if n.name == name {
            return Ok(self.text.clone());
        }
        if self.sibling_names(n.parent, Some(node)).contains(name) {
            return Err(format!("A sibling is already called \"{name}\"."));
        }
        let mut edits = vec![self.header_with(n.section, "name", Some(&quote(name)))];
        if n.parent.is_some() || self.section(node).attr("parent").is_some() {
            let new_path = match n.path.rsplit_once('/') {
                Some((p, _)) => format!("{p}/{name}"),
                None => name.to_owned(),
            };
            edits.extend(self.repath(&n.path, &new_path, &HashSet::from([n.section])));
        }
        Ok(apply(&self.text, edits))
    }

    /// Removes nodes with everything under them, and the connections to and from them.
    pub fn remove(&self, nodes: &[usize]) -> Result<String, String> {
        if nodes.contains(&0) {
            return Err("The root node can't be deleted.".into());
        }
        let mut gone: Vec<usize> = nodes.iter().flat_map(|&n| self.subtree(n)).collect();
        gone.sort_unstable();
        gone.dedup();
        let paths: Vec<&str> = gone.iter().map(|&n| self.nodes[n].path.as_str()).collect();
        let hits = |p: &str| paths.iter().any(|g| p == *g || p.strip_prefix(g).is_some_and(|r| r.starts_with('/')));
        let mut edits: Vec<Edit> = gone.iter().map(|&n| (self.section(n).range.clone(), String::new())).collect();
        for sec in &self.sections {
            let refers = match sec.tag.as_str() {
                "connection" => sec.attr("from").is_some_and(|p| hits(&p)) || sec.attr("to").is_some_and(|p| hits(&p)),
                "editable" => sec.attr("path").is_some_and(|p| hits(&p)),
                _ => false,
            };
            if refers {
                edits.push((sec.range.clone(), String::new()));
            }
        }
        Ok(tidy_end(apply(&self.text, edits)))
    }

    /// Where a new section goes to come right after `node`'s subtree, and the text to put around it.
    fn after_subtree(&self, node: usize) -> usize {
        let last = *self.subtree(node).last().unwrap_or(&node);
        self.section(last).range.end
    }

    /// Inserts section texts (each `[...]\nprops\n`) at `at`, with Godot's blank line between sections.
    fn insert_sections(&self, at: usize, sections: &[String]) -> Edit {
        let mut body: String = sections.iter().map(|s| format!("{s}\n")).collect();
        if at >= self.text.len() {
            // At the end: a blank line before, none after.
            body.pop();
            let lead = if self.text.ends_with("\n\n") {
                ""
            } else if self.text.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            body.insert_str(0, lead);
            return (self.text.len()..self.text.len(), body);
        }
        (at..at, body)
    }

    /// The text of a subtree's sections, re-rooted: its top node renamed to `name` under the path `parent`
    /// (with `unique_id` attributes dropped, since copies need their own).
    fn subtree_text(&self, node: usize, name: &str, parent: &str) -> Vec<String> {
        let old = &self.nodes[node].path;
        let new = if parent == "." { name.to_owned() } else { format!("{parent}/{name}") };
        self.subtree(node)
            .into_iter()
            .map(|n| {
                let sec = self.section(n);
                let mut attrs: Vec<(String, String)> = sec.attrs.iter().filter(|(k, _)| k != "unique_id").cloned().collect();
                if n == node {
                    set_attr(&mut attrs, "name", quote(name));
                    set_attr(&mut attrs, "parent", quote(parent));
                } else if let Some(p) = sec.attr("parent") {
                    let moved = if p == *old { new.clone() } else { p.strip_prefix(old.as_str()).map_or(p.clone(), |r| format!("{new}{r}")) };
                    set_attr(&mut attrs, "parent", quote(&moved));
                }
                let props: String = sec.props.iter().map(|p| self.text[p.range.clone()].to_owned()).collect();
                let mut s = header_text(&sec.tag, &attrs);
                s.push('\n');
                s.push_str(&props);
                if !s.ends_with('\n') {
                    s.push('\n');
                }
                s
            })
            .collect()
    }

    /// Copies a node (and what's under it) next to itself; returns the text and the copy's index.
    pub fn duplicate(&self, node: usize) -> Result<(String, usize), String> {
        let n = &self.nodes[node];
        let Some(parent) = n.parent else { return Err("The root node can't be duplicated.".into()) };
        let name = self.unique_name(Some(parent), &n.name, None);
        let sections = self.subtree_text(node, &name, &self.nodes[parent].path);
        let at = self.after_subtree(node);
        let text = apply(&self.text, vec![self.insert_sections(at, &sections)]);
        let index = self.subtree(node).last().copied().unwrap_or(node) + 1;
        Ok((text, index))
    }

    /// Adds a node as the last child of `parent`; returns the text and its index.
    pub fn add_node(&self, parent: usize, ty: &str, name: &str, props: &[(&str, String)]) -> (String, usize) {
        let name = self.unique_name(Some(parent), name, None);
        let attrs = vec![("name".to_owned(), quote(&name)), ("type".to_owned(), quote(ty)), ("parent".to_owned(), quote(&self.nodes[parent].path))];
        self.insert_node(parent, attrs, props)
    }

    fn insert_node(&self, parent: usize, attrs: Vec<(String, String)>, props: &[(&str, String)]) -> (String, usize) {
        let mut s = header_text("node", &attrs);
        s.push('\n');
        for (k, v) in props {
            s.push_str(&format!("{k} = {v}\n"));
        }
        let at = self.after_subtree(parent);
        let text = apply(&self.text, vec![self.insert_sections(at, &[s])]);
        (text, self.subtree(parent).last().copied().unwrap_or(parent) + 1)
    }

    /// The scene with an `[ext_resource]` for `path` (reusing one that's there); returns it and the id.
    pub fn with_ext_resource(&self, ty: &str, path: &str) -> (Scene, String) {
        if let Some(sec) = self.sections.iter().find(|s| s.tag == "ext_resource" && s.attr("path").as_deref() == Some(path))
            && let Some(id) = sec.attr("id")
        {
            return (self.clone(), id);
        }
        let taken: HashSet<String> = self.sections.iter().filter(|s| s.tag == "ext_resource").filter_map(|s| s.attr("id")).collect();
        let count = taken.len() + 1;
        // Godot's own ids look like "2_k3x9a": a number and a few letters from the path.
        let mut hash: u32 = 2166136261;
        for b in path.bytes() {
            hash = (hash ^ b as u32).wrapping_mul(16777619);
        }
        let letters: String = (0..5).map(|i| (b'a' + ((hash >> (i * 5)) % 26) as u8) as char).collect();
        let id = (count..).map(|n| format!("{n}_{letters}")).find(|c| !taken.contains(c)).unwrap_or_default();
        let header = header_text("ext_resource", &[("type".into(), quote(ty)), ("path".into(), quote(path)), ("id".into(), quote(&id))]);
        let last_ext = self.sections.iter().rposition(|s| s.tag == "ext_resource");
        let mut edits = Vec::new();
        match last_ext {
            // Right after the last one, on the next line (ext_resources stay together).
            Some(i) => {
                let sec = &self.sections[i];
                let at = sec.props_end();
                edits.push((at..at, format!("{header}\n")));
            }
            None => {
                let at = self.sections[0].range.end;
                edits.push(self.insert_sections(at, &[format!("{header}\n")]));
            }
        }
        // load_steps (when written) counts the resources and the scene.
        if self.sections[0].attr_raw("load_steps").is_some() {
            let steps = self.sections.iter().filter(|s| s.tag == "ext_resource" || s.tag == "sub_resource").count() + 2;
            edits.push(self.header_with(0, "load_steps", Some(&steps.to_string())));
        }
        let text = apply(&self.text, edits);
        (Scene::parse(&text).unwrap_or_else(|_| self.clone()), id)
    }

    /// Adds an instance of another scene (`res://...tscn`) under `parent`; returns the text and its index.
    pub fn instance(&self, parent: usize, scene_path: &str, props: &[(&str, String)]) -> (String, usize) {
        let (scene, id) = self.with_ext_resource("PackedScene", scene_path);
        let stem = scene_path.rsplit('/').next().unwrap_or(scene_path).trim_end_matches(".tscn").trim_end_matches(".scn");
        let base = scene.unique_name(Some(parent), &to_pascal(stem), None);
        let attrs = vec![
            ("name".to_owned(), quote(&base)),
            ("parent".to_owned(), quote(&scene.nodes[parent].path)),
            ("instance".to_owned(), format!("ExtResource({})", quote(&id))),
        ];
        scene.insert_node(parent, attrs, props)
    }

    /// Sets a node's property to an external resource (a script, a texture), adding the `[ext_resource]`.
    pub fn set_resource(&self, node: usize, key: &str, ty: &str, path: &str) -> String {
        let (scene, id) = self.with_ext_resource(ty, path);
        scene.set_props(node, &[(key, Some(format!("ExtResource({})", quote(&id))))])
    }

    /// Moves a node (and what's under it) to be the last child of `parent`, or before its child `before`.
    /// The node keeps its local position; its name changes if the new parent has one like it.
    pub fn reparent(&self, node: usize, parent: usize, before: Option<usize>) -> Result<(String, usize), String> {
        if node == 0 {
            return Err("The root node can't be moved.".into());
        }
        if self.is_within(parent, node) {
            return Err("A node can't go inside itself.".into());
        }
        let n = &self.nodes[node];
        let name = if n.parent == Some(parent) { n.name.clone() } else { self.unique_name(Some(parent), &n.name, Some(node)) };
        let sections = self.subtree_text(node, &name, &self.nodes[parent].path);
        let subtree = self.subtree(node);
        let at = match before {
            Some(b) if !subtree.contains(&b) => self.section(b).range.start,
            _ => {
                // After the parent's last descendant that isn't moving.
                let last = self.subtree(parent).into_iter().rfind(|i| !subtree.contains(i)).unwrap_or(parent);
                self.section(last).range.end
            }
        };
        let new_path = if self.nodes[parent].path == "." { name.clone() } else { format!("{}/{name}", self.nodes[parent].path) };
        let skip: HashSet<usize> = subtree.iter().map(|&i| self.nodes[i].section).collect();
        let mut edits: Vec<Edit> = subtree.iter().map(|&i| (self.section(i).range.clone(), String::new())).collect();
        edits.extend(self.repath(&n.path, &new_path, &skip).into_iter().filter(|(r, _)| !self.sections.iter().any(|s| s.tag == "node" && s.range.start == r.start)));
        edits.push(self.insert_sections(at, &sections));
        let text = tidy_end(apply(&self.text, edits));
        let scene = Scene::parse(&text)?;
        let index = scene.nodes.iter().position(|x| x.path == new_path).unwrap_or(0);
        Ok((text, index))
    }

    /// Moves a node before or after its neighbour among its siblings.
    pub fn move_among_siblings(&self, node: usize, down: bool) -> Result<(String, usize), String> {
        let Some(parent) = self.nodes[node].parent else { return Ok((self.text.clone(), node)) };
        let siblings: Vec<usize> = self.children(parent).collect();
        let i = siblings.iter().position(|&s| s == node).unwrap_or(0);
        match (down, i) {
            (false, 0) => Ok((self.text.clone(), node)),
            (false, _) => self.reparent(node, parent, Some(siblings[i - 1])),
            (true, _) if i + 1 >= siblings.len() => Ok((self.text.clone(), node)),
            (true, _) => match siblings.get(i + 2) {
                Some(&after) => self.reparent(node, parent, Some(after)),
                None => self.reparent(node, parent, None),
            },
        }
    }

    /// A node's subtree as text, for the clipboard.
    pub fn copy_text(&self, node: usize) -> String {
        let n = &self.nodes[node];
        let parent = n.parent.map_or(".".to_owned(), |p| self.nodes[p].path.clone());
        self.subtree_text(node, &n.name, &parent).join("\n")
    }

    /// Pastes node sections (from [`Scene::copy_text`]) under `parent`; returns the text and the first one.
    pub fn paste(&self, parent: usize, clip: &str) -> Result<(String, usize), String> {
        let wrapped = format!("[gd_scene format=3]\n\n{clip}");
        let piece = Scene::parse(&wrapped).map_err(|_| "The clipboard doesn't hold Godot nodes.".to_owned())?;
        if piece.nodes.iter().all(|n| n.parent.is_some()) {
            return Err("The clipboard doesn't hold Godot nodes.".into());
        }
        // Copies keep their own resources only if this scene has them: sub_resources aren't carried over.
        let mut sections = Vec::new();
        for (ix, n) in piece.nodes.iter().enumerate() {
            if n.parent.is_some() {
                continue;
            }
            let name = self.unique_name(Some(parent), &n.name, None);
            sections.extend(piece.subtree_text(ix, &name, &self.nodes[parent].path));
        }
        let at = self.after_subtree(parent);
        let text = apply(&self.text, vec![self.insert_sections(at, &sections)]);
        Ok((text, self.subtree(parent).last().copied().unwrap_or(parent) + 1))
    }
}

fn set_attr(attrs: &mut Vec<(String, String)>, key: &str, value: String) {
    match attrs.iter_mut().find(|(k, _)| k == key) {
        Some(a) => a.1 = value,
        None => attrs.push((key.to_owned(), value)),
    }
}

fn header_text(tag: &str, attrs: &[(String, String)]) -> String {
    let mut s = format!("[{tag}");
    for (k, v) in attrs {
        s.push_str(&format!(" {k}={v}"));
    }
    s.push(']');
    s
}

/// No more than one line break at the end (removing the last sections leaves blank lines).
fn tidy_end(mut s: String) -> String {
    while s.ends_with("\n\n") {
        s.pop();
    }
    s
}

/// `my_level` → `MyLevel`, as Godot names an instanced scene's node.
fn to_pascal(s: &str) -> String {
    s.split(['_', '-', ' ']).filter(|w| !w.is_empty()).map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
    }).collect()
}

/// The Godot project a file belongs to: the nearest folder above it with `project.godot`.
pub fn project_dir(file: &Path) -> Option<PathBuf> {
    file.ancestors().skip(1).find(|d| d.join("project.godot").is_file()).map(Path::to_path_buf)
}

/// `res://a/b.png` → the file in the project.
pub fn res_to_path(project: &Path, res: &str) -> Option<PathBuf> {
    res.strip_prefix("res://").map(|r| project.join(r))
}

/// A file in the project → `res://...`.
pub fn path_to_res(project: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(project).ok()?;
    Some(format!("res://{}", rel.to_string_lossy().replace('\\', "/")))
}

/// The game's window size from `project.godot` (Godot's default: 1152 × 648).
pub fn viewport_size(project: Option<&Path>) -> (f32, f32) {
    let text = project.and_then(|p| std::fs::read_to_string(p.join("project.godot")).ok()).unwrap_or_default();
    let get = |key: &str, d: f32| text.lines().find_map(|l| l.trim().strip_prefix(key).and_then(|r| r.trim_start().strip_prefix('=')).and_then(|v| v.trim().parse::<f32>().ok())).unwrap_or(d);
    (get("window/size/viewport_width", 1152.0), get("window/size/viewport_height", 648.0))
}

/// Whether a path is a scene the designer opens.
pub fn is_scene(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tscn"))
}

/// A picture's size in pixels, read from its header (PNG, JPEG, WebP, or an SVG's width and height).
pub fn image_size(path: &Path) -> Option<(f32, f32)> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if ext == "svg" {
        let text = std::fs::read_to_string(path).ok()?;
        let tag = &text[text.find("<svg")?..];
        let tag = &tag[..tag.find('>')?];
        let num = |key: &str| -> Option<f32> {
            let at = tag.find(&format!(" {key}=\""))? + key.len() + 3;
            tag[at..].split('"').next()?.trim_end_matches("px").parse().ok()
        };
        return Some((num("width")?, num("height")?));
    }
    use std::io::Read;
    let mut head = vec![0u8; 64 * 1024];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let b = &head[..n];
    let be32 = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as f32;
    if b.len() >= 24 && b.starts_with(b"\x89PNG") {
        return Some((be32(16), be32(20)));
    }
    if b.len() >= 30 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        let le24 = |i: usize| (b[i] as u32 | (b[i + 1] as u32) << 8 | (b[i + 2] as u32) << 16) as f32;
        return match &b[12..16] {
            b"VP8X" => Some((le24(24) + 1.0, le24(27) + 1.0)),
            b"VP8 " => Some(((u16::from_le_bytes([b[26], b[27]]) & 0x3fff) as f32, (u16::from_le_bytes([b[28], b[29]]) & 0x3fff) as f32)),
            b"VP8L" => {
                let v = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
                Some(((v & 0x3fff) as f32 + 1.0, ((v >> 14) & 0x3fff) as f32 + 1.0))
            }
            _ => None,
        };
    }
    if b.starts_with(&[0xff, 0xd8]) {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xff {
                i += 1;
                continue;
            }
            let marker = b[i + 1];
            let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
            if matches!(marker, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as f32;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as f32;
                return Some((w, h));
            }
            i += 2 + len;
        }
    }
    None
}
