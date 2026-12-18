//! Only standard two-sided unified hunks can be referenced. Count each side
//! independently and reject the entire mapping on malformed or partial input.
use lumo_domain::ChangedLines;

struct Side {
    next: u32,
    remaining: u32,
}
impl Side {
    fn parse(s: &str, sign: char) -> Option<Self> {
        let s = s.strip_prefix(sign)?;
        let (start, len) = s.split_once(',').unwrap_or((s, "1"));
        let next = start.parse().ok()?;
        let remaining = len.parse().ok()?;
        (next > 0 || remaining == 0).then_some(Self { next, remaining })
    }
    fn consume(&mut self) -> Option<u32> {
        let n = self.next;
        self.remaining = self.remaining.checked_sub(1)?;
        self.next = n.checked_add(1)?;
        Some(n)
    }
}
pub(super) fn blocks(patch: &str) -> Option<Vec<ChangedLines>> {
    let mut out: Vec<ChangedLines> = vec![];
    let mut sides: Option<(Side, Side)> = None;
    for (i, raw) in patch.split_inclusive('\n').enumerate() {
        let line = raw.trim_end_matches(['\r', '\n']);
        if let Some(header) = line.strip_prefix("@@ ") {
            if sides
                .as_ref()
                .is_some_and(|(a, b)| a.remaining != 0 || b.remaining != 0)
            {
                return None;
            }
            let mut tokens = header.split(' ');
            let old = Side::parse(tokens.next()?, '-')?;
            let new = Side::parse(tokens.next()?, '+')?;
            if tokens.next()? != "@@" {
                return None;
            }
            sides = Some((old, new));
            continue;
        }
        let Some((a, b)) = &mut sides else { continue };
        let (old, n) = match line.as_bytes().first()? {
            b' ' => {
                a.consume()?;
                b.consume()?;
                continue;
            }
            b'-' => (true, a.consume()?),
            b'+' => (false, b.consume()?),
            b'\\' if line.starts_with("\\ ") => continue,
            _ => return None,
        };
        // Consume the original line number even when the client cannot load
        // this row. The gap prevents an adjacent range from crossing it.
        if raw.len() > lumo_domain::PATCH_PAGE_BYTES {
            continue;
        }
        let row = u32::try_from(i + 1).ok()?;
        if let Some(prev) = out.last_mut()
            && prev.old == old
            && prev.end + 1 == n
            && prev.row + (prev.end - prev.start) + 1 == row
        {
            prev.end = n;
        } else {
            if out.len() >= 4096 {
                return None;
            }
            out.push(ChangedLines {
                row,
                old,
                start: n,
                end: n,
            });
        }
    }
    let (a, b) = sides?;
    (a.remaining == 0 && b.remaining == 0).then_some(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn omitted_lines_split_ranges_and_preserve_absolute_coordinates() {
        let long = "a".repeat(lumo_domain::PATCH_PAGE_BYTES - 1);
        let patch =
            format!("@@ -1,3 +1,3 @@\n-before\n-{long}\n-after\n+before\n+{long}\n+after\n");
        let lines = blocks(&patch).unwrap();
        assert_eq!(
            lines
                .iter()
                .map(|l| (l.row, l.start, l.end, l.old))
                .collect::<Vec<_>>(),
            [
                (2, 1, 1, true),
                (4, 3, 3, true),
                (5, 1, 1, false),
                (7, 3, 3, false)
            ]
        );
    }
    #[test]
    fn unified_hunks_count_content_not_headers_or_newline_markers() {
        let patch = "--- a/file\n+++ b/file\n@@ -1,3 +1,2 @@ func\n context\n--- old\n-old\n+++ new\n@@ -12,0 +12 @@\n+last\n\\ No newline at end of file\n";
        let result = blocks(patch)
            .unwrap()
            .into_iter()
            .map(|b| (b.row, b.old, b.start, b.end))
            .collect::<Vec<_>>();
        assert_eq!(
            result,
            [(5, true, 2, 3), (7, false, 2, 2), (9, false, 12, 12)]
        );
        assert!(blocks("@@ -1 +1 @@\n-a\n").is_none());
        assert!(blocks("@@@ -1 -2 +1 @@@\n++a\n").is_none());
        assert!(blocks("@@ -1,0 +1 @@\n-a\n+b\n").is_none());
    }
}
