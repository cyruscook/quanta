import { MAX_COMMENT_BYTES, cleanComment, commentByteLength, reviewDraftKey, savedDraft, saveDraft, clearDraft, reviewComments, submittedDate } from "./review-model.js";

const byId = (id) => document.getElementById(id);
const stage = byId("photo-stage");
const wipe = byId("wipe");
const editor = byId("review-comment");
const picker = byId("review-items");
const dialog = byId("review-summary");
const summaryButton = byId("review-summary-open");
const viewerLink = byId("open-viewer");
const modeButtons = [...document.querySelectorAll("[data-view]")].filter((node) => node instanceof HTMLButtonElement);
const photos = [byId("baseline-photo"), byId("candidate-photo")];
const zoomIncrement = 1.25;
const zoomFormat = new Intl.NumberFormat(undefined, { maximumFractionDigits: 2 });
const clamp = (value, min, max) => Math.max(min, Math.min(max, value));
const previewMimeTypes = new Set(["image/png", "image/jpeg", "image/webp"]);
const previewCacheSize = 4;
let host = { state: "connecting" };
let session;
let gesture;
let view = "pair";
let zoomFactor = 1;
let actualSize = false;
let focusX = 0.5;
let focusY = 0.5;
let wipeBounds;
let inspecting = false;
let displayMode;
let inspectOwnsFullscreen = false;

let library;
let deepLink;
let photoGeneration = 0;
let briefVersion;
let briefDirty = false;
let savingBrief = false;
let studioBusy = false;
const recentLimit = 4;
let allReviews = false;
const workflowPicker = byId("workflow-choice");

function applyDeepLink() {
  if (!library || typeof deepLink !== "string") return;
  const match = /^\/workflows\/([a-z0-9_]+)$/.exec(deepLink);
  if (match && library.workflows.some(w => w.uri === "quanta://workflows/" + match[1])) {
    workflowPicker.value = "quanta://workflows/" + match[1];
  }
}

function selectedWorkflow() {
  return library?.workflows.find(workflow => workflow.uri === workflowPicker.value);
}

function updateWorkflow() {
  const selected = selectedWorkflow();
  const sentences = (selected?.description ?? "").split(/(?<=\.)\s+(?=[A-Z])/);
  byId("workflow-description").textContent = sentences.shift();
  byId("workflow-guidance").textContent = sentences.join(" ");
  byId("workflow-details").hidden = !sentences.length;
  byId("workflow-draft").disabled = studioBusy || !selected || (!projectUI.hasProject() && !host.canShareFeedback);
  byId("workflow-draft").textContent = projectUI.hasProject() ? "Use in editing brief" : host.shareMode === "send" ? "Send to chat" : "Add to chat draft";
}

async function loadPhoto() {
  if (!library?.file) return;
  if (briefDirty || savingBrief) {
    byId("reload-brief").hidden = false;
    byId("brief-status").textContent = "The file may have changed. Your edits are still here.";
    return;
  }
  const generation = ++photoGeneration;
  try {
    const src = await bridge.photo();
    if (generation !== photoGeneration) return;
    if (typeof src === "object") {
      if (briefDirty || savingBrief) return;
      byId("studio-title").textContent = "Photo brief";
      byId("brief-panel").hidden = false;
      byId("brief-text").value = src.text;
      briefVersion = src.version;
      byId("brief-text").readOnly = !briefVersion;
      byId("save-brief").disabled = true;
      byId("reload-brief").hidden = true;
      byId("brief-status").textContent = briefVersion ? "" : "Read-only file";
      return;
    }
    if (projectUI.hasProject()) return;
    byId("studio-photo").src = src;
    byId("studio-photo").hidden = false;
    showMessage("photo-status", "");
  } catch (error) {
    if (generation === photoGeneration) showMessage("photo-status", error.message);
  }
}

function renderStudio(data) {
  library = data;
  session = undefined;
  byId("connection").hidden = true;
  byId("review").hidden = true;
  byId("open-viewer").hidden = true;
  byId("studio-back").hidden = true;
  byId("studio").hidden = false;
  document.querySelector(".brand-product").textContent = "Studio";
  const file = library.file;
  if (file) {
    const image = byId("studio-photo");
    image.closest("div").dataset.file = "";
    image.alt = file.name;
    image.hidden = true;
    byId("studio-photo-name").textContent = file.name;
    byId("open-original").hidden = !host.canOpenFile;
    void loadPhoto();
  }
  renderRecentReviews();
  const previous = workflowPicker.value;
  workflowPicker.replaceChildren(...library.workflows.map(w => new Option(w.name, w.uri)));
  if (library.workflows.some(w => w.uri === previous)) workflowPicker.value = previous;
  applyDeepLink();
  updateWorkflow();
  registerWorkflowTool();
  projectUI.showStudio(file);
}

