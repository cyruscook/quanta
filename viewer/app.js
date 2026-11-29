import { ProjectStorage } from "./storage.js";
import { RenderClient, drawFrame } from "./render-client.js";
import {
  lineageIds, maskPixels, operationLabel, recipeChanges, revisionLineage,
  revisionPrefixes, revisionSummary, sameGeometry,
} from "./review.js";

const byId = (id) => document.getElementById(id);
const storage = new ProjectStorage();
const renderer = new RenderClient();
const compact = matchMedia("(max-width: 760px)");
const photo = byId("photo");
const photoInner = byId("photo-inner");
const list = byId("revision-list");
const folderSupported = typeof window.showDirectoryPicker === "function";
const state = {
  project: null,
  storageStatus: { state: "empty" },
  actionError: null,
  selected: null,
  baseline: null,
  side: "b",
  lineage: false,
  railOpen: !compact.matches,
  inspectorOpen: !compact.matches,
  clean: false,
  tab: "changes",
  mask: null,
  prefixes: new Map(),
  firstSeen: new Map(),
  tree: { order: [], children: new Map() },
  pair: null,
  visible: null,
  maskRequest: null,
  longEdge: 1440,
};
let resizeTimer;
let toastTimer;
let railGeneration;
const thumbSlots = new Map();
let watchedThumbs;

function make(tag, className, content) {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (content !== undefined) element.textContent = content;
  return element;
}

function write(id, value) {
  const item = byId(id);
  if (item.textContent !== value) item.textContent = value;
}

function show(id, value) {
  byId(id).hidden = !value;
}

function pressed(id, value) {
  byId(id).setAttribute("aria-pressed", String(value));
}

function prefix(id) {
  return state.prefixes.get(id) ?? id?.slice(0, 7) ?? "";
}

function announce(message) {
  clearTimeout(toastTimer);
  write("toast", message);
  show("toast", true);
  toastTimer = setTimeout(() => show("toast", false), 3600);
}

function errorMessage(error) {
  return error?.message || "Unable to read this project.";
}

function canceledPicker(error) {
  return ["AbortError", "cancelled", "canceled", "picker_cancelled"].some(
    (value) => error?.name === value || error?.code === value,
  );
}

async function fileAction(action) {
  state.actionError = null;
  renderNotice();
  try {
    return await action();
  } catch (error) {
    if (!canceledPicker(error) && state.storageStatus.error !== error) {
      state.actionError = error;
      renderNotice();
    }
  }
}

function renderNotice() {
  const { project, storageStatus, actionError } = state;
  const needsSource = project && project.source.state !== "ready";
  const permission = storageStatus.state === "permission";
  const stale = storageStatus.state === "stale";
  if (permission) {
    write("notice-message", `Folder access needs to be restored. ${project ? "Showing the last readable project." : "Reconnect or import a snapshot."}`);
  } else if (actionError) {
    write("notice-message", errorMessage(actionError));
  } else if (stale || storageStatus.state === "error") {
    write("notice-message", stale
      ? `Could not read a coherent update. Showing the last readable project. ${errorMessage(storageStatus.error)}`
      : errorMessage(storageStatus.error));
  } else if (needsSource) {
    const source = project.source;
    let message = `Select the original source${source.name ? ` (${source.name})` : ""} to render this project.`;
    if (source.state === "mismatch") {
      message = `The selected file does not match the stored fingerprint for ${source.name || "the original source"}.`;
    } else if (source.error && source.error.code !== "source_unavailable") {
      message = errorMessage(source.error);
    }
    write("notice-message", message);
  }
  show("notice", permission || actionError || stale || storageStatus.state === "error" || needsSource);
  show("reconnect", permission && folderSupported);
  show("select-source", needsSource);
}

function renderTop() {
  const project = state.project;
  show("project-context", project);
  show("open-folder", project && folderSupported);
  show("import-snapshot", project && project.mode === "live");
  show("refresh", project);
  show("welcome", !project);
  show("workspace", project);
  if (project) {
    write("project-name", project.name);
    byId("project-name").title = project.name;
    write("project-mode", project.mode === "live" ? "Live folder" : "Snapshot");
    write("refresh", project.mode === "live" ? "Refresh" : "Reimport");
  }
  renderNotice();
}

function availableRevisions() {
  return state.project?.manifest.revisions ?? {};
}

