//! Finding elements in exported .ymt/.meta XML by their structure rather than their layout.
//!
//! Mods ship these files written by different tools: two-space or tab indentation, CRLF or LF,
//! `<x />` or `<x/>`, with or without an XML declaration. Locating elements by nesting makes the
//! merge work on all of them, while every byte we don't touch stays as it was.

use anyhow::{anyhow, bail, Result};

/// An element's place in the text (byte offsets).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct El {
    /// the `<` of its start tag
    pub start: usize,
    /// just past the `>` of its start tag
    pub open_end: usize,
    /// the `<` of its end tag (`open_end` for `<x/>`)
    pub close_start: usize,
    /// just past the `>` of its end tag (`open_end` for `<x/>`)
    pub end: usize,
}

impl El {
    pub fn is_empty_tag(&self) -> bool {
        self.close_start == self.open_end && self.end == self.open_end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    /// a start tag: `<` position, position after `>`, self-closing
    Open(usize, usize, bool),
    /// an end tag: `<` position, position after `>`
    Close(usize, usize),
}

/// The next start or end tag at or after `from` (comments, declarations and CDATA are skipped).
fn next_tag(t: &str, mut from: usize) -> Result<Option<Tok>> {
    let b = t.as_bytes();
    loop {
        let Some(k) = t[from..].find('<') else { return Ok(None) };
        let p = from + k;
        let rest = &t[p..];
        if rest.starts_with("<!--") {
            let e = rest.find("-->").ok_or_else(|| anyhow!("unclosed comment at byte {p}"))?;
            from = p + e + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let e = rest.find("]]>").ok_or_else(|| anyhow!("unclosed CDATA at byte {p}"))?;
            from = p + e + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let e = rest.find("?>").ok_or_else(|| anyhow!("unclosed declaration at byte {p}"))?;
            from = p + e + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let e = rest.find('>').ok_or_else(|| anyhow!("unclosed declaration at byte {p}"))?;
            from = p + e + 1;
            continue;
        }
        // find the closing '>' outside quoted attribute values
        let mut q = p + 1;
        let mut quote = 0u8;
        while q < b.len() {
            let c = b[q];
            if quote != 0 {
                if c == quote {
                    quote = 0;
                }
            } else if c == b'"' || c == b'\'' {
                quote = c;
            } else if c == b'>' {
                break;
            }
            q += 1;
        }
        if q >= b.len() {
            bail!("unclosed tag at byte {p}");
        }
        if b.get(p + 1) == Some(&b'/') {
            return Ok(Some(Tok::Close(p, q + 1)));
        }
        return Ok(Some(Tok::Open(p, q + 1, b[q - 1] == b'/')));
    }
}

/// The name of the element whose start tag begins at `pos`.
pub fn name(t: &str, el: El) -> &str {
    let s = &t[el.start + 1..];
    let n = s.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(s.len());
    &s[..n]
}

/// The element whose start tag begins at `start`.
pub fn element_at(t: &str, start: usize) -> Result<El> {
    let Some(Tok::Open(s, open_end, empty)) = next_tag(t, start)? else {
        bail!("no element starts at byte {start}");
    };
    if empty {
        return Ok(El { start: s, open_end, close_start: open_end, end: open_end });
    }
    let mut depth = 0usize;
    let mut at = open_end;
    while let Some(tok) = next_tag(t, at)? {
        match tok {
            Tok::Open(_, e, empty) => {
                if !empty {
                    depth += 1;
                }
                at = e;
            }
            Tok::Close(c, e) => {
                if depth == 0 {
                    return Ok(El { start: s, open_end, close_start: c, end: e });
                }
                depth -= 1;
                at = e;
            }
        }
    }
    bail!("<{}> at byte {s} is never closed", name(t, El { start: s, open_end, close_start: open_end, end: open_end }))
}

/// The document's root element.
pub fn root(t: &str) -> Result<El> {
    match next_tag(t, 0)? {
        Some(Tok::Open(s, ..)) => element_at(t, s),
        _ => bail!("no root element"),
    }
}

/// The direct children of `parent`, in order.
pub fn children(t: &str, parent: El) -> Result<Vec<El>> {
    let mut out = vec![];
    if parent.is_empty_tag() {
        return Ok(out);
    }
    let mut depth = 0usize;
    let mut at = parent.open_end;
    let mut cur: Option<(usize, usize)> = None;
    while let Some(tok) = next_tag(t, at)? {
        if at >= parent.close_start {
            break;
        }
        match tok {
            Tok::Open(s, e, empty) => {
                if depth == 0 {
                    if empty {
                        out.push(El { start: s, open_end: e, close_start: e, end: e });
                    } else {
                        cur = Some((s, e));
                    }
                }
                if !empty {
                    depth += 1;
                }
                at = e;
            }
            Tok::Close(c, e) => {
                if depth == 0 {
                    break; // the parent's own end tag
                }
                depth -= 1;
                if depth == 0
                    && let Some((s, oe)) = cur.take() {
                        out.push(El { start: s, open_end: oe, close_start: c, end: e });
                    }
                at = e;
            }
        }
    }
    Ok(out)
}

/// The first direct child called `name`.
pub fn child(t: &str, parent: El, child_name: &str) -> Result<Option<El>> {
    Ok(children(t, parent)?.into_iter().find(|c| name(t, *c) == child_name))
}

/// The element at a path of names from the root (`["CWeaponInfoBlob", "Infos"]`).
pub fn path(t: &str, names: &[&str]) -> Result<El> {
    let mut el = root(t)?;
    let (first, rest) = names.split_first().ok_or_else(|| anyhow!("empty path"))?;
    if name(t, el) != *first {
        bail!("the file's root is <{}>, not <{first}>", name(t, el));
    }
    for (i, n) in rest.iter().enumerate() {
        el = child(t, el, n)?.ok_or_else(|| anyhow!("not found: <{}>", names[..i + 2].join("/")))?;
    }
    Ok(el)
}

/// The text between an element's tags.
pub fn inner(t: &str, el: El) -> &str {
    &t[el.open_end..el.close_start]
}

/// An attribute of the element's start tag.
pub fn attr<'a>(t: &'a str, el: El, key: &str) -> Option<&'a str> {
    let tag = &t[el.start..el.open_end];
    let mut from = 0;
    while let Some(k) = tag[from..].find(key) {
        let p = from + k;
        let before = tag[..p].chars().next_back();
        let rest = tag[p + key.len()..].trim_start();
        if before.is_some_and(char::is_whitespace)
            && let Some(rest) = rest.strip_prefix('=') {
                let rest = rest.trim_start();
                if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'')
                    && let Some(e) = rest[1..].find(q) {
                        return Some(&rest[1..1 + e]);
                    }
            }
        from = p + key.len();
    }
    None
}

