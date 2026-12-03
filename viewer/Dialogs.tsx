export function Dialogs() {
  return (
    <>
      <dialog id="review-summary" class="review-summary" aria-labelledby="review-summary-heading">
        <header class="dialog-heading">
          <h2 id="review-summary-heading">Submit feedback</h2>
          <form method="dialog"><button type="submit" autofocus>Close</button></form>
        </header>
        <p id="review-summary-description"></p>
        <ol id="review-summary-items" class="review-summary-items"></ol>
        <p id="review-submit-error" class="review-feedback-error" role="alert" hidden></p>
        <div class="review-summary-actions">
          <button id="review-submit" class="primary" type="button">Submit feedback</button>
        </div>
      </dialog>

      <dialog id="fullscreen" class="fullscreen-dialog" aria-labelledby="fullscreen-heading">
        <div class="fullscreen-stage" id="fullscreen-stage">
          <header class="fullscreen-header">
            <h2 id="fullscreen-heading" class="pane-label">
              <span id="fullscreen-caption"></span>
              <span class="assigned-name" id="fullscreen-caption-assigned" hidden></span>
            </h2>
            <div class="preview-zoom" id="fullscreen-preview-zoom" role="group" aria-label="Fullscreen preview zoom">
              <button id="fullscreen-zoom-out" type="button" aria-label="Zoom out" title="Zoom out" disabled>−</button>
              <output id="fullscreen-zoom-level" class="zoom-level" aria-label="Preview magnification relative to fit">—</output>
              <button id="fullscreen-zoom-in" type="button" aria-label="Zoom in" title="Zoom in" disabled>+</button>
              <button id="fullscreen-zoom-fit" class="zoom-fit" type="button" aria-label="Fit preview to view" aria-pressed="false" disabled>Fit</button>
            </div>
            <button id="actual-pixels" type="button" aria-pressed="false">Actual pixels</button>
            <button id="exit-fullscreen" type="button" autofocus>Exit fullscreen</button>
          </header>
          <p id="actual-pixel-status" role="status" hidden></p>
          <div class="viewport" id="fullscreen-viewport" data-surround="neutral">
            <div id="actual-pixel-area" tabindex={0} aria-label="Full-resolution photograph" hidden></div>
            <div class="photo-inner image-area" id="fullscreen-area">
              <div class="photo" id="fullscreen-photo" data-alpha="neutral" hidden></div>
              <p id="fullscreen-message" class="preview-message" role="status" hidden></p>
            </div>
          </div>
        </div>
      </dialog>
      <dialog id="help" aria-labelledby="help-heading">
        <header class="dialog-heading"><h2 id="help-heading">Viewer help</h2><form method="dialog"><button type="submit" aria-label="Close help">Close</button></form></header>
        <h3>Keyboard</h3>
        <dl class="key-list">
          <div><dt><kbd>↑</kbd> <kbd>↓</kbd></dt><dd>Select a revision in the current view</dd></div>
          <div><dt><kbd>←</kbd> <kbd>→</kbd></dt><dd>Go up a level or browse children from a revision row</dd></div>
          <div><dt><kbd>A</kbd> <kbd>B</kbd> <kbd>Space</kbd></dt><dd>View either side or switch between them</dd></div>
        </dl>
        <h3>Zoom and pan</h3>
        <p>Use the zoom buttons or scroll over a preview to magnify it. The zoom readout is relative to Fit. Drag a zoomed photograph to pan, or focus it and use the arrow keys.</p>
        <h3>Color viewing</h3>
        <p>For critical color work, use a calibrated, profiled display. Keep room lighting stable, avoid glare and turn off screen tinting while judging color.</p>
        <h3>Snapshot import</h3>
        <p>Open a copied <code>.quanta</code> folder or a project archive exported by the viewer.</p>
      </dialog>
      <dialog id="copy-dialog" aria-labelledby="copy-heading">
        <header class="dialog-heading"><h2 id="copy-heading">Copy revision ID</h2><form method="dialog"><button type="submit">Close</button></form></header>
        <label class="visually-hidden" for="copy-value">Full revision ID</label>
        <input id="copy-value" type="text" readonly />
      </dialog>
      <dialog id="export-dialog" aria-labelledby="export-heading">
        <header class="dialog-heading">
          <h2 id="export-heading">Export image</h2>
          <form method="dialog"><button id="close-export" type="submit">Close</button></form>
        </header>
        <label class="export-revision" id="export-revision">Revision
          <select id="export-revision-select" aria-describedby="export-dimensions" autofocus></select>
        </label>
        <p id="export-dimensions" role="status"></p>
        <form id="export-form">
          <fieldset class="export-options" id="export-options" aria-label="Export settings">
            <label>Format <select id="export-format">
              <option value="png">PNG</option><option value="jpeg">JPEG</option><option value="tiff">TIFF</option>
            </select></label>
            <label>Color profile <select id="export-profile">
              <option value="srgb">sRGB</option><option value="display_p3">Display P3</option><option value="linear_srgb">Linear sRGB</option>
            </select></label>
            <label>Gamut mapping <select id="export-gamut">
              <option value="">Profile default</option><option value="luminance_preserving">Preserve luminance</option><option value="clip">Clip channels</option>
            </select></label>
            <label>Bit depth <select id="export-depth">
              <option value="8">8-bit</option><option value="16">16-bit</option>
            </select></label>
            <label>Alpha <select id="export-alpha">
              <option value="auto">Automatic</option><option value="straight">Preserve transparency</option>
              <option value="composite_white">Composite over white</option>
            </select></label>
            <label id="export-compression-label">Compression <select id="export-compression"></select></label>
            <label id="export-quality-label" hidden>JPEG quality
              <input id="export-quality" type="number" min="1" max="100" value="90" required />
            </label>
            <label>Metadata <select id="export-metadata">
              <option value="color_only">Output color only</option><option value="strip">Strip metadata</option>
            </select></label>
          </fieldset>
          <p id="export-status" role="status"></p>
          <div class="export-actions">
            <button id="download-export" type="submit" class="primary">Download image</button>
            <button id="copy-export" type="button">Copy agent request</button>
          </div>
          <p id="export-copy-status" role="status"></p>
          <label class="visually-hidden" for="export-request">Agent export request</label>
          <textarea id="export-request" rows={6} readonly hidden></textarea>
        </form>
      </dialog>
      <dialog id="selection-dialog" aria-labelledby="selection-heading">
        <header class="dialog-heading">
          <h2 id="selection-heading">Select subject</h2>
          <form method="dialog"><button type="submit">Close</button></form>
        </header>
        <div class="dialog-tools">
          <label>Click mode <select id="selection-mode">
            <option value="include">Include</option>
            <option value="exclude">Exclude</option>
          </select></label>
          <button id="selection-undo" type="button" disabled>Undo point</button>
          <button id="selection-preview" type="button" disabled>Preview mask</button>
        </div>
        <div class="selection-stage">
          <canvas id="selection-canvas" tabindex={0} aria-label="Place selection points on the photograph" aria-describedby="selection-instructions"></canvas>
        </div>
        <p id="selection-instructions">Click to place an include or exclude point. Use the arrow keys and Space to place points with the keyboard.</p>
        <p id="selection-status" role="status"></p>
        <form id="selection-form" class="dialog-actions">
          <label>Exposure (EV) <input id="selection-exposure" type="number" min="-6" max="6" value="0.35" step="any" required /></label>
          <button id="selection-apply" type="submit" class="primary" disabled>Apply masked exposure</button>
        </form>
      </dialog>
      <dialog id="grade-dialog" aria-labelledby="grade-heading">
        <header class="dialog-heading">
          <h2 id="grade-heading">Suggest grade</h2>
          <form method="dialog"><button type="submit">Close</button></form>
        </header>
        <form id="grade-form" class="dialog-actions">
          <label>Strength <input id="grade-strength" type="number" min="0" max="1" value="0.45" step="any" required /></label>
          <label>Mask <select id="grade-mask"></select></label>
          <button id="grade-submit" class="primary" type="submit">Create candidate</button>
        </form>
        <p id="grade-status" role="status"></p>
      </dialog>
    </>
  );
}