function useProject(project, status) {
  const previous = state.project;
  state.storageStatus = status;
  if (!project || previous === project) {
    renderTop();
    renderVisible();
    return;
  }

  const sameProject = previous?.key === project.key && previous?.mode === project.mode;
  const manifestChanged = !sameProject || previous.manifestText !== project.manifestText;
  const oldRevisions = previous?.manifest.revisions ?? {};
  const { revisions, head } = project.manifest;
  const identifiers = Object.keys(revisions);
  const historyChanged = manifestChanged && (identifiers.length !== Object.keys(oldRevisions).length
    || identifiers.some((id) => !oldRevisions[id]));
  const sourceChanged = previous?.source.state !== project.source.state;

  state.project = project;
  renderer.setProject(project);
  if (!sameProject) state.firstSeen = new Map();
  if (!sameProject || historyChanged) {
    state.prefixes = revisionPrefixes(revisions);
    state.tree = revisionLineage(revisions);
  }
  if (!sameProject || !revisions[state.selected]) {
    clearPair();
    state.selected = head;
    state.baseline = revisions[head].parent;
    state.side = "b";
    state.mask = null;
  } else if (!revisions[state.baseline]) {
    if (state.baseline) state.baseline = revisions[state.selected].parent;
    if (!state.baseline) state.side = "b";
  }

  if (sameProject && manifestChanged) {
    const added = identifiers.filter((id) => !oldRevisions[id]);
    const now = project.lastRead ?? Date.now();
    for (const id of added) state.firstSeen.set(id, now);
    const savedChanged = head !== previous.manifest.head;
    const additions = added.length === 1 ? `New revision ${prefix(added[0])}`
      : added.length ? `${added.length} new revisions` : "";
    const saved = savedChanged ? `Saved is now ${prefix(head)}` : "";
    if (additions || saved) write("update-status", [additions, saved].filter(Boolean).join(" · "));
  } else if (!sameProject) {
    write("update-status", "");
  }
  if (state.mask && !project.manifest.masks?.[state.mask]) state.mask = null;

  renderTop();
  if (manifestChanged || sourceChanged) {
    renderReviewControls();
    renderInspector();
  }
  if (!sameProject || historyChanged || sourceChanged) buildRail();
  else if (manifestChanged) updateRail();
  if (!sameProject) state.longEdge = fitEdge();
  else if (sourceChanged) state.longEdge = Math.max(state.longEdge, fitEdge());
  if (sameProject && state.pair?.settled && Object.keys(state.pair.errors).length) {
    requestPair(true);
  } else {
    requestPair(!sameProject || sourceChanged);
  }
  renderVisible();
}

function placeholder(message) {
  const node = make("span", "revision-placeholder", "—");
  node.title = message;
  return node;
}

function railIds() {
  if (!state.lineage) return state.tree.order;
  const included = lineageIds(state.project.manifest, state.selected, state.tree.children);
  if (state.baseline) included.add(state.baseline);
  included.add(state.project.manifest.head);
  return state.tree.order.filter(({ id }) => included.has(id));
}

function updateRail() {
  const head = state.project.manifest.head;
  for (const card of list.children) {
    const id = card.dataset.revision;
    const saved = id === head;
    const viewed = id === state.selected;
    const tags = [viewed ? "Viewed" : "", saved ? "Saved" : ""].filter(Boolean).join(" · ");
    card.setAttribute("aria-current", String(viewed));
    card.querySelector(".revision-select").setAttribute("aria-current", String(viewed));
    card.querySelector(".revision-tags").textContent = tags;
  }
}

