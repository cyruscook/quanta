export interface ReviewItem {
  id: string;
  baseline_revision: string;
  candidate_revision: string;
}

export interface Review {
  id: string;
  title?: string;
  items: ReviewItem[];
}

export interface ReviewComment {
  item_id: string;
  comment: string;
}

export interface Feedback {
  version: 1;
  project_id: string;
  review_id: string;
  submitted_at_ms: number;
  comments: ReviewComment[];
}

export const MAX_COMMENT_BYTES = 4096;
const utf8 = new TextEncoder();
const decoder = new TextDecoder("utf-8", { ignoreBOM: true });

export function cleanComment(comment: string) {
  return decoder.decode(utf8.encode(comment));
}

export function commentByteLength(comment: string) {
  return utf8.encode(comment).length;
}

export function reviewDraftKey(projectId: string, reviewId: string) {
  return `quanta-review-draft:${projectId}:${reviewId}`;
}

export function savedDraft(
  key: string,
  review: Review,
): Partial<{ comments: Map<string, string>; index: number }> {
  try {
    const stored = JSON.parse(localStorage.getItem(key) ?? "null");
    if (!stored || !Array.isArray(stored.comments)) return {};
    const itemIds = new Set(review.items.map(({ id }) => id));
    const comments = new Map(
      (stored.comments as unknown[])
        .filter(
          (entry): entry is [string, string] =>
            Array.isArray(entry) && itemIds.has(entry[0]) && typeof entry[1] === "string",
        )
        .map(([id, comment]) => [id, cleanComment(comment)]),
    );
    const index = review.items.findIndex(({ id }) => id === stored.item);
    return { comments, index: Math.max(0, index) };
  } catch {
    return {};
  }
}

export function saveDraft(key: string, itemId: string, comments: ReadonlyMap<string, string>) {
  try {
    localStorage.setItem(key, JSON.stringify({ item: itemId, comments: [...comments] }));
    return true;
  } catch {
    return false;
  }
}

export function clearDraft(key: string) {
  try {
    localStorage.removeItem(key);
  } catch {
    // The recorded submission takes precedence over any local draft.
  }
}

export function reviewComments(
  review: Review,
  comments: ReadonlyMap<string, string>,
): ReviewComment[] {
  return review.items.map(({ id }) => ({ item_id: id, comment: comments.get(id) ?? "" }));
}

export function submittedDate(submission?: Feedback | null) {
  const date = new Date(submission?.submitted_at_ms ?? NaN);
  return submission?.submitted_at_ms && Number.isFinite(date.valueOf())
    ? new Intl.DateTimeFormat(undefined, {
        dateStyle: "medium",
        timeStyle: "short",
      }).format(date)
    : "";
}
