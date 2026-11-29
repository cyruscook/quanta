const tools = {
  target: { color: "#ff8e8e", help: "Outline the object and any shadow you want removed." },
  sampling: { color: "#79dfff", help: "Outline texture for any part of the target without its own donors." },
  protection: { color: "#afff9c", help: "Outline details to preserve inside the target." },
  guide: { color: "#ffe380", help: "Trace an edge that should continue across the target." },
};
const maxGuidePoints = 64;
const maxTotalGuidePoints = 256;
const maxGuides = 16;
const maxPolygons = 16;
const maxDonorRegions = 15;
const regionalTools = {
  target: { label: "Region target", help: "Outline the part of the removal target this region should fill." },
  sampling: { label: "Region donors", help: "Outline texture to sample when filling this region." },
};

export function framePoint(x, y, bounds, frame) {
  const scale = (value, offset, size, pixels) =>
    Math.min(pixels - 0.001, Math.max(0, Math.round((value - offset) * pixels / size * 1000) / 1000));
  return [scale(x, bounds.left, bounds.width, frame.width), scale(y, bounds.top, bounds.height, frame.height)];
}

function polygonArea(points) {
  return points.reduce((area, [x, y], i) => {
    const [nextX, nextY] = points[(i + 1) % points.length];
    return area + x * nextY - y * nextX;
  }, 0);
}

export function removeRequest({ project, slot, shapes, grain, donorRegions = [] }) {
  const { id: revision, longEdge, frame: { receipt: { frame } } } = slot;
  const retained = Object.hasOwn(project.manifest.frames, frame.id);
  const frameId = retained ? frame.id : "<FRAME_ID>";
  const document = project.name;
  const steps = [];
  const command = (name, body, result) => {
    const note = result ? ` → ${result}` : "";
    steps.push(`quanta ${name} --json - (MCP quanta_${name})${note}\n${JSON.stringify(body, null, 2)}`);
  };
  const instructions = [
    "Create a Quanta Remove candidate from the reviewed revision. Resolve the .quanta project path on this system and substitute it for document in each request.",
    "Run the requests in order. Substitute each labeled result in the requests that follow. Inspect the native-resolution candidate before saving.",
  ];
  if (!retained) {
    instructions.push(
      `Render the base first. Use the returned frame.id for <FRAME_ID> after checking it against the observed browser frame ${frame.id} (${frame.width} × ${frame.height}). If it differs, confirm the grid and mapping against the native preview before using the coordinates.`,
    );
    command("render", { document, revision, long_edge: longEdge }, "frame.id as <FRAME_ID>");
  } else {
    instructions.push(`Use the retained ${frame.width} × ${frame.height} frame in the requests below.`);
  }

  function polygonMask(polygons, name) {
    const maskId = `<${name}>`;
    let combined;
    polygons.forEach((points, index) => {
      const part = polygons.length === 1 ? maskId : `<${name}_PART_${index + 1}>`;
      command("mask", { document, frame: frameId, geometry: { type: "polygon", points } }, `mask.id as ${part}`);
      if (!combined) {
        combined = part;
        return;
      }
      const union = index === polygons.length - 1 ? maskId : `<${name}_UNION_${index + 1}>`;
      command("mask", { document, frame: frameId, geometry: {
        type: "combine", operation: "union", left: combined, right: part,
      } }, `mask.id as ${union}`);
      combined = union;
    });
    return combined;
  }
  const target = polygonMask(shapes.target, "TARGET_MASK_ID");
  const sampling = polygonMask(shapes.sampling, "DONOR_MASK_ID");
  const protection = polygonMask(shapes.protection, "PROTECTION_MASK_ID");
  const regions = donorRegions.map(({ target, sampling }, index) => ({
    target_mask: polygonMask(target, `REGION_${index + 1}_TARGET_MASK_ID`),
    sampling_mask: polygonMask(sampling, `REGION_${index + 1}_DONOR_MASK_ID`),
  }));
  const ids = new Set(project.manifest.revisions[revision].recipe.operations.map(({ id }) => id));
  let id = "remove";
  for (let index = 2; ids.has(id); index++) id = `remove-${index}`;
  const params = {
    grain,
    ...(sampling && { sampling_mask: sampling }),
    ...(protection && { protection_mask: protection }),
    ...(shapes.guide.length && { frame: frameId, guides: shapes.guide }),
    ...(regions.length && { donor_regions: regions }),
  };
  command("apply", { document, base_revision: revision, edits: [{
    action: "insert", node: { id, type: "remove", version: regions.length ? 2 : 1, mask: target, params },
  }] }, "revision.id as <CANDIDATE_REVISION_ID>");
  command("render", { document, revision: "<CANDIDATE_REVISION_ID>" });
  return [...instructions, ...steps].join("\n\n");
}

