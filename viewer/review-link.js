const PREFIX = "#review?";
const ID = /^[0-9a-f]{64}$/;

export function matchesReviewLink(hash) {
  return hash === "#review" || hash.startsWith(PREFIX);
}

export function readReviewLink(hash) {
  if (!matchesReviewLink(hash)) return null;
  const params = new URLSearchParams(hash.slice(PREFIX.length));
  const projectId = params.get("project");
  const name = params.get("name");
  const revision = params.get("revision");
  const reviewId = params.get("review");
  if (!projectId || !ID.test(projectId) || !name || name.length > 1024
      || (revision !== null && !ID.test(revision))
      || (reviewId !== null && (!ID.test(reviewId) || revision !== null))
      || ["project", "name", "revision", "review"].some((key) => params.getAll(key).length > 1)) {
    throw new Error("This review link is incomplete or invalid. Ask for a new link.");
  }
  return reviewId ? { projectId, name, reviewId } : { projectId, name, revision };
}
