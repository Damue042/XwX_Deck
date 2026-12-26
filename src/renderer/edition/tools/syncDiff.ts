/**
 * Pure zero-dependency diff engine for XwX Deck Config Sync.
 *
 * Computes line-level LCS diffs (exact DP for normal slices, Myers O((N+M)D)
 * for large sparse multi-hunk files, with safe fallback), groups changes into
 * context hunks with collapsible unchanged intervals, aligns consecutive
 * delete/insert lines for inline word-level highlights, and pairs rows for
 * side-by-side comparison.
 */

export interface DiffTextSegment {
  readonly text: string;
  readonly changed: boolean;
}

export type SyncDiffRowType = 'ctx' | 'del' | 'add';

export interface SyncDiffRow {
  readonly type: SyncDiffRowType;
  readonly oldLn: number | null;
  readonly newLn: number | null;
  readonly text: string;
  readonly segments: readonly DiffTextSegment[];
}

export interface SyncDiffHunkBlock {
  readonly type: 'hunk';
  readonly id: string;
  readonly hunkIndex: number;
  readonly oldStart: number;
  readonly oldEnd: number;
  readonly newStart: number;
  readonly newEnd: number;
  readonly rows: readonly SyncDiffRow[];
}

export interface SyncDiffFoldBlock {
  readonly type: 'fold';
  readonly id: string;
  readonly oldStart: number;
  readonly oldEnd: number;
  readonly newStart: number;
  readonly newEnd: number;
  readonly collapsedLines: number;
  readonly rows: readonly SyncDiffRow[];
}

export type SyncDiffBlock = SyncDiffHunkBlock | SyncDiffFoldBlock;

export interface SyncSplitPair {
  readonly left: SyncDiffRow | null;
  readonly right: SyncDiffRow | null;
}

export interface SyncDiffModel {
  readonly blocks: readonly SyncDiffBlock[];
  readonly hunkCount: number;
  readonly additions: number;
  readonly deletions: number;
  readonly singleGutter: 'add' | 'del' | null;
  readonly hasChanges: boolean;
  readonly eolOnlyChange: boolean;
}

interface RawDiffOp {
  readonly type: SyncDiffRowType;
  readonly oldLn: number | null;
  readonly newLn: number | null;
  readonly text: string;
}

const DEFAULT_CONTEXT_LINES = 3;
const MIN_FOLD_GAP = 3;
const LCS_DP_CELL_LIMIT = 250_000;
const MYERS_MAX_EDIT_DISTANCE = 1500;
const WORD_DP_CELL_LIMIT = 22_000;

const TOKEN_RE = /[A-Za-z0-9_.-]+|\s+|[\u4e00-\u9fff]|[^\sA-Za-z0-9_.\-\u4e00-\u9fff]/g;

export function splitDiffLines(text: string | null | undefined): string[] {
  if (text == null || text.length === 0) return [];
  const normalized = text.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
  const lines = normalized.split('\n');
  if (lines.length > 0 && lines[lines.length - 1] === '') {
    lines.pop();
  }
  return lines;
}

function tokenizeLine(line: string): string[] {
  return line.match(TOKEN_RE) ?? [];
}

function mergeSegments(parts: readonly DiffTextSegment[]): DiffTextSegment[] {
  const merged: DiffTextSegment[] = [];
  for (const part of parts) {
    if (!part.text) continue;
    const prev = merged[merged.length - 1];
    if (prev && prev.changed === part.changed) {
      merged[merged.length - 1] = { text: prev.text + part.text, changed: prev.changed };
    } else {
      merged.push(part);
    }
  }
  return merged;
}

function plainSegments(text: string): readonly DiffTextSegment[] {
  return text ? [{ text, changed: false }] : [];
}