function renderRecentReviews() {
  const list = byId("studio-reviews");
  list.replaceChildren();
  for (const review of allReviews ? library.reviews : library.reviews.slice(0, recentLimit)) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = review.title || "Photo review";
    const detail = document.createElement("small");
    detail.textContent = review.projectName + " · " + review.count + (review.count === 1 ? " comparison" : " comparisons");
    button.append(detail);
    button.onclick = () => studioAction(() => bridge.resume(review.project, review.id));
    list.append(button);
  }
  if (!list.childElementCount) {
    const hint = document.createElement("p");
    hint.textContent = "Ask Quanta to compare revisions. Your comparisons will appear here.";
    list.append(hint);
  }
  const toggle = byId("toggle-reviews");
  toggle.hidden = library.reviews.length <= recentLimit;
  toggle.textContent = allReviews ? "Show fewer reviews" : `Show all ${library.reviews.length} reviews`;
  toggle.setAttribute("aria-expanded", String(allReviews));
}

byId("toggle-reviews").onclick = () => {
  allReviews = !allReviews;
  renderRecentReviews();
  if (allReviews) byId("studio-reviews").children[recentLimit]?.focus();
};

let workflowToolRegistered = false;
function registerWorkflowTool() {
  if (workflowToolRegistered || !document.modelContext?.registerTool) return;
  const tool = {
    name: "choose_photographic_workflow",
    description: "Select a photographic workflow in the open Quanta studio.",
    inputSchema: { type: "object", properties: { workflow: { type: "string", enum: library.workflows.map(item => item.uri) } }, required: ["workflow"] },
    async execute({ workflow }) {
      if (byId("studio").hidden || !library.workflows.some(item => item.uri === workflow)) throw new Error("This workflow is unavailable.");
      workflowPicker.value = workflow;
      updateWorkflow();
      bridge.workflowContext(selectedWorkflow());
      return selectedWorkflow().description;
    },
  };
  try {
    document.modelContext.registerTool(tool);
    workflowToolRegistered = true;
  } catch {
    // Some embedded browsers expose WebMCP while their frame policy disables registration.
  }
}

async function studioAction(action) {
  if (studioBusy) return;
  studioBusy = true;
  byId("studio").setAttribute("aria-busy", "true");
  showMessage("studio-status", "");
  updateWorkflow();
  try { await action(); }
  catch (error) { showMessage("studio-status", error.message || "Try again."); }
  finally {
    studioBusy = false;
    byId("studio").removeAttribute("aria-busy");
    updateWorkflow();
  }
}

async function refreshStudio() {
  const data = await bridge.library();
  renderStudio({ ...data, file: library?.file });
}

byId("open-original").onclick = () => studioAction(() => bridge.openOriginal());
byId("brief-text").oninput = () => {
  briefDirty = true;
  byId("save-brief").disabled = false;
  byId("brief-status").textContent = "Unsaved changes";
};
byId("save-brief").onclick = async () => {
  if (savingBrief) return;
  savingBrief = true;
  const editor = byId("brief-text");
  editor.readOnly = true;
  byId("save-brief").disabled = true;
  try {
    await bridge.saveBrief(editor.value, briefVersion);
    briefDirty = false;
    byId("brief-status").textContent = "Notes saved.";
    byId("reload-brief").hidden = true;
  } catch (error) {
    byId("brief-status").textContent = error.message;
    byId("reload-brief").hidden = false;
  } finally {
    savingBrief = false;
    editor.readOnly = false;
    byId("save-brief").disabled = !briefDirty;
    if (!briefDirty) await loadPhoto();
  }
};
byId("reload-brief").onclick = () => { if (!savingBrief) { briefDirty = false; void loadPhoto(); } };

workflowPicker.onchange = () => {
  deepLink = null;
  updateWorkflow();
  if (selectedWorkflow()) bridge.workflowContext(selectedWorkflow());
};
byId("refresh-library").onclick = () => studioAction(refreshStudio);
byId("studio-back").onclick = () => studioAction(async () => {
  if (session?.saving) return;
  setInspecting(false);
  await refreshStudio();
  byId("refresh-library").focus();
});
byId("workflow-draft").onclick = () => studioAction(async () => {
  if (projectUI.hasProject()) { projectUI.useWorkflow(selectedWorkflow()); return; }
  await bridge.draftWorkflow(selectedWorkflow(), library.file?.name.toLowerCase().endsWith(".quantabrief") ? byId("brief-text").value : "");
  showMessage("studio-status", host.shareMode === "draft" ? "Workflow added to your chat draft." : "Workflow sent to chat.");
});


