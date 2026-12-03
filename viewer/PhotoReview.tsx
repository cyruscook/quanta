import { PreviewSurface, PreviewZoom, type ViewingOptions } from "./PreviewZoom";
import { ComparisonControls, type ComparisonActions } from "./ComparisonControls";
import type { ViewerActions, ViewerView } from "./view-state";

type Props = Pick<
  ViewerView,
  "panels" | "build" | "authoring" | "feedback" | "comparison" | "viewing" | "zoom"
> & {
  actions: () => ComparisonActions;
  viewPhoto: () => ViewerActions["viewPhoto"];
  setViewing: (options: Partial<ViewingOptions>) => void;
  toggleHistory: () => void;
};

export function PhotoReview({
  panels,
  build,
  authoring,
  feedback,
  comparison,
  actions,
  toggleHistory,
  viewing,
  viewPhoto,
  setViewing,
  zoom,
}: Props) {
  return (
    <section class="review" aria-label="Photograph review">
      <header class="review-focus" id="review-focus" hidden={!panels.reviewing}>
        <div class="review-focus-copy">
          <p id="review-title">{feedback.title}</p>
          <h2 id="review-item-title">{feedback.itemTitle}</h2>
        </div>
        <div class="review-focus-actions">
          <div class="review-display" role="group" aria-label="Photograph view">
            <button
              id="review-view-pair"
              type="button"
              aria-controls="comparison-photos"
              aria-pressed={comparison.mode === "pair"}
              onClick={() => actions().showPair()}
            >
              Side by side
            </button>
            <button
              id="review-view-baseline"
              type="button"
              aria-pressed={comparison.mode === "a"}
              onClick={() => actions().selectSide("a")}
            >
              Compared against
            </button>
            <button
              id="review-view-candidate"
              type="button"
              aria-pressed={comparison.mode === "b"}
              onClick={() => actions().selectSide("b")}
            >
              Revision
            </button>
          </div>
          <button
            id="review-fullscreen"
            type="button"
            aria-haspopup="dialog"
            onClick={() => actions().openFullscreen()}
          >
            Fullscreen
          </button>
        </div>
      </header>
      <ComparisonControls reviewing={panels.reviewing} view={comparison} actions={actions} />

      <div class="viewport" id="viewport" data-surround={viewing.surround}>
        <div class="photo-inner" id="photo-inner">
          <PreviewSurface id="photo" viewing={viewing} />
        </div>
        <div
          class="comparison-photos"
          id="comparison-photos"
          aria-label="Side-by-side revision previews"
          role="group"
          hidden
        >
          <ComparisonPane side="a" viewing={viewing} />
          <ComparisonPane side="b" viewing={viewing} />
        </div>
        <div id="preview-message" class="preview-message" role="status" hidden></div>
      </div>

      <div class="preview-footer">
        <PreviewZoom view={zoom.preview} step={(direction) => viewPhoto().zoom(false, direction)} />
        <div class="preview-details" role="group" aria-label="Preview details" tabindex={0}>
          <span id="preview-status" aria-live="polite"></span>
          <span id="geometry-status"></span>
          <span id="version" class="build" title={build.commit}>
            {build.label}
          </span>
        </div>
      </div>
      <div class="view-toolbar" id="view-toolbar">
        <button
          id="fullscreen-view"
          type="button"
          aria-haspopup="dialog"
          onClick={() => actions().openFullscreen()}
        >
          Fullscreen
        </button>
        <button
          id="show-manual-edit"
          type="button"
          aria-haspopup="dialog"
          hidden={!authoring.editable}
        >
          Adjust exposure and crop…
        </button>
        <button
          id="show-selection"
          type="button"
          aria-haspopup="dialog"
          hidden={!authoring.editable}
        >
          Select subject…
        </button>
        <button id="show-grade" type="button" aria-haspopup="dialog" hidden={!authoring.canGrade}>
          Suggest grade…
        </button>
        <button
          id="toggle-history"
          type="button"
          onClick={toggleHistory}
          aria-controls="history"
          hidden={panels.reviewing}
          aria-expanded={panels.history}
        >
          {panels.history ? "Hide revisions" : "Show revisions"}
        </button>
        <label class="compact-control">
          Proof
          <select
            id="print-proof"
            aria-label="Print proof"
            onChange={(event) => viewPhoto().setProof(event.currentTarget.value)}
          >
            <option value="">Off</option>
            <option value="fogra39_coated">FOGRA39 coated</option>
          </select>
        </label>
        <label class="compact-control">
          Surround
          <select
            id="surround"
            aria-label="Surround"
            onChange={(event) => setViewing({ surround: event.currentTarget.value })}
          >
            <option value="neutral">Neutral</option>
            <option value="dark">Dark gray</option>
            <option value="white">White</option>
            <option value="black">Black</option>
          </select>
        </label>
        <label class="compact-control">
          Transparency
          <select
            id="alpha"
            aria-label="Transparency background"
            onChange={(event) => setViewing({ alpha: event.currentTarget.value })}
          >
            <option value="neutral">Neutral</option>
            <option value="checkerboard">Checkerboard</option>
            <option value="white">White</option>
            <option value="black">Black</option>
            <option value="custom">Custom</option>
          </select>
        </label>
        <input
          id="alpha-color"
          type="color"
          value={viewing.alphaColor}
          onInput={(event) => setViewing({ alphaColor: event.currentTarget.value })}
          aria-label="Custom transparency background"
          hidden={viewing.alpha !== "custom"}
        />
      </div>
    </section>
  );
}

function ComparisonPane(props: { side: "a" | "b"; viewing: ViewingOptions }) {
  const side = props.side;
  return (
    <section class="comparison-pane" aria-labelledby={`comparison-label-${side}`}>
      <h2 id={`comparison-label-${side}`} class="pane-label">
        <span id={`comparison-caption-${side}`}></span>
        <span class="assigned-name" id={`comparison-caption-${side}-assigned`} hidden></span>
      </h2>
      <div class="image-area" id={`comparison-area-${side}`}>
        <PreviewSurface id={`comparison-photo-${side}`} viewing={props.viewing} />
        <p id={`comparison-message-${side}`} class="preview-message" role="status" hidden></p>
      </div>
    </section>
  );
}