export function computeWordDiff(
  oldLine: string,
  newLine: string,
): { readonly oldSegments: readonly DiffTextSegment[]; readonly newSegments: readonly DiffTextSegment[] } {
  if (oldLine === newLine) {
    return { oldSegments: plainSegments(oldLine), newSegments: plainSegments(newLine) };
  }
  const a = tokenizeLine(oldLine);
  const b = tokenizeLine(newLine);

  let prefix = 0;
  const maxPrefix = Math.min(a.length, b.length);
  while (prefix < maxPrefix && a[prefix] === b[prefix]) prefix++;

  let suffix = 0;
  const maxSuffix = Math.min(a.length - prefix, b.length - prefix);
  while (suffix < maxSuffix && a[a.length - 1 - suffix] === b[b.length - 1 - suffix]) suffix++;

  const midA = a.slice(prefix, a.length - suffix);
  const midB = b.slice(prefix, b.length - suffix);

  if (midA.length * midB.length > WORD_DP_CELL_LIMIT) {
    return { oldSegments: plainSegments(oldLine), newSegments: plainSegments(newLine) };
  }

  const n = midA.length;
  const m = midB.length;
  const stride = m + 1;
  const dp = new Int32Array((n + 1) * stride);

  for (let i = n - 1; i >= 0; i--) {
    const row = i * stride;
    const nextRow = (i + 1) * stride;
    const tokenA = midA[i];
    for (let j = m - 1; j >= 0; j--) {
      if (tokenA === midB[j]) {
        dp[row + j] = dp[nextRow + j + 1] + 1;
      } else {
        const down = dp[nextRow + j];
        const right = dp[row + j + 1];
        dp[row + j] = down >= right ? down : right;
      }
    }
  }

  const oldParts: DiffTextSegment[] = [];
  const newParts: DiffTextSegment[] = [];
  let matchedNonWsChars = 0;

  for (let k = 0; k < prefix; k++) {
    const t = a[k];
    oldParts.push({ text: t, changed: false });
    newParts.push({ text: t, changed: false });
    if (/\S/.test(t)) matchedNonWsChars += t.length;
  }

  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && midA[i] === midB[j]) {
      const t = midA[i];
      oldParts.push({ text: t, changed: false });
      newParts.push({ text: t, changed: false });
      if (/\S/.test(t)) matchedNonWsChars += t.length;
      i++;
      j++;
    } else if (j < m && (i === n || dp[i * stride + (j + 1)] >= dp[(i + 1) * stride + j])) {
      newParts.push({ text: midB[j], changed: true });
      j++;
    } else {
      oldParts.push({ text: midA[i], changed: true });
      i++;
    }
  }

  for (let k = 0; k < suffix; k++) {
    const t = a[a.length - suffix + k];
    oldParts.push({ text: t, changed: false });
    newParts.push({ text: t, changed: false });
    if (/\S/.test(t)) matchedNonWsChars += t.length;
  }

  // If the two lines share zero non-whitespace tokens, skip inline highlight so
  // the row keeps its clean uniform diff tint instead of double-darkening everything.
  if (matchedNonWsChars === 0) {
    return { oldSegments: plainSegments(oldLine), newSegments: plainSegments(newLine) };
  }

  return {
    oldSegments: mergeSegments(oldParts),
    newSegments: mergeSegments(newParts),
  };
}

function lcsDiffSlice(
  a: readonly string[],
  b: readonly string[],
  oldOffset: number,
  newOffset: number,
): RawDiffOp[] {
  const n = a.length;
  const m = b.length;
  const stride = m + 1;
  const dp = new Int32Array((n + 1) * stride);

  for (let i = n - 1; i >= 0; i--) {
    const row = i * stride;
    const nextRow = (i + 1) * stride;
    const lineA = a[i];
    for (let j = m - 1; j >= 0; j--) {
      if (lineA === b[j]) {
        dp[row + j] = dp[nextRow + j + 1] + 1;
      } else {
        const down = dp[nextRow + j];
        const right = dp[row + j + 1];
        dp[row + j] = down >= right ? down : right;
      }
    }
  }

  const ops: RawDiffOp[] = [];
  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && a[i] === b[j]) {
      ops.push({ type: 'ctx', oldLn: oldOffset + i + 1, newLn: newOffset + j + 1, text: a[i] });
      i++;
      j++;
    } else if (i < n && (j === m || dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)])) {
      ops.push({ type: 'del', oldLn: oldOffset + i + 1, newLn: null, text: a[i] });
      i++;
    } else {
      ops.push({ type: 'add', oldLn: null, newLn: newOffset + j + 1, text: b[j] });
      j++;
    }
  }
  return ops;
}