function showMessage(id, text) {
  const node = byId(id);
  if (node.textContent !== text) node.textContent = text;
  node.hidden = !text;
}

function fallbackUrl(value) {
  if (typeof value !== "string") return null;
  try {
    const url = new URL(value);
    return url.protocol === "https:" && !url.username && !url.password ? url.href : null;
  } catch {
    return null;
  }
}

function canUseTools() {
  return host.state === "ready" && !session?.expired;
}

function setHostContext(context = {}) {
  if (Object.hasOwn(context, "openai/deepLink")) {
    const next = context["openai/deepLink"]?.url;
    if (next !== deepLink) { deepLink = next; applyDeepLink(); updateWorkflow(); }
  }
  for (const [source, target] of [["--color-background-primary","--paper"],["--color-text-primary","--ink"],["--color-text-secondary","--muted"],["--color-border-primary","--line"]]) {
    const value = context.styles?.variables?.[source];
    if (typeof value === "string" && CSS.supports("color",value)) document.documentElement.style.setProperty(target,value);
    else document.documentElement.style.removeProperty(target);
  }
  const { theme, safeAreaInsets, displayMode: mode } = context;
  const root = document.documentElement;
  if (theme === "dark" || theme === "light") root.dataset.theme = theme;
  if (mode === "inline" || mode === "fullscreen") {
    if (mode === "inline" && displayMode === "fullscreen" && inspectOwnsFullscreen) {
      inspectOwnsFullscreen = false;
      setInspecting(false);
    }
    displayMode = mode;
    root.dataset.displayMode = mode;
  }
  for (const side of ["top", "right", "bottom", "left"]) {
    const value = safeAreaInsets?.[side];
    if (Number.isFinite(value) && value >= 0) {
      root.style.setProperty(`--safe-${side}`, `${value}px`);
    } else {
      root.style.removeProperty(`--safe-${side}`);
    }
  }
}

function receiveResult(result) {
  if (result?.structuredContent?.studio) { renderStudio(result.structuredContent); return; }
  const { review, url, project_id: projectId, project_name: projectName } = result?.structuredContent ?? {};
  const link = fallbackUrl(url);
  viewerLink.hidden = !link;
  if (link) viewerLink.href = link;
  else viewerLink.removeAttribute("href");
  if (result?.isError || typeof review?.id !== "string" || typeof projectId !== "string"
    || !Array.isArray(review.items) || !review.items.length
    || !review.items.every((item) => typeof item?.id === "string"
      && typeof item.baseline_revision === "string" && typeof item.candidate_revision === "string")) {
    byId("connection-message").textContent = "This photo review could not be opened.";
    return;
  }

  byId("studio").hidden = true;
  byId("studio-back").hidden = !library;
  document.querySelector(".brand-product").textContent = "Photo Review";
  view = ({ Wipe:"wipe", Baseline:"baseline", Revision:"candidate" })[result._meta?.["quanta/comparison"]] ?? "pair";
  const key = reviewDraftKey(projectId, review.id);
  session = {
    review, projectId, key, link, index: 0, comments: new Map(),
    ...savedDraft(key, review),
    cache: new Map(), generation: 0,
  };
  const labels = result._meta?.["quanta/reviewLabels"];
  session.labels = review.items.map((item, index) => {
    const label = labels?.[item.id];
    return {
      baseline: typeof label?.baseline === "string" && label.baseline.trim() ? label.baseline : item.baseline_revision.slice(0, 8),
      candidate: typeof label?.candidate === "string" && label.candidate.trim() ? label.candidate : `Revision ${index + 1}`,
    };
  });
  const initialSubmission = result._meta?.["quanta/reviewSubmission"];
  session.submissionKnown = initialSubmission === null || adoptSubmission(session, initialSubmission);
  byId("review-title").textContent = typeof review.title === "string" && review.title.trim() ? review.title : "Photo review";
  showMessage("project-name", typeof projectName === "string" ? projectName : "");
  picker.replaceChildren(...session.labels.map(({ candidate }, index) => new Option(`${index + 1}. ${candidate}`, String(index))));
  byId("review-step-actions").hidden = review.items.length === 1;
  byId("connection").hidden = true;
  byId("review").hidden = false;
  updateNotice();
  select(session.index);
}

function updateNotice() {
  const notice = session.expired
    ? (session.link ? "This in-chat review has expired. Continue in Quanta Viewer." : "This in-chat review has expired. Open the review again.")
    : !canUseTools()
      ? (session.link ? "In-chat review is unavailable. Continue in Quanta Viewer." : "In-chat review is unavailable. Open the review again.")
      : session.linkFailed ? "Open the Viewer link again to try opening it directly." : "";
  showMessage("review-notice", notice);
}