/// The text of the direct child `<child_name>`, trimmed.
pub fn child_text<'a>(t: &'a str, parent: El, child_name: &str) -> Result<Option<&'a str>> {
    Ok(child(t, parent, child_name)?.map(|c| inner(t, c).trim()))
}

fn line_start(t: &str, at: usize) -> usize {
    t[..at].rfind('\n').map_or(0, |k| k + 1)
}

fn only_space(s: &str) -> bool {
    s.bytes().all(|b| b == b' ' || b == b'\t')
}

/// The element widened to whole lines: from the start of its first line (when only indentation
/// comes before it) to just past its last line's newline (when nothing else follows it).
pub fn line_span(t: &str, el: El) -> (usize, usize) {
    let ls = line_start(t, el.start);
    let start = if only_space(&t[ls..el.start]) { ls } else { el.start };
    let le = t[el.end..].find('\n').map_or(t.len(), |k| el.end + k + 1);
    let end = if t[el.end..le].trim().is_empty() { le } else { el.end };
    (start, end)
}

/// Where to insert lines just before `el`'s end tag: the start of that tag's line when only
/// indentation precedes it there, else the tag itself.
pub fn before_close(t: &str, el: El) -> usize {
    let ls = line_start(t, el.close_start);
    if only_space(&t[ls..el.close_start]) && ls > el.open_end { ls } else { el.close_start }
}