function buildRail() {
  const focusedRevision = document.activeElement?.closest(".revision-card")?.dataset.revision;
  const focusedCopy = document.activeElement?.classList.contains("copy");
  const top = list.scrollTop;
  railGeneration?.abort();
  railGeneration = new AbortController();
  watchedThumbs?.disconnect();
  thumbSlots.clear();
  watchedThumbs = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      const thumb = entry.target;
      const record = thumbSlots.get(thumb.dataset.revision);
      if (!record || record.element !== thumb) continue;
      if (entry.isIntersecting) {
        if (!record.done && !record.active) loadThumbnail(record);
      } else {
        if (record.active) record.active.abort();
        if (thumb.firstChild instanceof HTMLCanvasElement) {
          thumb.replaceChildren(placeholder("Preview"));
          record.done = false;
        }
      }
    }
  }, { root: list, rootMargin: "90px 0px" });

  const revisions = availableRevisions();
  const entries = railIds();
  const fragment = document.createDocumentFragment();
  for (const { id, depth } of entries) {
    const revision = revisions[id];
    const card = make("li", "revision-card");
    card.dataset.revision = id;
    card.style.setProperty("--indent", `${Math.min(3, depth) * 4}px`);

    const select = make("button", "revision-select");
    select.type = "button";
    select.addEventListener("click", () => selectRevision(id));
    const thumb = make("span", "revision-thumb");
    thumb.dataset.revision = id;
    thumb.setAttribute("aria-hidden", "true");
    thumb.append(placeholder("Preview"));
    const rowText = make("span", "revision-text");
    rowText.append(make("span", "revision-summary", revisionSummary(revision, revisions)));
    const ref = make("code", "revision-reference", prefix(id));
    ref.title = id;
    rowText.append(ref);
    if (revision.parent) rowText.append(make("span", "revision-parent", `Parent ${prefix(revision.parent)}`));
    rowText.append(make("span", "revision-tags"));
    if (state.firstSeen.has(id)) {
      const firstSeen = new Date(state.firstSeen.get(id));
      card.title = `First seen ${firstSeen.toLocaleString()}`;
    }
    select.append(thumb, rowText);

    const copy = make("button", "icon-button copy");
    copy.type = "button";
    const label = `Copy revision ID ${prefix(id)}`;
    copy.setAttribute("aria-label", label);
    copy.title = label;
    copy.append(make("span", "copy-symbol"));
    copy.addEventListener("click", () => copyRevision(id));
    card.append(select, copy);
    fragment.append(card);
    thumbSlots.set(id, { id, element: thumb, done: false });
  }
  list.replaceChildren(fragment);
  list.scrollTop = top;
  for (const { element } of thumbSlots.values()) watchedThumbs.observe(element);
  write("revision-count", String(state.tree.order.length));
  updateRail();
  if (focusedRevision) {
    const card = list.querySelector(`[data-revision="${CSS.escape(focusedRevision)}"]`);
    card?.querySelector(focusedCopy ? ".copy" : ".revision-select")?.focus({ preventScroll: true });
  }
}

async function loadThumbnail(record) {
  const display = Object.values(state.pair?.slots ?? {}).find(({ id }) => id === record.id);
  if (display) {
    try {
      thumbnailFromPreview(record, display.canvas, display.frame);
      return;
    } catch {
      // A display canvas can fail to scale independently of the worker thumbnail.
    }
  }
  const generation = railGeneration;
  const controller = new AbortController();
  const abort = () => controller.abort();
  generation.signal.addEventListener("abort", abort, { once: true });
  record.active = controller;
  try {
    const frame = await renderer.render(record.id, { long_edge: 108 }, {
      signal: controller.signal,
      priority: "thumbnail",
    });
    if (controller.signal.aborted) return;
    const canvas = make("canvas");
    if (frame.source === "native") {
      if (frame.bitmap) {
        thumbnailFromPreview(record, frame.bitmap, frame);
      } else {
        drawFrame(canvas, frame);
        thumbnailFromPreview(record, canvas, frame);
        canvas.width = 0;
        canvas.height = 0;
      }
    } else {
      drawFrame(canvas, frame);
      installThumbnail(record, canvas, frame);
    }
  } catch (error) {
    if (controller.signal.aborted) return;
    record.element.replaceChildren(placeholder(errorMessage(error)));
    record.done = true;
  } finally {
    generation.signal.removeEventListener("abort", abort);
    record.active = null;
  }
}

function thumbnailFromPreview(record, image, frame) {
  const fit = Math.min(48 / frame.width, 42 / frame.height);
  const density = Math.min(2, window.devicePixelRatio || 1);
  const canvas = make("canvas");
  canvas.width = Math.max(1, Math.round(frame.width * fit * density));
  canvas.height = Math.max(1, Math.round(frame.height * fit * density));
  const context = canvas.getContext("2d", { alpha: true, colorSpace: "srgb" });
  if (!context || (context.getContextAttributes?.()?.colorSpace ?? "srgb") !== "srgb") {
    throw new Error("The browser could not create an sRGB thumbnail.");
  }
  context.drawImage(image, 0, 0, canvas.width, canvas.height);
  installThumbnail(record, canvas, frame);
}

function installThumbnail(record, canvas, frame) {
  const fit = Math.min(48 / frame.width, 42 / frame.height);
  canvas.style.width = `${frame.width * fit}px`;
  canvas.style.height = `${frame.height * fit}px`;
  record.element.replaceChildren(canvas);
  record.done = true;
}