function receiveStatus(status) {
  host = status;
  projectUI?.hostChanged(status);
  updateWorkflow();
  if (!session) {
    if (status.state === "read-only" || status.state === "closed") {
      byId("connection-message").textContent = "In-chat photo review is unavailable.";
    }
    return;
  }
  updateNotice();
  renderFeedback();
}

function adoptSubmission(active, submission) {
  if (submission?.version !== 1 || submission.project_id !== active.projectId
    || submission.review_id !== active.review.id || !Array.isArray(submission.comments)
    || submission.comments.length !== active.review.items.length
    || !submission.comments.every((note, index) => note?.item_id === active.review.items[index].id
      && typeof note.comment === "string")) return false;
  active.submission = submission;
  active.submissionKnown = true;
  active.comments.clear();
  clearDraft(active.key);
  return true;
}

function persistDraft() {
  session.draftError = !saveDraft(session.key, session.review.items[session.index].id, session.comments);
}

function select(index) {
  if (!session || session.saving || index < 0 || index >= session.review.items.length) return;
  session.index = index;
  projectUI.showReview(session);
  const active = session.review.items[index];
  const labels = session.labels[index];
  const alreadyShown = session.pair?.itemId === active.id;
  byId("review-position").textContent = `Revision ${index + 1} of ${session.review.items.length}`;
  picker.value = String(index);
  byId("baseline-label").textContent = labels.baseline;
  byId("candidate-label").textContent = labels.candidate;
  byId("baseline-label").title = active.baseline_revision;
  byId("candidate-label").title = active.candidate_revision;
  photos[0].alt = `Baseline preview, ${labels.baseline}`;
  photos[1].alt = `Revision preview, ${labels.candidate}`;
  if (!session.submission && canUseTools()) persistDraft();
  renderFeedback();
  if (alreadyShown) return;

  session.pair = undefined;
  wipe.value = "50";
  resetZoom();
  renderComparison();
  void loadPreview(session, active);
}

function toolError(result, fallback) {
  const detail = result?.structuredContent?.error;
  const error = new Error(typeof detail?.message === "string" ? detail.message : fallback);
  error.code = detail?.code;
  error.retryable = detail?.retryable;
  return error;
}

function setPreviewStatus(message, { busy = false, retry = false } = {}) {
  stage.setAttribute("aria-busy", String(busy));
  byId("preview-status").hidden = !message;
  byId("preview-message").textContent = message;
  byId("preview-retry").hidden = !retry;
}

async function decodePreview(content) {
  if (content?.type !== "image" || typeof content.data !== "string" || !previewMimeTypes.has(content.mimeType)) {
    throw new Error("Quanta returned an unreadable preview.");
  }
  const url = `data:${content.mimeType};base64,${content.data}`;
  try {
    const image = new Image();
    image.src = url;
    await image.decode();
    return { url, width: image.naturalWidth, height: image.naturalHeight };
  } catch {
    throw new Error("Quanta returned an unreadable preview.");
  }
}

async function decodePair(result, itemId) {
  const detail = result.structuredContent;
  if (detail?.item_id !== itemId) throw new Error("Quanta returned a preview for another revision.");
  const blocks = result.content?.filter((block) => block.type === "image");
  if (blocks?.length !== 2) throw new Error("Quanta did not return both previews.");
  const images = await Promise.all(blocks.map(decodePreview));
  const [a, b] = images;
  return { itemId, images, canWipe: detail.can_wipe !== false && a.width === b.width && a.height === b.height };
}

function rememberPair(active, pair) {
  active.cache.set(pair.itemId, pair);
  if (active.cache.size > previewCacheSize) {
    active.cache.delete(active.cache.keys().next().value);
  }
}

function displayPair(active, pair) {
  active.pair = pair;
  if (view === "wipe" && !pair.canWipe) view = "pair";
  for (const [index, photo] of photos.entries()) photo.src = pair.images[index].url;
  setPreviewStatus("");
  renderComparison();
}

