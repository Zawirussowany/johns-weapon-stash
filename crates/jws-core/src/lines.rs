//! Line-based XML helpers. Exported .ymt/.meta files keep one element per line, so a section can be
//! located and copied as a run of lines, and every line we don't touch stays byte-identical.

use anyhow::{anyhow, bail, Result};

/// Whitespace as Python's `\s` sees it in a str pattern.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

/// Name of the first element on a line (`\s*<([A-Za-z0-9_]+)` at its start).
pub fn first_tag(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(is_space).strip_prefix('<')?;
    let n = rest.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
    (n > 0).then(|| &rest[..n])
}

/// Opening tags of `tag` on a line, not counting self-closing ones
/// (Python: `<tag(?=[\s>/])[^>]*(?<!/)>`).
fn count_opens(line: &str, tag: &str) -> isize {
    let pat = format!("<{tag}");
    let b = line.as_bytes();
    let (mut n, mut from) = (0, 0);
    while let Some(off) = line[from..].find(&pat) {
        let p = from + off;
        let after = p + pat.len();
        if matches!(line[after..].chars().next(), Some(c) if is_space(c) || c == '>' || c == '/')
            && let Some(q) = line[after..].find('>').map(|k| after + k)
                && b[q - 1] != b'/' {
                    n += 1;
                    from = q + 1;
                    continue;
                }
        from = p + 1;
    }
    n
}

/// Closing tags of `tag` on a line (Python: `</tag\s*>`).
fn count_closes(line: &str, tag: &str) -> isize {
    let pat = format!("</{tag}");
    let (mut n, mut from) = (0, 0);
    while let Some(off) = line[from..].find(&pat) {
        let p = from + off;
        let rest = line[p + pat.len()..].trim_start_matches(is_space);
        if rest.starts_with('>') {
            n += 1;
            from = line.len() - rest.len() + 1;
        } else {
            from = p + 1;
        }
    }
    n
}

/// Index of the line that closes the element opened on line `i`.
pub fn element_end(lines: &[&str], i: usize, tag: Option<&str>) -> Result<usize> {
    let tag = match tag {
        Some(t) => t,
        None => first_tag(lines[i]).ok_or_else(|| anyhow!("no element starts on line {}", i + 1))?,
    };
    let mut depth = 0isize;
    for (j, l) in lines.iter().enumerate().skip(i) {
        depth += count_opens(l, tag) - count_closes(l, tag);
        if depth <= 0 {
            return Ok(j);
        }
    }
    bail!("<{tag}> opened on line {} is never closed", i + 1)
}

/// First line at or after `start` that satisfies `pred`.
pub fn find_line(lines: &[&str], start: usize, what: &str, pred: impl Fn(&str) -> bool) -> Result<usize> {
    (start..lines.len())
        .find(|&k| pred(lines[k]))
        .ok_or_else(|| anyhow!("not found: {what}"))
}

/// `(first, last)` line spans of the child elements that start at exactly `indent` spaces within
/// lines `start..stop` (comments, closing tags and deeper lines are skipped).
pub fn children(lines: &[&str], start: usize, stop: usize, indent: usize) -> Result<Vec<(usize, usize)>> {
    let mut out = vec![];
    let mut k = start;
    while k < stop {
        let b = lines[k].as_bytes();
        if b.len() > indent + 1
            && b[..indent].iter().all(|&c| c == b' ')
            && b[indent] == b'<'
            && b[indent + 1].is_ascii_alphabetic()
        {
            let j = element_end(lines, k, None)?;
            out.push((k, j));
            k = j + 1;
        } else {
            k += 1;
        }
    }
    Ok(out)
}

/// The lines with blocks inserted before the given line indexes (indexes refer to `lines`).
pub fn splice(lines: &[&str], inserts: &mut [(usize, Vec<String>)]) -> String {
    inserts.sort_by_key(|(at, _)| *at);
    let total = lines.iter().map(|l| l.len()).sum::<usize>()
        + inserts.iter().flat_map(|(_, b)| b.iter()).map(|l| l.len()).sum::<usize>();
    let mut out = String::with_capacity(total);
    let mut next = 0;
    for (at, block) in inserts.iter() {
        for l in &lines[next..*at] {
            out.push_str(l);
        }
        for l in block {
            out.push_str(l);
        }
        next = *at;
    }
    for l in &lines[next..] {
        out.push_str(l);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_closes() {
        assert_eq!(count_opens(r#"<Item type="x">"#, "Item"), 1);
        assert_eq!(count_opens("<Item />", "Item"), 0);
        assert_eq!(count_opens("<Item/>", "Item"), 0);
        assert_eq!(count_opens("<Items>", "Item"), 0);
        assert_eq!(count_opens("<Item><Item>", "Item"), 2);
        assert_eq!(count_closes("</Item ></Item>", "Item"), 2);
        assert_eq!(count_closes("</Items>", "Item"), 0);
    }

    #[test]
    fn spans() {
        let text = "<a>\n  <b>\n    <c />\n  </b>\n  <!-- note -->\n  <b x=\"1\">\n  </b>\n</a>\n";
        let lines = crate::text::split_lines(text);
        assert_eq!(element_end(&lines, 0, None).unwrap(), 7);
        assert_eq!(children(&lines, 1, 7, 2).unwrap(), vec![(1, 3), (5, 6)]);
        assert_eq!(first_tag("  <b x=\"1\">"), Some("b"));
        let mut ins = vec![(7, vec!["  <z />\n".to_string()])];
        assert!(splice(&lines, &mut ins).ends_with("  </b>\n  <z />\n</a>\n"));
    }
}
