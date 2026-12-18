//! Split the verified patch without normalizing Git's bytes. A page can start
//! inside a large hunk. Its gutter rows are local, its source line numbers aren't.
use super::{Changes, Fault, PATCH_PAGE_BYTES as BYTES, PatchPage, PatchWindow};
const ROWS: u32 = 1024;

#[derive(Clone, Copy, Default)]
struct Boundary {
    offset: usize,
    rows: u32,
}
impl Boundary {
    fn fits(self, end: Self) -> bool {
        end.offset - self.offset <= BYTES && end.rows - self.rows <= ROWS
    }
}
fn boundaries(patch: &str) -> Vec<Boundary> {
    let mut pages = vec![Boundary::default()];
    let mut cursor = Boundary::default();
    let mut start = cursor;
    let mut hunk = None;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("@@") {
            // Keep file headers with the first hunk where possible.
            if hunk.is_some() {
                hunk = Some(cursor)
            } else {
                hunk = Some(start)
            }
        }
        let end = Boundary {
            offset: cursor.offset + line.len(),
            rows: cursor.rows + 1,
        };
        if cursor.rows > start.rows && !start.fits(end) {
            // Prefer whole hunks. Oversize hunks split at line boundaries.
            start = hunk
                .filter(|h| h.rows > start.rows && h.fits(end))
                .unwrap_or(cursor);
            pages.push(start);
        }
        cursor = end;
    }
    pages.push(cursor);
    pages
}

pub(super) fn select(changes: &mut Changes, window: PatchWindow) -> Result<(), Fault> {
    if window.digest.is_some() && window.digest != changes.digest {
        return Err(Fault::Stale);
    }
    let Some(patch) = changes.patch.take() else {
        return if window.page == 0 && window.digest.is_none() {
            Ok(())
        } else {
            Err(Fault::Invalid)
        };
    };
    let offsets = boundaries(&patch);
    let pages = offsets.len() - 1;
    if window.page >= pages {
        return Err(Fault::Invalid);
    }
    let a = offsets[window.page];
    let b = offsets[window.page + 1];
    changes.window = Some(PatchPage {
        page: window.page,
        pages,
        first_row: a.rows + 1,
        last_row: b.rows,
        total_rows: offsets[pages].rows,
        bytes: patch.len(),
    });
    if b.offset - a.offset > BYTES {
        changes.lines.clear();
        changes.limited = Some("本段单行超过 64 KiB，已省略，无法引用该行".into());
        return Ok(());
    }
    changes.lines.retain_mut(|block| {
        let first = block.row.max(a.rows + 1);
        let last = (block.row + (block.end - block.start)).min(b.rows);
        if first > last {
            return false;
        }
        block.start += first - block.row;
        block.end = block.start + (last - first);
        block.row = first - a.rows;
        true
    });
    changes.patch = Some(patch[a.offset..b.offset].to_owned());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_hunks_together_then_split_at_newlines() {
        let first = format!("header\n@@ -1 +1 @@\n{}", "+中文\r\n".repeat(700));
        let patch = format!("{first}@@ -900 +900 @@\n{}", "+😀\n".repeat(1500));
        let points = boundaries(&patch);
        assert_eq!(points.len(), 4);
        assert_eq!(points[1].offset, first.len());
        assert_eq!(points[2].rows, points[1].rows + ROWS);
        assert_eq!(points[3].offset, patch.len());
    }
    #[test]
    fn isolate_an_oversized_line_and_keep_the_following_lines() {
        let patch = format!("header\n+{}\n+visible", "a".repeat(BYTES));
        assert_eq!(
            boundaries(&patch)
                .iter()
                .map(|p| p.rows)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
    }
}
