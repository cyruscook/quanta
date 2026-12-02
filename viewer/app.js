import { ProjectStorage } from "./storage.js";
import { RenderClient, drawFrame } from "./render-client.js";
import { readReviewLink } from "./review-link.js";
import { createReviewSession } from "./review-session.js";
import { createRemoveAuthor } from "./remove-author.js";
import { createAuthoring, downloadFile } from "./author.js";
import { installModelPack, modelPackStatus, modelRegistry } from "./model-packs.js";
import { projectFolderName } from "./project-archive.js";
import {
  maskPixels, operationLabel, recipeChanges, revisionLineage,
  revisionPrefixes, revisionSummary, sameGeometry,
} from "./review.js";

const byId = (id) => document.getElementById(id);
const storage = new ProjectStorage();
const renderer = new RenderClient();
const removeAuthor = createRemoveAuthor();
const compact = matchMedia("(max-width: 760px)");
const photo = byId("photo");
const photoInner = byId("photo-inner");
const fullscreenDialog = byId("fullscreen");
const fullscreenStage = byId("fullscreen-stage");
const comparisonPanes = Object.fromEntries(["a", "b"].map((side) => [side, {
  area: byId(`comparison-area-${side}`),
  photo: byId(`comparison-photo-${side}`),
  message: `comparison-message-${side}`,
}]));
const fullscreenPane = {
  area: byId("fullscreen-area"),
  photo: byId("fullscreen-photo"),
  message: "fullscreen-message",
};
const pixelArea = byId("actual-pixel-area");
const previewPanes = [{ area: photoInner, photo }, ...Object.values(comparisonPanes), fullscreenPane];
const list = byId("revision-list");
const previewZoom = new WeakMap();
const photoDrags = new WeakMap();
const zoomStops = [1, 1.25, 1.5, 2, 3, 4, 6, 8];
const maxZoom = zoomStops.at(-1);
const panKeys = {
  ArrowLeft: [36, 0], ArrowRight: [-36, 0], ArrowUp: [0, 36], ArrowDown: [0, -36],
};
const folderSupported = typeof window.showDirectoryPicker === "function";
const state = {
  project: null,
  storageStatus: { state: "empty" },
  actionError: null,
  reviewLink: null,
  reviewLinkError: null,
  linkedTargetMissing: false,
  selectLinkedRevision: false,
  review: null,
  selected: null,
  baseline: null,
  side: "b",
  sideBySide: false,
  fullscreenSide: null,
  fullscreenPreview: null,
  fullTree: false,
  railParent: null,
  railOpen: false,
  inspectorOpen: false,
  clean: false,
  tab: "changes",
  mask: null,
  prefixes: new Map(),
  firstSeen: new Map(),
  tree: revisionLineage({}),
  pair: null,
  visible: null,
  visiblePair: null,
  maskRequest: null,
  longEdge: 1440,
};
let resizeTimer;
let toastTimer;
let railGeneration;
let nativeFullscreen = false;
let pixelInspection;
let exportSession;
let selectionSession;
let gradeSession;
let styleSession;
let repairSession;
let folderExport;
let modelPacksAvailable = false;
let installedGrade = false;
let installedStyle = false;
let installedDenoise = false;
let installedRepair = false;
let gradeDownload;
let installedPortrait = false;
const author = createAuthoring({ storage, renderer, enabled: () => !state.reviewLink && !state.reviewLinkError });
Object.defineProperty(window, "quanta", { value: Object.freeze({ connect: author.connect,
  project: () => !state.reviewLink && !state.reviewLinkError ? storage.project?.manifest.project_id ?? null : null,
  models: Object.freeze({ install: installPack, status: modelPackStatus }),
}) });
const exportFormats = {
  png: { type: "image/png", extension: "png", compression: ["auto", "none", "fast", "balanced", "high"] },
  jpeg: { type: "image/jpeg", extension: "jpg", compression: ["auto"] },
  tiff: { type: "image/tiff", extension: "tif", compression: ["auto", "none", "deflate"] },
};
const compressionLabels = {
  auto: "Automatic", none: "Uncompressed", fast: "Fast", balanced: "Balanced", high: "High", deflate: "Deflate",
};
const thumbSlots = new Map();
let watchedThumbs;
const reviewSession = createReviewSession({
  storage,
  describeItem: ({ candidate_revision: id }, { manifest: { revisions } }) => revisionSummary(revisions[id], revisions),
  showItem: (item) => {
    setReviewItem(item);
    renderReviewControls();
    fitReviewPair();
    requestPair();
    renderVisible();
  },
});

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
  const hash = location.hash;
  state.actionError = null;
  renderNotice();
  try {
    return await action();
  } catch (error) {
    if (hash === location.hash && !canceledPicker(error) && state.storageStatus.error !== error) {
      state.actionError = error;
      renderNotice();
    }
  }
}

function renderNotice() {
  const { project, storageStatus, actionError, reviewLink, reviewLinkError, linkedTargetMissing } = state;
  const needsSource = project && project.source.state !== "ready";
  const permission = storageStatus.state === "permission";
  const stale = storageStatus.state === "stale";
  if (reviewLinkError) {
    write("notice-message", errorMessage(reviewLinkError));
  } else if (reviewLink && storageStatus.error?.code === "project_mismatch") {
    write("notice-message", `This selection does not match ${reviewLink.name}. Choose the linked folder or a snapshot of it.`);
  } else if (permission) {
    write("notice-message", `Folder access needs to be restored. ${project ? "Showing the last readable project." : "Reconnect or import a snapshot."}`);
  } else if (actionError) {
    write("notice-message", errorMessage(actionError));
  } else if (stale || storageStatus.state === "error") {
    write("notice-message", stale && project
      ? `Could not read a coherent update. Showing the last readable project. ${errorMessage(storageStatus.error)}`
      : errorMessage(storageStatus.error));
  } else if (linkedTargetMissing) {
    write("notice-message", reviewLink.reviewId
      ? `This copy of ${reviewLink.name} doesn’t contain the linked review. Open the updated project folder or a newer snapshot.`
      : `This copy of ${reviewLink.name} does not contain revision ${reviewLink.revision}. Check the full revision ID in the link, or open a copy that contains it.`);
  } else if (needsSource) {
    write("notice-message", errorMessage(project.source.error));
  }
  const waitingForLink = reviewLink && !reviewLink.reviewId && !project;
  const showNotice = reviewLinkError || permission || actionError || stale || storageStatus.state === "error"
    || needsSource || linkedTargetMissing;
  if (!showNotice && waitingForLink) write("notice-message", "The linked project opens from files on this device.");
  show("notice", showNotice || waitingForLink);
  show("reconnect", !reviewLinkError && permission && folderSupported);
  show("choose-linked-source", !reviewLinkError && needsSource && project.source.linked);
  show("clear-review-link", reviewLinkError || (reviewLink && (waitingForLink || showNotice)));
}

function renderTop() {
  const project = state.project;
  const local = !state.reviewLink && !state.reviewLinkError;
  const editable = local && project?.mode === "managed";
  removeAuthor.checkProject(project);
  if (selectionSession && selectionSession.key !== project?.key) byId("selection-dialog").close();
  if (gradeSession && gradeSession.key !== project?.key) byId("grade-dialog").close();
  if (styleSession && styleSession.key !== project?.key) byId("style-dialog").close();
  if (repairSession && repairSession.key !== project?.key) byId("generative-repair-dialog").close();
  show("project-context", project);
  show("project-mode", !state.review);
  show("leave-review", state.reviewLink?.reviewId);
  show("show-help", !state.reviewLink?.reviewId);
  show("show-export", project && state.selected && !state.review);
  show("new-project", project && local);
  show("welcome-new", local);
  show("welcome-archive", !state.reviewLinkError);
  show("edit-copy", local && project && !editable && !project.source.linked && project.source.state === "ready");
  const portable = local && project && !project.source.linked && project.source.state === "ready";
  show("download-project", portable);
  show("export-folder", portable && folderSupported);
  show("cancel-folder-export", folderExport);
  byId("export-folder").disabled = Boolean(folderExport);
  show("install-model", local && project && modelPacksAvailable);
  show("welcome-model", local && !project && modelPacksAvailable);
  show("download-model", local && project && gradeDownload && !installedGrade);
  show("welcome-download-model", local && !project && gradeDownload && !installedGrade);
  show("save-project", editable);
  show("show-selection", editable);
  show("show-grade", editable && installedGrade);
  show("show-style", editable && installedStyle);
  show("show-denoise", editable && installedDenoise);
  show("show-generative-repair", editable && state.selected);
  byId("save-project").disabled = !state.selected || state.selected === project?.manifest.head;
  if (exportSession) {
    if (exportSession.project.key !== project?.key || exportSession.project.mode !== project?.mode) closeExport();
    else refreshExportProject(project);
  }
  show("open-folder", project && folderSupported && !state.review);
  show("import-snapshot", project && project.mode !== "snapshot" && !state.review);
  show("refresh", (project && (!state.review || ["permission", "stale"].includes(state.storageStatus.state)))
    || (state.linkedTargetMissing && storage.project?.mode === "live"));
  show("welcome", !project);
  show("workspace", project);
  show("welcome-open", !state.reviewLinkError && folderSupported);
  show("welcome-import", !state.reviewLinkError);
  show("welcome-footnote", !state.reviewLink?.reviewId);
  if (project) {
    write("project-name", project.name);
    byId("project-name").title = project.name;
    write("project-mode", project.mode === "live" ? "Live folder" : editable ? "Browser project" : "Snapshot");
    write("refresh", project.mode === "snapshot" ? "Reimport" : "Refresh");
  } else {
    write("refresh", "Refresh");
    write("welcome-title", state.reviewLinkError ? "Review link unavailable"
      : state.reviewLink?.reviewId ? "Open your photo review"
      : state.reviewLink ? "Open linked project" : "Edit a photograph");
    write("welcome-description", state.reviewLinkError ? "Ask your agent for a new review link."
      : state.reviewLink ? (folderSupported ? `Choose ${state.reviewLink.name} or import its snapshot.`
        : `Import a snapshot of ${state.reviewLink.name}.`)
      : "Import a photograph to start editing, or open a Quanta project to review its revisions.");
  }
  renderNotice();
}

function availableRevisions() {
  return state.project?.manifest.revisions ?? {};
}

function parentRevision(id) {
  return availableRevisions()[id]?.parent ?? null;
}

function setReviewItem({ candidate_revision: candidate, baseline_revision: baseline }) {
  state.selected = candidate;
  state.baseline = baseline;
  state.railParent = parentRevision(candidate);
  state.side = "b";
  state.sideBySide = true;
  state.mask = null;
  clearMask();
}

