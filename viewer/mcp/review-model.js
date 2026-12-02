export const MAX_COMMENT_BYTES = 4096;
const utf8 = new TextEncoder();
const decoder = new TextDecoder("utf-8", { ignoreBOM: true });

export function cleanComment(comment) {
  return comment.toWellFormed?.() ?? decoder.decode(utf8.encode(comment));
}

export function commentByteLength(comment) {
  return utf8.encode(comment).length;
}

export function reviewDraftKey(projectId, reviewId) {
  return `quanta-review-draft:${projectId}:${reviewId}`;
}

export function savedDraft(key, review) {
  try {
    const stored = JSON.parse(localStorage.getItem(key));
    if (!stored || !Array.isArray(stored.comments)) return {};
    const itemIds = new Set(review.items.map(({ id }) => id));
    const comments = new Map(stored.comments.filter((entry) => Array.isArray(entry)
      && itemIds.has(entry[0]) && typeof entry[1] === "string").map(([id, comment]) => [id, cleanComment(comment)]));
    const index = review.items.findIndex(({ id }) => id === stored.item);
    return { comments, index: Math.max(0, index) };
  } catch {
    return {};
  }
}

export function saveDraft(key, itemId, comments) {
  try {
    localStorage.setItem(key, JSON.stringify({ item: itemId, comments: [...comments] }));
    return true;
  } catch {
    return false;
  }
}

export function clearDraft(key) {
  try {
    localStorage.removeItem(key);
  } catch {
    // The recorded submission takes precedence over any local draft.
  }
}

export function reviewComments(review, comments) {
  return review.items.map(({ id }) => ({ item_id: id, comment: comments.get(id) ?? "" }));
}

export function submittedDate(submission) {
  const date = new Date(submission?.submitted_at_ms);
  return submission?.submitted_at_ms && Number.isFinite(date.valueOf()) ? new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium", timeStyle: "short",
  }).format(date) : "";
}
