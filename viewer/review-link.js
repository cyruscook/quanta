const PREFIX = "#review?";
const ID = /^[0-9a-f]{64}$/;

export function readReviewLink(hash) {
  if (hash !== "#review" && !hash.startsWith(PREFIX)) return null;
  const params = new URLSearchParams(hash.slice(PREFIX.length));
  const projectId = params.get("project");
  const name = params.get("name");
  const revision = params.get("revision");
  if (!projectId || !ID.test(projectId) || !name || name.length > 1024
      || (revision !== null && !ID.test(revision))
      || ["project", "name", "revision"].some((key) => params.getAll(key).length > 1)) {
    throw new Error("This review link is incomplete or invalid. Ask for a new link.");
  }
  return { projectId, name, revision };
}
