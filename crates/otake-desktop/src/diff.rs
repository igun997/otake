//! Line diffs of a note: what an older version has that the current note
//! does not, and the other way round. A port of `web/src/lib/diff.ts`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// In both texts.
    Same,
    /// Only in the new text.
    Added,
    /// Only in the old text.
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line<'a> {
    pub change: Change,
    pub text: &'a str,
}

/// The lines of `old` and `new` in order, marked where they differ. The
/// longest common subsequence of lines is kept as `Same`; the common head and
/// tail are skipped before the table, which has one cell per pair of lines in
/// the part that differs.
pub fn diff_lines<'a>(old: &'a str, new: &'a str) -> Vec<Line<'a>> {
    let a: Vec<&str> = old.split('\n').collect();
    let b: Vec<&str> = new.split('\n').collect();

    let mut head = 0;
    while head < a.len() && head < b.len() && a[head] == b[head] {
        head += 1;
    }
    let (mut end_a, mut end_b) = (a.len(), b.len());
    while end_a > head && end_b > head && a[end_a - 1] == b[end_b - 1] {
        end_a -= 1;
        end_b -= 1;
    }

    let n = end_a - head;
    let m = end_b - head;
    let width = m + 1;
    // cells[i * width + j]: the length of the common subsequence of
    // a[head + i..end_a) and b[head + j..end_b).
    let mut cells = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            cells[i * width + j] = if a[head + i] == b[head + j] {
                cells[(i + 1) * width + j + 1] + 1
            } else {
                cells[(i + 1) * width + j].max(cells[i * width + j + 1])
            };
        }
    }
    let cell = |i: usize, j: usize| cells[i * width + j];

    let mut out: Vec<Line> = a[..head]
        .iter()
        .map(|&text| Line {
            change: Change::Same,
            text,
        })
        .collect();

    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[head + i] == b[head + j] {
            out.push(Line {
                change: Change::Same,
                text: a[head + i],
            });
            i += 1;
            j += 1;
        } else if cell(i + 1, j) >= cell(i, j + 1) {
            out.push(Line {
                change: Change::Removed,
                text: a[head + i],
            });
            i += 1;
        } else {
            out.push(Line {
                change: Change::Added,
                text: b[head + j],
            });
            j += 1;
        }
    }
    out.extend(a[head + i..end_a].iter().map(|&text| Line {
        change: Change::Removed,
        text,
    }));
    out.extend(b[head + j..end_b].iter().map(|&text| Line {
        change: Change::Added,
        text,
    }));
    out.extend(a[end_a..].iter().map(|&text| Line {
        change: Change::Same,
        text,
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks<'a>(lines: &[Line<'a>]) -> Vec<(char, &'a str)> {
        lines
            .iter()
            .map(|line| {
                let mark = match line.change {
                    Change::Same => ' ',
                    Change::Added => '+',
                    Change::Removed => '-',
                };
                (mark, line.text)
            })
            .collect()
    }

    #[test]
    fn a_changed_line_is_removed_and_added_in_its_place() {
        let lines = diff_lines("Title\nold line\nend", "Title\nnew line\nend");
        assert_eq!(
            marks(&lines),
            [
                (' ', "Title"),
                ('-', "old line"),
                ('+', "new line"),
                (' ', "end"),
            ]
        );
    }

    #[test]
    fn an_added_block_is_only_added() {
        let lines = diff_lines("A\nC", "A\nB1\nB2\nC");
        assert_eq!(
            marks(&lines),
            [(' ', "A"), ('+', "B1"), ('+', "B2"), (' ', "C")]
        );
    }

    #[test]
    fn a_removed_block_is_only_removed() {
        let lines = diff_lines("A\nB1\nB2\nC", "A\nC");
        assert_eq!(
            marks(&lines),
            [(' ', "A"), ('-', "B1"), ('-', "B2"), (' ', "C")]
        );
    }
}