function useProject(project, status) {
  const previous = state.project;
  const previousReview = state.review;
  const { reviewLink, reviewLinkError } = state;
  state.storageStatus = status;
  const matches = !reviewLink || project?.manifest.project_id === reviewLink.projectId;
  const review = matches && reviewLink?.reviewId ? project?.manifest.reviews[reviewLink.reviewId] : null;
  state.linkedTargetMissing = Boolean(matches && (reviewLink?.reviewId && !review || reviewLink?.revision
    && !Object.hasOwn(project.manifest.revisions, reviewLink.revision)));
  if (reviewLinkError || !matches || state.linkedTargetMissing) {
    state.review = null;
    reviewSession.sync(null, null);
    if (previous) {
      state.project = null;
      state.selected = null;
      state.baseline = null;
      if (state.fullscreenSide) closeFullscreen();
      clearPair();
      renderer.setProject(null);
      railGeneration?.abort();
      watchedThumbs?.disconnect();
      write("update-status", "");
    }
    renderTop();
    renderPanels();
    return;
  }
  const linkedSelection = project && state.selectLinkedRevision && !review && (reviewLink.revision ?? project.manifest.head);
  if (project && state.selectLinkedRevision) state.selectLinkedRevision = false;
  state.review = review;
  const linkedItem = reviewSession.sync(project, review);
  const reviewChanged = previousReview?.id !== review?.id;
  if (reviewChanged) {
    if (state.fullscreenSide) closeFullscreen();
    state.clean = false;
    if (!review) {
      state.baseline = parentRevision(state.selected);
      state.sideBySide = false;
      state.side = "b";
    }
  }
  if (!project || previous === project) {
    if (linkedItem) setReviewItem(linkedItem);
    if (linkedSelection) selectRevision(linkedSelection, false, true);
    renderTop();
    if (reviewChanged) {
      renderPanels();
      renderReviewControls();
      if (review) reviewSession.render();
      else if (project) { buildRail(true); renderInspector(); }
      if (linkedItem) fitReviewPair();
      requestPair();
    }
    renderVisible();
    return;
  }

  const sameProject = previous?.key === project.key && previous?.mode === project.mode;
  const manifestChanged = !sameProject || previous.manifestText !== project.manifestText;
  const oldRevisions = previous?.manifest.revisions ?? {};
  const { revisions, head } = project.manifest;
  const identifiers = Object.keys(revisions);
  const historyChanged = manifestChanged && (identifiers.length !== Object.keys(oldRevisions).length
    || identifiers.some((id) => !oldRevisions[id] || oldRevisions[id].parent !== revisions[id].parent));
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
    if (!sameProject) state.sideBySide = false;
    state.selected = linkedSelection || head;
    state.railParent = parentRevision(state.selected);
    state.baseline = parentRevision(state.selected);
    state.side = "b";
    state.mask = null;
  } else if (!revisions[state.baseline]) {
    if (state.baseline) state.baseline = revisions[state.selected].parent;
    if (!state.baseline) state.side = "b";
  }
  if (linkedItem) setReviewItem(linkedItem);

  if (state.railParent && !revisions[state.railParent]) state.railParent = parentRevision(state.selected);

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
  renderPanels();
  if (review && (linkedItem || manifestChanged)) reviewSession.render();
  if (manifestChanged || sourceChanged || reviewChanged || linkedItem) {
    renderReviewControls();
    if (!review) renderInspector();
  }
  if (!review) {
    if (!sameProject || historyChanged || sourceChanged || reviewChanged) buildRail(!sameProject);
    else if (manifestChanged) updateRail(true);
  } else if (linkedItem) {
    railGeneration?.abort();
    watchedThumbs?.disconnect();
    thumbSlots.clear();
  }
  if (sameProject && linkedSelection) selectRevision(linkedSelection, false, true);
  if (linkedItem) fitReviewPair();
  else if (!sameProject) state.longEdge = fitEdge();
  else if (sourceChanged) state.longEdge = Math.max(state.longEdge, fitEdge());
  if (sameProject && state.pair?.settled && Object.keys(state.pair.errors).length) {
    requestPair(true);
  } else {
    requestPair(!sameProject || sourceChanged);
  }
  renderVisible();
}

function syncReviewLink() {
  state.reviewLinkError = null;
  state.actionError = null;
  try {
    state.reviewLink = readReviewLink(location.hash);
  } catch (error) {
    state.reviewLink = null;
    state.reviewLinkError = error;
  }
  state.selectLinkedRevision = Boolean(state.reviewLink);
  storage.setReviewTarget(state.reviewLink);
  useProject(storage.project, storage.status);
  if (!state.reviewLinkError && !state.project) void fileAction(async () => {
    if (!state.reviewLink && await storage.restoreManaged()) return;
    await storage.restoreFolder();
  });
}

function placeholder(message) {
  const node = make("span", "revision-placeholder", "—");
  node.title = message;
  return node;
}

function railIds() {
  return state.fullTree
    ? state.tree.order
    : (state.tree.children.get(state.railParent) ?? []).map((id) => ({ id, depth: 0 }));
}

function revisionButton(id, control = ".revision-select") {
  return list.querySelector(`[data-revision="${CSS.escape(id)}"] ${control}`);
}

function updateRailContext() {
  const parent = state.fullTree ? null : availableRevisions()[state.railParent];
  pressed("all-revisions", state.fullTree);
  pressed("revision-level", !state.fullTree);
  show("rail-navigation", parent);
  show("revision-level-parent", parent);
  // The Up button already returns to roots from the first level.
  show("revision-roots", parent?.parent);
  write("rail-level-heading", state.fullTree ? "All retained revisions" : parent ? "Children of" : "Root revisions");
  list.setAttribute("aria-labelledby", parent ? "rail-level-heading rail-parent-name rail-parent-id" : "rail-level-heading");
  write("revision-count", String(state.tree.order.length));
  const count = list.children.length;
  const level = parent ? `Level ${state.tree.depths.get(parent.id) + 2} · ` : "";
  write("rail-level-status", `${level}${count} ${count === 1 ? "revision" : "revisions"}`);
  if (parent) {
    const name = revisionSummary(parent, availableRevisions());
    const button = byId("revision-level-parent");
    write("rail-parent-name", name);
    write("rail-parent-id", prefix(parent.id));
    button.title = `View ${name} (${parent.id})`;
    button.setAttribute("aria-label", `View ${name} (${prefix(parent.id)})`);
    button.setAttribute("aria-current", String(parent.id === state.selected));
  }
}

function updateRail(refreshSummaries = false) {
  const head = state.project.manifest.head;
  const revisions = availableRevisions();
  for (const card of list.children) {
    const id = card.dataset.revision;
    const saved = id === head;
    const viewed = id === state.selected;
    const tags = [viewed ? "Viewed" : "", saved ? "Saved" : ""].filter(Boolean).join(" · ");
    card.setAttribute("aria-current", String(viewed));
    card.querySelector(".revision-select").setAttribute("aria-current", String(viewed));
    if (refreshSummaries) {
      const summary = revisionSummary(revisions[id], revisions);
      const summaryElement = card.querySelector(".revision-summary");
      if (summaryElement.textContent !== summary) summaryElement.textContent = summary;
      const descend = card.querySelector(".revision-descend");
      if (descend) {
        const count = state.tree.descendants.get(id);
        const label = `Browse children of ${summary} (${prefix(id)}), ${count} ${count === 1 ? "descendant" : "descendants"}`;
        descend.setAttribute("aria-label", label);
        descend.title = label;
      }
    }
    card.querySelector(".revision-tags").textContent = tags;
  }
  updateRailContext();
}

