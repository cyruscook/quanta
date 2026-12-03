export function revisionPrefixes(revisions) {
  const ids = Object.keys(revisions).sort();
  return new Map(ids.map((id, index) => {
    let length = Math.min(7, id.length);
    while (length < id.length && (
      ids[index - 1]?.startsWith(id.slice(0, length))
      || ids[index + 1]?.startsWith(id.slice(0, length))
    )) length += 1;
    return [id, id.slice(0, length)];
  }));
}

export function revisionLineage(revisions) {
  const children = new Map();
  for (const id of Object.keys(revisions).sort()) {
    const candidate = revisions[id].parent;
    const parent = candidate && revisions[candidate] ? candidate : null;
    if (!children.has(parent)) children.set(parent, []);
    children.get(parent).push(id);
  }

  const order = [];
  const depths = new Map();
  const remaining = (children.get(null) ?? []).slice().reverse().map((id) => ({ id, depth: 0 }));
  while (remaining.length) {
    const entry = remaining.pop();
    depths.set(entry.id, entry.depth);
    order.push(entry);
    for (const child of (children.get(entry.id) ?? []).slice().reverse()) {
      remaining.push({ id: child, depth: entry.depth + 1 });
    }
  }

  const descendants = new Map();
  for (let index = order.length - 1; index >= 0; index -= 1) {
    const { id } = order[index];
    const parent = revisions[id].parent;
    if (parent) descendants.set(parent, (descendants.get(parent) ?? 0) + (descendants.get(id) ?? 0) + 1);
  }
  return { order, children, depths, descendants };
}

function canonical(value) {
  if (value && typeof value === "object" && !Array.isArray(value)) {
    return Object.fromEntries(Object.keys(value).sort().map((key) => [key, canonical(value[key])]));
  }
  return Array.isArray(value) ? value.map(canonical) : value;
}

function sameValue(left, right) {
  return JSON.stringify(canonical(left)) === JSON.stringify(canonical(right));
}

function operationLabel(kind) {
  return kind.replace(/[_-]/g, " ").replace(/^./, (c) => c.toUpperCase());
}

function recipeChanges(baseline, candidate) {
  const before = baseline?.operations ?? [];
  const after = candidate.operations;
  const original = new Map(before.map((node) => [node.id, node]));
  const edited = new Map(after.map((node) => [node.id, node]));
  const beforeCommon = before.filter((node) => edited.has(node.id)).map((node) => node.id);
  const afterCommon = after.filter((node) => original.has(node.id)).map((node) => node.id);
  const changes = [];

  for (const node of after) {
    const previous = original.get(node.id);
    if (!previous || previous.type !== node.type || previous.version !== node.version
        || previous.mask !== node.mask || !sameValue(previous.params ?? {}, node.params ?? {})) {
      changes.push({ action: previous ? "Changed" : "Added", label: operationLabel(node.type) });
    }
  }

  for (const node of before) {
    if (!edited.has(node.id)) changes.push({ action: "Removed", label: operationLabel(node.type) });
  }

  if (!sameValue(beforeCommon, afterCommon)) changes.push({ action: "Changed", label: "Operation order" });
  if (baseline && ["baseline", "renderer_version", "dependencies"].some((name) => !sameValue(baseline[name], candidate[name]))) {
    changes.push({ action: "Changed", label: "Recipe settings" });
  }
  return changes;
}

export function revisionSummary(revision, revisions) {
  if (typeof revision.label === "string" && revision.label.trim()) return revision.label;
  if (!revision.parent && revision.recipe.operations.length === 0) return "Original";
  const changes = recipeChanges(revisions[revision.parent]?.recipe, revision.recipe);
  if (changes.length === 0) return "Same treatment";
  const suffix = changes.length > 1 ? ` +${changes.length - 1}` : "";
  return `${changes[0].action} ${changes[0].label.toLowerCase()}${suffix}`;
}

export function sameGeometry(left, right) {
  if (!left || !right) return false;
  if (left.width !== right.width || left.height !== right.height) return false;
  return sameValue(left.source_to_frame, right.source_to_frame)
    && sameValue(left.geometry, right.geometry)
    && sameValue(left.region, right.region)
    && left.full_width === right.full_width && left.full_height === right.full_height;
}
