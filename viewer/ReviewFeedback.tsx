import { createEffect, Index } from "solid-js";
import type { ReviewActions, ReviewView } from "./review-session";

interface Props {
  active: boolean;
  review: ReviewView;
  actions: () => ReviewActions;
}

export function ReviewFeedback(props: Props) {
  const review = props.review;
  const multiple = () => review.items.length > 1;
  const hasNext = () => review.index < review.items.length - 1;
  let navigation!: HTMLElement;

  createEffect(() => {
    const active = navigation.children[review.index] as HTMLElement | undefined;
    if (!props.active || !multiple() || !active) return;
    const { offsetLeft: left, offsetTop: top, offsetWidth: width, offsetHeight: height } = active;
    if (left <= navigation.scrollLeft) navigation.scrollLeft = left - 3;
    else if (left + width >= navigation.scrollLeft + navigation.clientWidth) {
      navigation.scrollLeft = left + width - navigation.clientWidth + 3;
    }
    if (top <= navigation.scrollTop) navigation.scrollTop = top - 3;
    else if (top + height >= navigation.scrollTop + navigation.clientHeight) {
      navigation.scrollTop = top + height - navigation.clientHeight + 3;
    }
  });

  function navigate(event: KeyboardEvent) {
    const last = review.items.length - 1;
    const target = {
      ArrowDown: review.index + 1,
      ArrowRight: review.index + 1,
      ArrowUp: review.index - 1,
      ArrowLeft: review.index - 1,
      Home: 0,
      End: last,
    }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    props.actions().select(Math.min(last, Math.max(0, target)), true);
  }

  return (
    <aside
      class="review-feedback"
      id="review-feedback"
      aria-labelledby="review-feedback-heading"
      hidden={!props.active}
    >
      <header class="review-feedback-header">
        <div class="review-feedback-kicker">
          <p id="review-position" aria-live="polite">
            {review.position}
          </p>
          <span id="review-state">{review.status}</span>
        </div>
        <h2 id="review-feedback-heading" tabindex={-1}>
          {review.submitted ? "Submitted feedback" : "Your feedback"}
        </h2>
      </header>
      <nav
        ref={(element) => (navigation = element)}
        id="review-items"
        class="review-items"
        aria-label="Review revisions"
        hidden={!multiple()}
        onKeyDown={navigate}
      >
        <Index each={review.items}>
          {(item, index) => (
            <button
              type="button"
              title={item().title}
              aria-label={item().hasComment ? `${item().title}, has feedback` : item().title}
              data-has-comment={String(item().hasComment)}
              tabindex={index === review.index ? 0 : -1}
              aria-current={index === review.index ? "step" : undefined}
              onClick={() => props.actions().select(index)}
            >
              {item().label}
            </button>
          )}
        </Index>
      </nav>
      <div class="review-notes">
        <label id="review-comment-label" for="review-comment" hidden={review.submitted}>
          Comment on this revision <span>Optional</span>
        </label>
        <textarea
          id="review-comment"
          rows={5}
          aria-describedby="review-draft-state review-feedback-error"
          aria-invalid={review.invalid}
          placeholder="What works? What would you change?"
          hidden={review.submitted}
          disabled={review.saving}
          value={review.comment}
          onInput={(event) => props.actions().changeComment(event.currentTarget.value)}
        />
        <p id="review-draft-state" role="status">
          {review.draftStatus}
        </p>
        <p class="review-recorded-comment" id="review-recorded-comment" hidden={!review.submitted}>
          {review.recordedComment}
        </p>
        <p
          class="review-feedback-error"
          id="review-feedback-error"
          role="alert"
          hidden={!review.error}
        >
          {review.error}
        </p>
      </div>
      <footer class="review-feedback-actions">
        <div class="review-step-actions" id="review-step-actions" hidden={!multiple()}>
          <button
            id="review-previous"
            type="button"
            disabled={review.index === 0 || review.saving}
            onClick={() => props.actions().select(review.index - 1, true)}
          >
            ← Previous
          </button>
          <button
            id="review-next"
            type="button"
            classList={{ primary: hasNext() && !review.submitted }}
            disabled={!hasNext() || review.saving}
            onClick={() => props.actions().select(review.index + 1, true)}
          >
            Next revision →
          </button>
        </div>
        <button
          id="review-summary-open"
          type="button"
          aria-haspopup="dialog"
          classList={{ primary: !hasNext() || review.submitted }}
          disabled={!review.canSubmit}
          onClick={() => props.actions().openSummary()}
        >
          {review.submitted ? "View all feedback" : "Review & submit"}
        </button>
      </footer>
    </aside>
  );
}