function selectRevision(id, focus = false) {
  if (id !== state.selected) {
    state.selected = id;
    state.baseline = availableRevisions()[id].parent;
    state.side = "b";
    hideMask();
    if (state.lineage) buildRail();
    else updateRail();
    renderReviewControls();
    renderInspector();
    requestPair();
  } else {
    switchSide("b");
  }
  const button = list.querySelector(`[data-revision="${CSS.escape(id)}"] .revision-select`);
  button?.scrollIntoView({ block: "nearest" });
  if (focus) button?.focus({ preventScroll: true });
}

function chooseBaseline(id) {
  const changed = state.baseline !== id;
  state.baseline = id || null;
  if (!state.baseline) state.side = "b";
  if (changed) {
    if (state.lineage) buildRail();
    renderReviewControls();
    renderInspector();
    requestPair();
  }
}

function switchSide(side) {
  if (side === "a" && !state.baseline) return;
  if (side === state.side) return;
  state.side = side;
  renderReviewControls();
  renderMaskControls();
  renderVisible();
}

function renderReviewControls() {
  const revisions = availableRevisions();
  const selected = revisions[state.selected];
  if (!selected) return;
  const baseline = revisions[state.baseline];
  const head = state.project.manifest.head;
  const isParent = Boolean(baseline && baseline.id === selected.parent);
  const isSaved = baseline?.id === head;
  const baselineText = [isParent ? "Parent" : "", isSaved ? "Saved" : ""].filter(Boolean).join(" / ");
  write("name-a", baselineText || (baseline ? "Baseline" : "No baseline"));
  write("name-b", selected.id === head ? "Selected · Saved" : "Selected");
  write("id-a", baseline ? prefix(baseline.id) : "—");
  write("id-b", prefix(selected.id));
  byId("id-a").title = baseline?.id ?? "";
  byId("id-b").title = selected.id;
  byId("view-a").disabled = !baseline;
  byId("copy-a").disabled = !baseline;
  pressed("view-a", state.side === "a");
  pressed("view-b", state.side === "b");
  byId("compare-parent").disabled = !selected.parent;
  byId("compare-saved").disabled = selected.id === head;
  pressed("compare-parent", isParent);
  pressed("compare-saved", isSaved);

  const other = byId("baseline");
  const options = [new Option("Other baseline…", "")];
  for (const { id } of state.tree.order) {
    if (id !== selected.id) options.push(new Option(`${prefix(id)} · ${revisionSummary(revisions[id], revisions)}`, id));
  }
  other.replaceChildren(...options);
  other.options[0].disabled = true;
  other.value = state.baseline && !isParent && !isSaved ? state.baseline : "";
  other.disabled = options.length <= 1;
  pressed("all-revisions", !state.lineage);
  pressed("lineage", state.lineage);
}

function formatValue(value) {
  if (value === undefined) return "—";
  return typeof value === "string" ? value : JSON.stringify(value);
}

function renderInspector() {
  const revisions = availableRevisions();
  const selected = revisions[state.selected];
  if (!selected) return;
  const baseline = revisions[state.baseline];
  const changes = recipeChanges(baseline?.recipe, selected.recipe);
  const context = baseline
    ? `Recorded recipe differences · ${prefix(baseline.id)} → ${prefix(selected.id)}`
    : `Recorded recipe for ${prefix(selected.id)}`;
  const block = [make("p", "inspector-detail", context)];
  if (!changes.length) block.push(make("p", "inspector-detail",
    baseline ? "No recorded recipe differences." : "No recorded operations.",
  ));
  for (const { action, label, nodeId, fields } of changes) {
    const card = make("section", "change-card");
    card.append(make("h3", null, `${action} ${label}`));
    if (nodeId) card.append(make("code", "change-id", nodeId));
    if (fields.length) {
      const values = make("dl", "change-fields");
      for (const field of fields) {
        const row = make("div");
        row.append(make("dt", null, field.name.replaceAll("_", " ")));
        const value = make("dd");
        if (action === "Added") {
          value.append(make("code", null, formatValue(field.after)));
        } else if (action === "Removed") {
          value.append(make("code", null, formatValue(field.before)));
        } else {
          value.append(make("code", null, formatValue(field.before)), make("span", "change-arrow", "→"), make("code", null, formatValue(field.after)));
        }
        row.append(value);
        values.append(row);
      }
      card.append(values);
    }
    block.push(card);
  }
  byId("changes").replaceChildren(...block);
  renderMaskControls();
}