async function loadPreview(active, item) {
  const generation = ++active.generation;
  const stillSelected = () => active === session && active.generation === generation;
  const cached = active.cache.get(item.id);
  if (cached) {
    active.cache.delete(item.id);
    rememberPair(active, cached);
    displayPair(active, cached);
    return;
  }
  if (!canUseTools()) {
    setPreviewStatus("Preview unavailable in this chat.");
    return;
  }

  setPreviewStatus("Loading previews…", { busy: true });
  try {
    const result = await bridge.loadPreview(item.id);
    if (active !== session) return;
    if (result.isError) throw toolError(result, "Quanta could not render these previews.");
    const submission = result.structuredContent?.submission;
    if (submission === null || adoptSubmission(active, submission)) active.submissionKnown = true;
    renderFeedback();
    if (dialog.open && active.submission && !active.saving) renderSummary();
    if (!stillSelected()) return;

    const pair = await decodePair(result, item.id);
    if (!stillSelected()) return;
    rememberPair(active, pair);
    displayPair(active, pair);
  } catch (error) {
    if (!stillSelected()) return;
    if (error.code === "review_session_expired") {
      active.expired = true;
      updateNotice();
      renderFeedback();
    }
    setPreviewStatus(error.message || "Quanta could not render these previews.", {
      retry: canUseTools() && error.retryable !== false,
    });
  }
}

function inspectionDetail() {
  const { pair } = session ?? {};
  if (!pair) return "";
  if (stage.hasAttribute("data-pannable")) return "Drag or use arrow keys to pan";
  if (!pair.canWipe && view === "pair") return "Wipe requires matching frame geometry";
  const dimensions = ({ width, height }) => `${width} × ${height}`;
  const [first, second] = pair.images.map(dimensions);
  if (view === "baseline") return `${first} preview`;
  if (view === "candidate" || first === second) return `${second} preview`;
  return `A ${first} · B ${second}`;
}

function renderComparison() {
  const pair = session?.pair;
  stage.dataset.view = view;
  for (const button of modeButtons) {
    const mode = button.dataset.view;
    button.setAttribute("aria-pressed", String(view === mode));
    button.disabled = !pair || (mode === "wipe" && !pair.canWipe);
    if (mode === "wipe") button.title = pair && !pair.canWipe ? "Wipe requires matching frame geometry" : "";
  }
  for (const [index, photo] of photos.entries()) {
    photo.closest("figure").hidden = view === (index === 0 ? "candidate" : "baseline");
    photo.hidden = !pair;
    if (!pair) photo.removeAttribute("src");
  }
  byId("wipe-widget").hidden = view !== "wipe" || !pair;
  byId("inspect").disabled = !pair && !inspecting;
  stage.tabIndex = pair ? 0 : -1;
  layoutPhotos();
}

function setInspecting(next) {
  inspecting = next;
  document.documentElement.toggleAttribute("data-inspecting", next);
  const label = next ? "Exit inspection" : "Inspect";
  byId("inspect").title = label;
  byId("inspect-label").textContent = label;
}

function toggleInspect() {
  setInspecting(!inspecting);
  if (inspecting && displayMode !== "fullscreen" && host.canExpand && !inspectOwnsFullscreen) {
    inspectOwnsFullscreen = true;
    void bridge.requestDisplayMode("fullscreen").then((mode) => {
      if (mode !== "fullscreen") inspectOwnsFullscreen = false;
      if (!inspecting && mode === "fullscreen" && inspectOwnsFullscreen) {
        void bridge.requestDisplayMode("inline").catch(() => {});
      }
    }).catch(() => { inspectOwnsFullscreen = false; });
  } else if (!inspecting && displayMode === "fullscreen" && inspectOwnsFullscreen) {
    void bridge.requestDisplayMode("inline").catch(() => {});
  }
}

function axisPosition(available, size, normalized) {
  return size <= available ? (available - size) / 2 : clamp(available / 2 - size * normalized, available - size, 0);
}

function viewBox(photo, index) {
  const image = session?.pair?.images[index];
  const { clientWidth: width, clientHeight: height } = photo.parentElement;
  if (!image || !width || !height) return null;
  const fitScale = Math.min(width / image.width, height / image.height);
  const density = window.devicePixelRatio || 1;
  const actualScale = 1 / density;
  const scale = actualSize ? actualScale : zoomFactor * fitScale;
  const imageWidth = image.width * scale;
  const imageHeight = image.height * scale;
  let left = axisPosition(width, imageWidth, focusX);
  let top = axisPosition(height, imageHeight, focusY);
  if (actualSize) {
    const origin = photo.parentElement.getBoundingClientRect();
    left = Math.round((origin.left + left) * density) / density - origin.left;
    top = Math.round((origin.top + top) * density) / density - origin.top;
  }
  return {
    width, height, imageWidth, imageHeight, left, top,
    actualRelativeToFit: actualScale / fitScale,
  };
}

