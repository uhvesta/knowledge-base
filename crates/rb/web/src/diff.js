// A line diff (Myers), for the File view's change marks, the +/- counts
// and jumping between changes. Monaco's diff editor draws the Inline and
// Split views itself.

/**
 * Hunks between two lists of lines. Each hunk is
 * { baseStart, baseCount, headStart, headCount } with 1-based starts; a
 * count of 0 means nothing on that side, and its start is the line after
 * which the other side's lines go. Returns null when the files differ in
 * more lines than is worth working out.
 */
export function hunks(base, head, limit = 4000) {
  const n = base.length;
  const m = head.length;
  // Trim the shared start and end, which most edits leave alone.
  let start = 0;
  while (start < n && start < m && base[start] === head[start]) start++;
  let endB = n;
  let endH = m;
  while (endB > start && endH > start && base[endB - 1] === head[endH - 1]) {
    endB--;
    endH--;
  }
  const a = base.slice(start, endB);
  const b = head.slice(start, endH);
  const ops = myers(a, b, limit);
  if (!ops) return null;
  const out = [];
  let i = 0;
  let j = 0;
  let k = 0;
  while (k < ops.length) {
    if (ops[k] === "=") {
      i++;
      j++;
      k++;
      continue;
    }
    const hunk = { baseStart: start + i + 1, baseCount: 0, headStart: start + j + 1, headCount: 0 };
    while (k < ops.length && ops[k] !== "=") {
      if (ops[k] === "-") {
        hunk.baseCount++;
        i++;
      } else {
        hunk.headCount++;
        j++;
      }
      k++;
    }
    if (hunk.baseCount === 0) hunk.baseStart -= 1;
    if (hunk.headCount === 0) hunk.headStart -= 1;
    out.push(hunk);
  }
  return out;
}

function myers(a, b, limit) {
  const n = a.length;
  const m = b.length;
  if (n === 0) return Array(m).fill("+");
  if (m === 0) return Array(n).fill("-");
  const max = Math.min(n + m, limit);
  const offset = max + 1;
  let v = new Int32Array(2 * max + 3);
  const trace = [];
  for (let d = 0; d <= max; d++) {
    trace.push(v.slice());
    for (let k = -d; k <= d; k += 2) {
      let x;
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
        return backtrack(trace, d, n, m, offset);
      }
    }
  }
  return null;
}

function backtrack(trace, d, n, m, offset) {
  const ops = [];
  let x = n;
  let y = m;
  for (let step = d; step > 0; step--) {
    const v = trace[step];
    const k = x - y;
    let prevK;
    if (k === -step || (k !== step && v[offset + k - 1] < v[offset + k + 1])) {
      prevK = k + 1;
    } else {
      prevK = k - 1;
    }
    const prevX = v[offset + prevK];
    const prevY = prevX - prevK;
    while (x > prevX && y > prevY) {
      ops.push("=");
      x--;
      y--;
    }
    if (x === prevX) {
      ops.push("+");
      y--;
    } else {
      ops.push("-");
      x--;
    }
  }
  while (x > 0 && y > 0) {
    ops.push("=");
    x--;
    y--;
  }
  return ops.reverse();
}

/** Where a base line sits in the head: the head line it became, or the
 * line after which it was removed. */
export function baseToHead(hunkList, line) {
  let shift = 0;
  for (const h of hunkList) {
    if (h.baseCount > 0) {
      if (line < h.baseStart) break;
      if (line < h.baseStart + h.baseCount) return Math.max(1, h.headStart);
    } else if (line <= h.baseStart) {
      break;
    }
    shift += h.headCount - h.baseCount;
  }
  return Math.max(1, line + shift);
}
