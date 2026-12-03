export type ZoomDirection = "out" | "in" | "fit";

export interface ZoomView {
  canZoomOut: boolean;
  canZoomIn: boolean;
  canFit: boolean;
  isFit: boolean;
  level: string;
  visible: boolean;
}

export interface ViewingOptions {
  surround: string;
  alpha: string;
  alphaColor: string;
}

export function PreviewZoom(props: {
  fullscreen?: boolean;
  view: ZoomView;
  step: (direction: ZoomDirection) => void;
}) {
  const prefix = props.fullscreen ? "fullscreen-" : "";
  const view = props.view;
  return (
    <div
      class="preview-zoom"
      id={`${prefix}preview-zoom`}
      role="group"
      aria-label={props.fullscreen ? "Fullscreen preview zoom" : "Preview zoom"}
      hidden={!view.visible}
    >
      <button
        id={`${prefix}zoom-out`}
        type="button"
        aria-label="Zoom out"
        title="Zoom out"
        disabled={!view.canZoomOut}
        onClick={() => props.step("out")}
      >
        −
      </button>
      <output
        id={`${prefix}zoom-level`}
        class="zoom-level"
        aria-label="Preview magnification relative to fit"
      >
        {view.level}
      </output>
      <button
        id={`${prefix}zoom-in`}
        type="button"
        aria-label="Zoom in"
        title="Zoom in"
        disabled={!view.canZoomIn}
        onClick={() => props.step("in")}
      >
        +
      </button>
      <button
        id={`${prefix}zoom-fit`}
        class="zoom-fit"
        type="button"
        aria-label="Fit preview to view"
        aria-pressed={view.isFit}
        disabled={!view.canFit}
        onClick={() => props.step("fit")}
      >
        Fit
      </button>
    </div>
  );
}

export function PreviewSurface(props: { id: string; viewing: ViewingOptions }) {
  return (
    <div
      id={props.id}
      class="photo"
      data-alpha={props.viewing.alpha}
      style={{ "--custom-alpha-background": props.viewing.alphaColor }}
      hidden
    />
  );
}
