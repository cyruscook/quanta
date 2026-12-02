import type { ViewerView } from "./view-state";

export function ReviewFeedback({ panels }: Pick<ViewerView, "panels">) {
  return (
    <aside class="review-feedback" id="review-feedback" aria-labelledby="review-feedback-heading" hidden={!panels.reviewing || panels.clean}>
      <header class="review-feedback-header">
        <div class="review-feedback-kicker">
          <p id="review-position" aria-live="polite"></p>
          <span id="review-state"></span>
        </div>
        <h2 id="review-feedback-heading" tabindex={-1}>Your feedback</h2>
      </header>
      <nav id="review-items" class="review-items" aria-label="Review revisions"></nav>
      <div class="review-notes">
        <label id="review-comment-label" for="review-comment">Comment on this revision <span>Optional</span></label>
        <textarea id="review-comment" rows={5} aria-describedby="review-draft-state review-feedback-error" placeholder="What works? What would you change?"></textarea>
        <p id="review-draft-state" role="status"></p>
        <p class="review-recorded-comment" id="review-recorded-comment" hidden></p>
        <p class="review-feedback-error" id="review-feedback-error" role="alert" hidden></p>
      </div>
      <footer class="review-feedback-actions">
        <div class="review-step-actions" id="review-step-actions">
          <button id="review-previous" type="button">← Previous</button>
          <button id="review-next" type="button">Next revision →</button>
        </div>
        <button class="primary" id="review-summary-open" type="button" aria-haspopup="dialog">Review &amp; submit</button>
      </footer>
    </aside>
  );
}