function renderMaskControls() {
  const manifest = state.project?.manifest;
  if (!manifest) return;
  const id = state.side === "a" ? state.baseline : state.selected;
  const revision = manifest.revisions[id];
  const used = new Set(revision?.recipe.operations.map(({ mask }) => mask).filter(Boolean));
  const masks = manifest.masks ?? {};
  const ids = Object.keys(masks).sort();
  const maskPrefixes = revisionPrefixes(masks);
  const menu = byId("mask-select");
  const options = [new Option(ids.length ? "Choose a mask…" : "No masks stored", "")];
  const linked = make("optgroup");
  linked.label = "Used in this revision";
  const stored = make("optgroup");
  stored.label = "Other stored masks";
  for (const id of ids) {
    const type = operationLabel(masks[id].kind.type);
    const option = new Option(`${type} · ${maskPrefixes.get(id)}`, id);
    (used.has(id) ? linked : stored).append(option);
  }
  if (linked.children.length) options.push(linked);
  if (stored.children.length) options.push(stored);
  menu.replaceChildren(...options);
  menu.value = state.mask ?? "";
  menu.disabled = !ids.length;
  const mask = masks[state.mask];
  write("mask-context", `Inspect masks on ${prefix(id)}.`);
  write("mask-type", mask ? `${operationLabel(mask.kind.type)} · ${maskPrefixes.get(state.mask)}` : "");
  byId("mask-style").disabled = !mask;
  byId("hide-mask").disabled = !mask;
  show("mask-opacity-label", mask && byId("mask-style").value === "tint");
}

function hideMask() {
  state.mask = null;
  clearMask();
  renderMaskControls();
}

function clearMask() {
  state.maskRequest?.controller.abort();
  state.maskRequest = null;
  photo.querySelector("[data-overlay]")?.remove();
  write("mask-status", "");
}

function updateMask() {
  const current = state.visible;
  const activeId = state.side === "a" ? state.baseline : state.selected;
  if (!state.mask || state.clean || !current || current.id !== activeId || current !== state.pair?.slots[state.side]) {
    if (state.maskRequest) clearMask();
    return;
  }
  const key = `${current.id}/${current.longEdge}/${state.mask}`;
  if (state.maskRequest?.key === key) return;
  clearMask();
  const controller = new AbortController();
  const request = { key, controller, frame: null };
  state.maskRequest = request;
  write("mask-status", "Rendering mask…");
  renderer.render(current.id, { long_edge: current.longEdge, coverage: state.mask }, { signal: controller.signal })
    .then((frame) => {
      if (request !== state.maskRequest) return;
      if (!sameGeometry(frame.receipt?.frame, current.frame.receipt?.frame)) {
        throw new Error("The stored mask and this preview have different geometry.");
      }
      request.frame = frame;
      write("mask-status", "");
      paintMask();
    })
    .catch((error) => {
      if (request === state.maskRequest) write("mask-status", errorMessage(error));
    });
}

function paintMask() {
  const frame = state.maskRequest?.frame;
  if (!frame || state.clean) return;
  const mode = byId("mask-style").value;
  const opacity = Number(byId("mask-opacity").value) / 100;
  let canvas = photo.querySelector("[data-overlay]");
  if (!canvas) {
    canvas = make("canvas");
    canvas.dataset.overlay = "";
    canvas.setAttribute("aria-hidden", "true");
    photo.append(canvas);
  }
  canvas.style.opacity = mode === "tint" ? String(opacity) : "";
  if (canvas.dataset.overlay === mode) return;
  try {
    drawFrame(canvas, mode === "coverage" ? frame : maskPixels(frame, mode));
    canvas.dataset.overlay = mode;
  } catch (error) {
    canvas.remove();
    write("mask-status", errorMessage(error));
  }
}

function clearPair() {
  state.pair?.controller.abort();
  state.pair = null;
  state.visible = null;
  clearMask();
  photo.replaceChildren();
  photo.hidden = true;
}

