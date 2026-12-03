import { For } from "solid-js";
import type { ComparisonMode, McpActions, McpView, PhotoPreview } from "./view-state";

const modes: readonly { id: ComparisonMode; label: string }[] = [
  { id: "pair", label: "Side by side" },
  { id: "wipe", label: "Wipe" },
  { id: "baseline", label: "Baseline" },
  { id: "candidate", label: "Revision" },
];

export function Comparison(props: {
  view: McpView["comparison"];
  actions: () => McpActions["comparison"];
}) {
  const view = props.view;
  const inspectLabel = () => (view.inspecting ? "Exit inspection" : "Inspect");
  const wipeUnsupported = () => view.hasPair && !view.canWipe;
  return (
    <section class="comparison" aria-label="Photograph comparison">
      <div class="comparison-toolbar">
        <div class="view-modes" role="group" aria-label="Comparison view">
          <For each={modes}>
            {(mode) => (
              <button
                type="button"
                data-view={mode.id}
                aria-pressed={view.mode === mode.id}
                aria-controls="photo-stage"
                disabled={!view.hasPair || (mode.id === "wipe" && !view.canWipe)}
                title={
                  mode.id === "wipe" && wipeUnsupported()
                    ? "Wipe requires matching frame geometry"
                    : undefined
                }
                onClick={() => props.actions().changeMode(mode.id)}
              >
                {mode.label}
              </button>
            )}
          </For>
        </div>
        <button
          id="inspect"
          class="inspect-button"
          type="button"
          aria-controls="photo-stage"
          title={inspectLabel()}
          disabled={!view.hasPair && !view.inspecting}
          onClick={() => props.actions().inspect()}
        >
          <span class="inspect-icon" aria-hidden="true"></span>
          <span id="inspect-label">{inspectLabel()}</span>
        </button>
      </div>

      <p id="pan-help" class="visually-hidden">
        Use + or − to zoom, 0 to fit, 1 for actual size, and the arrow keys to pan after zooming.
      </p>
      <div
        id="photo-stage"
        class="photo-stage"
        data-view={view.mode}
        aria-label="Preview inspection"
        role="group"
        aria-describedby="pan-help"
        aria-busy={view.busy}
        tabindex={view.hasPair ? 0 : -1}
      >
        <PhotoPane side="baseline" preview={view.a} hidden={view.mode === "candidate"} />
        <PhotoPane side="candidate" preview={view.b} hidden={view.mode === "baseline"} />
        <div id="wipe-widget" class="wipe-widget" hidden={view.mode !== "wipe" || !view.hasPair}>
          <div class="wipe-line"></div>
          <div class="wipe-handle" aria-hidden="true">
            <span class="chevron left"></span>
            <span class="chevron right"></span>
          </div>
          <label for="wipe" class="visually-hidden">
            Width of baseline in the wipe comparison
          </label>
          <input id="wipe" class="visually-hidden" type="range" min="0" max="100" value="50" />
        </div>
        <div id="preview-status" class="preview-status" hidden={!view.message}>
          <p id="preview-message" role="status">
            {view.message}
          </p>
          <button
            id="preview-retry"
            type="button"
            hidden={!view.retry}
            onClick={() => props.actions().retry()}
          >
            Retry preview
          </button>
        </div>
      </div>

      <div class="inspection-toolbar">
        <div class="zoom-controls" role="group" aria-label="Preview zoom">
          <button
            id="zoom-out"
            class="icon-button"
            type="button"
            aria-label="Zoom out"
            title="Zoom out (−)"
            disabled={!view.zoom.canOut}
            onClick={() => props.actions().zoom(-1)}
          >
            −
          </button>
          <output id="zoom-level" aria-label="Preview magnification">
            {view.zoom.readout}
          </output>
          <button
            id="zoom-in"
            class="icon-button"
            type="button"
            aria-label="Zoom in"
            title="Zoom in (+)"
            disabled={!view.zoom.canIn}
            onClick={() => props.actions().zoom(1)}
          >
            +
          </button>
          <button
            id="zoom-fit"
            type="button"
            title="Fit preview (0)"
            disabled={!view.zoom.canFit}
            onClick={() => props.actions().fit()}
          >
            Fit
          </button>
          <button
            id="zoom-actual"
            type="button"
            title="Actual size (1)"
            aria-label="Actual size, one preview pixel per screen pixel"
            aria-pressed={view.zoom.actual}
            disabled={!view.zoom.canActual}
            onClick={() => props.actions().actual()}
          >
            1:1
          </button>
        </div>
        <span id="preview-detail">{view.detail}</span>
      </div>
    </section>
  );
}

function PhotoPane(props: {
  side: "baseline" | "candidate";
  preview: PhotoPreview;
  hidden: boolean;
}) {
  const side = props.side;
  const preview = () => props.preview;
  const baseline = side === "baseline";
  const imageLabel = baseline ? "Baseline preview" : "Revision preview";
  return (
    <figure
      class={`photo-pane ${side}-pane`}
      aria-labelledby={`${side}-caption`}
      hidden={props.hidden}
    >
      <div class="photo-window">
        <img
          id={`${side}-photo`}
          alt={preview().label ? `${imageLabel}, ${preview().label}` : imageLabel}
          draggable={false}
          src={preview().url}
          hidden={!preview().url}
        />
      </div>
      <figcaption class="photo-caption" id={`${side}-caption`}>
        <span class="photo-key" aria-hidden="true">
          {baseline ? "A" : "B"}
        </span>
        <span>
          <span class="caption-role">{baseline ? "Compared against" : "Revision"}</span>
          <span id={`${side}-label`} class="caption-label" title={preview().revision}>
            {preview().label}
          </span>
        </span>
      </figcaption>
    </figure>
  );
}