function myersDiffSlice(
  a: readonly string[],
  b: readonly string[],
  oldOffset: number,
  newOffset: number,
): RawDiffOp[] | null {
  const n = a.length;
  const m = b.length;
  const maxD = Math.min(MYERS_MAX_EDIT_DISTANCE, n + m);
  const offset = maxD;
  const v = new Int32Array(2 * maxD + 1);
  const trace: Int32Array[] = [];

  let foundD = -1;
  for (let d = 0; d <= maxD; d++) {
    trace.push(v.slice(offset - d, offset + d + 1));
    for (let k = -d; k <= d; k += 2) {
      let x: number;
      if (k === -d || (k !== d && v[offset + k - 1] < v[offset + k + 1])) {
        x = v[offset + k + 1];
      } else {
        x = v[offset + k - 1] + 1;
      }
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) {
        x++;
        y++;
      }
      v[offset + k] = x;
      if (x >= n && y >= m) {
        foundD = d;
        break;
      }
    }
    if (foundD >= 0) break;
  }

  if (foundD < 0) return null;

  const rev: RawDiffOp[] = [];
  let x = n;
  let y = m;
  for (let d = foundD; d >= 0; d--) {
    const snap = trace[d];
    const k = x - y;
    let prevK: number;
    if (d === 0) {
      prevK = 0;
    } else if (k === -d || (k !== d && snap[d + k - 1] < snap[d + k + 1])) {
      prevK = k + 1;
    } else {
      prevK = k - 1;
    }
    const prevX = d === 0 ? 0 : snap[d + prevK];
    const prevY = prevX - prevK;

    while (x > prevX && y > prevY) {
      x--;
      y--;
      rev.push({ type: 'ctx', oldLn: oldOffset + x + 1, newLn: newOffset + y + 1, text: a[x] });
    }
    if (d > 0) {
      if (x === prevX) {
        y--;
        rev.push({ type: 'add', oldLn: null, newLn: newOffset + y + 1, text: b[y] });
      } else {
        x--;
        rev.push({ type: 'del', oldLn: oldOffset + x + 1, newLn: null, text: a[x] });
      }
    }
  }

  rev.reverse();
  return normalizeChangeOrder(rev);
}

/** Group deletions before additions within every contiguous changed run. */
function normalizeChangeOrder(ops: readonly RawDiffOp[]): RawDiffOp[] {
  const out: RawDiffOp[] = [];
  let i = 0;
  while (i < ops.length) {
    if (ops[i].type === 'ctx') {
      out.push(ops[i]);
      i++;
      continue;
    }
    const dels: RawDiffOp[] = [];
    const adds: RawDiffOp[] = [];
    while (i < ops.length && ops[i].type !== 'ctx') {
      if (ops[i].type === 'del') dels.push(ops[i]);
      else adds.push(ops[i]);
      i++;
    }
    out.push(...dels, ...adds);
  }
  return out;
}

