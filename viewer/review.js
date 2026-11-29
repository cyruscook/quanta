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
  const roots = [];
  for (const id of Object.keys(revisions).sort()) {
    const parent = revisions[id].parent;
    if (!parent || !revisions[parent]) {
      roots.push(id);
    } else {
      if (!children.has(parent)) children.set(parent, []);
      children.get(parent).push(id);
    }
  }

  const order = [];
  const visited = new Set();
  const remaining = roots.reverse().map((id) => ({ id, depth: 0 }));
  while (remaining.length) {
    const entry = remaining.pop();
    if (visited.has(entry.id)) continue;
    visited.add(entry.id);
    order.push(entry);
    for (const child of (children.get(entry.id) ?? []).slice().reverse()) {
      remaining.push({ id: child, depth: entry.depth + 1 });
    }
  }
  return { order, children };
}

export function lineageIds(manifest, viewedId, children) {
  const visible = new Set(children.get(viewedId) ?? []);
  let id = viewedId;
  while (id && !visible.has(id)) {
    visible.add(id);
    const parent = manifest.revisions[id]?.parent;
    for (const alternative of children.get(parent) ?? []) {
      if (alternative !== id) visible.add(alternative);
    }
    id = parent;
  }
  return visible;
}

function canonical(value) {
  if (value && typeof value === "object" && !Array.isArray(value)) {
    return Object.fromEntries(Object.keys(value).sort().map((key) => [key, canonical(value[key])]));
  }
  return Array.isArray(value) ? value.map(canonical) : value;
}

export function sameValue(left, right) {
  return JSON.stringify(canonical(left)) === JSON.stringify(canonical(right));
}

export function operationLabel(kind) {
  return kind.replace(/[_-]/g, " ").replace(/^./, (c) => c.toUpperCase());
}

function changedFields(before, after) {
  const names = new Set([...Object.keys(before), ...Object.keys(after)]);
  return [...names].sort()
    .filter((name) => !sameValue(before[name], after[name]))
    .map((name) => ({ name, before: before[name], after: after[name] }));
}

export function recipeChanges(baseline, candidate) {
  const before = baseline?.operations ?? [];
  const after = candidate.operations;
  const original = new Map(before.map((node) => [node.id, node]));
  const edited = new Map(after.map((node) => [node.id, node]));
  const beforeCommon = before.filter((node) => edited.has(node.id)).map((node) => node.id);
  const afterCommon = after.filter((node) => original.has(node.id)).map((node) => node.id);
  const reordered = !sameValue(beforeCommon, afterCommon);
  const changes = [];

  for (const node of after) {
    const previous = original.get(node.id);
    const fields = changedFields(previous?.params ?? {}, node.params ?? {});
    if (previous && previous.type !== node.type) fields.unshift({
      name: "operation", before: previous.type, after: node.type,
    });
    if (previous && previous.version !== node.version) fields.push({
      name: "operation version", before: previous.version, after: node.version,
    });
    if (previous?.mask !== node.mask) fields.push({
      name: "mask", before: previous?.mask, after: node.mask,
    });
    if (!previous || fields.length) changes.push({
      action: previous ? "Changed" : "Added", label: operationLabel(node.type), nodeId: node.id, fields,
    });
  }

  for (const node of before) {
    if (edited.has(node.id)) continue;
    const fields = changedFields(node.params ?? {}, {});
    if (node.mask) fields.push({ name: "mask", before: node.mask, after: undefined });
    changes.push({
      action: "Removed", label: operationLabel(node.type), nodeId: node.id,
      fields,
    });
  }

  if (reordered) changes.push({
    action: "Changed", label: "Operation order",
    fields: [{ name: "node order", before: beforeCommon, after: afterCommon }],
  });
  if (baseline) {
    const settings = ["baseline", "renderer_version", "dependencies"];
    const fields = changedFields(
      Object.fromEntries(settings.map((name) => [name, baseline[name]])),
      Object.fromEntries(settings.map((name) => [name, candidate[name]])),
    );
    if (fields.length) changes.push({ action: "Changed", label: "Recipe settings", fields });
  }
  return changes;
}

export function revisionSummary(revision, revisions) {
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

export function maskPixels(frame, mode) {
  const { pixels, width, height } = frame;
  const result = new Uint8ClampedArray(pixels.length);
  const stride = width * 4;

  if (mode === "tint") {
    for (let index = 0; index < result.length; index += 4) {
      result[index] = 62;
      result[index + 1] = 210;
      result[index + 2] = 236;
      result[index + 3] = pixels[index];
    }
  } else {
    // Adjacent dark and light edges show the 50% boundary on either a bright or dark subject.
    for (let y = 0; y < height; y += 1) {
      for (let x = 0; x < width; x += 1) {
        const index = y * stride + x * 4;
        const inside = pixels[index] >= 128;
        const edge = (x > 0 ? pixels[index - 4] >= 128 : false) !== inside
          || (x < width - 1 ? pixels[index + 4] >= 128 : false) !== inside
          || (y > 0 ? pixels[index - stride] >= 128 : false) !== inside
          || (y < height - 1 ? pixels[index + stride] >= 128 : false) !== inside;
        if (edge) {
          result[index] = result[index + 1] = result[index + 2] = inside ? 250 : 15;
          result[index + 3] = 255;
        }
      }
    }
  }
  return { pixels: result, width, height };
}
