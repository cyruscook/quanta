import type { ViewerView } from "./view-state";

export function PhotoReview({ panels, build, authoring }: Pick<ViewerView, "panels" | "build" | "authoring">) {
  return (
    <section class="review" aria-label="Photograph review">
      <header class="review-focus" id="review-focus" hidden={!panels.reviewing || panels.clean}>
        <div class="review-focus-copy">
          <p id="review-title"></p>
          <h2 id="review-item-title"></h2>
        </div>
        <div class="review-focus-actions">
          <div class="review-display" role="group" aria-label="Photograph view">
            <button id="review-view-pair" type="button" aria-controls="comparison-photos" aria-pressed="true">Side by side</button>
            <button id="review-view-baseline" type="button" aria-pressed="false">Compared against</button>
            <button id="review-view-candidate" type="button" aria-pressed="false">Revision</button>
          </div>
          <button id="review-fullscreen" type="button" aria-haspopup="dialog">Fullscreen</button>
        </div>
      </header>
      <div class="comparison" id="comparison" hidden={panels.reviewing} aria-label="Comparison controls">
        <div class="reference-group" role="group" aria-label="A/B comparison">
          <div class="reference" id="reference-a">
            <button id="view-a" class="reference-view" type="button" aria-label="A, view baseline" aria-pressed="false">
              <span class="side-key" aria-hidden="true">A</span>
              <span class="reference-text"><span id="name-a">Baseline</span><span class="assigned-name" id="name-a-assigned" hidden></span><code id="id-a"></code></span>
            </button>
            <button id="copy-a" class="icon-button copy" type="button" aria-label="Copy A revision ID" title="Copy A revision ID"><span class="copy-symbol" aria-hidden="true"></span></button>
          </div>
          <div class="reference" id="reference-b">
            <button id="view-b" class="reference-view" type="button" aria-label="B, view selected revision" aria-pressed="true">
              <span class="side-key" aria-hidden="true">B</span>
              <span class="reference-text"><span id="name-b">Candidate</span><span class="assigned-name" id="name-b-assigned" hidden></span><code id="id-b"></code></span>
            </button>
            <button id="copy-b" class="icon-button copy" type="button" aria-label="Copy B revision ID" title="Copy B revision ID"><span class="copy-symbol" aria-hidden="true"></span></button>
          </div>
          <button id="side-by-side" type="button" aria-controls="comparison-photos" aria-pressed="false" disabled>Side by side</button>
        </div>
        <div class="baseline-controls" role="group" aria-label="Select comparison baseline">
          <button id="compare-parent" type="button" aria-pressed="false">Compare with Parent</button>
          <button id="compare-saved" type="button" aria-pressed="false">Compare with Saved</button>
          <label class="visually-hidden" for="baseline">Other baseline</label>
          <select id="baseline" title="Select another baseline"></select>
        </div>
      </div>

      <div class="viewport" id="viewport" data-surround="neutral">
        <div class="photo-inner" id="photo-inner">
          <div id="photo" class="photo" data-alpha="neutral" hidden></div>
        </div>
        <div class="comparison-photos" id="comparison-photos" aria-label="Side-by-side revision previews" role="group" hidden>
          <section class="comparison-pane" aria-labelledby="comparison-label-a">
            <h2 id="comparison-label-a" class="pane-label">
              <span id="comparison-caption-a"></span>
              <span class="assigned-name" id="comparison-caption-a-assigned" hidden></span>
            </h2>
            <div class="image-area" id="comparison-area-a">
              <div id="comparison-photo-a" class="photo" data-alpha="neutral" hidden></div>
              <p id="comparison-message-a" class="preview-message" role="status" hidden></p>
            </div>
          </section>
          <section class="comparison-pane" aria-labelledby="comparison-label-b">
            <h2 id="comparison-label-b" class="pane-label">
              <span id="comparison-caption-b"></span>
              <span class="assigned-name" id="comparison-caption-b-assigned" hidden></span>
            </h2>
            <div class="image-area" id="comparison-area-b">
              <div id="comparison-photo-b" class="photo" data-alpha="neutral" hidden></div>
              <p id="comparison-message-b" class="preview-message" role="status" hidden></p>
            </div>
          </section>
        </div>
        <div id="preview-message" class="preview-message" role="status" hidden></div>
      </div>

      <div class="preview-footer">
        <div class="preview-zoom" id="preview-zoom" role="group" aria-label="Preview zoom">
          <button id="zoom-out" type="button" aria-label="Zoom out" title="Zoom out" disabled>−</button>
          <output id="zoom-level" class="zoom-level" aria-label="Preview magnification relative to fit">—</output>
          <button id="zoom-in" type="button" aria-label="Zoom in" title="Zoom in" disabled>+</button>
          <button id="zoom-fit" class="zoom-fit" type="button" aria-label="Fit preview to view" aria-pressed="false" disabled>Fit</button>
        </div>
        <div class="preview-details" role="group" aria-label="Preview details" tabindex={0}>
          <span id="preview-status" aria-live="polite"></span>
          <span id="geometry-status"></span>
          <span id="version" class="build" title={build.commit}>{build.label}</span>
        </div>
      </div>
      <div class="view-toolbar" id="view-toolbar">
        <button id="fullscreen-view" type="button" aria-haspopup="dialog">Fullscreen</button>
        <button id="clean-view" type="button">{panels.clean ? "Exit clean view" : <>Clean view <kbd aria-hidden="true">F</kbd></>}</button>
        <button id="show-selection" type="button" aria-haspopup="dialog" hidden={!authoring.editable}>Select subject…</button>
        <button id="show-grade" type="button" aria-haspopup="dialog" hidden={!authoring.canGrade}>Suggest grade…</button>
        <button id="show-remove" type="button" aria-haspopup="dialog" disabled>Remove…</button>
        <button id="toggle-history" type="button" aria-controls="history" hidden={panels.reviewing} aria-expanded={panels.history}>{panels.history ? "Hide revisions" : "Show revisions"}</button>
        <button id="toggle-inspector" type="button" aria-controls="inspector" hidden={panels.reviewing} aria-expanded={panels.inspector}>{panels.inspector ? "Hide inspector" : "Show inspector"}</button>
        <label class="compact-control">Proof
          <select id="print-proof" aria-label="Print proof">
            <option value="">Off</option><option value="fogra39_coated">FOGRA39 coated</option>
          </select>
        </label>
        <label class="compact-control">Surround
          <select id="surround" aria-label="Surround">
            <option value="neutral">Neutral</option><option value="dark">Dark gray</option>
            <option value="white">White</option><option value="black">Black</option>
          </select>
        </label>
        <label class="compact-control">Transparency
          <select id="alpha" aria-label="Transparency background">
            <option value="neutral">Neutral</option><option value="checkerboard">Checkerboard</option>
            <option value="white">White</option><option value="black">Black</option>
            <option value="custom">Custom</option>
          </select>
        </label>
        <input id="alpha-color" type="color" value="#777777" aria-label="Custom transparency background" hidden />
      </div>
    </section>
  );
}