function updateZoomControls(box) {
  const ratio = actualSize ? box?.actualRelativeToFit : zoomFactor;
  const maximum = Math.max(4, box?.actualRelativeToFit ?? 1);
  byId("zoom-in").disabled = !box || ratio >= maximum;
  byId("zoom-out").disabled = !box || ratio <= 1;
  byId("zoom-fit").disabled = !box || (!actualSize && zoomFactor === 1);
  byId("zoom-actual").disabled = !box;
  byId("zoom-actual").setAttribute("aria-pressed", String(actualSize));
  const readout = box ? (actualSize ? "1:1" : `${zoomFormat.format(zoomFactor)}× fit`) : "—";
  byId("zoom-level").textContent = readout;
}

function layoutPhotos() {
  const boxes = photos.map(viewBox);
  for (const [index, box] of boxes.entries()) {
    if (!box) continue;
    const style = photos[index].style;
    style.setProperty("--image-width", `${box.imageWidth}px`);
    style.setProperty("--image-height", `${box.imageHeight}px`);
    style.setProperty("--image-x", `${box.left}px`);
    style.setProperty("--image-y", `${box.top}px`);
  }

  stage.toggleAttribute("data-pannable", boxes.some((box) => box
    && (box.imageWidth > box.width + 1 || box.imageHeight > box.height + 1)));
  byId("preview-detail").textContent = inspectionDetail();
  updateZoomControls(boxes[1] ?? boxes[0]);

  const box = boxes[0];
  if (view !== "wipe" || !box) {
    wipeBounds = undefined;
    return;
  }
  const left = Math.max(0, box.left);
  const width = Math.min(box.width, box.left + box.imageWidth) - left;
  const top = Math.max(0, box.top);
  const height = Math.min(box.height, box.top + box.imageHeight) - top;
  wipeBounds = { left, width };
  const edge = left + width * Number(wipe.value) / 100;
  stage.style.setProperty("--wipe-x", `${edge}px`);
  stage.style.setProperty("--wipe-top", `${top}px`);
  stage.style.setProperty("--wipe-height", `${height}px`);
  wipe.setAttribute("aria-valuetext", `${wipe.value}% baseline`);
}

function resetZoom() {
  zoomFactor = 1;
  actualSize = false;
  focusX = 0.5;
  focusY = 0.5;
}

function fitPreview() {
  resetZoom();
  renderComparison();
}

function actualPreview() {
  if (!session?.pair || actualSize) return;
  actualSize = true;
  renderComparison();
}

function stepZoom(direction) {
  const box = panBox();
  if (!box) return;
  const ratio = actualSize ? box.actualRelativeToFit : zoomFactor;
  const maximum = Math.max(4, box.actualRelativeToFit);
  if ((direction > 0 && ratio >= maximum) || (direction < 0 && ratio <= 1)) return;
  const factor = clamp(ratio * zoomIncrement ** direction, 1, maximum);
  if (factor === 1) fitPreview();
  else {
    zoomFactor = factor;
    actualSize = false;
    renderComparison();
  }
}

function panBox(event) {
  const pane = event?.target?.closest?.(".photo-pane");
  const index = pane?.classList.contains("baseline-pane") || view === "baseline" ? 0 : 1;
  return viewBox(photos[index], index);
}

function pan(box, x, y) {
  if (!box) return;
  if (box.imageWidth > box.width) {
    const margin = box.width / (2 * box.imageWidth);
    focusX = clamp(x, margin, 1 - margin);
  }
  if (box.imageHeight > box.height) {
    const margin = box.height / (2 * box.imageHeight);
    focusY = clamp(y, margin, 1 - margin);
  }
  layoutPhotos();
}

function updateWipe(clientX) {
  if (!wipeBounds) return;
  wipe.value = String(clamp(Math.round((clientX - stage.getBoundingClientRect().left - wipeBounds.left) * 100 / wipeBounds.width), 0, 100));
  layoutPhotos();
}

for (const button of modeButtons) {
  button.addEventListener("click", () => {
    if (button.dataset.view === view) return;
    view = button.dataset.view;
    renderComparison();
  });
}
byId("zoom-in").addEventListener("click", () => stepZoom(1));
byId("zoom-out").addEventListener("click", () => stepZoom(-1));
byId("zoom-fit").addEventListener("click", fitPreview);
byId("zoom-actual").addEventListener("click", actualPreview);
byId("inspect").addEventListener("click", toggleInspect);
document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || event.defaultPrevented || !inspecting || dialog.open) return;
  event.preventDefault();
  toggleInspect();
  byId("inspect").focus();
});
wipe.addEventListener("input", layoutPhotos);
stage.addEventListener("click", event => {
  if (view === "wipe" && !stage.hasAttribute("data-pannable") && event.target.closest(".photo-window")) {
    updateWipe(event.clientX);
  }
});
new ResizeObserver(layoutPhotos).observe(stage);
window.addEventListener("resize", layoutPhotos);