function requestPair(force = false) {
  if (!state.selected) return;
  const { selected, baseline, side, longEdge } = state;
  const key = `${selected}/${baseline ?? ""}/${longEdge}`;
  if (state.pair?.key === key && !force) return;
  const previous = state.pair;
  previous?.controller.abort();
  const controller = new AbortController();
  const pair = { key, controller, slots: {}, errors: {}, settled: false };
  const previousSlots = previous?.refit ?? previous?.slots;
  const previousA = previousSlots?.a;
  const previousB = previousSlots?.b;
  if ((previousA?.id ?? null) === (baseline ?? null) && previousB?.id === selected
      && previousB.longEdge < longEdge) {
    pair.refit = previousSlots;
  }
  state.pair = pair;
  renderVisible();

  const ids = { a: baseline, b: selected };
  const renderSide = async (side) => {
    const id = ids[side];
    if (!id) return;
    const existing = Object.values(previous?.slots ?? {}).find(
      (slot) => slot.id === id && slot.longEdge === longEdge && slot.frame.source === "wasm",
    );
    if (existing && !force) {
      pair.slots[side] = existing;
      return;
    }
    try {
      const frame = await renderer.render(id, { long_edge: longEdge }, { signal: controller.signal });
      if (controller.signal.aborted) return;
      const canvas = make("canvas");
      canvas.dataset.preview = "";
      canvas.dataset.revision = id;
      canvas.setAttribute("role", "img");
      canvas.setAttribute("aria-label", `Photograph preview for revision ${prefix(id)}`);
      drawFrame(canvas, frame);
      const { width, height, receipt, source, reduced, fallbackReason } = frame;
      pair.slots[side] = { id, canvas, frame: { width, height, receipt, source, reduced, fallbackReason }, longEdge };
      const thumb = thumbSlots.get(id);
      if (thumb?.active && !thumb.done) {
        try {
          thumbnailFromPreview(thumb, canvas, frame);
          thumb.active.abort();
        } catch {
          // Keep the worker thumbnail request if the browser could not resize the display canvas.
        }
      }
      renderVisible();
    } catch (error) {
      if (!controller.signal.aborted) pair.errors[side] = error;
    }
  };
  const otherSide = side === "a" ? "b" : "a";
  void Promise.all([renderSide(side), renderSide(otherSide)]).then(() => {
    if (controller.signal.aborted || state.pair !== pair) return;
    pair.settled = true;
    pair.refit = null;
    renderVisible();
  });
}

function fitPhoto() {
  const frame = state.visible?.frame;
  if (!frame) return;
  const fit = Math.min(photoInner.clientWidth / frame.width, photoInner.clientHeight / frame.height);
  if (fit <= 0) return;
  photo.style.width = `${frame.width * fit}px`;
  photo.style.height = `${frame.height * fit}px`;
}

function renderVisible() {
  const activeId = state.side === "a" ? state.baseline : state.selected;
  if (!activeId) return;
  const { pair, side, storageStatus } = state;
  const failure = pair?.errors[side];
  let slot = pair?.refit && !pair.settled ? pair.refit[side] : pair?.slots[side];
  if (pair?.settled && !slot && !state.visible) slot = pair.slots[side === "a" ? "b" : "a"];
  if (slot && state.visible !== slot) {
    clearMask();
    state.visible = slot;
    photo.replaceChildren(slot.canvas);
    photo.hidden = false;
    fitPhoto();
  }
  const current = state.visible;
  const loading = !pair?.settled && !slot && !failure;
  const stale = ["permission", "stale"].includes(storageStatus.state);
  const older = current && current.id !== activeId;
  let statusText;
  if (current) {
    const { frame, id, canvas } = current;
    const rendererVersion = frame.receipt?.settings?.renderer_version;
    const reference = prefix(id);
    canvas.setAttribute("aria-label", `Photograph preview for revision ${reference}`);
    const read = state.project?.lastRead;
    const lastRead = read ? new Date(read).toLocaleTimeString() : "unknown";
    const source = frame.source === "native" ? "Native preview" : "Browser preview";
    const parts = [
      `Fit · ${reference} · ${frame.width} × ${frame.height}`,
      rendererVersion ? `Renderer ${rendererVersion}` : "",
      source,
      frame.reduced ? "Reduced resolution" : "",
      stale ? `Last read ${lastRead}` : "",
      older ? `Retained preview for ${reference}` : "",
      frame.fallbackReason?.message ?? "",
    ];
    statusText = parts.filter(Boolean).join(" · ");
  } else {
    statusText = `Fit · ${prefix(activeId)}`;
  }

  const errorDetails = failure?.details;
  const missingDigest = errorDetails?.digest;
  const errorText = failure ? [`Preview unavailable for ${prefix(activeId)}.`, errorMessage(failure),
    missingDigest ? `Dependency ${missingDigest.slice(0, 12)}.` : "", errorDetails?.preview_message,
  ].filter(Boolean).join(" ") : "";
  const loadText = loading ? `Rendering ${prefix(activeId)}…` : "";
  write("preview-message", errorText || loadText);
  show("preview-message", !current && Boolean(errorText || loadText));
  if (current && (errorText || loadText)) statusText += ` · ${errorText || loadText}`;
  const previewStatus = byId("preview-status");
  previewStatus.dataset.previewRevision = current?.id ?? "";
  previewStatus.dataset.state = failure ? "error" : loading ? "loading" : stale || older ? "stale" : "ready";
  previewStatus.title = statusText;
  write("preview-status", statusText);

  const { a, b } = pair?.slots ?? {};
  let comparison = "";
  if (a && b && !sameGeometry(a.frame.receipt?.frame, b.frame.receipt?.frame)) {
    comparison = "Different geometry · Independently fitted";
  } else if (pair?.settled && state.baseline && (pair.errors.a || pair.errors.b)) {
    const failedSide = pair.errors.a ? "A" : "B";
    const error = pair.errors.a ?? pair.errors.b;
    comparison = `${failedSide} unavailable · ${errorMessage(error)}`;
  }
  write("geometry-status", comparison);
  updateMask();
}