function emptyDrawing(toolNames) {
  return {
    shapes: Object.fromEntries(toolNames.map((tool) => [tool, []])),
    drafts: Object.fromEntries(toolNames.map((tool) => [tool, []])),
  };
}

export function createRemoveAuthor() {
  const element = (id) => document.getElementById(id);
  const dialog = element("remove-dialog");
  const stage = element("remove-stage");
  const photo = element("remove-photo");
  const image = element("remove-image");
  const overlay = element("remove-overlay");
  const toolSelect = element("remove-tool");
  const regionSelect = element("remove-region");
  const addRegion = element("remove-add-region");
  const deleteRegion = element("remove-delete-region");
  const grain = element("remove-grain");
  const finish = element("remove-finish");
  const undo = element("remove-undo");
  const clear = element("remove-clear");
  const copy = element("copy-remove");
  const request = element("remove-request");
  const copyStatus = element("remove-copy-status");
  const cursorStatus = element("remove-cursor");
  const globalToolLabels = new Map(Array.from(toolSelect.options, ({ value, label }) => [value, label]));
  let session;

  function region() {
    return session.regions[regionSelect.value];
  }

  function drawing() {
    return region() ?? session;
  }

  function updateRegionOptions(value = "") {
    const { regions } = session;
    regionSelect.replaceChildren(new Option("Whole removal", ""), ...regions.map((_, index) =>
      new Option(`Region ${index + 1}`, index)));
    regionSelect.value = value;
    element("remove-region-label").hidden = !regions.length;
    element("remove-region-help").hidden = !regions.length;
    addRegion.disabled = regions.length >= maxDonorRegions;
    updateScope();
  }

  function updateScope() {
    const regional = Boolean(region());
    deleteRegion.hidden = !regional;
    for (const option of toolSelect.options) {
      const regionalTool = regionalTools[option.value];
      option.hidden = option.disabled = regional && !regionalTool;
      option.textContent = (regional && regionalTool?.label) || globalToolLabels.get(option.value);
    }
    toolSelect.value = "target";
    session.pointer = null;
    update();
  }

  function fit() {
    if (!session) return;
    const scale = Math.min(stage.clientWidth / image.width, stage.clientHeight / image.height);
    photo.style.width = `${image.width * scale}px`;
    photo.style.height = `${image.height * scale}px`;
    paint();
  }

  function paint() {
    const bounds = overlay.getBoundingClientRect();
    if (!bounds.width || !bounds.height) return;
    const density = devicePixelRatio || 1;
    const width = Math.max(1, Math.round(bounds.width * density));
    const height = Math.max(1, Math.round(bounds.height * density));
    if (overlay.width !== width) overlay.width = width;
    if (overlay.height !== height) overlay.height = height;
    const ctx = overlay.getContext("2d");
    const scale = [width / image.width, height / image.height];
    ctx.clearRect(0, 0, width, height);
    ctx.lineWidth = 2 * density;
    ctx.lineJoin = "round";
    ctx.lineCap = "round";
    function trace(points, tool, committed, opacity = 1) {
      ctx.globalAlpha = opacity;
      ctx.strokeStyle = tools[tool].color;
      ctx.fillStyle = tools[tool].color;
      const [first, ...rest] = points;
      const [x, y] = [first[0] * scale[0], first[1] * scale[1]];
      ctx.beginPath();
      if (!rest.length) {
        ctx.arc(x, y, 3 * density, 0, 2 * Math.PI);
        ctx.fill();
        return;
      }
      ctx.moveTo(x, y);
      for (const [x, y] of rest) ctx.lineTo(x * scale[0], y * scale[1]);
      if (committed && tool !== "guide") {
        ctx.closePath();
        ctx.globalAlpha = 0.24 * opacity;
        ctx.fill();
        ctx.globalAlpha = opacity;
      }
      ctx.setLineDash(committed ? [] : [4 * density, 3 * density]);
      ctx.stroke();
    }
    const { shapes, drafts } = drawing();
    if (region()) {
      for (const polygon of session.shapes.target) trace(polygon, "target", true, 0.4);
    }
    for (const [tool, items] of Object.entries(shapes)) {
      for (const points of items) trace(points, tool, true);
    }
    for (const [tool, points] of Object.entries(drafts)) {
      if (points.length) trace(points, tool, false);
    }
    ctx.globalAlpha = 1;
    if (document.activeElement !== overlay || !session.cursor) return;
    const [x, y] = session.cursor.map((value, index) => value * scale[index]);
    const radius = 6 * density;
    ctx.beginPath();
    ctx.moveTo(x - radius, y);
    ctx.lineTo(x + radius, y);
    ctx.moveTo(x, y - radius);
    ctx.lineTo(x, y + radius);
    ctx.setLineDash([]);
    ctx.strokeStyle = "#000";
    ctx.lineWidth = 3 * density;
    ctx.stroke();
    ctx.strokeStyle = "#fff";
    ctx.lineWidth = density;
    ctx.stroke();
  }

  function current() {
    return drawing().drafts[toolSelect.value];
  }

  function guideBudget() {
    return Math.min(maxGuidePoints, maxTotalGuidePoints - session.shapes.guide.reduce((sum, guide) => sum + guide.length, 0));
  }

  function update(message = "") {
    const tool = toolSelect.value;
    const { shapes } = drawing();
    const points = current();
    const guide = tool === "guide";
    const anyDraft = [session, ...session.regions].some(({ drafts }) => Object.values(drafts).some((points) => points.length));
    const incompleteRegion = session.regions.findIndex(({ shapes }) => !shapes.target.length || !shapes.sampling.length);
    const targetReady = session.shapes.target.length > 0;
    element("remove-tool-help").textContent = (region() ? regionalTools : tools)[tool].help;
    finish.textContent = guide ? "Finish line" : "Finish shape";
    finish.disabled = guide ? points.length < 2 : points.length < 3 || Math.abs(polygonArea(points)) < 0.000001;
    clear.disabled = undo.disabled = !points.length && !shapes[tool].length;
    copy.disabled = !targetReady || anyDraft || incompleteRegion !== -1 || !grain.validity.valid;
    element("remove-status").textContent = message || (points.length ? `${points.length} points in progress.`
      : anyDraft ? "Finish or clear the remaining draft shapes."
        : !targetReady ? "Trace and finish the whole removal target to create a request."
          : incompleteRegion !== -1 ? `Finish the target and donors for Region ${incompleteRegion + 1}.`
            : "Removal ready.");
    paint();
  }

  function markChanged() {
    session.generation++;
    request.hidden = true;
    request.value = "";
    copyStatus.textContent = "";
  }

  function addPoint(point) {
    const tool = toolSelect.value;
    const points = current();
    const previous = points.at(-1);
    if (previous && previous[0] === point[0] && previous[1] === point[1]) return;
    session.cursor = point;
    if (tool === "guide" && (session.shapes.guide.length === maxGuides || points.length >= guideBudget())) {
      update("Continuation line limit reached. Finish this line or clear a line to make room.");
      return;
    }
    if (tool !== "guide" && drawing().shapes[tool].length === maxPolygons) {
      update("Shape limit reached for this tool. Undo a shape to make room.");
      return;
    }
    if (points.length === 2048) {
      update("Shape point limit reached. Finish this shape.");
      return;
    }
    points.push(point);
    markChanged();
    update();
  }

  function position(event) {
    return framePoint(event.clientX, event.clientY, overlay.getBoundingClientRect(), image);
  }

  function announceCursor() {
    const [x, y] = session.cursor.map(Math.floor);
    cursorStatus.textContent = `Column ${x}, row ${y} in the ${image.width} by ${image.height} frame.`;
  }

  overlay.addEventListener("pointerdown", (event) => {
    if (!session || event.button !== 0 || session.pointer) return;
    overlay.focus({ preventScroll: true });
    overlay.setPointerCapture(event.pointerId);
    session.pointer = { id: event.pointerId, length: current().length, x: event.clientX, y: event.clientY };
    addPoint(position(event));
  });
  overlay.addEventListener("pointermove", (event) => {
    const pointer = session?.pointer;
    if (pointer?.id !== event.pointerId) return;
    if (Math.hypot(event.clientX - pointer.x, event.clientY - pointer.y) < 8) return;
    pointer.x = event.clientX;
    pointer.y = event.clientY;
    addPoint(position(event));
  });
  overlay.addEventListener("pointerup", (event) => {
    if (session?.pointer?.id !== event.pointerId) return;
    session.pointer = null;
    addPoint(position(event));
  });
  function cancelPointer(event) {
    if (session?.pointer?.id !== event.pointerId) return;
    current().length = session.pointer.length;
    session.pointer = null;
    markChanged();
    update();
  }
  overlay.addEventListener("pointercancel", cancelPointer);
  overlay.addEventListener("lostpointercapture", cancelPointer);
  overlay.addEventListener("focus", () => {
    if (!session) return;
    session.cursor ??= [image.width / 2, image.height / 2];
    announceCursor();
    paint();
  });
  overlay.addEventListener("blur", () => { if (session) paint(); });
  overlay.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.key === " ") {
      addPoint(session.cursor);
    } else if (event.key.startsWith("Arrow")) {
      const [x, y] = session.cursor;
      const step = event.shiftKey ? 20 : 2;
      const dx = Number(event.key === "ArrowRight") - Number(event.key === "ArrowLeft");
      const dy = Number(event.key === "ArrowDown") - Number(event.key === "ArrowUp");
      const bounds = { left: 0, top: 0, width: image.width, height: image.height };
      session.cursor = framePoint(x + dx * step, y + dy * step, bounds, image);
      announceCursor();
      paint();
    } else return;
    event.preventDefault();
  });

  toolSelect.addEventListener("change", () => {
    // A second input may switch tools during a touch stroke.
    session.pointer = null;
    update();
  });
  regionSelect.addEventListener("change", updateScope);
  addRegion.addEventListener("click", () => {
    const count = session.regions.push(emptyDrawing(Object.keys(regionalTools)));
    markChanged();
    updateRegionOptions(String(count - 1));
    toolSelect.focus();
  });
  deleteRegion.addEventListener("click", () => {
    session.regions.splice(Number(regionSelect.value), 1);
    markChanged();
    updateRegionOptions();
    addRegion.focus();
  });
  grain.addEventListener("input", () => { markChanged(); update(); });
  finish.addEventListener("click", () => {
    const tool = toolSelect.value;
    const { shapes, drafts } = drawing();
    const count = shapes[tool].push(current());
    drafts[tool] = [];
    markChanged();
    const noun = tool === "guide" ? "line" : "shape";
    update(`${count} ${noun}${count === 1 ? "" : "s"} ready.`);
  });
  undo.addEventListener("click", () => {
    const tool = toolSelect.value;
    if (current().length) current().pop();
    else drawing().shapes[tool].pop();
    markChanged();
    update();
  });
  clear.addEventListener("click", () => {
    const tool = toolSelect.value;
    const { shapes, drafts } = drawing();
    drafts[tool] = [];
    shapes[tool] = [];
    markChanged();
    update();
  });
  copy.addEventListener("click", async () => {
    const draft = session;
    const generation = draft.generation;
    const message = removeRequest({
      project: draft.project, slot: draft.slot, shapes: draft.shapes,
      grain: grain.valueAsNumber, donorRegions: draft.regions.map(({ shapes }) => shapes),
    });
    try {
      await navigator.clipboard.writeText(message);
      if (session === draft && draft.generation === generation) copyStatus.textContent = "Agent request copied.";
    } catch {
      if (session !== draft || draft.generation !== generation) return;
      request.value = message;
      request.hidden = false;
      copyStatus.textContent = "Select and copy the request below.";
      request.focus();
      request.select();
    }
  });

  const resize = new ResizeObserver(fit);
  dialog.addEventListener("close", () => {
    if (dialog.open) return;
    resize.disconnect();
    session = undefined;
    image.width = 1;
    image.height = 1;
    overlay.width = 1;
    overlay.height = 1;
    request.value = "";
    cursorStatus.textContent = "";
  });
  return {
    open(project, slot, revisionLabel) {
      session = {
        project, slot, generation: 0, regions: [], ...emptyDrawing(Object.keys(tools)),
      };
      grain.value = "1";
      element("remove-revision").textContent = `${revisionLabel} · ${slot.frame.width} × ${slot.frame.height}`;
      image.width = slot.frame.width;
      image.height = slot.frame.height;
      image.getContext("2d", { colorSpace: "srgb" }).drawImage(slot.canvas, 0, 0);
      markChanged();
      updateRegionOptions();
      dialog.showModal();
      resize.observe(stage);
      fit();
    },
    checkProject(project) {
      if (session && dialog.open && (session.project.key !== project?.key
          || !Object.hasOwn(project.manifest.revisions, session.slot.id))) dialog.close();
    },
  };
}