stage.addEventListener("pointerdown", (event) => {
  if (gesture || event.button !== 0) return;
  if (event.target.closest("#wipe-widget")) {
    event.preventDefault();
    wipe.focus({ preventScroll: true });
    gesture = { id: event.pointerId, type: "wipe" };
    updateWipe(event.clientX);
  } else {
    if (!stage.hasAttribute("data-pannable") || !event.target.closest(".photo-window")) return;
    const box = panBox(event);
    if (!box) return;
    stage.focus({ preventScroll: true });
    const startX = (box.width / 2 - box.left) / box.imageWidth;
    const startY = (box.height / 2 - box.top) / box.imageHeight;
    gesture = { id: event.pointerId, type: "pan", box, startX, startY, x: event.clientX, y: event.clientY };
    stage.toggleAttribute("data-dragging", true);
  }
  stage.setPointerCapture(event.pointerId);
});

stage.addEventListener("pointermove", (event) => {
  if (gesture?.id !== event.pointerId) return;
  if (gesture.type === "wipe") {
    updateWipe(event.clientX);
    return;
  }
  const { box, startX, startY, x, y } = gesture;
  pan(box, startX - (event.clientX - x) / box.imageWidth, startY - (event.clientY - y) / box.imageHeight);
});

stage.addEventListener("lostpointercapture", (event) => {
  if (gesture?.id !== event.pointerId) return;
  gesture = undefined;
  stage.removeAttribute("data-dragging");
});

stage.addEventListener("dblclick", (event) => {
  if (!event.target.closest(".photo-window")) return;
  if (actualSize) fitPreview();
  else actualPreview();
});

stage.addEventListener("keydown", (event) => {
  if (event.target !== stage || event.altKey || event.ctrlKey || event.metaKey) return;
  const zoom = { "+": () => stepZoom(1), "=": () => stepZoom(1), "-": () => stepZoom(-1), "0": fitPreview, "1": actualPreview }[event.key];
  if (zoom) {
    event.preventDefault();
    zoom();
    return;
  }
  const delta = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[event.key];
  if (!delta || !stage.hasAttribute("data-pannable")) return;
  const box = panBox();
  if (!box) return;
  event.preventDefault();
  pan(box, focusX + delta[0] * 36 / box.imageWidth, focusY + delta[1] * 36 / box.imageHeight);
});

function renderFeedback() {
  const { index, review, comments, submission, submissionKnown, saving, draftError } = session;
  const recorded = Boolean(submission);
  const current = comments.get(review.items[index].id) ?? "";
  const invalidIndex = review.items.findIndex(({ id }) => commentByteLength(comments.get(id) ?? "") > MAX_COMMENT_BYTES);
  const canEdit = canUseTools() && !recorded;
  const selectedError = invalidIndex === index || commentByteLength(current) > MAX_COMMENT_BYTES;

  byId("review-feedback-heading").textContent = recorded ? "Submitted feedback" : "Your feedback";
  showMessage("review-state", recorded ? "Submitted" : saving ? "Submitting…" : "");
  byId("review-comment-label").hidden = recorded;
  editor.hidden = recorded;
  editor.disabled = !canEdit || Boolean(saving);
  editor.setAttribute("aria-invalid", String(selectedError));
  if (editor.value !== current) editor.value = current;
  const record = byId("review-recorded-comment");
  record.hidden = !recorded;
  record.textContent = submission?.comments[index].comment || "No comment on this revision.";
  byId("review-draft-state").textContent = recorded ? submittedDate(submission)
    : comments.size ? (draftError ? "Draft is available until you close this tab." : "Draft saved on this device") : "";

  const invalidMessage = selectedError ? "Shorten this comment before submitting. The limit is 4 KB of text."
    : invalidIndex >= 0 ? `Shorten the comment on revision ${invalidIndex + 1} before submitting.` : "";
  showMessage("review-feedback-error", invalidMessage);
  summaryButton.textContent = recorded ? "View all feedback" : "Review & submit";
  summaryButton.disabled = Boolean(saving) || (!recorded && (!canUseTools() || !submissionKnown || invalidIndex >= 0));
  const share = byId("share-feedback");
  share.hidden = !recorded || !host.canShareFeedback;
  share.disabled = Boolean(session.sharing || session.shared);
  share.textContent = host.shareMode === "draft" ? "Add to chat draft" : "Send to chat";

  picker.disabled = Boolean(saving);
  byId("review-previous").disabled = index <= 0 || Boolean(saving);
  byId("review-next").disabled = index >= review.items.length - 1 || Boolean(saving);
}