function computeLineOps(oldLines: readonly string[], newLines: readonly string[]): RawDiffOp[] {
  let prefix = 0;
  const maxPrefix = Math.min(oldLines.length, newLines.length);
  while (prefix < maxPrefix && oldLines[prefix] === newLines[prefix]) prefix++;

  let suffix = 0;
  const maxSuffix = Math.min(oldLines.length - prefix, newLines.length - prefix);
  while (
    suffix < maxSuffix
    && oldLines[oldLines.length - 1 - suffix] === newLines[newLines.length - 1 - suffix]
  ) {
    suffix++;
  }

  const ops: RawDiffOp[] = [];
  for (let k = 0; k < prefix; k++) {
    ops.push({ type: 'ctx', oldLn: k + 1, newLn: k + 1, text: oldLines[k] });
  }

  const midOld = oldLines.slice(prefix, oldLines.length - suffix);
  const midNew = newLines.slice(prefix, newLines.length - suffix);

  if (midOld.length === 0) {
    for (let k = 0; k < midNew.length; k++) {
      ops.push({ type: 'add', oldLn: null, newLn: prefix + k + 1, text: midNew[k] });
    }
  } else if (midNew.length === 0) {
    for (let k = 0; k < midOld.length; k++) {
      ops.push({ type: 'del', oldLn: prefix + k + 1, newLn: null, text: midOld[k] });
    }
  } else if (midOld.length * midNew.length <= LCS_DP_CELL_LIMIT) {
    ops.push(...lcsDiffSlice(midOld, midNew, prefix, prefix));
  } else {
    const myers = myersDiffSlice(midOld, midNew, prefix, prefix);
    if (myers) {
      ops.push(...myers);
    } else {
      for (let k = 0; k < midOld.length; k++) {
        ops.push({ type: 'del', oldLn: prefix + k + 1, newLn: null, text: midOld[k] });
      }
      for (let k = 0; k < midNew.length; k++) {
        ops.push({ type: 'add', oldLn: null, newLn: prefix + k + 1, text: midNew[k] });
      }
    }
  }

  const oldSuffixStart = oldLines.length - suffix;
  const newSuffixStart = newLines.length - suffix;
  for (let k = 0; k < suffix; k++) {
    ops.push({
      type: 'ctx',
      oldLn: oldSuffixStart + k + 1,
      newLn: newSuffixStart + k + 1,
      text: oldLines[oldSuffixStart + k],
    });
  }

  return ops;
}

function enrichRowsWithWordDiff(rawRows: readonly RawDiffOp[]): SyncDiffRow[] {
  const out: Array<{
    type: SyncDiffRowType;
    oldLn: number | null;
    newLn: number | null;
    text: string;
    segments: readonly DiffTextSegment[];
  }> = rawRows.map(row => ({
    ...row,
    segments: plainSegments(row.text),
  }));

  let i = 0;
  while (i < out.length) {
    if (out[i].type === 'del') {
      const delStart = i;
      while (i < out.length && out[i].type === 'del') i++;
      const addStart = i;
      while (i < out.length && out[i].type === 'add') i++;
      const pairs = Math.min(addStart - delStart, i - addStart);
      for (let k = 0; k < pairs; k++) {
        const delRow = out[delStart + k];
        const addRow = out[addStart + k];
        const wordDiff = computeWordDiff(delRow.text, addRow.text);
        delRow.segments = wordDiff.oldSegments;
        addRow.segments = wordDiff.newSegments;
      }
    } else {
      i++;
    }
  }
  return out;
}

function lineBounds(rows: readonly RawDiffOp[]): {
  oldStart: number;
  oldEnd: number;
  newStart: number;
  newEnd: number;
} {
  let oldStart = 0;
  let oldEnd = 0;
  let newStart = 0;
  let newEnd = 0;
  for (const row of rows) {
    if (row.oldLn !== null) {
      if (oldStart === 0) oldStart = row.oldLn;
      oldEnd = row.oldLn;
    }
    if (row.newLn !== null) {
      if (newStart === 0) newStart = row.newLn;
      newEnd = row.newLn;
    }
  }
  return { oldStart, oldEnd, newStart, newEnd };
}

/**
 * Build a grouped diff model from local disk text (`oldText`) and planned sync
 * content (`newText`).
 */