function buildRail(resetScroll = false) {
  const active = document.activeElement;
  const focusedRevision = active?.closest(".revision-card")?.dataset.revision;
  const focusedControl = active?.classList.contains("copy") ? ".copy"
    : active?.classList.contains("revision-descend") ? ".revision-descend" : ".revision-select";
  const top = resetScroll ? 0 : list.scrollTop;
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
    card.style.setProperty("--indent", `${Math.min(6, depth) * 7}px`);

    const select = make("button", "revision-select");
    select.type = "button";
    select.addEventListener("click", () => selectRevision(id));
    const thumb = make("span", "revision-thumb");
    thumb.dataset.revision = id;
    thumb.setAttribute("aria-hidden", "true");
    thumb.append(placeholder("Preview"));
    const rowText = make("span", "revision-text");
    rowText.append(make("span", "revision-summary"));
    const ref = make("code", "revision-reference", prefix(id));
    ref.title = id;
    rowText.append(ref);
    if (state.fullTree && revision.parent) {
      rowText.append(make("span", "revision-parent", `Parent ${prefix(revision.parent)}`));
    }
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
    const actions = make("div", "revision-actions");
    actions.append(copy);
    const descendants = state.tree.descendants.get(id);
    if (descendants) {
      const descend = make("button", "revision-descend");
      descend.type = "button";
      descend.textContent = `${descendants} ›`;
      descend.setAttribute("aria-controls", list.id);
      descend.addEventListener("click", () => browseLevel(id));
      actions.append(descend);
    }
    card.append(select, actions);
    fragment.append(card);
    thumbSlots.set(id, { id, element: thumb, done: false });
  }
  list.replaceChildren(fragment);
  list.scrollTop = top;
  for (const { element } of thumbSlots.values()) watchedThumbs.observe(element);
  updateRail(true);
  if (focusedRevision && !resetScroll) {
    const focus = revisionButton(focusedRevision, focusedControl)
      ?? revisionButton(focusedRevision) ?? byId("rail-level-heading");
    focus.focus({ preventScroll: true });
  } else if (active?.closest(".rail-context") && active.closest("[hidden]")) {
    byId("rail-level-heading").focus({ preventScroll: true });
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

function browseLevel(parent, focusId) {
  state.fullTree = false;
  state.railParent = parent;
  buildRail(true);
  const focus = (focusId ? revisionButton(focusId) : null) ?? list.querySelector(".revision-select");
  (focus ?? byId("rail-level-heading")).focus();
}

function goUpLevel() {
  if (state.railParent) browseLevel(parentRevision(state.railParent), state.railParent);
}

function selectRevision(id, focus = false, reveal = false) {
  const parent = parentRevision(id);
  const changed = id !== state.selected;
  const moveLevel = reveal && !state.fullTree && state.railParent !== parent;
  const restoreFocus = moveLevel && list.contains(document.activeElement);
  if (state.fullTree || moveLevel) state.railParent = parent;
  if (changed) {
    state.selected = id;
    state.baseline = parent;
    state.side = "b";
    byId("save-project").disabled = id === state.project.manifest.head;
    hideMask();
    renderReviewControls();
    renderInspector();
    requestPair();
  } else if (!state.sideBySide) {
    switchSide("b");
  }
  if (moveLevel) buildRail(true);
  else if (changed) updateRail();
  const button = revisionButton(id);
  button?.scrollIntoView({ block: "nearest" });
  if (focus || restoreFocus) button?.focus({ preventScroll: true });
}

function chooseBaseline(id) {
  const changed = state.baseline !== id;
  state.baseline = id || null;
  if (!state.baseline) state.side = "b";
  if (changed) {
    renderReviewControls();
    renderInspector();
    requestPair();
  }
}

function switchSide(side) {
  if (side === "a" && !state.baseline) return;
  if (side === state.side && !state.sideBySide) return;
  state.sideBySide = false;
  state.side = side;
  renderReviewControls();
  renderMaskControls();
  renderVisible();
}

function writeRevisionCaption(id, text, label) {
  const labelId = `${id}-assigned`;
  write(id, text);
  write(labelId, label);
  show(labelId, Boolean(label));
  byId(labelId).title = label;
}

function renderRevisionReference(side, role, revision) {
  const label = revision?.label?.trim() ?? "";
  const reference = revision ? prefix(revision.id) : "—";
  writeRevisionCaption(`name-${side}`, role, label);
  write(`id-${side}`, reference);
  byId(`id-${side}`).title = revision?.id ?? "";
  byId(`view-${side}`).setAttribute("aria-label", [
    side.toUpperCase(), role, label, revision ? `revision ${reference}` : "",
  ].filter(Boolean).join(", "));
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
  renderRevisionReference("a", state.review ? "Compared against" : baselineText || (baseline ? "Baseline" : "No baseline"), baseline);
  renderRevisionReference("b", state.review ? "Revision" : selected.id === head ? "Selected · Saved" : "Selected", selected);
  byId("view-a").disabled = !baseline;
  byId("copy-a").disabled = !baseline;
  if (!baseline) state.sideBySide = false;
  byId("side-by-side").disabled = !baseline;
  pressed("side-by-side", state.sideBySide);
  pressed("view-a", !state.sideBySide && state.side === "a");
  pressed("view-b", !state.sideBySide && state.side === "b");
  pressed("review-view-pair", state.sideBySide);
  pressed("review-view-baseline", !state.sideBySide && state.side === "a");
  pressed("review-view-candidate", !state.sideBySide && state.side === "b");
  if (state.review) return;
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
  if (!state.reviewLink && !state.reviewLinkError) {
    for (const node of selected.recipe.operations.filter(({ type }) => type === "generative_repair")) {
      block.push(repairProvenance(selected, node));
    }
  }
  byId("changes").replaceChildren(...block);
  renderMaskControls();
}

function renderMaskControls() {
  const manifest = state.project?.manifest;
  if (!manifest) return;
  const id = state.side === "a" ? state.baseline : state.selected;
  const revision = manifest.revisions[id];
  const used = new Map();
  for (const node of revision?.recipe.operations ?? []) {
    const references = [[node.mask, node.id]];
    if (node.type === "remove") {
      const { sampling_mask, protection_mask, donor_regions } = node.params ?? {};
      references.push([sampling_mask, `${node.id} donors`], [protection_mask, `${node.id} protection`]);
      if (Array.isArray(donor_regions)) {
        donor_regions.forEach((region, index) => {
          const role = `${node.id} region ${index + 1}`;
          references.push([region?.target_mask, `${role} target`], [region?.sampling_mask, `${role} donors`]);
        });
      }
    }
    for (const [mask, role] of references) {
      if (!mask) continue;
      if (!used.has(mask)) used.set(mask, []);
      used.get(mask).push(role);
    }
  }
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
    const option = new Option([type, ...(used.get(id) ?? []), maskPrefixes.get(id)].join(" · "), id);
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
  if (!state.mask || state.clean || state.sideBySide || state.fullscreenSide || !current
      || current.id !== activeId || current !== state.pair?.slots[state.side]) {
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
  if (!frame || state.clean || state.sideBySide || state.fullscreenSide) return;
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
  state.visiblePair = null;
  clearMask();
  clearFullscreenPreview();
  photo.replaceChildren();
  photo.hidden = true;
  resetPreviewZoom(photo);
  for (const pane of [...Object.values(comparisonPanes), fullscreenPane]) {
    resetPreviewZoom(pane.photo);
    pane.photo.replaceChildren();
    pane.photo.hidden = true;
  }
  renderZoomControls();
}

function previewSlot(id, longEdge, frame) {
  const canvas = make("canvas");
  canvas.dataset.preview = "";
  canvas.dataset.revision = id;
  canvas.setAttribute("role", "img");
  canvas.setAttribute("aria-label", `Photograph preview for revision ${prefix(id)}`);
  drawFrame(canvas, frame);
  const { width, height, receipt, source, reduced, fallbackReason, provenance } = frame;
  return { id, canvas, frame: { width, height, receipt, source, reduced, fallbackReason, provenance }, longEdge };
}

function nativePreviewFits(slot, longEdge) {
  const frame = slot?.frame;
  return frame?.source === "native" && Math.max(frame.width, frame.height) >= longEdge;
}

function requestPair(force = false) {
  if (!state.selected) return;
  const { selected, baseline, side, longEdge } = state;
  const preferNativePreview = Boolean(state.review);
  const selectionKey = `${selected}/${baseline ?? ""}`;
  const key = `${selectionKey}/${longEdge}/${preferNativePreview}`;
  if (state.pair?.key === key && !force) return;
  const previous = state.pair;
  previous?.controller.abort();
  const controller = new AbortController();
  const pair = { key, selectionKey, controller, slots: {}, errors: {}, settled: false };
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
      (slot) => slot.id === id && !Object.values(pair.slots).includes(slot)
        && (slot.longEdge === longEdge && slot.frame.source === "wasm" || preferNativePreview && nativePreviewFits(slot, longEdge)),
    );
    if (existing && !force) {
      pair.slots[side] = existing;
      return;
    }
    try {
      const frame = await renderer.render(id, { long_edge: longEdge }, { signal: controller.signal, preferNativePreview });
      if (controller.signal.aborted) return;
      const slot = previewSlot(id, longEdge, frame);
      pair.slots[side] = slot;
      const thumb = thumbSlots.get(id);
      if (thumb?.active && !thumb.done) {
        try {
          thumbnailFromPreview(thumb, slot.canvas, frame);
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

function fitPhoto(element, area, frame) {
  if (!frame) return;
  const { width: areaWidth, height: areaHeight } = area.getBoundingClientRect();
  const fit = Math.min(areaWidth / frame.width, areaHeight / frame.height);
  if (fit <= 0) return;
  const width = frame.width * fit;
  const height = frame.height * fit;
  const previous = previewZoom.get(element);
  if (previous?.width === width && previous.height === height
      && previous.areaWidth === areaWidth && previous.areaHeight === areaHeight) return;
  const zoom = previous ?? { scale: 1, x: 0, y: 0 };
  if (previous) {
    // Keep the same point of the photograph at the center when the fitted dimensions change.
    zoom.x *= width / zoom.width;
    zoom.y *= height / zoom.height;
  }
  Object.assign(zoom, { width, height, areaWidth, areaHeight });
  previewZoom.set(element, zoom);
  element.style.width = `${width}px`;
  element.style.height = `${height}px`;
  applyPreviewZoom(element, zoom);
}

function resetPreviewZoom(element) {
  stopPhotoDrag(element);
  previewZoom.delete(element);
  element.style.transform = "";
  setPreviewPannable(element, false);
}

function setPreviewPannable(element, pannable) {
  if (element.hasAttribute("data-pannable") === pannable) return;
  element.toggleAttribute("data-pannable", pannable);
  if (pannable) {
    element.tabIndex = 0;
    element.setAttribute("aria-describedby", "preview-pan-help");
  } else {
    stopPhotoDrag(element);
    element.removeAttribute("tabindex");
    element.removeAttribute("aria-describedby");
  }
}

function applyPreviewZoom(element, zoom) {
  const limit = (imageSize, areaSize) => Math.max(0, (imageSize * zoom.scale - areaSize) / 2);
  const clamp = (value, max) => Math.max(-max, Math.min(max, value));
  const maxX = limit(zoom.width, zoom.areaWidth);
  const maxY = limit(zoom.height, zoom.areaHeight);
  zoom.x = clamp(zoom.x, maxX);
  zoom.y = clamp(zoom.y, maxY);
  setPreviewPannable(element, zoom.scale > 1 && (maxX > 0 || maxY > 0));
  element.style.transform = zoom.scale === 1 ? "" : `translate3d(${zoom.x}px, ${zoom.y}px, 0) scale(${zoom.scale})`;
}

function setPreviewScale(element, zoom, scale, anchorX, anchorY) {
  if (scale === zoom.scale) return;
  const ratio = scale / zoom.scale;
  zoom.x += anchorX * (1 - ratio);
  zoom.y += anchorY * (1 - ratio);
  zoom.scale = scale;
  applyPreviewZoom(element, zoom);
}

function zoomPreview(event, element) {
  const zoom = previewZoom.get(element);
  if (!zoom || element.hidden || !event.deltaY || event.metaKey || event.ctrlKey) return;
  const pixels = event.deltaY * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? zoom.areaHeight : 1);
  const scale = Math.max(1, Math.min(maxZoom, zoom.scale * Math.exp(-pixels * 0.002)));
  if (scale === zoom.scale) return;
  event.preventDefault();
  const { left, top, width, height } = element.getBoundingClientRect();
  setPreviewScale(element, zoom, scale, event.clientX - left - width / 2, event.clientY - top - height / 2);
  renderZoomControls();
}

function stopPhotoDrag(element) {
  const drag = photoDrags.get(element);
  if (!drag) return;
  photoDrags.delete(element);
  element.removeAttribute("data-dragging");
  if (element.hasPointerCapture(drag.id)) element.releasePointerCapture(drag.id);
}

function enablePhotoDrag(element, dragBy, canStart = () => true) {
  element.addEventListener("pointerdown", (event) => {
    if (!event.isPrimary || event.button !== 0 || photoDrags.has(element)
        || !element.hasAttribute("data-pannable") || !canStart(event)) return;
    element.setPointerCapture(event.pointerId);
    photoDrags.set(element, { id: event.pointerId, x: event.clientX, y: event.clientY });
    element.setAttribute("data-dragging", "");
    element.focus({ preventScroll: true });
    event.preventDefault();
  });
  element.addEventListener("pointermove", (event) => {
    const drag = photoDrags.get(element);
    if (drag?.id !== event.pointerId) return;
    if (event.pointerType !== "touch" && !(event.buttons & 1)) {
      stopPhotoDrag(element);
      return;
    }
    dragBy(event.clientX - drag.x, event.clientY - drag.y);
    drag.x = event.clientX;
    drag.y = event.clientY;
  });
  for (const type of ["pointerup", "pointercancel", "lostpointercapture"]) {
    element.addEventListener(type, (event) => {
      if (photoDrags.get(element)?.id === event.pointerId) stopPhotoDrag(element);
    });
  }
}

function panPreview(element, dx, dy) {
  const zoom = previewZoom.get(element);
  zoom.x += dx;
  zoom.y += dy;
  applyPreviewZoom(element, zoom);
}

function activeZoomPhotos(fullscreen) {
  if (fullscreen && (!state.fullscreenSide || !pixelArea.hidden)) return [];
  const photos = fullscreen ? [fullscreenPane.photo]
    : state.sideBySide && !state.clean ? [comparisonPanes.a.photo, comparisonPanes.b.photo] : [photo];
  return photos.filter((image) => !image.hidden && previewZoom.has(image));
}

function renderZoomControls() {
  show("fullscreen-preview-zoom", pixelArea.hidden);
  for (const fullscreen of [false, true]) {
    const prefix = fullscreen ? "fullscreen-" : "";
    const scales = activeZoomPhotos(fullscreen).map((element) => previewZoom.get(element).scale);
    const scale = scales[0];
    const fit = scales.length > 0 && scales.every((value) => value === 1);
    byId(`${prefix}zoom-out`).toggleAttribute("disabled", !scales.some((value) => value > 1));
    byId(`${prefix}zoom-in`).toggleAttribute("disabled", !scales.some((value) => value < maxZoom));
    byId(`${prefix}zoom-fit`).toggleAttribute("disabled", !scales.length);
    pressed(`${prefix}zoom-fit`, fit);
    write(`${prefix}zoom-level`, scale === undefined ? "—"
      : scales.every((value) => value === scale) ? `${Number(scale.toFixed(2))}×` : "Mixed");
  }
}

function stepPreviewZoom(fullscreen, direction) {
  for (const element of activeZoomPhotos(fullscreen)) {
    const zoom = previewZoom.get(element);
    const scale = direction === "in" ? zoomStops.find((value) => value > zoom.scale) ?? maxZoom
      : direction === "out" ? zoomStops.findLast((value) => value < zoom.scale) ?? 1 : 1;
    setPreviewScale(element, zoom, scale, -zoom.x, -zoom.y);
  }
  renderZoomControls();
}

function updatePixelPan() {
  const scrollable = !pixelArea.hidden
    && (pixelArea.scrollWidth > pixelArea.clientWidth || pixelArea.scrollHeight > pixelArea.clientHeight);
  pixelArea.toggleAttribute("data-pannable", scrollable);
  if (!scrollable) stopPhotoDrag(pixelArea);
}

function previewFailure(id, failure) {
  if (!failure) return "";
  const details = failure.details;
  return [state.review ? "Preview unavailable." : `Preview unavailable for ${prefix(id)}.`, errorMessage(failure),
    details?.digest ? `Dependency ${details.digest.slice(0, 12)}.` : "", details?.preview_message,
  ].filter(Boolean).join(" ");
}

function describePreview({ frame, id }) {
  const rendererVersion = frame.receipt?.settings?.renderer_version;
  const source = frame.source === "native"
    ? frame.fallbackReason ? frame.provenance?.origin === "review" ? "Native preview fallback from review bundle" : "Native preview fallback"
      : "Verified native preview"
    : "Browser preview";
  return [
    `${prefix(id)} · ${frame.width} × ${frame.height}`,
    rendererVersion ? `Renderer ${rendererVersion}` : "",
    source,
    frame.reduced ? "Reduced resolution" : frame.provenance?.dimensionsMatch === false ? "Saved preview dimensions" : "",
    frame.fallbackReason?.message ?? "",
  ].filter(Boolean).join(" · ");
}

function renderImagePane(pane, side, slots) {
  const id = side === "a" ? state.baseline : state.selected;
  const candidate = slots?.[side];
  const slot = candidate?.id === id ? candidate : null;
  const failure = slot ? null : state.pair?.errors[side];
  const loading = !state.pair?.settled && !failure && !slot;
  const message = previewFailure(id, failure) || (loading ? state.review ? "Rendering…" : `Rendering ${prefix(id)}…` : "");
  if (slot) {
    slot.canvas.setAttribute("aria-label", `Photograph preview for revision ${prefix(id)}`);
    if (pane.photo.firstChild?.dataset.revision !== slot.id) resetPreviewZoom(pane.photo);
    if (pane.photo.firstChild !== slot.canvas) pane.photo.replaceChildren(slot.canvas);
    pane.photo.hidden = false;
    fitPhoto(pane.photo, pane.area, slot.frame);
  } else {
    resetPreviewZoom(pane.photo);
    pane.photo.replaceChildren();
    pane.photo.hidden = true;
  }
  write(pane.message, message);
  show(pane.message, Boolean(message));
  return { slot, failure, loading, message };
}

function updatePreviewStatus(text, status, revision = "") {
  const previewStatus = byId("preview-status");
  previewStatus.dataset.previewRevision = revision;
  previewStatus.dataset.state = status;
  previewStatus.title = text;
  write("preview-status", text);
}

function renderComparison(slots, stale) {
  const parts = [];
  let loading = false;
  let failure = false;
  for (const side of Object.keys(comparisonPanes)) {
    renderPaneCaption(`comparison-caption-${side}`, side);
  }
  for (const [side, pane] of Object.entries(comparisonPanes)) {
    const key = side.toUpperCase();
    const result = renderImagePane(pane, side, slots);
    parts.push(`${key} · ${result.slot ? describePreview(result.slot) : result.message}`);
    loading ||= result.loading;
    failure ||= Boolean(result.failure);
  }
  updatePreviewStatus(parts.join(" / "), failure ? "error" : loading ? "loading" : stale ? "stale" : "ready");
}

function renderPaneCaption(id, side) {
  const role = byId(`name-${side}`).textContent;
  if (state.review) {
    const revisions = availableRevisions();
    const revision = revisions[side === "a" ? state.baseline : state.selected];
    const label = side === "a" || id === "fullscreen-caption" ? revisionSummary(revision, revisions) : "";
    writeRevisionCaption(id, role, label);
    return;
  }
  const reference = byId(`id-${side}`).textContent;
  const label = byId(`name-${side}-assigned`).textContent;
  writeRevisionCaption(id, `${side.toUpperCase()} · ${role} · ${reference}`, label);
}

function fullscreenSide() {
  return state.fullscreenSide === "a" && state.baseline ? "a" : "b";
}

function removalSlot() {
  const side = state.sideBySide && !state.clean ? "b" : state.side;
  const id = side === "a" ? state.baseline : state.selected;
  const pair = state.pair;
  const slot = (pair?.refit ?? pair?.slots)?.[side];
  if (slot?.id === id && slot.frame.receipt?.settings?.renderer_version === "2.0.0") return slot;
  return null;
}

function renderVisible() {
  const { pair, side, storageStatus } = state;
  const activeId = side === "a" ? state.baseline : state.selected;
  if (!activeId) return;
  const slots = pair?.refit && !pair.settled ? pair.refit : pair?.slots;
  byId("show-remove").disabled = !removalSlot();
  if (state.fullscreenSide) {
    const viewingSide = fullscreenSide();
    renderPaneCaption("fullscreen-caption", viewingSide);
    const preview = state.fullscreenPreview?.slot;
    const revision = viewingSide === "a" ? state.baseline : state.selected;
    if (pixelInspection && (pixelInspection.id !== revision || pixelInspection.project.key !== state.project?.key)) {
      closePixelInspection();
    }
    if (pixelInspection && !pixelArea.hidden) return;
    const fullscreenSlots = preview?.id === revision ? { [viewingSide]: preview } : slots;
    renderImagePane(fullscreenPane, viewingSide, fullscreenSlots);
    renderZoomControls();
    return;
  }

  const stale = ["permission", "stale"].includes(storageStatus.state);
  const compare = state.sideBySide && !state.clean;
  if (!compare && !byId("comparison-photos").hidden) {
    for (const { photo } of Object.values(comparisonPanes)) {
      resetPreviewZoom(photo);
      photo.replaceChildren();
      photo.hidden = true;
    }
  }
  show("comparison-photos", compare);
  show("photo-inner", !compare);
  if (compare) {
    stopPhotoDrag(photo);
    show("preview-message", false);
    renderComparison(slots, stale);
    renderComparisonGeometry(pair, slots);
    renderZoomControls();
    return;
  }
  const failure = pair?.errors[side];
  let slot = slots?.[side];
  if (!state.review && pair?.settled && !slot && !state.visible) slot = pair.slots[side === "a" ? "b" : "a"];
  const displayed = slot ?? (state.review && state.visible?.id !== activeId ? null : state.visible);
  if (!displayed && state.review) {
    state.visible = null;
    state.visiblePair = null;
    resetPreviewZoom(photo);
    photo.replaceChildren();
    photo.hidden = true;
  }
  if (displayed) {
    const changedPair = slot && pair.selectionKey !== state.visiblePair;
    const changedPhoto = state.visible !== displayed || photo.firstChild !== displayed.canvas;
    if (changedPair || changedPhoto) {
      const switchedRevision = state.visible?.id !== displayed.id;
      if (changedPair || (switchedRevision && !sameGeometry(state.visible?.frame.receipt?.frame, displayed.frame.receipt?.frame))) {
        resetPreviewZoom(photo);
      } else if (switchedRevision) {
        stopPhotoDrag(photo);
      }
      if (changedPhoto) {
        clearMask();
        state.visible = displayed;
        photo.replaceChildren(displayed.canvas);
        photo.hidden = false;
      }
      fitPhoto(photo, photoInner, displayed.frame);
    }
    if (slot) state.visiblePair = pair.selectionKey;
  }
  const current = state.visible;
  const loading = !pair?.settled && !slot && !failure;
  const older = current && current.id !== activeId;
  let statusText;
  if (current) {
    const { id, canvas } = current;
    const reference = prefix(id);
    canvas.setAttribute("aria-label", `Photograph preview for revision ${reference}`);
    const read = state.project?.lastRead;
    const lastRead = read ? new Date(read).toLocaleTimeString() : "unknown";
    const parts = [
      describePreview(current),
      stale ? `Last read ${lastRead}` : "",
      older ? `Retained preview for ${reference}` : "",
    ];
    statusText = parts.filter(Boolean).join(" · ");
  } else {
    statusText = prefix(activeId);
  }

  const errorText = previewFailure(activeId, failure);
  const loadText = loading ? state.review ? "Rendering…" : `Rendering ${prefix(activeId)}…` : "";
  write("preview-message", errorText || loadText);
  show("preview-message", !current && Boolean(errorText || loadText));
  if (current && (errorText || loadText)) statusText += ` · ${errorText || loadText}`;
  updatePreviewStatus(statusText, failure ? "error" : loading ? "loading" : stale || older ? "stale" : "ready", current?.id);
  renderComparisonGeometry(pair, slots);
  updateMask();
  renderZoomControls();
}

function renderComparisonGeometry(pair, slots) {
  const { a, b } = slots ?? {};
  let comparison = "";
  if (a && b && !sameGeometry(a.frame.receipt?.frame, b.frame.receipt?.frame)) {
    comparison = "Different geometry · Independently fitted";
  } else if (!state.review && pair?.settled && state.baseline && (pair.errors.a || pair.errors.b)) {
    const failedSide = pair.errors.a ? "A" : "B";
    const error = pair.errors.a ?? pair.errors.b;
    comparison = `${failedSide} unavailable · ${errorMessage(error)}`;
  }
  write("geometry-status", comparison);
}

function fitEdge() {
  const area = state.fullscreenSide ? fullscreenPane.area : state.sideBySide && !state.clean ? comparisonPanes.b.area : photoInner;
  const bounds = Math.max(area.clientWidth, area.clientHeight);
  if (!bounds) return state.longEdge;
  const density = Math.min(2, window.devicePixelRatio || 1);
  return Math.max(192, Math.min(1984, Math.ceil(bounds * density / 64) * 64));
}

function fitReviewPair() {
  show("comparison-photos", true);
  show("photo-inner", false);
  state.longEdge = fitEdge();
}

function layoutChanged() {
  if (state.fullscreenSide || (state.sideBySide && !state.clean)) renderVisible();
  else fitPhoto(photo, photoInner, state.visible?.frame);
  clearTimeout(resizeTimer);
  resizeTimer = setTimeout(() => {
    if (!state.project) return;
    const edge = fitEdge();
    if (state.fullscreenSide) {
      requestFullscreenPreview(edge);
      return;
    }
    if (state.longEdge >= edge) return;
    state.longEdge = edge;
    requestPair();
  }, 240);
}

function clearFullscreenPreview() {
  state.fullscreenPreview?.controller.abort();
  state.fullscreenPreview = null;
}

function requestFullscreenPreview(longEdge) {
  const side = fullscreenSide();
  const id = side === "a" ? state.baseline : state.selected;
  const previous = state.fullscreenPreview;
  if (longEdge <= state.longEdge || (previous?.id === id && previous.longEdge >= longEdge)) return;
  if (state.review && nativePreviewFits(state.pair?.slots[side], longEdge)) return;
  clearFullscreenPreview();
  const controller = new AbortController();
  const slot = previous?.id === id ? previous.slot : null;
  const request = { controller, id, longEdge, slot };
  state.fullscreenPreview = request;
  renderer.render(id, { long_edge: longEdge }, { signal: controller.signal })
    .then((frame) => {
      if (controller.signal.aborted) return;
      request.slot = previewSlot(id, longEdge, frame);
      renderVisible();
    })
    .catch(() => {
      // The fitted review preview remains available if the larger frame fails.
    });
}

function renderPanels() {
  const rail = state.railOpen && !state.clean && !state.review;
  const inspector = state.inspectorOpen && !state.clean && !state.review;
  show("history", rail);
  show("inspector", inspector);
  show("comparison", !state.review);
  show("review-focus", state.review && !state.clean);
  show("review-feedback", state.review && !state.clean);
  show("toggle-history", !state.review);
  show("toggle-inspector", !state.review);
  byId("workspace").classList.toggle("is-reviewing", Boolean(state.review));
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

function toggleComparison() {
  if (!state.baseline) return;
  state.sideBySide = !state.sideBySide;
  if (state.sideBySide) clearMask();
  renderReviewControls();
  renderVisible();
}

function closePixelInspection() {
  pixelInspection?.controller.abort();
  if (pixelInspection?.url) URL.revokeObjectURL(pixelInspection.url);
  pixelInspection = null;
  pixelArea.replaceChildren();
  pixelArea.hidden = true;
  updatePixelPan();
  show("actual-pixel-status", false);
  show("fullscreen-area", true);
  pressed("actual-pixels", false);
  renderZoomControls();
}

async function togglePixelInspection() {
  if (pixelInspection) {
    closePixelInspection();
    renderVisible();
    return;
  }
  const id = fullscreenSide() === "a" ? state.baseline : state.selected;
  const project = state.project;
  const zoom = previewZoom.get(fullscreenPane.photo);
  const focusX = zoom ? 0.5 - zoom.x / (zoom.scale * zoom.width) : 0.5;
  const focusY = zoom ? 0.5 - zoom.y / (zoom.scale * zoom.height) : 0.5;
  const inspection = { id, project, controller: new AbortController() };
  pixelInspection = inspection;
  pressed("actual-pixels", true);
  write("actual-pixel-status", "Rendering full-resolution pixels…");
  show("actual-pixel-status", true);
  try {
    const reason = browserExportIssue(project, id);
    if (reason) throw new Error(reason);
    const { bytes, receipt } = await renderer.exportImage(id, {
      profile: "srgb", encoding: { format: "png", bit_depth: 8, alpha_handling: "straight", compression: "fast" },
    }, { signal: inspection.controller.signal });
    if (pixelInspection !== inspection) return;
    inspection.url = URL.createObjectURL(new Blob([bytes], { type: "image/png" }));
    const image = new Image();
    image.alt = `Full-resolution preview of revision ${prefix(id)}`;
    image.draggable = false;
    image.src = inspection.url;
    await image.decode();
    if (pixelInspection !== inspection) return;
    const { width, height } = receipt.frame;
    image.width = width;
    image.height = height;
    pixelArea.replaceChildren(image);
    stopPhotoDrag(fullscreenPane.photo);
    show("fullscreen-area", false);
    pixelArea.hidden = false;
    write("actual-pixel-status", `${width} × ${height} · 100%`);
    renderZoomControls();
    pixelArea.scrollTo(width * focusX - pixelArea.clientWidth / 2, height * focusY - pixelArea.clientHeight / 2);
    updatePixelPan();
    pixelArea.focus({ preventScroll: true });
  } catch (error) {
    if (pixelInspection !== inspection) return;
    closePixelInspection();
    renderVisible();
    write("actual-pixel-status", `${error.message} For a native 100% preview, ask your agent to render this revision without resizing.`);
    show("actual-pixel-status", true);
  }
}

function openFullscreen() {
  if (!state.selected || fullscreenDialog.open) return;
  for (const pane of previewPanes) stopPhotoDrag(pane.photo);
  state.fullscreenSide = state.sideBySide && !state.clean ? "b" : state.side;
  clearMask();
  renderVisible();
  fullscreenDialog.showModal();
  renderVisible();
  if (document.fullscreenEnabled && fullscreenStage.requestFullscreen) {
    void fullscreenStage.requestFullscreen().catch(() => {
      // The full-window dialog stays open when native fullscreen is unavailable.
    });
  }
}

function closeFullscreen() {
  if (document.fullscreenElement === fullscreenStage) {
    void document.exitFullscreen().then(finishFullscreen, finishFullscreen);
  } else {
    finishFullscreen();
  }
}

function finishFullscreen() {
  if (!fullscreenDialog.open) return;
  fullscreenDialog.close();
  closePixelInspection();
  clearFullscreenPreview();
  state.fullscreenSide = null;
  nativeFullscreen = false;
  resetPreviewZoom(fullscreenPane.photo);
  fullscreenPane.photo.replaceChildren();
  fullscreenPane.photo.hidden = true;
  renderVisible();
  byId(state.review ? "review-fullscreen" : "fullscreen-view").focus({ preventScroll: true });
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

function browserExportIssue(project, revision) {
  const { source, manifest } = project;
  const { decoder, width, height } = manifest.source.identity.interpretation;
  const version = manifest.revisions[revision]?.recipe.renderer_version;
  if (!version) return "This revision is no longer retained in the open project.";
  if (!["1.0.0", "2.0.0"].includes(version)) return `This revision requires Quanta renderer ${version} for export.`;
  const { format } = manifest.source.metadata ?? {};
  const photoDecoder = /^image-.*\/(zune-jpeg|png)-/.test(decoder) || decoder.startsWith("tiff-");
  const rawDecoder = decoder.startsWith("rawler-") && ["cr2", "dng", "raf"].includes(format);
  if (!photoDecoder && !rawDecoder) return "Export for this source format requires the Quanta CLI.";
  if (width * height > 24_000_000) return "The original exceeds the browser's 24 megapixel source limit.";
  if (source.error) return source.error.message;
  return "";
}

function updateExportControls() {
  const { revision, controller, dimensions, dimensionRequest, dimensionError, status, error } = exportSession;
  const format = byId("export-format").value;
  const profile = byId("export-profile");
  const depth = byId("export-depth");
  const alpha = byId("export-alpha");
  const compression = byId("export-compression");
  const jpeg = format === "jpeg";
  const tiff = format === "tiff";
  if (!tiff) profile.value = "srgb";
  profile.disabled = !tiff;
  if (profile.value === "linear_srgb") depth.value = "16";
  if (jpeg) depth.value = "8";
  depth.disabled = jpeg || profile.value === "linear_srgb";
  if (jpeg && alpha.value === "straight") alpha.value = "auto";
  alpha.querySelector('[value="straight"]').disabled = jpeg;
  const choices = exportFormats[format].compression;
  if (compression.dataset.format !== format) {
    const previous = compression.value;
    compression.replaceChildren(...choices.map((choice) => new Option(compressionLabels[choice], choice)));
    if (choices.includes(previous)) compression.value = previous;
    compression.dataset.format = format;
  }
  show("export-compression-label", !jpeg);
  show("export-quality-label", jpeg);
  byId("export-quality").disabled = !jpeg;
  byId("export-options").disabled = Boolean(controller);
  byId("export-revision-select").disabled = Boolean(controller);
  write("export-dimensions", dimensions ? `Full resolution · ${dimensions.width} × ${dimensions.height} px`
    : dimensionRequest ? "Checking full-resolution dimensions…" : "Full-resolution dimensions unavailable.");
  const reason = browserExportIssue(state.project, revision);
  write("export-status", controller ? "Rendering and encoding the full image…" : reason || error || status || dimensionError);
  write("close-export", controller ? "Cancel" : "Close");
  byId("download-export").disabled = Boolean(controller || reason || dimensionRequest);
  byId("copy-export").disabled = Boolean(controller || !Object.hasOwn(availableRevisions(), revision));
}

function clearExportFeedback(session) {
  session.status = "";
  session.error = "";
  session.copyRequest = undefined;
  write("export-copy-status", "");
  show("export-request", false);
}

async function readExportDimensions(session) {
  session.dimensionRequest?.abort();
  session.dimensions = undefined;
  session.dimensionError = "";
  const revision = session.revision;
  const request = Object.hasOwn(availableRevisions(), revision) ? new AbortController() : undefined;
  session.dimensionRequest = request;
  updateExportControls();
  if (!request) return;
  const isCurrent = () => exportSession === session && session.dimensionRequest === request;
  try {
    const dimensions = await renderer.exportDimensions(revision, { signal: request.signal });
    if (isCurrent()) session.dimensions = dimensions;
  } catch (error) {
    if (isCurrent()) session.dimensionError = error?.message || "Unable to determine the output dimensions.";
  } finally {
    if (isCurrent()) {
      session.dimensionRequest = undefined;
      updateExportControls();
    }
  }
}

function refreshExportProject(project) {
  const session = exportSession;
  const previous = session.project;
  session.project = project;
  const manifestChanged = previous?.manifestText !== project.manifestText;
  if (manifestChanged) {
    const revisions = availableRevisions();
    const options = state.tree.order.map(({ id }) => {
      const tags = [];
      if (id === state.selected) tags.push("Selected");
      if (id === project.manifest.head) tags.push("Saved");
      return new Option([revisionSummary(revisions[id], revisions), prefix(id), ...tags].join(" · "), id);
    });
    if (!Object.hasOwn(revisions, session.revision)) {
      const unavailable = new Option(`Unavailable · ${prefix(session.revision)}`, session.revision);
      unavailable.disabled = true;
      options.unshift(unavailable);
      clearExportFeedback(session);
    }
    const picker = byId("export-revision-select");
    picker.replaceChildren(...options);
    picker.value = session.revision;
  }
  if (manifestChanged || previous?.source.state !== project.source.state) void readExportDimensions(session);
  else updateExportControls();
}

function openExport() {
  const dialog = byId("export-dialog");
  if (!state.project || !state.selected || dialog.open) return;
  closeExport();
  exportSession = { revision: state.selected };
  clearExportFeedback(exportSession);
  refreshExportProject(state.project);
  dialog.showModal();
}

function closeExport() {
  exportSession?.controller?.abort();
  exportSession?.dimensionRequest?.abort();
  exportSession = undefined;
  if (byId("export-dialog").open) byId("export-dialog").close();
}

function exportOptions() {
  const format = byId("export-format").value;
  return {
    profile: byId("export-profile").value,
    encoding: {
      format,
      bit_depth: Number(byId("export-depth").value),
      ...(format === "jpeg" && { jpeg_quality: Number(byId("export-quality").value) }),
      alpha_handling: byId("export-alpha").value,
      compression: byId("export-compression").value,
      metadata: byId("export-metadata").value,
    },
  };
}

function exportFilename({ project, revision }, format) {
  const stem = project.name.replace(/\.quanta$/i, "").replace(/[<>:"/\\|?*\u0000-\u001f]/g, "_");
  return `${stem || "Quanta"}-${prefix(revision)}.${exportFormats[format].extension}`;
}

async function downloadExport(event) {
  event.preventDefault();
  const session = exportSession;
  if (!session || session.controller || session.dimensionRequest || browserExportIssue(state.project, session.revision)) return;
  const { dimensions, revision } = session;
  const options = exportOptions();
  const filename = exportFilename(session, options.encoding.format);
  const controller = new AbortController();
  session.controller = controller;
  session.error = "";
  session.status = "";
  updateExportControls();
  try {
    const { bytes, receipt } = await renderer.exportImage(revision, options, { signal: controller.signal });
    if (exportSession !== session || !byId("export-dialog").open) return;
    const { width, height } = receipt.frame;
    if (dimensions && (dimensions.width !== width || dimensions.height !== height)) {
      throw new Error(`Expected ${dimensions.width} × ${dimensions.height} px but received ${width} × ${height} px.`);
    }
    const format = options.encoding.format;
    const url = URL.createObjectURL(new Blob([bytes], { type: exportFormats[format].type }));
    const link = make("a");
    link.href = url;
    link.download = filename;
    document.body.append(link);
    try {
      link.click();
    } finally {
      link.remove();
      // Keep the URL alive until the browser has taken ownership of the download.
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
    }
    session.status = `Download started · ${width} × ${height}`;
  } catch (error) {
    if (error?.name !== "AbortError") {
      session.error = `Browser export failed. ${error?.message || "Unable to encode the image."}`;
    }
  } finally {
    session.controller = undefined;
    if (exportSession === session) updateExportControls();
  }
}

async function copyExport() {
  const session = exportSession;
  if (!session || session.controller || !Object.hasOwn(availableRevisions(), session.revision)
      || !byId("export-form").reportValidity()) return;
  const { profile, encoding } = exportOptions();
  const request = {
    document: session.project.name, revision: session.revision,
    profile, ...encoding, destination: exportFilename(session, encoding.format),
  };
  const message = "Use Quanta to export this revision at full resolution. Resolve the project and destination paths on this system.\n\n"
    + JSON.stringify(request, null, 2);
  session.copyRequest = request;
  const isCurrent = () => exportSession === session && session.copyRequest === request && byId("export-dialog").open;
  try {
    await navigator.clipboard.writeText(message);
    if (isCurrent()) write("export-copy-status", "Agent request copied.");
  } catch {
    if (!isCurrent()) return;
    const input = byId("export-request");
    input.value = message;
    show("export-request", true);
    input.focus();
    input.select();
  }
}

function paintSelection(session) {
  if (!session?.image || selectionSession !== session) return;
  const canvas = byId("selection-canvas");
  drawFrame(canvas, session.maskImage ?? session.image);
  const stage = canvas.parentElement;
  const scale = Math.min(stage.clientWidth / canvas.width, stage.clientHeight / canvas.height);
  if (!Number.isFinite(scale) || scale <= 0) return;
  canvas.style.width = `${canvas.width * scale}px`;
  canvas.style.height = `${canvas.height * scale}px`;
  const context = canvas.getContext("2d");
  for (const { point: [x, y], include } of session.points) {
    context.beginPath();
    context.arc(x, y, 5 / scale, 0, Math.PI * 2);
    context.fillStyle = include ? "#53eab5" : "#ff826b";
    context.fill();
    context.lineWidth = 2 / scale;
    context.strokeStyle = "#181818";
    context.stroke();
  }
  if (session.showCursor) {
    const [x, y] = session.cursor;
    context.strokeStyle = "white";
    context.lineWidth = 2 / scale;
    context.strokeRect(x - 5 / scale, y - 5 / scale, 10 / scale, 10 / scale);
  }
}

function updateSelection(session) {
  if (selectionSession !== session) return;
  byId("selection-preview").disabled = session.busy || !session.points.some(({ include }) => include);
  byId("selection-undo").disabled = session.busy || !session.points.length;
  byId("selection-apply").disabled = session.busy || !session.mask;
  byId("selection-model").disabled = session.busy;
  byId("selection-region").disabled = session.busy;
  const portrait = session.model === "mediapipe-portrait";
  show("selection-model-label", installedPortrait);
  show("selection-region-label", portrait);
  show("selection-mode-label", !portrait);
  write("selection-instructions", portrait
    ? "Click the face you want to edit. Use the arrow keys and Space to place the point with the keyboard."
    : "Click to place an include or exclude point. Use the arrow keys and Space to place points with the keyboard.");
  paintSelection(session);
}

async function selectionAction(session, action) {
  if (!session || session.busy) return;
  session.busy = true;
  updateSelection(session);
  try {
    await action({ signal: session.controller.signal });
  } catch (error) {
    if (selectionSession === session && !canceledPicker(error)) write("selection-status", errorMessage(error));
  } finally {
    session.busy = false;
    updateSelection(session);
  }
}

const selectionDialog = byId("selection-dialog");
const selectionCanvas = byId("selection-canvas");
new ResizeObserver(() => { if (selectionDialog.open) paintSelection(selectionSession); }).observe(selectionCanvas.parentElement);
byId("show-selection").addEventListener("click", () => {
  if (selectionDialog.open || !state.selected || state.project?.mode !== "managed") return;
  const session = {
    key: state.project.key, document: state.project.manifest.project_id, revision: state.selected,
    points: [], model: "cpu-point-v2", controller: new AbortController(),
  };
  selectionSession = session;
  selectionCanvas.hidden = true;
  byId("selection-mode").value = "include";
  byId("selection-model").value = session.model;
  byId("selection-region").value = "face-skin";
  write("selection-status", "Preparing the photograph…");
  selectionDialog.showModal();
  void selectionAction(session, async (options) => {
    const { width, height } = await renderer.exportDimensions(session.revision, options);
    session.settings = { long_edge: Math.min(640, Math.max(width, height)) };
    const { result } = await author.run("render", {
      document: session.document, revision: session.revision, targets: ["receipt"], ...session.settings,
    }, options);
    const image = await renderer.render(session.revision, session.settings, options);
    if (selectionSession !== session) return;
    if (image.receipt.frame.id !== result.frame.id) throw new Error("The point selection frame changed.");
    session.frame = result.frame.id;
    session.image = image;
    session.cursor = [image.width / 2, image.height / 2];
    selectionCanvas.hidden = false;
    write("selection-status", "");
  });
});
selectionDialog.addEventListener("close", () => {
  selectionSession?.controller.abort();
  selectionSession = undefined;
});

function pointsChanged(session) {
  session.maskImage = undefined;
  session.mask = undefined;
  session.namedMasks = undefined;
  session.detectedPerson = undefined;
  write("selection-status", `${session.points.length} selection ${session.points.length === 1 ? "point" : "points"}`);
  updateSelection(session);
}

function addSelectionPoint(session) {
  if (session.model === "mediapipe-portrait") {
    session.points = [{ point: session.cursor.slice(), include: true }];
  } else {
    if (session.points.length >= 64) return;
    session.points.push({ point: session.cursor.slice(), include: byId("selection-mode").value === "include" });
  }
  pointsChanged(session);
}

selectionCanvas.addEventListener("click", (event) => {
  const session = selectionSession;
  if (!session?.image || session.busy) return;
  const bounds = selectionCanvas.getBoundingClientRect();
  session.showCursor = false;
  session.cursor = [Math.max(0, Math.min(session.image.width - 1, (event.clientX - bounds.left) * session.image.width / bounds.width)),
    Math.max(0, Math.min(session.image.height - 1, (event.clientY - bounds.top) * session.image.height / bounds.height))];
  addSelectionPoint(session);
});
selectionCanvas.addEventListener("keydown", (event) => {
  const session = selectionSession;
  if (!session?.image || session.busy) return;
  if (Object.hasOwn(panKeys, event.key)) {
    const [dx, dy] = panKeys[event.key];
    const step = event.shiftKey ? 1 : Math.max(1, Math.round(session.image.width / 80));
    session.cursor = [Math.max(0, Math.min(session.image.width - 1, session.cursor[0] - Math.sign(dx) * step)),
      Math.max(0, Math.min(session.image.height - 1, session.cursor[1] - Math.sign(dy) * step))];
    session.showCursor = true;
    paintSelection(session);
  } else if (event.key === " ") {
    addSelectionPoint(session);
  } else return;
  event.preventDefault();
});
byId("selection-undo").addEventListener("click", () => {
  const session = selectionSession;
  session.points.pop();
  pointsChanged(session);
});
byId("selection-model").addEventListener("change", () => {
  const session = selectionSession;
  if (!session) return;
  session.model = byId("selection-model").value;
  session.points = [];
  pointsChanged(session);
});
byId("selection-region").addEventListener("change", () => {
  const session = selectionSession;
  if (!session) return;
  session.mask = undefined;
  session.maskImage = undefined;
  updateSelection(session);
});

byId("selection-preview").addEventListener("click", () => {
  const session = selectionSession;
  void selectionAction(session, async (options) => {
    write("selection-status", "Computing selection…");
    let mask;
    if (!session.namedMasks) {
      const { result } = await author.run("segment", {
        document: session.document, revision: session.revision, frame: session.frame,
        model: session.model, idempotency_key: crypto.randomUUID(),
        positive_points: session.points.filter(({ include }) => include).map(({ point }) => point),
        negative_points: session.points.filter(({ include }) => !include).map(({ point }) => point),
      }, options);
      session.namedMasks = result.metadata.named_masks;
      session.detectedPerson = result.metadata.person_detected;
      [mask] = result.mask_ids;
    }
    if (session.model === "mediapipe-portrait") {
      if (session.detectedPerson === false) {
        write("selection-status", "No person was detected.");
        return;
      }
      mask = session.namedMasks?.[byId("selection-region").value];
      if (!mask) {
        write("selection-status", "Choose a point inside a detected face to preview this region.");
        return;
      }
    }
    const image = await renderer.render(session.revision, { ...session.settings, overlay: mask }, options);
    if (selectionSession !== session) return;
    session.maskImage = image;
    session.mask = mask;
    write("selection-status", session.namedMasks ? "Portrait region ready." : "Mask ready. Add or undo points to refine it.");
  });
});
byId("selection-form").addEventListener("submit", (event) => {
  event.preventDefault();
  const session = selectionSession;
  if (!session?.mask) return;
  void selectionAction(session, async (options) => {
    const node = { id: `lift_${crypto.randomUUID().slice(0, 8)}`, type: "exposure", version: 1,
      params: { ev: byId("selection-exposure").valueAsNumber }, mask: session.mask };
    const { result } = await author.run("apply", { document: session.document, base_revision: session.revision,
      edits: [{ action: "insert", node }] }, options);
    if (selectionSession !== session) return;
    selectionDialog.close();
    selectRevision(result.revision.id, false, true);
    if (!state.sideBySide) toggleComparison();
    announce("Candidate ready to compare.");
  });
});

const gradeDialog = byId("grade-dialog");
function offerProjectMasks(control) {
  const options = [new Option("Entire image", "")];
  for (const id of Object.keys(state.project.manifest.masks)) options.push(new Option(`Mask ${id.slice(0, 10)}`, id));
  control.replaceChildren(...options);
  control.value = state.mask ?? "";
}
byId("show-grade").addEventListener("click", () => {
  if (!installedGrade || state.project?.mode !== "managed" || gradeDialog.open) return;
  gradeSession = { key: state.project.key, document: state.project.manifest.project_id,
    revision: state.selected, controller: new AbortController() };
  offerProjectMasks(byId("grade-mask"));
  byId("grade-submit").disabled = false;
  write("grade-status", "");
  gradeDialog.showModal();
});
gradeDialog.addEventListener("close", () => {
  gradeSession?.controller.abort();
  gradeSession = undefined;
});
byId("grade-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const session = gradeSession;
  if (!session || byId("grade-submit").disabled) return;
  byId("grade-submit").disabled = true;
  write("grade-status", "Predicting grade…");
  const id = crypto.randomUUID();
  try {
    const { result } = await author.run("grade", {
      document: session.document, revision: session.revision, id: `grade_${id.slice(0, 8)}`,
      strength: byId("grade-strength").valueAsNumber, mask: byId("grade-mask").value || null,
      idempotency_key: id,
    }, { signal: session.controller.signal });
    if (gradeSession !== session) return;
    gradeDialog.close();
    selectRevision(result.revision.id, false, true);
    if (!state.sideBySide) toggleComparison();
    announce("Grade ready to compare.");
  } catch (error) {
    if (gradeSession === session && !canceledPicker(error)) write("grade-status", errorMessage(error));
  } finally {
    if (gradeSession === session) byId("grade-submit").disabled = false;
  }
});

const denoiseDialog = byId("denoise-dialog");
let denoiseSession;
byId("show-denoise").addEventListener("click", () => {
  if (!installedDenoise || state.project?.mode !== "managed" || !state.selected || denoiseDialog.open) return;
  denoiseSession = { document: state.project.manifest.project_id, revision: state.selected, controller: new AbortController() };
  write("denoise-status", "");
  byId("denoise-submit").disabled = false;
  denoiseDialog.showModal();
});
denoiseDialog.addEventListener("close", () => {
  denoiseSession?.controller.abort();
  denoiseSession = undefined;
});
byId("denoise-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const session = denoiseSession;
  if (!session) return;
  byId("denoise-submit").disabled = true;
  write("denoise-status", "Preparing the developed pixels…");
  try {
    const { result } = await author.run("learned-denoise", {
      document: session.document,
      revision: session.revision,
      id: `denoise_${crypto.randomUUID().slice(0, 8)}`,
      sigma: byId("denoise-sigma").valueAsNumber,
      strength: byId("denoise-strength").valueAsNumber,
    }, {
      signal: session.controller.signal,
      onProgress: ({ phase, completed, total }) => {
        if (denoiseSession !== session) return;
        write("denoise-status", phase === "inference" ? `Denoising tile ${completed + 1} of ${total}…`
          : "Retaining the denoising candidate…");
      },
    });
    if (denoiseSession !== session) return;
    denoiseDialog.close();
    selectRevision(result.revision.id, false, true);
    if (!state.sideBySide) toggleComparison();
    announce("Denoising candidate ready to compare.");
  } catch (error) {
    if (denoiseSession === session && !canceledPicker(error)) write("denoise-status", errorMessage(error));
  } finally {
    if (denoiseSession === session) byId("denoise-submit").disabled = false;
  }
});

const styleDialog = byId("style-dialog");
const styleForm = byId("style-form");
const stylePreview = byId("style-preview");
const styleSubmit = byId("style-submit");
const styleImage = byId("style-preview-image");
function clearStylePreview() {
  if (styleSession?.previewUrl) {
    URL.revokeObjectURL(styleSession.previewUrl);
    styleSession.previewUrl = undefined;
  }
  styleImage.removeAttribute("src");
  styleImage.hidden = true;
}
byId("show-style").addEventListener("click", () => {
  if (!installedStyle || state.project?.mode !== "managed" || styleDialog.open) return;
  styleSession = { key: state.project.key, document: state.project.manifest.project_id,
    revision: state.selected, controller: new AbortController() };
  byId("style-reference").value = "";
  offerProjectMasks(byId("style-mask"));
  styleSubmit.disabled = false;
  stylePreview.disabled = false;
  clearStylePreview();
  write("style-status", "");
  styleDialog.showModal();
});
styleDialog.addEventListener("close", () => {
  clearStylePreview();
  styleSession?.controller.abort();
  styleSession = undefined;
});
styleForm.addEventListener("input", clearStylePreview);
stylePreview.addEventListener("click", async () => {
  const session = styleSession;
  if (!session || stylePreview.disabled || !styleForm.reportValidity()) return;
  const reference = byId("style-reference").files[0];
  const strength = byId("style-strength").valueAsNumber;
  const mask = byId("style-mask").value || null;
  stylePreview.disabled = styleSubmit.disabled = true;
  clearStylePreview();
  write("style-status", "Making a preview…");
  try {
    const { files } = await author.run("style-preview", {
      document: session.document, revision: session.revision, reference: reference.name, strength, mask,
    }, { files: { reference }, signal: session.controller.signal });
    if (styleSession !== session) return;
    if (reference !== byId("style-reference").files[0] || strength !== byId("style-strength").valueAsNumber
      || mask !== (byId("style-mask").value || null)) {
      write("style-status", "");
      return;
    }
    session.previewUrl = URL.createObjectURL(files.preview);
    styleImage.src = session.previewUrl;
    styleImage.hidden = false;
    write("style-status", "Preview ready.");
  } catch (error) {
    if (styleSession === session && !canceledPicker(error)) write("style-status", errorMessage(error));
  } finally {
    if (styleSession === session) stylePreview.disabled = styleSubmit.disabled = false;
  }
});
styleForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  const session = styleSession;
  const reference = byId("style-reference").files[0];
  if (!session || !reference || styleSubmit.disabled) return;
  stylePreview.disabled = styleSubmit.disabled = true;
  write("style-status", "Preparing the reference and photograph…");
  try {
    const { result } = await author.run("style", {
      document: session.document, revision: session.revision, id: `style_${crypto.randomUUID().slice(0, 8)}`,
      reference: reference.name, strength: byId("style-strength").valueAsNumber,
      mask: byId("style-mask").value || null,
    }, { files: { reference }, signal: session.controller.signal, onProgress: ({ phase, completed, total }) => {
      if (styleSession !== session) return;
      write("style-status", phase === "inference" ? `Applying reference style · ${completed + 1} of ${total} tiles`
        : "Retaining the full comparison candidate…");
    } });
    if (styleSession !== session) return;
    styleDialog.close();
    selectRevision(result.revision.id, false, true);
    if (!state.sideBySide) toggleComparison();
    announce("Style ready to compare.");
  } catch (error) {
    if (styleSession === session && !canceledPicker(error)) write("style-status", errorMessage(error));
  } finally {
    if (styleSession === session) stylePreview.disabled = styleSubmit.disabled = false;
  }
});

function repairMethod(provenance) {
  if (provenance.model === "migan-places2-256-v1") return "MI-GAN Places2 · 256 px · v1";
  if (provenance.model === "periodic-neighbor-sampling-v1") return "Periodic sample repair · v1";
  return provenance.model;
}

function repairProvenance(revision, node) {
  const details = make("details", "change-card");
  const text = make("p", "inspector-detail");
  details.append(make("summary", null, `Repair provenance · ${node.id}`), text);
  const document = state.project.manifest.project_id;
  details.addEventListener("toggle", async () => {
    if (!details.open || text.textContent) return;
    text.textContent = "Reading repair receipt…";
    try {
      const { result } = await author.run("describe", { document, revision: revision.id });
      const receipts = Object.values(result.inferences ?? {}).map(({ metadata }) => metadata)
        .filter((metadata) => metadata?.patch_sha256 === node.params.patch && metadata.provenance);
      const provenance = (receipts.find(({ candidate }) => candidate === revision.id) ?? receipts[0])?.provenance;
      text.textContent = provenance ? `${repairMethod(provenance)} · ${provenance.runtime}` : "No inference receipt found.";
      if (provenance) {
        const pin = make("p", "inspector-detail", "Graph or method SHA-256 ");
        pin.append(make("code", "change-id", provenance.graph_sha256));
        details.append(pin);
      }
    } catch (error) {
      text.textContent = errorMessage(error);
    }
  });
  return details;
}

const repairDialog = byId("generative-repair-dialog");
const repairForm = byId("generative-repair-form");
const repairMenu = byId("generative-repair-mask");
const repairCanvas = byId("generative-repair-canvas");
const repairSubmit = byId("generative-repair-submit");
const repairRegionFields = Object.fromEntries(["x", "y", "width", "height"].map((field) => [field, byId(`repair-${field}`)]));

function repairTarget(frame) {
  const target = Object.fromEntries(Object.entries(repairRegionFields).map(([field, input]) => [field, input.valueAsNumber]));
  const { x, y, width, height } = target;
  if (Object.values(target).every(Number.isSafeInteger) && x >= 0 && y >= 0
    && width >= 1 && height >= 1 && width <= 208 && height <= 208
    && x + width <= frame.width && y + height <= frame.height) return target;
  return null;
}

function updateRepairTarget(session) {
  const frame = session?.masks.get(repairMenu.value);
  const target = frame && repairTarget(frame);
  repairSubmit.disabled = !session?.image || session.busy || !target || !byId("repair-strength").validity.valid;
  if (!session?.image || !frame) return;
  drawFrame(repairCanvas, session.image);
  const stage = repairCanvas.parentElement;
  const scale = Math.min(stage.clientWidth / repairCanvas.width, stage.clientHeight / repairCanvas.height);
  if (scale <= 0) return;
  repairCanvas.style.width = `${repairCanvas.width * scale}px`;
  repairCanvas.style.height = `${repairCanvas.height * scale}px`;
  if (!target) return;
  const sx = repairCanvas.width / frame.full_width;
  const sy = repairCanvas.height / frame.full_height;
  const rect = [(frame.region.x + target.x) * sx, (frame.region.y + target.y) * sy, target.width * sx, target.height * sy];
  const ctx = repairCanvas.getContext("2d");
  ctx.strokeStyle = "#181818";
  ctx.lineWidth = 4 / scale;
  ctx.strokeRect(...rect);
  ctx.strokeStyle = "#ffdf75";
  ctx.lineWidth = 2 / scale;
  ctx.strokeRect(...rect);
}

async function showRepairMask(session) {
  const mask = repairMenu.value;
  const frame = session.masks.get(mask);
  if (!frame) return;
  session.image = null;
  const initial = { width: Math.min(128, frame.width), height: Math.min(128, frame.height) };
  initial.x = Math.floor((frame.width - initial.width) / 2);
  initial.y = Math.floor((frame.height - initial.height) / 2);
  for (const [field, input] of Object.entries(repairRegionFields)) input.value = initial[field];
  updateRepairTarget(session);
  write("generative-repair-status", "Preparing the selected mask…");
  try {
    const image = await renderer.render(session.revision, { long_edge: session.longEdge, overlay: mask }, {
      signal: session.controller.signal,
    });
    if (repairSession !== session || repairMenu.value !== mask) return;
    session.image = image;
    show("generative-repair-stage", true);
    write("generative-repair-status", "");
    updateRepairTarget(session);
  } catch (error) {
    if (repairSession === session && repairMenu.value === mask) write("generative-repair-status", errorMessage(error));
  }
}

new ResizeObserver(() => { if (repairDialog.open) updateRepairTarget(repairSession); }).observe(repairCanvas.parentElement);
byId("show-generative-repair").addEventListener("click", async () => {
  if (repairDialog.open || state.project?.mode !== "managed" || !state.selected) return;
  const { key, manifest } = state.project;
  const session = { key, document: manifest.project_id, revision: state.selected, masks: new Map(), controller: new AbortController() };
  repairSession = session;
  repairMenu.replaceChildren(new Option("No compatible masks", ""));
  repairMenu.disabled = true;
  repairSubmit.disabled = true;
  show("generative-repair-stage", false);
  byId("repair-strength").value = "1";
  write("generative-repair-pack", installedRepair ? "MI-GAN Places2 is installed. Repeating textures may use periodic sampling."
    : "Periodic sampling handles some repeating textures. Install the MI-GAN Places2 pack for other repairs.");
  write("generative-repair-status", "Checking the native pixel grid…");
  repairDialog.showModal();
  if (manifest.source.identity.interpretation.domain !== "display_referred") {
    write("generative-repair-status", "Repair requires a display-referred photograph.");
    return;
  }
  try {
    const { width, height } = await renderer.exportDimensions(session.revision, { signal: session.controller.signal });
    if (repairSession !== session) return;
    session.longEdge = Math.min(640, Math.max(width, height));
    for (const mask of Object.values(manifest.masks)) {
      const frame = manifest.frames[mask.frame];
      if (frame?.revision !== session.revision || frame.full_width !== width || frame.full_height !== height) continue;
      const [a, b, c, d, e, f] = frame.source_to_frame ?? [];
      if (![a, b, d, e].every((value) => [-1, 0, 1].includes(value))
        || Math.abs(a * e - b * d) !== 1 || a * a + d * d !== 1 || b * b + e * e !== 1
        || !Number.isInteger(c) || !Number.isInteger(f)) continue;
      session.masks.set(mask.id, frame);
    }
    if (!session.masks.size) {
      write("generative-repair-status", "Create a mask on this revision’s native pixel grid before repairing it.");
      return;
    }
    repairMenu.replaceChildren(...Array.from(session.masks.keys(), (id) => new Option(`Mask ${id.slice(0, 10)} · ${manifest.masks[id].kind.type}`, id)));
    if (session.masks.has(state.mask)) repairMenu.value = state.mask;
    repairMenu.disabled = false;
    await showRepairMask(session);
  } catch (error) {
    if (repairSession === session) write("generative-repair-status", errorMessage(error));
  }
});
repairDialog.addEventListener("close", () => {
  repairSession?.controller.abort();
  repairSession = undefined;
});
repairMenu.addEventListener("change", () => { if (repairSession) void showRepairMask(repairSession); });
repairForm.addEventListener("input", () => updateRepairTarget(repairSession));
repairCanvas.addEventListener("click", (event) => {
  const session = repairSession;
  const frame = session?.masks.get(repairMenu.value);
  if (!session?.image || !frame || session.busy) return;
  const bounds = repairCanvas.getBoundingClientRect();
  const coordinates = [
    (event.clientX - bounds.left) / bounds.width * frame.full_width - frame.region.x,
    (event.clientY - bounds.top) / bounds.height * frame.full_height - frame.region.y,
  ];
  for (const [index, axis, size] of [[0, "x", "width"], [1, "y", "height"]]) {
    const input = repairRegionFields[size];
    if (!input.validity.valid || input.valueAsNumber > frame[size]) input.value = Math.min(128, frame[size]);
    const edge = input.valueAsNumber;
    repairRegionFields[axis].value = Math.max(0, Math.min(frame[size] - edge, Math.floor(coordinates[index] - edge / 2)));
  }
  updateRepairTarget(session);
});
repairForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  const session = repairSession;
  const mask = repairMenu.value;
  const frame = session?.masks.get(mask);
  if (!frame || repairSubmit.disabled) return;
  const id = crypto.randomUUID();
  session.busy = true;
  repairMenu.disabled = true;
  updateRepairTarget(session);
  write("generative-repair-status", "Preparing the repair candidate…");
  try {
    const { result } = await author.run("generative-repair", {
      document: session.document, revision: session.revision, id: `repair_${id.slice(0, 8)}`,
      mask, target: repairTarget(frame), strength: byId("repair-strength").valueAsNumber, idempotency_key: id,
    }, { signal: session.controller.signal });
    if (repairSession !== session) return;
    repairDialog.close();
    selectRevision(result.revision.id, false, true);
    if (!state.sideBySide) toggleComparison();
    announce(`${repairMethod(result.receipt.provenance)} candidate ready to compare.`);
  } catch (error) {
    if (repairSession === session && !canceledPicker(error)) write("generative-repair-status", errorMessage(error));
  } finally {
    if (repairSession === session) {
      session.busy = false;
      repairMenu.disabled = false;
      updateRepairTarget(session);
    }
  }
});

async function installPack(manifest, files) {
  const result = await installModelPack(manifest, files);
  await refreshModelStatus();
  return result;
}

async function refreshModelStatus() {
  const status = await modelPackStatus();
  const grade = status.find((pack) => pack.id === "quanta-adaptive-grade");
  installedGrade = grade?.status === "installed";
  installedStyle = status.some((pack) => pack.id === "quanta-magenta-style-onnx" && pack.status === "installed");
  installedDenoise = status.some((pack) => pack.id === "quanta-ffdnet-color" && pack.status === "installed");
  installedRepair = status.some((pack) => pack.id === "quanta-migan-places2" && pack.status === "installed");
  gradeDownload = grade?.download_url;
  for (const id of ["download-model", "welcome-download-model"]) {
    if (gradeDownload) byId(id).href = gradeDownload;
    else byId(id).removeAttribute("href");
  }
  installedPortrait = status.some((pack) => pack.id === "mediapipe-portrait" && pack.status === "installed");
  renderTop();
}

const openFolder = () => fileAction(() => storage.openFolder());
byId("open-folder").addEventListener("click", openFolder);
byId("welcome-open").addEventListener("click", openFolder);
for (const id of ["new-project", "welcome-new"]) {
  byId(id).addEventListener("click", () => byId("new-project-input").click());
}
byId("new-project-input").addEventListener("change", (event) => {
  const file = event.currentTarget.files[0];
  event.currentTarget.value = "";
  if (!file) return;
  const stem = file.name.replace(/\.[^.]+$/u, "");
  void fileAction(async () => {
    announce("Importing photograph…");
    await author.run("open", { document: stem, source: file.name }, { files: { source: file } });
    announce("Photograph imported.");
  });
});
byId("welcome-archive").addEventListener("click", () => byId("archive-input").click());
byId("archive-input").addEventListener("change", (event) => {
  const file = event.currentTarget.files[0];
  event.currentTarget.value = "";
  if (file) void fileAction(() => author.importArchive(file));
});
for (const id of ["install-model", "welcome-model"]) {
  byId(id).addEventListener("click", () => byId("model-input").click());
}
byId("model-input").addEventListener("change", (event) => {
  const files = [...event.currentTarget.files];
  event.currentTarget.value = "";
  if (!files.length) return;
  void fileAction(async () => {
    const manifest = files.find((file) => file.name === "manifest.json");
    const model = await installPack(manifest, files);
    announce(`Installed ${model.id} ${model.revision}.`);
  });
});
byId("edit-copy").addEventListener("click", () => fileAction(() => storage.makeEditable()));
byId("save-project").addEventListener("click", () => fileAction(async () => {
  const { project, selected: revision } = state;
  await author.run("save", { document: project.manifest.project_id, revision, expected_head: project.manifest.head });
  announce("Revision saved.");
}));
byId("download-project").addEventListener("click", () => fileAction(async () => {
  const project = state.project;
  const reply = await author.run("backup", { document: project.manifest.project_id, destination: `${project.name}.zip` });
  downloadFile(reply.files.project.name, reply.files.project);
}));
byId("export-folder").addEventListener("click", async () => {
  if (folderExport || !state.project) return;
  const controller = new AbortController();
  folderExport = controller;
  renderTop();
  try {
    await fileAction(async () => {
      const output = await storage.exportToFolder(projectFolderName(state.project.name), { signal: controller.signal });
      announce(`Project exported to ${output.name}.`);
    });
  } finally {
    folderExport = undefined;
    renderTop();
  }
});
byId("cancel-folder-export").addEventListener("click", () => folderExport?.abort());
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
        announce("Project refreshed.");
      }
    });
  }
});
byId("reconnect").addEventListener("click", () => fileAction(() => storage.reconnect()));
byId("choose-linked-source").addEventListener("click", () => byId("linked-source-input").click());
byId("linked-source-input").addEventListener("change", (event) => {
  const file = event.currentTarget.files[0];
  event.currentTarget.value = "";
  if (file) void fileAction(() => storage.chooseLinkedSource(file));
});
function leaveReview() {
  history.replaceState(history.state, "", location.pathname + location.search);
  syncReviewLink();
}
byId("clear-review-link").addEventListener("click", leaveReview);
byId("leave-review").addEventListener("click", leaveReview);
byId("snapshot-input").addEventListener("change", (event) => {
  const files = Array.from(event.currentTarget.files);
  event.currentTarget.value = "";
  if (files.length) void fileAction(() => storage.importSnapshot(files));
});
byId("all-revisions").addEventListener("click", () => {
  if (state.fullTree) return;
  state.fullTree = true;
  buildRail(true);
  revisionButton(state.selected)?.scrollIntoView({ block: "nearest" });
});
byId("revision-level").addEventListener("click", () => {
  if (!state.fullTree) return;
  state.fullTree = false;
  buildRail(true);
  revisionButton(state.selected)?.scrollIntoView({ block: "nearest" });
});
byId("revision-up").addEventListener("click", goUpLevel);
byId("revision-roots").addEventListener("click", () => browseLevel(null));
byId("revision-level-parent").addEventListener("click", () => selectRevision(state.railParent));
byId("view-a").addEventListener("click", () => switchSide("a"));
byId("view-b").addEventListener("click", () => switchSide("b"));
byId("side-by-side").addEventListener("click", toggleComparison);
byId("review-view-pair").addEventListener("click", () => { if (!state.sideBySide) toggleComparison(); });
byId("review-view-baseline").addEventListener("click", () => switchSide("a"));
byId("review-view-candidate").addEventListener("click", () => switchSide("b"));
byId("review-fullscreen").addEventListener("click", openFullscreen);
byId("copy-a").addEventListener("click", () => copyRevision(state.baseline));
byId("copy-b").addEventListener("click", () => copyRevision(state.selected));
byId("compare-parent").addEventListener("click", () => chooseBaseline(availableRevisions()[state.selected].parent));
byId("compare-saved").addEventListener("click", () => chooseBaseline(state.project.manifest.head));
byId("baseline").addEventListener("change", (event) => chooseBaseline(event.currentTarget.value));
byId("surround").addEventListener("change", ({ currentTarget }) => {
  byId("viewport").dataset.surround = currentTarget.value;
  byId("fullscreen-viewport").dataset.surround = currentTarget.value;
});
byId("alpha").addEventListener("change", ({ currentTarget }) => {
  for (const element of [photo, comparisonPanes.a.photo, comparisonPanes.b.photo, fullscreenPane.photo]) {
    element.dataset.alpha = currentTarget.value;
  }
});
byId("clean-view").addEventListener("click", toggleClean);
byId("fullscreen-view").addEventListener("click", openFullscreen);
byId("show-remove").addEventListener("click", () => {
  const slot = removalSlot();
  if (slot) removeAuthor.open(state.project, slot, `Revision ${prefix(slot.id)}`);
});
byId("actual-pixels").addEventListener("click", togglePixelInspection);
byId("exit-fullscreen").addEventListener("click", closeFullscreen);
fullscreenDialog.addEventListener("cancel", (event) => {
  event.preventDefault();
  closeFullscreen();
});
document.addEventListener("fullscreenchange", () => {
  if (document.fullscreenElement === fullscreenStage) {
    if (fullscreenDialog.open) nativeFullscreen = true;
    else void document.exitFullscreen().catch(() => {});
  } else if (nativeFullscreen) {
    finishFullscreen();
  }
});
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
byId("show-export").addEventListener("click", openExport);
byId("export-dialog").addEventListener("close", () => {
  if (!byId("export-dialog").open) closeExport();
});
byId("export-revision-select").addEventListener("change", ({ currentTarget }) => {
  if (!exportSession || exportSession.controller || exportSession.revision === currentTarget.value) return;
  exportSession.revision = currentTarget.value;
  clearExportFeedback(exportSession);
  void readExportDimensions(exportSession);
});
byId("export-form").addEventListener("submit", downloadExport);
byId("export-form").addEventListener("input", () => {
  if (!exportSession) return;
  clearExportFeedback(exportSession);
  updateExportControls();
});
byId("copy-export").addEventListener("click", copyExport);