function fitEdge() {
  const bounds = Math.max(photoInner.clientWidth, photoInner.clientHeight);
  if (!bounds) return state.longEdge;
  const density = Math.min(2, window.devicePixelRatio || 1);
  return Math.max(192, Math.min(1984, Math.ceil(bounds * density / 64) * 64));
}

function layoutChanged() {
  fitPhoto();
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => {
    if (!state.project) return;
    const edge = fitEdge();
    if (state.longEdge >= edge) return;
    state.longEdge = edge;
    requestPair();
  }, 240);
}

function renderPanels() {
  const rail = state.railOpen && !state.clean;
  const inspector = state.inspectorOpen && !state.clean;
  show("history", rail);
  show("inspector", inspector);
  byId("workspace").classList.toggle("is-clean", state.clean);
  byId("workspace").classList.toggle("has-overlay-panel", rail || inspector);
  byId("toggle-history").setAttribute("aria-expanded", String(rail));
  byId("toggle-inspector").setAttribute("aria-expanded", String(inspector));
  write("toggle-history", rail ? "Hide revisions" : "Show revisions");
  write("toggle-inspector", inspector ? "Hide inspector" : "Show inspector");
  if (state.clean) write("clean-view", "Exit clean view");
  else {
    const key = make("kbd", null, "F");
    key.setAttribute("aria-hidden", "true");
    byId("clean-view").replaceChildren("Clean view ", key);
  }
  pressed("show-changes", state.tab === "changes");
  pressed("show-masks", state.tab === "masks");
  show("changes", state.tab === "changes");
  show("masks", state.tab === "masks");
}

function toggleClean() {
  if (!state.project) return;
  state.clean = !state.clean;
  if (state.clean) {
    clearMask();
    byId("clean-view").focus({ preventScroll: true });
  }
  renderPanels();
  renderVisible();
}

function setInspectorView(tab) {
  state.tab = tab;
  renderPanels();
}

async function copyRevision(id) {
  if (!id) return;
  try {
    await navigator.clipboard.writeText(id);
    announce(`Copied revision ${prefix(id)}.`);
  } catch {
    const dialog = byId("copy-dialog");
    const text = byId("copy-value");
    text.value = id;
    dialog.showModal();
    text.select();
  }
}

function pickSnapshot() {
  byId("snapshot-input").click();
}

