// What the extension shows, worked out from `rb status --json`. Kept apart
// from extension.js so it can be tested without VS Code.

"use strict";

const path = require("path");

const LETTER = { modified: "M", added: "A", deleted: "D", renamed: "R" };
const COLOR = {
  modified: "reviewBase.modified",
  added: "reviewBase.added",
  deleted: "reviewBase.deleted",
  renamed: "reviewBase.modified",
};
const WORD = {
  modified: "Changed",
  added: "New",
  deleted: "Deleted",
  renamed: "Renamed",
};

/**
 * Turns rb's answer into a map from absolute path to change.
 * @param {object} status the parsed JSON
 * @returns {{review: object|null, files: Map<string, object>}}
 */
function parse(status) {
  const files = new Map();
  const review = status && status.review ? status.review : null;
  if (review) {
    for (const file of status.files || []) {
      files.set(path.join(review.path, ...file.path.split("/")), file);
    }
  }
  return { review, files };
}

/**
 * The decoration a file takes: its letter, colour and tooltip. Folders
 * pick up the colour of what changed inside them, through VS Code's
 * propagation.
 */
function decoration(file, review) {
  if (!file) return null;
  const where = review && review.pr ? "in this pull request" : "since " + (review ? review.base : "the base");
  let tooltip = `${WORD[file.status]} ${where}`;
  if (file.from) tooltip += `, from ${file.from}`;
  if (file.ghost) tooltip += ". Kept here read-only so you can read it; Clear removes it";
  return {
    badge: LETTER[file.status],
    color: COLOR[file.status],
    tooltip,
    propagate: true,
  };
}

/**
 * A comment thread's context value, which picks its buttons: rbOpen,
 * rbResolved or rbSuggested (a self-review waiting for Accept or
 * Dismiss), then rbNew when someone else answered since you last did.
 */
function threadContext(c) {
  const state = c.resolved ? "rbResolved" : c.suggested && !c.verdict ? "rbSuggested" : "rbOpen";
  return c.new ? `${state} rbNew` : state;
}

/** The status bar's words for a review. */
function summary(state) {
  if (!state.review) return null;
  const n = state.files.size;
  return n === 0 ? "Reviewed" : n === 1 ? "1 file to review" : `${n} files to review`;
}

/** Every path whose decoration differs between two states. */
function changedPaths(before, after) {
  const out = new Set();
  for (const [p, f] of before.files) {
    const g = after.files.get(p);
    if (!g || g.status !== f.status || !!g.ghost !== !!f.ghost) out.add(p);
  }
  for (const p of after.files.keys()) if (!before.files.has(p)) out.add(p);
  return [...out];
}

module.exports = { parse, decoration, summary, changedPaths, threadContext, LETTER };
