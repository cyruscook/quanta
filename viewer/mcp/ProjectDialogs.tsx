import { FeedbackSummary } from "../review/FeedbackSummary";
import type { McpView, McpActions } from "./view-state";

export function ProjectDecision(props: {
  view: McpView["project"]["decision"];
  actions: () => McpActions["project"];
}) {
  const view = props.view;
  return (
    <section id="project-decision" aria-labelledby="decision-heading" hidden={!view.active}>
      <h2 id="decision-heading">{view.saved ? "Saved version" : "Choose this version"}</h2>
      <p id="decision-description">{view.description}</p>
      <div class="project-actions">
        <button
          id="approve-revision"
          class="primary"
          type="button"
          disabled={view.busy || view.saved || !view.active}
          onClick={() => props.actions().approve()}
        >
          Save this revision
        </button>
        <button
          id="export-revision"
          type="button"
          disabled={view.busy}
          onClick={() => props.actions().export()}
        >
          Export this revision
        </button>
        <button
          id="refine-revision"
          type="button"
          disabled={view.busy}
          onClick={() => props.actions().refine()}
        >
          Develop another version
        </button>
      </div>
      <p id="decision-status" role="status">
        {view.status}
      </p>
    </section>
  );
}

export function ExportDialog() {
  return (
    <dialog id="export-dialog" aria-labelledby="export-heading">
      <div class="summary-header">
        <h2 id="export-heading">Export photograph</h2>
        <button class="icon-button" id="export-close" type="button" aria-label="Close export">
          ×
        </button>
      </div>
      <div class="export-body">
        <p id="export-source"></p>
        <label for="export-format">File format</label>
        <select id="export-format">
          <option value="jpeg">JPEG · 8-bit</option>
          <option value="png">PNG · 8-bit</option>
          <option value="tiff">TIFF · 16-bit</option>
        </select>
        <label for="export-profile">Color profile</label>
        <select id="export-profile">
          <option value="srgb">sRGB</option>
          <option value="display_p3">Display P3</option>
        </select>
        <button class="primary" id="export-create" type="button">
          Export full resolution
        </button>
        <p id="export-status" role="status"></p>
        <div id="delivery" hidden>
          <p id="delivery-name"></p>
          <p id="delivery-path"></p>
          <button id="delivery-open" type="button" hidden>
            Open exported file
          </button>
          <button id="delivery-download" type="button">
            Prepare download
          </button>
          <a id="delivery-link" hidden>
            Download photograph
          </a>
        </div>
      </div>
    </dialog>
  );
}

export function FeedbackDialog(props: { view: McpView["summary"]; actions: () => McpActions }) {
  const view = props.view;
  return (
    <dialog
      id="review-summary"
      aria-labelledby="review-summary-heading"
      aria-describedby="review-summary-description"
    >
      <div class="summary-header">
        <div>
          <h2 id="review-summary-heading">{view.title}</h2>
          <p id="review-summary-description">{view.description}</p>
        </div>
        <button
          id="review-summary-close"
          class="icon-button"
          type="button"
          aria-label="Close feedback summary"
          autofocus
          onClick={() => props.actions().closeSummary()}
        >
          ×
        </button>
      </div>
      <ol id="review-summary-items">
        <FeedbackSummary
          entries={view.entries}
          editable={!view.submitted}
          busy={view.saving}
          emptyClass="summary-empty"
          edit={(index) => props.actions().editComment(index)}
        />
      </ol>
      <div class="summary-footer" hidden={view.submitted}>
        <p id="review-submit-error" class="feedback-error" role="alert" hidden={!view.error}>
          {view.error}
        </p>
        <button
          id="review-submit"
          type="button"
          class="primary"
          disabled={!view.canSubmit}
          onClick={() => void props.actions().submit()}
        >
          {view.saving ? "Submitting…" : "Submit feedback"}
        </button>
      </div>
    </dialog>
  );
}
