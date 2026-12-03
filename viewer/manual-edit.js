import { drawFrame } from "./render-client.js";

export function bindManualEditor({ author, renderer, byId, current, applied, signal }) {
  const dialog = byId("manual-edit-dialog");
  const form = byId("manual-edit-form");
  const canvas = byId("manual-edit-canvas");
  const stage = byId("manual-edit-stage");
  const box = byId("manual-crop-box");
  const submit = byId("manual-edit-apply");
  const status = byId("manual-edit-status");
  const crop = byId("manual-crop-enabled");
  const fields = ["x", "y", "width", "height"];
  const field = (name) => byId(`manual-crop-${name}`);
  const bind = (element, name, listener) => element.addEventListener(name, listener, { signal });
  let session;

  function rectangle() {
    return Object.fromEntries(fields.map((name) => [name, field(name).valueAsNumber]));
  }

  function drawCrop() {
    if (!session?.width) return;
    const { width, height } = session;
    const rect = rectangle();
    const valid = Object.values(rect).every(Number.isInteger) && rect.x >= 0 && rect.y >= 0
      && rect.width > 0 && rect.height > 0 && rect.x + rect.width <= width && rect.y + rect.height <= height;
    box.hidden = !crop.checked || !valid;
    submit.disabled = session.busy || (crop.checked && !valid);
    if (!session.busy) status.textContent = !crop.checked ? `${width} × ${height} pixels`
      : valid ? `${rect.width} × ${rect.height} pixel crop` : `Keep the crop within ${width} × ${height} pixels.`;
    if (valid) Object.assign(box.style, {
      left: `${100 * rect.x / width}%`, top: `${100 * rect.y / height}%`,
      width: `${100 * rect.width / width}%`, height: `${100 * rect.height / height}%`,
    });
  }

  function setRectangle(rect) {
    for (const name of fields) field(name).value = rect[name];
    drawCrop();
  }

  function point(event) {
    const bounds = canvas.getBoundingClientRect();
    const scale = (position, start, length, pixels) =>
      Math.round(Math.max(0, Math.min(1, (position - start) / length)) * pixels);
    return {
      x: scale(event.clientX, bounds.left, bounds.width, session.width),
      y: scale(event.clientY, bounds.top, bounds.height, session.height),
    };
  }

  bind(byId("show-manual-edit"), "click", async () => {
    const working = current();
    if (!working || dialog.open) return;
    const active = session = { ...working, controller: new AbortController(), busy: true };
    const options = { signal: active.controller.signal };
    submit.disabled = true;
    stage.hidden = true;
    crop.checked = false;
    byId("manual-exposure").value = "0";
    status.textContent = "Preparing local preview…";
    dialog.showModal();
    try {
      const dimensions = await renderer.exportDimensions(active.revision, options);
      const preview = await renderer.render(active.revision, { long_edge: 1200 }, options);
      if (session !== active) return;
      Object.assign(active, dimensions, { busy: false });
      drawFrame(canvas, preview);
      stage.hidden = false;
      setRectangle({ x: 0, y: 0, width: active.width, height: active.height });
    } catch (error) {
      if (session === active) status.textContent = error.message ?? "The preview could not be prepared.";
    }
  });

  bind(dialog, "close", () => {
    session?.controller.abort();
    session = undefined;
  });
  bind(crop, "change", drawCrop);
  for (const name of fields) bind(field(name), "input", () => {
    crop.checked = true;
    drawCrop();
  });
  bind(stage, "pointerdown", (event) => {
    if (!session?.width || session.busy || !event.isPrimary || event.button !== 0) return;
    stage.setPointerCapture(event.pointerId);
    session.drag = { id: event.pointerId, ...point(event) };
  });
  bind(stage, "pointermove", (event) => {
    const start = session?.drag;
    if (start?.id !== event.pointerId) return;
    const end = point(event);
    if (end.x === start.x || end.y === start.y) return;
    crop.checked = true;
    setRectangle({
      x: Math.min(start.x, end.x), y: Math.min(start.y, end.y),
      width: Math.abs(end.x - start.x), height: Math.abs(end.y - start.y),
    });
  });
  for (const event of ["pointerup", "pointercancel", "lostpointercapture"]) {
    bind(stage, event, () => { if (session) session.drag = undefined; });
  }

  bind(form, "submit", async (event) => {
    event.preventDefault();
    const active = session;
    if (!active || submit.disabled) return;
    const edits = [];
    const ev = byId("manual-exposure").valueAsNumber;
    const insert = (type, params) => ({ action: "insert", node: {
      id: `${type}_${crypto.randomUUID().slice(0, 8)}`, type, version: 1, params,
    } });
    if (Number.isFinite(ev) && ev !== 0) edits.push(insert("exposure", { ev }));
    const rect = rectangle();
    if (crop.checked && (rect.x || rect.y || rect.width !== active.width || rect.height !== active.height)) {
      edits.push(insert("crop", rect));
    }
    if (!edits.length) {
      status.textContent = "Adjust exposure or choose a smaller crop.";
      return;
    }
    active.busy = true;
    submit.disabled = true;
    status.textContent = "Creating candidate…";
    try {
      const { result } = await author.run("apply", {
        document: active.document, base_revision: active.revision, edits,
      }, { signal: active.controller.signal });
      if (session !== active) return;
      dialog.close();
      applied(result.revision.id);
    } catch (error) {
      if (session === active) {
        active.busy = false;
        submit.disabled = false;
        status.textContent = error.message ?? "The edit could not be created.";
      }
    }
  });

  signal.addEventListener("abort", () => session?.controller.abort(), { once: true });
  return (projectKey) => {
    if (session && session.key !== projectKey) dialog.close();
  };
}