/// The newline the file uses.
pub fn newline(t: &str) -> &'static str {
    if t.contains("\r\n") { "\r\n" } else { "\n" }
}

/// The hash an element name stands for. Members without a known name are written as a hash, and each
/// tool writes it its own way: `UNK_MEMBER_0x1234ABCD` (this app's converter), `0x1234ABCD` (CodeX,
/// which Catalogue Improvements and Red Dead Online Improvements were exported with) or
/// `hash_1234ABCD`. The game hashes real names as written.
pub fn member_hash(name: &str) -> u32 {
    ["UNK_MEMBER_0x", "0x", "hash_"]
        .iter()
        .find_map(|p| name.strip_prefix(p))
        .filter(|h| h.len() == 8)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or_else(|| crate::hash::joaat_literal(name))
}

/// The hash a value stands for: `0x1234ABCD` as written, or the (case-insensitive) hash of a name.
pub fn value_hash(text: &str) -> u32 {
    let t = text.trim();
    t.strip_prefix("0x")
        .filter(|h| h.len() == 8)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or_else(|| crate::hash::joaat(t))
}

/// The first direct child whose name stands for the same member as `child_name` (so
/// `UNK_MEMBER_0x…` and a real name match each other).
pub fn child_h(t: &str, parent: El, child_name: &str) -> Result<Option<El>> {
    let h = member_hash(child_name);
    Ok(children(t, parent)?.into_iter().find(|c| member_hash(name(t, *c)) == h))
}

/// The trimmed text of the direct child standing for `child_name`.
pub fn child_text_h<'a>(t: &'a str, parent: El, child_name: &str) -> Result<Option<&'a str>> {
    Ok(child_h(t, parent, child_name)?.map(|c| inner(t, c).trim()))
}

/// Like [`path`], matching names by the member they stand for.
pub fn path_h(t: &str, names: &[&str]) -> Result<El> {
    let mut el = root(t)?;
    let (first, rest) = names.split_first().ok_or_else(|| anyhow!("empty path"))?;
    if member_hash(name(t, el)) != member_hash(first) {
        bail!("the file's root is <{}>, not <{first}>", name(t, el));
    }
    for (i, n) in rest.iter().enumerate() {
        el = child_h(t, el, n)?.ok_or_else(|| anyhow!("not found: <{}>", names[..i + 2].join("/")))?;
    }
    Ok(el)
}

/// Elements anywhere in `t` whose start tag has `attr_name` standing for `value` (by hash), in order.
pub fn with_attr(t: &str, attr_name: &str, value: u32) -> Result<Vec<El>> {
    let pat = format!("{attr_name}=");
    let mut out = vec![];
    let mut from = 0;
    while let Some(k) = t[from..].find(&pat) {
        let p = from + k;
        from = p + pat.len();
        if !t[..p].ends_with(|c: char| c.is_whitespace()) {
            continue;
        }
        let Some(s) = t[..p].rfind('<') else { continue };
        if t[s..p].contains('>') {
            continue; // the text isn't inside a tag
        }
        let el = element_at(t, s)?;
        if attr(t, el, attr_name).is_some_and(|v| value_hash(v) == value) {
            out.push(el);
        }
    }
    Ok(out)
}

/// The leading whitespace of the line holding byte `at`.
pub fn indent_at(t: &str, at: usize) -> &str {
    let ls = line_start(t, at);
    let rest = &t[ls..];
    &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
}

/// The indentation children of `parent` get: that of its first child, or the parent's own plus the
/// file's usual step.
pub fn child_indent(t: &str, parent: El) -> Result<String> {
    if let Some(c) = children(t, parent)?.first() {
        return Ok(indent_at(t, c.start).to_owned());
    }
    let own = indent_at(t, parent.start);
    let step = if own.contains('\t') || t.contains("\n\t") { "\t" } else if t.contains("\n  <") { "  " } else { " " };
    Ok(format!("{own}{step}"))
}