function renderSummary() {
  const { review, labels, submission, comments, saving, submitError } = session;
  byId("review-summary-heading").textContent = submission ? "Submitted feedback" : "Review your feedback";
  byId("review-summary-description").textContent = submission ? submittedDate(submission)
    : "Feedback is saved to this review. Once submitted, it can’t be edited.";
  byId("review-summary-items").replaceChildren(...review.items.map(({ id }, index) => {
    const entry = document.createElement("li");
    const heading = document.createElement("h3");
    const note = document.createElement("p");
    const comment = submission?.comments[index].comment ?? comments.get(id);
    heading.textContent = `${index + 1}. ${labels[index].candidate}`;
    note.textContent = comment?.trim() ? comment : "No comment";
    note.classList.toggle("summary-empty", !comment?.trim());
    entry.append(heading, note);
    if (!submission) {
      const edit = document.createElement("button");
      edit.type = "button";
      edit.textContent = "Edit";
      edit.setAttribute("aria-label", `Edit comment for revision ${index + 1}`);
      edit.disabled = Boolean(saving);
      edit.addEventListener("click", () => {
        dialog.close();
        select(index);
        editor.focus({ preventScroll: true });
      });
      entry.append(edit);
    }
    return entry;
  }));
  const submit = byId("review-submit");
  submit.closest(".summary-footer").hidden = Boolean(submission);
  submit.disabled = Boolean(saving) || !canUseTools();
  submit.textContent = saving ? "Submitting…" : "Submit feedback";
  showMessage("review-submit-error", submitError || "");
}

byId("review-previous").addEventListener("click", () => select(session.index - 1));
byId("review-next").addEventListener("click", () => select(session.index + 1));
picker.addEventListener("change", () => select(Number(picker.value)));
byId("preview-retry").addEventListener("click", () => {
  if (session) void loadPreview(session, session.review.items[session.index]);
});

editor.addEventListener("input", () => {
  if (!session || session.submission || session.saving) return;
  const { id } = session.review.items[session.index];
  if (editor.value) session.comments.set(id, cleanComment(editor.value));
  else session.comments.delete(id);
  persistDraft();
  renderFeedback();
});

summaryButton.addEventListener("click", () => {
  if (!session) return;
  session.submitError = "";
  renderSummary();
  dialog.showModal();
});
byId("review-summary-close").addEventListener("click", () => dialog.close());

byId("review-submit").addEventListener("click", async () => {
  const active = session;
  if (!active || active.saving || active.submission || !canUseTools()) return;
  active.saving = true;
  active.submitError = "";
  renderFeedback();
  renderSummary();
  try {
    const result = await bridge.submit(reviewComments(active.review, active.comments));
    if (result.isError) throw toolError(result, "Quanta could not save this feedback.");
    if (!adoptSubmission(active, result.structuredContent?.submission)) {
      throw new Error("Quanta did not confirm that feedback was saved. Try submitting again.");
    }
  } catch (error) {
    active.submitError = error.message || "Quanta could not save this feedback.";
    if (error.code === "review_session_expired") {
      active.expired = true;
      updateNotice();
    }
  } finally {
    active.saving = false;
    renderFeedback();
    if (active.submission) {
      if (dialog.open) dialog.close();
      byId("review-feedback-heading").focus({ preventScroll: true });
    } else if (dialog.open) {
      renderSummary();
    } else {
      showMessage("review-feedback-error", active.submitError);
    }
  }
});

byId("share-feedback").addEventListener("click", async () => {
  if (!session?.submission || session.sharing || session.shared) return;
  session.sharing = true;
  renderFeedback();
  showMessage("share-status", "");
  try {
    await bridge.shareFeedback(session.submission);
    session.shared = true;
    showMessage("share-status", host.shareMode === "draft" ? "Added to your chat draft." : "Sent to chat.");
  } catch (error) {
    showMessage("share-status", error.message || "The chat host could not receive feedback.");
  } finally {
    session.sharing = false;
    renderFeedback();
  }
});

viewerLink.addEventListener("click", (event) => {
  if (!session?.link || !host.canOpenLink || session.linkFailed || event.button !== 0
    || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  event.preventDefault();
  void bridge.openViewer(session.link).catch(() => {
    session.linkFailed = true;
    updateNotice();
  });
});

const bridge = globalThis.quantaReviewBridge?.create({
  onToolResult: receiveResult,
  onResourceUpdated: loadPhoto,
  onHostContext: setHostContext,
  onStatus: receiveStatus,
  onToolCancelled: () => { byId("connection-message").textContent = "The photo review was cancelled."; },
});

const projectUI = globalThis.quantaProject.create(bridge, () => studioAction(refreshStudio));
if (!bridge) byId("connection-message").textContent = "A compatible chat host is required to open this review.";
