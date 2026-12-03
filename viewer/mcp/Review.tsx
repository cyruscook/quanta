import { Index } from "solid-js";
import type { McpView, McpActions } from "./view-state";
import { Comparison } from "./Comparison";

export function Review(props: {
  active: boolean;
  view: McpView["review"];
  comparison: McpView["comparison"];
  actions: () => McpActions;
}) {
  const view = props.view;
  return (
    <div id="review" hidden={!props.active}>
      <div class="review-heading">
        <div class="review-name">
          <h1 id="review-title">{view.title}</h1>
          <p id="project-name" hidden={!view.projectName}>
            {view.projectName}
          </p>
        </div>
        <div class="revision-navigation" role="group" aria-label="Review revisions">
          <span id="review-position" aria-live="polite">
            {view.position}
          </span>
          <div id="review-step-actions" class="revision-controls" hidden={view.labels.length <= 1}>
            <button
              id="review-previous"
              class="icon-button"
              type="button"
              aria-label="Previous revision"
              title="Previous revision"
              disabled={view.index === 0 || view.saving}
              onClick={() => props.actions().select(view.index - 1)}
            >
              <span class="chevron left" aria-hidden="true"></span>
            </button>
            <label for="review-items" class="visually-hidden">
              Choose revision
            </label>
            <select
              id="review-items"
              disabled={view.saving}
              onChange={(event) => props.actions().select(Number(event.currentTarget.value))}
            >
              <Index each={view.labels}>
                {(label, index) => (
                  <option value={index} selected={view.index === index}>
                    {index + 1}. {label()}
                  </option>
                )}
              </Index>
            </select>
            <button
              id="review-next"
              class="icon-button"
              type="button"
              aria-label="Next revision"
              title="Next revision"
              disabled={view.index >= view.labels.length - 1 || view.saving}
              onClick={() => props.actions().select(view.index + 1)}
            >
              <span class="chevron right" aria-hidden="true"></span>
            </button>
          </div>
        </div>
      </div>
      <p id="review-notice" class="notice" role="status" hidden={!view.notice}>
        {view.notice}
      </p>

      <div class="review-workspace">
        <Comparison view={props.comparison} actions={() => props.actions().comparison} />

        <section class="feedback" aria-labelledby="review-feedback-heading">
          <div class="feedback-heading">
            <h2 id="review-feedback-heading" tabindex={-1}>
              {view.submitted ? "Submitted feedback" : "Your feedback"}
            </h2>
            <span id="review-state" class="review-state" role="status" hidden={!view.status}>
              {view.status}
            </span>
          </div>
          <label id="review-comment-label" for="review-comment" hidden={view.submitted}>
            Comment on this revision
          </label>
          <textarea
            id="review-comment"
            rows={3}
            placeholder="What do you like? What should change?"
            aria-describedby="review-feedback-error review-draft-state"
            aria-invalid={view.invalid}
            hidden={view.submitted}
            disabled={!view.canEdit}
            value={view.comment}
            onInput={(event) => props.actions().changeComment(event.currentTarget.value)}
          />
          <p id="review-recorded-comment" class="recorded-comment" hidden={!view.submitted}>
            {view.recordedComment}
          </p>
          <p id="review-feedback-error" class="feedback-error" role="alert" hidden={!view.error}>
            {view.error}
          </p>
          <p id="review-draft-state" class="draft-state">
            {view.draftStatus}
          </p>
          <div class="feedback-actions">
            <button
              id="review-summary-open"
              class="primary"
              type="button"
              aria-haspopup="dialog"
              disabled={!view.canSubmit}
              onClick={() => props.actions().openSummary()}
            >
              {view.submitted ? "View all feedback" : "Review & submit"}
            </button>
            <button
              id="share-feedback"
              type="button"
              hidden={!view.canShare}
              disabled={view.shareDisabled}
              onClick={() => void props.actions().share()}
            >
              {view.shareLabel}
            </button>
          </div>
          <p id="share-status" class="draft-state" role="status" hidden={!view.shareStatus}>
            {view.shareStatus}
          </p>
        </section>
      </div>
    </div>
  );
}