document.addEventListener("keydown", (event) => {
  const origin = event.target instanceof Element ? event.target : null;
  if (!state.project || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey
      || document.querySelector("dialog[open]") || origin?.closest("select, input, textarea, [contenteditable]")) return;
  const key = event.key.toLowerCase();
  const focusedRevision = origin?.closest(".revision-card")?.dataset.revision;
  if (key === "escape" && state.clean) {
    toggleClean();
  } else if (key === "f" && !state.review) {
    toggleClean();
  } else if (key === "a" || key === "b") {
    switchSide(key);
  } else if (key === " " && !origin?.closest("button, a")) {
    switchSide(state.side === "a" ? "b" : "a");
  } else if (state.review) {
    return;
  } else if (key === "m" && !state.clean) {
    if (state.mask) hideMask();
    else {
      state.inspectorOpen = true;
      if (compact.matches) state.railOpen = false;
      setInspectorView("masks");
      byId("mask-select").focus();
    }
  } else if (focusedRevision && key === "arrowleft") {
    if (!state.fullTree) goUpLevel();
    else {
      const parent = parentRevision(focusedRevision);
      if (parent) selectRevision(parent, true);
    }
  } else if (focusedRevision && key === "arrowright") {
    if (state.tree.descendants.has(focusedRevision)) browseLevel(focusedRevision);
  } else if (key === "arrowup" || key === "arrowdown"
      || (origin?.closest("#history") && (key === "home" || key === "end"))) {
    const candidates = railIds();
    const index = candidates.findIndex(({ id }) => id === (focusedRevision ?? state.selected));
    const last = candidates.length - 1;
    const target = key === "home" ? 0 : key === "end" ? last
      : key === "arrowup" ? (index === -1 ? last : index - 1) : index + 1;
    const candidate = candidates[target];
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
const previewResize = new ResizeObserver(layoutChanged);
for (const { area, photo: image } of previewPanes) {
  previewResize.observe(area);
  image.addEventListener("wheel", (event) => zoomPreview(event, image), { passive: false });
  enablePhotoDrag(image, (dx, dy) => panPreview(image, dx, dy));
  image.addEventListener("keydown", (event) => {
    if (event.altKey || event.ctrlKey || event.metaKey || !image.hasAttribute("data-pannable")
        || !Object.hasOwn(panKeys, event.key)) return;
    panPreview(image, ...panKeys[event.key]);
    event.preventDefault();
  });
}
for (const fullscreen of [false, true]) {
  const prefix = fullscreen ? "fullscreen-" : "";
  for (const direction of ["out", "fit", "in"]) {
    byId(`${prefix}zoom-${direction}`).addEventListener("click", () => stepPreviewZoom(fullscreen, direction));
  }
}
enablePhotoDrag(pixelArea, (dx, dy) => pixelArea.scrollBy(-dx, -dy),
  (event) => event.pointerType !== "touch" && event.target instanceof HTMLImageElement);
new ResizeObserver(updatePixelPan).observe(pixelArea);
renderZoomControls();
storage.watch(useProject);
if (!folderSupported) {
  write("welcome-footnote", "Photographs and edits stay on this device. Export project archives to keep portable copies.");
}
renderPanels();
window.addEventListener("hashchange", syncReviewLink);
syncReviewLink();
modelRegistry().then(({ packs }) => {
  modelPacksAvailable = packs.length > 0;
  return refreshModelStatus();
}).catch(() => {});

fetch("./version.json")
  .then((response) => response.ok ? response.json() : null)
  .then((build) => {
    const channel = build?.channel === "development" ? " · development" : "";
    const label = build?.version ? `Quanta ${build.version}${channel}` : "Development build";
    for (const id of ["version", "version-welcome"]) {
      write(id, label);
      if (build?.commit) byId(id).title = `Commit ${build.commit}`;
    }
  })
  .catch(() => {
    write("version", "Development build");
    write("version-welcome", "Development build");
  });

if (navigator.serviceWorker && window.isSecureContext) {
  fetch("./version.json?probe", { cache: "no-store" })
    .then((response) => response.ok ? response.json() : null)
    .then((build) => {
      if (/^[0-9a-f]{40}$/u.test(build?.commit ?? "")) {
        return navigator.serviceWorker.register(`./offline.js?build=${build.commit}`);
      }
    })
    .catch(() => {});
}