/// `block` (whole lines) moved to indentation `to`, with the file's newline. Lines keep their depth
/// relative to the block's first line.
pub fn reindent(block: &str, to: &str, nl: &str) -> String {
    let lines: Vec<&str> = block.lines().filter(|l| !l.trim().is_empty()).collect();
    let base = lines.first().map(|l| &l[..l.len() - l.trim_start_matches([' ', '\t']).len()]).unwrap_or("");
    let mut out = String::with_capacity(block.len() + lines.len() * to.len());
    for l in lines {
        let l = l.trim_end_matches('\r');
        if base == to {
            out.push_str(l); // already at the right depth: copied as it is
        } else {
            out.push_str(to);
            out.push_str(l.strip_prefix(base).unwrap_or_else(|| l.trim_start()));
        }
        out.push_str(nl);
    }
    out
}

/// `t` with each text inserted at its byte offset (texts for the same offset keep their order).
pub fn insert_all(t: &str, mut ins: Vec<(usize, String)>) -> String {
    ins.sort_by_key(|(at, _)| *at);
    let mut out = String::with_capacity(t.len() + ins.iter().map(|(_, s)| s.len()).sum::<usize>());
    let mut next = 0;
    for (at, s) in &ins {
        out.push_str(&t[next..*at]);
        out.push_str(s);
        next = *at;
    }
    out.push_str(&t[next..]);
    out
}

/// An element as people would look for it: `<Item key="WEAPON_RIFLE_SPRINGFIELD">`, or with its first
/// child's text when it has no key (`<item> holding WEAPON_RIFLE_SPRINGFIELD`), or by its number
/// among its siblings.
struct Open {
    name: String,
    key: Option<String>,
    nth: usize,
    open_end: usize,
    kids: usize,
    first_text: Option<String>,
    last: Option<String>,
}

fn label(o: &Open) -> String {
    match (&o.key, &o.first_text) {
        (Some(k), _) => format!("<{} key=\"{k}\">", o.name),
        (None, Some(t)) => format!("<{}> holding {t}", o.name),
        (None, None) => format!("<{}> number {}", o.name, o.nth + 1),
    }
}

/// Where each offset of `t` is, in words: the elements it is inside and what it comes after, for
/// people merging by hand. One pass over the text for all offsets.
pub fn places(t: &str, offsets: &[usize]) -> Vec<String> {
    let mut order: Vec<usize> = (0..offsets.len()).collect();
    order.sort_by_key(|&i| offsets[i]);
    let mut out = vec![String::new(); offsets.len()];
    let mut stack: Vec<Open> = vec![];
    let mut top_kids = 0usize;
    let mut pos = 0usize;
    let mut oi = 0usize;
    let describe = |stack: &[Open], at: usize| -> String {
        let path: Vec<String> = stack.iter().map(|o| match &o.key {
            Some(k) => format!("<{} key=\"{k}\">", o.name),
            None if o.name.eq_ignore_ascii_case("item") => format!("<{}> number {}", o.name, o.nth + 1),
            None => format!("<{}>", o.name),
        }).collect();
        let Some(top) = stack.last() else { return "at the top of the file".into() };
        let at_end = matches!(next_tag(t, at), Ok(Some(Tok::Close(..))));
        let pos = match (&top.last, at_end) {
            (_, true) => "at the end".to_owned(),
            (Some(l), false) => format!("right after {l}"),
            (None, false) => "at the start".to_owned(),
        };
        format!("inside {}, {pos}", path.join(" / "))
    };
    while oi < order.len() {
        let target = offsets[order[oi]];
        let tok = next_tag(t, pos).ok().flatten();
        let start = match tok {
            Some(Tok::Open(s, ..)) | Some(Tok::Close(s, _)) => s,
            None => usize::MAX,
        };
        if start >= target {
            out[order[oi]] = describe(&stack, target);
            oi += 1;
            continue;
        }
        match tok.expect("a tag before the target") {
            Tok::Open(s, e, empty) => {
                let el = El { start: s, open_end: e, close_start: e, end: e };
                let o = Open {
                    name: name(t, el).to_owned(),
                    key: attr(t, el, "key").map(str::to_owned),
                    nth: stack.last().map_or(top_kids, |p| p.kids),
                    open_end: e,
                    kids: 0,
                    first_text: None,
                    last: None,
                };
                match stack.last_mut() {
                    Some(p) => p.kids += 1,
                    None => top_kids += 1,
                }
                if empty {
                    if let Some(p) = stack.last_mut() {
                        p.last = Some(label(&o));
                    }
                } else {
                    stack.push(o);
                }
                pos = e;
            }
            Tok::Close(c, e) => {
                if let Some(o) = stack.pop() {
                    let inner = t[o.open_end..c].trim();
                    if let Some(p) = stack.last_mut() {
                        if p.first_text.is_none() && p.kids == 1 && !inner.is_empty() && !inner.contains('<') {
                            p.first_text = Some(inner.chars().take(80).collect());
                        }
                        p.last = Some(label(&o));
                    }
                }
                pos = e;
            }
        }
    }
    out
}