const openFolder = () => fileAction(() => storage.openFolder());
byId("open-folder").addEventListener("click", openFolder);
byId("welcome-open").addEventListener("click", openFolder);
byId("welcome-import").addEventListener("click", pickSnapshot);
byId("import-snapshot").addEventListener("click", pickSnapshot);
byId("refresh").addEventListener("click", () => {
  if (state.project?.mode === "snapshot") {
    pickSnapshot();
  } else {
    void fileAction(async () => {
      const result = await storage.refresh();
      if (result && state.storageStatus.state === "ready") {
        if (state.pair?.settled && Object.keys(state.pair.errors).length) requestPair(true);
        announce("Folder refreshed.");
      }
    });
  }
});
byId("reconnect").addEventListener("click", () => fileAction(() => storage.reconnect()));
byId("select-source").addEventListener("click", () => byId("source-input").click());
byId("snapshot-input").addEventListener("change", (event) => {
  const files = Array.from(event.currentTarget.files);
  event.currentTarget.value = "";
  if (files.length) void fileAction(() => storage.importSnapshot(files));
});
byId("source-input").addEventListener("change", (event) => {
  const file = event.currentTarget.files[0];
  event.currentTarget.value = "";
  if (file) void fileAction(() => storage.attachSource(file));
});
byId("all-revisions").addEventListener("click", () => {
  if (!state.lineage) return;
  state.lineage = false;
  renderReviewControls();
  buildRail();
});
byId("lineage").addEventListener("click", () => {
  if (state.lineage) return;
  state.lineage = true;
  renderReviewControls();
  buildRail();
});
byId("view-a").addEventListener("click", () => switchSide("a"));
byId("view-b").addEventListener("click", () => switchSide("b"));
byId("copy-a").addEventListener("click", () => copyRevision(state.baseline));
byId("copy-b").addEventListener("click", () => copyRevision(state.selected));
byId("compare-parent").addEventListener("click", () => chooseBaseline(availableRevisions()[state.selected].parent));
byId("compare-saved").addEventListener("click", () => chooseBaseline(state.project.manifest.head));
byId("baseline").addEventListener("change", (event) => chooseBaseline(event.currentTarget.value));
byId("surround").addEventListener("change", ({ currentTarget }) => {
  byId("viewport").dataset.surround = currentTarget.value;
});
byId("alpha").addEventListener("change", ({ currentTarget }) => {
  photo.dataset.alpha = currentTarget.value;
});
byId("clean-view").addEventListener("click", toggleClean);
byId("toggle-history").addEventListener("click", () => {
  state.railOpen = !state.railOpen;
  if (compact.matches && state.railOpen) state.inspectorOpen = false;
  renderPanels();
});
byId("toggle-inspector").addEventListener("click", () => {
  state.inspectorOpen = !state.inspectorOpen;
  if (compact.matches && state.inspectorOpen) state.railOpen = false;
  renderPanels();
});
byId("show-changes").addEventListener("click", () => setInspectorView("changes"));
byId("show-masks").addEventListener("click", () => setInspectorView("masks"));
byId("mask-select").addEventListener("change", ({ currentTarget }) => {
  state.mask = currentTarget.value || null;
  renderMaskControls();
  updateMask();
});
byId("mask-style").addEventListener("change", () => {
  renderMaskControls();
  paintMask();
});
byId("mask-opacity").addEventListener("input", ({ currentTarget }) => {
  write("mask-opacity-value", `${currentTarget.value}%`);
  paintMask();
});
byId("hide-mask").addEventListener("click", hideMask);
byId("show-help").addEventListener("click", () => byId("help").showModal());

document.addEventListener("keydown", (event) => {
  const origin = event.target instanceof Element ? event.target : null;
  if (!state.project || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey
      || document.querySelector("dialog[open]") || origin?.closest("select, input, textarea, [contenteditable]")) return;
  const key = event.key.toLowerCase();
  if (key === "escape" && state.clean) {
    toggleClean();
  } else if (key === "f") {
    toggleClean();
  } else if (key === "a" || key === "b") {
    switchSide(key);
  } else if (key === " " && !origin?.closest("button, a")) {
    switchSide(state.side === "a" ? "b" : "a");
  } else if (key === "m" && !state.clean) {
    if (state.mask) hideMask();
    else {
      state.inspectorOpen = true;
      if (compact.matches) state.railOpen = false;
      setInspectorView("masks");
      byId("mask-select").focus();
    }
  } else if (key === "arrowup" || key === "arrowdown") {
    const candidates = railIds();
    const index = candidates.findIndex(({ id }) => id === state.selected);
    const candidate = candidates[index + (key === "arrowup" ? -1 : 1)];
    if (candidate) selectRevision(candidate.id, state.railOpen && !state.clean);
  } else {
    return;
  }
  event.preventDefault();
});

compact.addEventListener("change", ({ matches }) => {
  if (matches) {
    state.railOpen = false;
    state.inspectorOpen = false;
  }
  renderPanels();
});
new ResizeObserver(layoutChanged).observe(photoInner);
storage.watch(useProject);
show("welcome-open", folderSupported);
if (!folderSupported) {
  write("welcome-footnote", "Import a copy of your project folder. Your photograph stays on this device.");
  byId("welcome-import").classList.add("primary");
}
renderTop();
renderPanels();
void fileAction(() => storage.restoreFolder());

fetch("./version.json")
  .then((response) => response.ok ? response.json() : null)
  .then((build) => {
    const label = build?.version ? `Quanta ${build.version}` : "Development build";
    for (const id of ["version", "version-welcome"]) {
      write(id, label);
      if (build?.commit) byId(id).title = `Commit ${build.commit}`;
    }
  })
  .catch(() => {
    write("version", "Development build");
    write("version-welcome", "Development build");
  });
