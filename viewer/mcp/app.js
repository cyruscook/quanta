import { batch } from "solid-js";
import { MAX_COMMENT_BYTES, cleanComment, commentByteLength, reviewDraftKey, savedDraft, saveDraft, clearDraft, reviewComments, submittedDate } from "../review/feedback";
import { createReviewBridge } from "./bridge.js";
import { createProject } from "./project.js";

/** @param {import("./view-state").SetMcpView} setView */
export function startReviewApp(setView) {
  const listeners = new AbortController();
  const byId = (id) => document.getElementById(id);
  const stage = byId("photo-stage");
  const wipe = byId("wipe");
  const editor = byId("review-comment");
  const dialog = byId("review-summary");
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
  let workflowUri = "";

  function applyDeepLink() {
    if (!library || typeof deepLink !== "string") return;
    const match = /^\/workflows\/([a-z0-9_]+)$/.exec(deepLink);
    if (match && library.workflows.some(w => w.uri === "quanta://workflows/" + match[1])) {
      workflowUri = "quanta://workflows/" + match[1];
    }
  }

  function selectedWorkflow() {
    return library?.workflows.find(workflow => workflow.uri === workflowUri);
  }

  function updateWorkflow() {
    const selected = selectedWorkflow();
    const sentences = (selected?.description ?? "").split(/(?<=\.)\s+(?=[A-Z])/);
    setView("studio", {
      workflow: workflowUri,
      workflowDescription: sentences.shift() ?? "",
      workflowGuidance: sentences.join(" "),
      canUseWorkflow: Boolean(!studioBusy && selected && (projectUI?.hasProject() || host.canShareFeedback)),
      workflowAction: projectUI?.hasProject() ? "Use in editing brief" : host.shareMode === "send" ? "Send to chat" : "Add to chat draft",
    });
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
    setView({ screen: "studio", viewerLink: undefined, hasStudio: true });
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
    setView("studio", "workflows", library.workflows);
    if (!library.workflows.some(w => w.uri === workflowUri)) workflowUri = library.workflows[0]?.uri ?? "";
    applyDeepLink();
    updateWorkflow();
    registerWorkflowTool();
    projectUI.showStudio(file);
  }

  function renderRecentReviews() {
    setView("studio", {
      reviews: library.reviews,
      visibleReviews: allReviews ? library.reviews : library.reviews.slice(0, recentLimit),
      allReviews,
    });
  }

  function toggleReviews() {
    allReviews = !allReviews;
    renderRecentReviews();
    if (allReviews) byId("studio-reviews").children[recentLimit]?.focus();
  }

  let workflowToolRegistered = false;
  function registerWorkflowTool() {
    if (workflowToolRegistered || !document.modelContext?.registerTool) return;
    const tool = {
      name: "choose_photographic_workflow",
      description: "Select a photographic workflow in the open Quanta studio.",
      inputSchema: { type: "object", properties: { workflow: { type: "string", enum: library.workflows.map(item => item.uri) } }, required: ["workflow"] },
      async execute({ workflow }) {
        if (session || !library.workflows.some(item => item.uri === workflow)) throw new Error("This workflow is unavailable.");
        workflowUri = workflow;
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
    setView("studio", "busy", true);
    showMessage("studio-status", "");
    updateWorkflow();
    try { await action(); }
    catch (error) { showMessage("studio-status", error.message || "Try again."); }
    finally {
      studioBusy = false;
      setView("studio", "busy", false);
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

  function selectWorkflow(uri) {
    workflowUri = uri;
    deepLink = null;
    updateWorkflow();
    if (selectedWorkflow()) bridge.workflowContext(selectedWorkflow());
  }
  byId("refresh-library").onclick = () => studioAction(refreshStudio);
  const backToStudio = () => studioAction(async () => {
    if (session?.saving) return;
    setInspecting(false);
    await refreshStudio();
    byId("refresh-library").focus();
  });
  const useWorkflow = () => studioAction(async () => {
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
    setView("viewerLink", link ?? undefined);
    if (result?.isError || typeof review?.id !== "string" || typeof projectId !== "string"
      || !Array.isArray(review.items) || !review.items.length
      || !review.items.every((item) => typeof item?.id === "string"
        && typeof item.baseline_revision === "string" && typeof item.candidate_revision === "string")) {
      setView("connectionMessage", "This photo review could not be opened.");
      return;
    }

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
    setView("review", {
      title: typeof review.title === "string" && review.title.trim() ? review.title : "Photo review",
      projectName: typeof projectName === "string" ? projectName : "",
      labels: session.labels.map(({ candidate }) => candidate),
      shareStatus: "",
    });
    setView("screen", "review");
    updateNotice();
    select(session.index);
  }

  function updateNotice() {
    const notice = session.expired
      ? (session.link ? "This in-chat review has expired. Continue in Quanta Viewer." : "This in-chat review has expired. Open the review again.")
      : !canUseTools()
        ? (session.link ? "In-chat review is unavailable. Continue in Quanta Viewer." : "In-chat review is unavailable. Open the review again.")
        : session.linkFailed ? "Open the Viewer link again to try opening it directly." : "";
    setView("review", "notice", notice);
  }

  function receiveStatus(status) {
    host = status;
    projectUI?.hostChanged(status);
    updateWorkflow();
    if (!session) {
      if (status.state === "read-only" || status.state === "closed") {
        setView("connectionMessage", "In-chat photo review is unavailable.");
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
    batch(() => {
      setView("review", { index, position: `Revision ${index + 1} of ${session.review.items.length}` });
      setView("comparison", "a", { label: labels.baseline, revision: active.baseline_revision });
      setView("comparison", "b", { label: labels.candidate, revision: active.candidate_revision });
    });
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
    setView("comparison", { message, busy, retry });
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
        if (active === session) updateNotice();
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
    batch(() => {
      setView("comparison", { mode: view, hasPair: Boolean(pair), canWipe: Boolean(pair?.canWipe) });
      setView("comparison", "a", "url", pair?.images[0].url);
      setView("comparison", "b", "url", pair?.images[1].url);
    });
    layoutPhotos();
  }

  function setInspecting(next) {
    inspecting = next;
    document.documentElement.toggleAttribute("data-inspecting", next);
    setView("comparison", "inspecting", next);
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
    setView("comparison", "zoom", {
      canIn: Boolean(box && ratio < maximum),
      canOut: Boolean(box && ratio > 1),
      canFit: Boolean(box && (actualSize || zoomFactor !== 1)),
      canActual: Boolean(box),
      actual: actualSize,
      readout: box ? (actualSize ? "1:1" : `${zoomFormat.format(zoomFactor)}× fit`) : "—",
    });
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
    setView("comparison", "detail", inspectionDetail());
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

  function changeMode(mode) {
    if (mode === view) return;
    view = mode;
    renderComparison();
  }
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || event.defaultPrevented || !inspecting || dialog.open) return;
    event.preventDefault();
    toggleInspect();
    byId("inspect").focus();
  }, { signal: listeners.signal });
  wipe.addEventListener("input", layoutPhotos);
  stage.addEventListener("click", event => {
    if (view === "wipe" && !stage.hasAttribute("data-pannable") && event.target.closest(".photo-window")) {
      updateWipe(event.clientX);
    }
  });
  const resize = new ResizeObserver(layoutPhotos);
  resize.observe(stage);
  window.addEventListener("resize", layoutPhotos, { signal: listeners.signal });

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

    const invalidMessage = selectedError ? "Shorten this comment before submitting. The limit is 4 KB of text."
      : invalidIndex >= 0 ? `Shorten the comment on revision ${invalidIndex + 1} before submitting.` : "";
    setView("review", {
      submitted: recorded,
      saving: Boolean(saving),
      status: recorded ? "Submitted" : saving ? "Submitting…" : "",
      canEdit: canEdit && !saving,
      invalid: selectedError,
      comment: current,
      recordedComment: submission?.comments[index].comment || "No comment on this revision.",
      draftStatus: recorded ? submittedDate(submission)
        : comments.size ? (draftError ? "Draft is available until you close this tab." : "Draft saved on this device") : "",
      error: invalidMessage,
      canSubmit: !saving && (recorded || (canUseTools() && submissionKnown && invalidIndex < 0)),
      canShare: recorded && Boolean(host.canShareFeedback),
      shareDisabled: Boolean(session.sharing || session.shared),
      shareLabel: host.shareMode === "draft" ? "Add to chat draft" : "Send to chat",
    });
  }

  function renderSummary() {
    const { review, labels, submission, comments, saving, submitError } = session;
    setView("summary", {
      title: submission ? "Submitted feedback" : "Review your feedback",
      description: submission ? submittedDate(submission)
        : "Feedback is saved to this review. Once submitted, it can’t be edited.",
      entries: review.items.map(({ id }, index) => ({
        label: `${index + 1}. ${labels[index].candidate}`,
        comment: submission?.comments[index].comment ?? comments.get(id),
      })),
      submitted: Boolean(submission),
      saving: Boolean(saving),
      canSubmit: !saving && canUseTools(),
      error: submitError || "",
    });
  }

  function changeComment(value) {
    if (!session || session.submission || session.saving) return;
    const { id } = session.review.items[session.index];
    if (value) session.comments.set(id, cleanComment(value));
    else session.comments.delete(id);
    persistDraft();
    renderFeedback();
  }

  function openSummary() {
    if (!session) return;
    session.submitError = "";
    renderSummary();
    dialog.showModal();
  }

  async function submit() {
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
        if (active === session) updateNotice();
      }
    } finally {
      active.saving = false;
      if (active === session) finishSubmit(active);
    }
  }

  function finishSubmit(active) {
    renderFeedback();
    if (active.submission) {
      if (dialog.open) dialog.close();
      byId("review-feedback-heading").focus({ preventScroll: true });
    } else if (dialog.open) {
      renderSummary();
    } else {
      setView("review", "error", active.submitError);
    }
  }

  async function share() {
    const active = session;
    if (!active?.submission || active.sharing || active.shared) return;
    active.sharing = true;
    renderFeedback();
    setView("review", "shareStatus", "");
    try {
      await bridge.shareFeedback(active.submission);
      active.shared = true;
      if (active === session) setView("review", "shareStatus", host.shareMode === "draft" ? "Added to your chat draft." : "Sent to chat.");
    } catch (error) {
      if (active === session) setView("review", "shareStatus", error.message || "The chat host could not receive feedback.");
    } finally {
      active.sharing = false;
      if (active === session) renderFeedback();
    }
  }

  function openViewer(event) {
    const active = session;
    if (!active?.link || !host.canOpenLink || active.linkFailed || event.button !== 0
      || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    event.preventDefault();
    void bridge.openViewer(active.link).catch(() => {
      active.linkFailed = true;
      if (active === session) updateNotice();
    });
  }

  const bridge = createReviewBridge({
    onToolResult: receiveResult,
    onResourceUpdated: loadPhoto,
    onHostContext: setHostContext,
    onStatus: receiveStatus,
    onToolCancelled: () => setView("connectionMessage", "The photo review was cancelled."),
  });

  const projectUI = createProject(bridge, {
    backToStudio: () => studioAction(refreshStudio),
    onProjectChange: updateWorkflow,
    setView,
  });
  return {
    actions: {
      select, changeComment, openSummary, submit, share, openViewer,
      comparison: {
        changeMode, inspect: toggleInspect, zoom: stepZoom, fit: fitPreview, actual: actualPreview,
        retry: () => { if (session) void loadPreview(session, session.review.items[session.index]); },
      },
      closeSummary: () => dialog.close(),
      editComment: (index) => {
        dialog.close();
        select(index);
        editor.focus({ preventScroll: true });
      },
      backToStudio, selectWorkflow, useWorkflow, toggleReviews,
      project: projectUI.actions,
      resumeReview: (review) => studioAction(() => bridge.resume(review.project, review.id)),
    },
    dispose() {
      listeners.abort();
      resize.disconnect();
      session = undefined;
      photoGeneration++;
      projectUI.dispose();
      bridge.stop();
    },
  };
}