/// The element's text replaced: `<Tag>new</Tag>` (an empty `<Tag />` gets a closing tag).
pub fn replace_text(t: &str, el: El, new_text: &str) -> String {
    let tag = name(t, el);
    if el.is_empty_tag() {
        let open = &t[el.start..el.open_end];
        let open = open.trim_end_matches('>').trim_end_matches('/').trim_end();
        format!("{}{open}>{new_text}</{tag}>{}", &t[..el.start], &t[el.end..])
    } else {
        format!("{}{new_text}{}", &t[..el.open_end], &t[el.close_start..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "\u{feff}<?xml version=\"1.0\"?>\r\n<!-- c <x> -->\r\n<A>\r\n\t<B k=\"1\">\r\n\t\t<C>x</C>\r\n\t\t<C/>\r\n\t</B>\r\n\t<B k='2' v=\"a>b\" />\r\n\t<D><![CDATA[<E>]]></D>\r\n</A>\r\n";

    #[test]
    fn structure_not_layout() {
        let t = DOC;
        let r = root(t).unwrap();
        assert_eq!(name(t, r), "A");
        let kids = children(t, r).unwrap();
        assert_eq!(kids.iter().map(|k| name(t, *k)).collect::<Vec<_>>(), ["B", "B", "D"]);
        assert_eq!(attr(t, kids[0], "k"), Some("1"));
        assert_eq!(attr(t, kids[1], "k"), Some("2"));
        assert_eq!(attr(t, kids[1], "v"), Some("a>b"));
        assert!(kids[1].is_empty_tag());
        let cs = children(t, kids[0]).unwrap();
        assert_eq!(cs.len(), 2);
        assert_eq!(inner(t, cs[0]), "x");
        assert!(cs[1].is_empty_tag());
        assert_eq!(children(t, kids[2]).unwrap().len(), 0);
        let (s, e) = line_span(t, kids[0]);
        assert_eq!(&t[s..e], "\t<B k=\"1\">\r\n\t\t<C>x</C>\r\n\t\t<C/>\r\n\t</B>\r\n");
        assert_eq!(&t[before_close(t, r)..], "</A>\r\n");
        assert_eq!(path(t, &["A", "B", "C"]).unwrap(), cs[0]);
        assert!(path(t, &["A", "Z"]).is_err());
        assert_eq!(newline(t), "\r\n");
    }

    #[test]
    fn hashed_member_names_of_every_tool() {
        let h = 0xA14E_ADD4;
        for n in ["UNK_MEMBER_0xA14EADD4", "0xA14EADD4", "hash_A14EADD4"] {
            assert_eq!(member_hash(n), h, "{n}");
        }
        assert_eq!(member_hash("Infos"), crate::hash::joaat_literal("Infos"));
        // CodeX writes unknown members bare, at any indentation
        let t = "<CItemDatabase>\n<0xA14EADD4>\n <Item key=\"X\" />\n</0xA14EADD4>\n</CItemDatabase>\n";
        let sets = child_h(t, root(t).unwrap(), "UNK_MEMBER_0xA14EADD4").unwrap().expect("found");
        assert_eq!(children(t, sets).unwrap().len(), 1);
    }
}
