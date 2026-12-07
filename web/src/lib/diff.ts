/** A line of a line diff: in both texts (`same`), only in the old one (`removed`), or only in the new one (`added`). */
export type DiffLine = { kind: 'same' | 'added' | 'removed'; text: string };

/**
 * The lines of `oldText` and `newText` in order, marked where they differ. The longest common
 * subsequence of lines is kept as "same"; the common head and tail are skipped before the table.
 * The table has one cell per pair of lines in the part that differs, so a note of a few thousand
 * changed lines takes a few tens of megabytes.
 */
export function diffLines(oldText: string, newText: string): DiffLine[] {
  const a = oldText.split('\n');
  const b = newText.split('\n');

  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head++;
  let endA = a.length;
  let endB = b.length;
  while (endA > head && endB > head && a[endA - 1] === b[endB - 1]) {
    endA--;
    endB--;
  }

  const n = endA - head;
  const m = endB - head;
  const width = m + 1;
  // cells[i * width + j]: the length of the common subsequence of a[head + i..endA) and b[head + j..endB).
  const cells = new Uint32Array((n + 1) * width);
  const cell = (i: number, j: number): number => cells[i * width + j] ?? 0;
  const lineA = (i: number): string => a[head + i] ?? '';
  const lineB = (j: number): string => b[head + j] ?? '';

  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      cells[i * width + j] =
        lineA(i) === lineB(j) ? cell(i + 1, j + 1) + 1 : Math.max(cell(i + 1, j), cell(i, j + 1));
    }
  }

  const out: DiffLine[] = [];
  for (let k = 0; k < head; k++) out.push({ kind: 'same', text: a[k] ?? '' });

  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (lineA(i) === lineB(j)) {
      out.push({ kind: 'same', text: lineA(i) });
      i++;
      j++;
    } else if (cell(i + 1, j) >= cell(i, j + 1)) {
      out.push({ kind: 'removed', text: lineA(i) });
      i++;
    } else {
      out.push({ kind: 'added', text: lineB(j) });
      j++;
    }
  }
  for (; i < n; i++) out.push({ kind: 'removed', text: lineA(i) });
  for (; j < m; j++) out.push({ kind: 'added', text: lineB(j) });

  for (let k = endA; k < a.length; k++) out.push({ kind: 'same', text: a[k] ?? '' });
  return out;
}
