import { For } from "solid-js";
import type { McpView, McpActions } from "./view-state";

export function Studio(props: {
  examplePhoto: string;
  active: boolean;
  view: McpView["studio"];
  project: McpView["project"];
  actions: () => McpActions;
}) {
  const view = props.view;
  return (
    <section
      id="studio"
      hidden={!props.active}
      aria-labelledby="studio-title"
      aria-busy={view.busy || undefined}
    >
      <div class="studio-hero">
        <img id="studio-photo" src={props.examplePhoto} alt="Sea stacks and surf at dusk" />
        <div class="studio-caption">
          <h1 id="studio-title">Photo studio</h1>
          <span id="studio-photo-name"></span>
        </div>
      </div>
      <section id="brief-panel" aria-labelledby="brief-heading" hidden>
        <h2 id="brief-heading">Edit brief</h2>
        <label for="brief-text">Notes for this photograph</label>
        <textarea id="brief-text" rows={5} maxlength={16000} readonly></textarea>
        <button id="save-brief" class="primary" type="button" disabled>
          Save notes
        </button>
        <button id="reload-brief" type="button" hidden>
          Discard edits and reload
        </button>
        <p id="brief-status" role="status"></p>
      </section>
      <section id="project-panel" aria-labelledby="project-heading" hidden>
        <div class="studio-section">
          <h2 id="project-heading">Develop a photograph</h2>
        </div>
        <p id="project-help">
          Import a JPEG, PNG, TIFF, CR2, DNG or RAF up to 256 MiB. Quanta keeps a local copy of your
          original.
        </p>
        <details id="photo-source" open>
          <summary id="photo-source-label" hidden>
            Change photograph
          </summary>
          <div class="project-actions">
            <button type="button" id="use-current-photo" hidden>
              Edit this photo
            </button>
            <button type="button" id="choose-photo" class="primary">
              Upload photo
            </button>
            <input
              id="photo-upload"
              type="file"
              accept=".jpg,.jpeg,.png,.tif,.tiff,.dng,.cr2,.raf"
              hidden
            />
          </div>
          <details id="import-options">
            <summary>TIFF import options</summary>
            <label for="source-interpretation">Interpret untagged TIFF as</label>
            <select id="source-interpretation">
              <option value="">Use embedded profile</option>
              <option value="srgb-v1">sRGB</option>
              <option value="scene-linear-srgb-v1">Scene-linear sRGB</option>
              <option value="display-linear-srgb-v1">Display-linear sRGB</option>
            </select>
          </details>
          <label id="project-selector" hidden>
            Studio project<select id="project-choice"></select>
          </label>
        </details>
        <p id="project-progress" role="status"></p>
        <div id="project-controls" hidden>
          <label for="edit-brief">Editing brief</label>
          <textarea
            id="edit-brief"
            maxlength={4000}
            rows={3}
            placeholder="Lift the shadows and keep the warmth in the sky."
          ></textarea>
          <div class="project-actions">
            <button id="develop-brief" class="primary" type="button">
              Develop from brief
            </button>
            <button id="check-candidates" type="button">
              Check for reviews
            </button>
          </div>
          <p id="agent-progress" role="status" hidden></p>
          <details id="quick-adjust">
            <summary>Adjust exposure and color directly</summary>
            <label for="edit-exposure">
              Exposure{" "}
              <output id="exposure-value" for="edit-exposure">
                +0.35 EV
              </output>
            </label>
            <input id="edit-exposure" type="range" min="-4" max="4" step="0.05" value="0.35" />
            <label for="edit-saturation">
              Saturation{" "}
              <output id="saturation-value" for="edit-saturation">
                100%
              </output>
            </label>
            <input id="edit-saturation" type="range" min="0" max="200" step="1" value="100" />
            <button id="adjust-photo" type="button">
              Compare adjustment
            </button>
          </details>
          <div id="project-reviews">
            <For each={props.project.reviews}>
              {(review) => (
                <button type="button" onClick={() => props.actions().project.openReview(review.id)}>
                  {review.title || "Open comparison"}
                </button>
              )}
            </For>
          </div>
          <button id="export-head" type="button">
            Export saved version
          </button>
        </div>
      </section>
      <p id="photo-status" class="notice" role="status" hidden></p>
      <button id="open-original" type="button" hidden>
        Open file in desktop
      </button>
      <section aria-labelledby="recent-heading">
        <div class="studio-section">
          <h2 id="recent-heading">Recent reviews</h2>
          <button id="refresh-library" type="button">
            Refresh
          </button>
        </div>
        <div id="studio-reviews">
          <For
            each={view.visibleReviews}
            fallback={<p>Ask Quanta to compare revisions. Your comparisons will appear here.</p>}
          >
            {(review) => (
              <button type="button" onClick={() => props.actions().resumeReview(review)}>
                {review.title || "Photo review"}
                <small>
                  {review.projectName} · {review.count}{" "}
                  {review.count === 1 ? "comparison" : "comparisons"}
                </small>
              </button>
            )}
          </For>
        </div>
        <button
          id="toggle-reviews"
          type="button"
          aria-controls="studio-reviews"
          aria-expanded={view.allReviews}
          hidden={view.reviews.length <= 4}
          onClick={() => props.actions().toggleReviews()}
        >
          {view.allReviews ? "Show fewer reviews" : `Show all ${view.reviews.length} reviews`}
        </button>
      </section>
      <section aria-labelledby="workflow-heading">
        <div class="studio-section">
          <h2 id="workflow-heading">Photographic workflows</h2>
        </div>
        <label for="workflow-choice" class="visually-hidden">
          Choose a photographic workflow
        </label>
        <select
          id="workflow-choice"
          onChange={(event) => props.actions().selectWorkflow(event.currentTarget.value)}
        >
          <For each={view.workflows}>
            {(workflow) => (
              <option value={workflow.uri} selected={workflow.uri === view.workflow}>
                {workflow.name}
              </option>
            )}
          </For>
        </select>
        <p id="workflow-description">{view.workflowDescription}</p>
        <details id="workflow-details" hidden={!view.workflowGuidance}>
          <summary>Review guidance</summary>
          <p id="workflow-guidance">{view.workflowGuidance}</p>
        </details>
        <button
          id="workflow-draft"
          type="button"
          disabled={!view.canUseWorkflow}
          onClick={() => props.actions().useWorkflow()}
        >
          {view.workflowAction}
        </button>
      </section>
    </section>
  );
}