export function buildSyncDiff(
  oldText: string | null | undefined,
  newText: string | null | undefined,
  options?: { readonly contextLines?: number },
): SyncDiffModel {
  const contextLines = Math.max(0, options?.contextLines ?? DEFAULT_CONTEXT_LINES);
  const oldLines = splitDiffLines(oldText);
  const newLines = splitDiffLines(newText);

  const singleGutter: 'add' | 'del' | null =
    oldText == null && newText != null
      ? 'add'
      : newText == null && oldText != null
        ? 'del'
        : null;

  const ops = computeLineOps(oldLines, newLines);
  let additions = 0;
  let deletions = 0;
  const visible = new Uint8Array(ops.length);

  for (let idx = 0; idx < ops.length; idx++) {
    const op = ops[idx];
    if (op.type === 'add') additions++;
    else if (op.type === 'del') deletions++;
    else continue;

    const from = Math.max(0, idx - contextLines);
    const to = Math.min(ops.length - 1, idx + contextLines);
    for (let k = from; k <= to; k++) visible[k] = 1;
  }

  const hasChanges = additions > 0 || deletions > 0;
  const eolOnlyChange =
    !hasChanges
    && oldText != null
    && newText != null
    && oldText !== newText;

  if (!hasChanges) {
    return {
      blocks: [],
      hunkCount: 0,
      additions: 0,
      deletions: 0,
      singleGutter,
      hasChanges: false,
      eolOnlyChange,
    };
  }

  // Avoid trivial 1-2 line fold bars by absorbing tiny unchanged gaps into adjacent hunks.
  let idx = 0;
  while (idx < ops.length) {
    if (visible[idx] === 1) {
      idx++;
      continue;
    }
    const gapStart = idx;
    while (idx < ops.length && visible[idx] === 0) idx++;
    if (idx - gapStart < MIN_FOLD_GAP) {
      for (let k = gapStart; k < idx; k++) visible[k] = 1;
    }
  }

  const blocks: SyncDiffBlock[] = [];
  let hunkIndex = 0;
  let foldIndex = 0;
  idx = 0;

  while (idx < ops.length) {
    const isHunk = visible[idx] === 1;
    const start = idx;
    while (idx < ops.length && (visible[idx] === 1) === isHunk) idx++;
    const slice = ops.slice(start, idx);
    const bounds = lineBounds(slice);

    if (isHunk) {
      const currentHunk = hunkIndex++;
      blocks.push({
        type: 'hunk',
        id: `h${currentHunk}`,
        hunkIndex: currentHunk,
        ...bounds,
        rows: enrichRowsWithWordDiff(slice),
      });
    } else {
      const currentFold = foldIndex++;
      blocks.push({
        type: 'fold',
        id: `f${currentFold}`,
        ...bounds,
        collapsedLines: slice.length,
        rows: slice.map(row => ({ ...row, segments: plainSegments(row.text) })),
      });
    }
  }

  return {
    blocks,
    hunkCount: hunkIndex,
    additions,
    deletions,
    singleGutter,
    hasChanges: true,
    eolOnlyChange: false,
  };
}

/** Pair unified rows into aligned left (local) / right (incoming) cells for side-by-side rendering. */
export function buildSplitPairs(rows: readonly SyncDiffRow[]): SyncSplitPair[] {
  const pairs: SyncSplitPair[] = [];
  let i = 0;
  while (i < rows.length) {
    const cur = rows[i];
    if (cur.type === 'ctx') {
      pairs.push({ left: cur, right: cur });
      i++;
    } else if (cur.type === 'del') {
      const dels: SyncDiffRow[] = [];
      const adds: SyncDiffRow[] = [];
      while (i < rows.length && rows[i].type === 'del') dels.push(rows[i++]);
      while (i < rows.length && rows[i].type === 'add') adds.push(rows[i++]);
      const count = Math.max(dels.length, adds.length);
      for (let k = 0; k < count; k++) {
        pairs.push({ left: dels[k] ?? null, right: adds[k] ?? null });
      }
    } else {
      pairs.push({ left: null, right: cur });
      i++;
    }
  }
  return pairs;
}
