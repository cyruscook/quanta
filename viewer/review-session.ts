import {
  MAX_COMMENT_BYTES,
  cleanComment,
  commentByteLength,
  reviewDraftKey,
  savedDraft,
  saveDraft,
  clearDraft,
  reviewComments,
  submittedDate,
  type Feedback,
  type Review,
  type ReviewItem,
} from "./review/feedback";
import type { FeedbackEntry } from "./review/FeedbackSummary";
import type { SetViewerView } from "./view-state";

interface ReviewProject {
  key: string;
  mode: string;
  manifest: { project_id: string; revisions: Record<string, unknown> };
  reader: { readReviewFeedback: (id: string) => Promise<Feedback | null> };
}

interface Session {
  review: Review;
  project: ReviewProject;
  key: string;
  comments: Map<string, string>;
  index: number;
  labels: string[];
  submitted?: Feedback | null;
  draftError?: boolean;
  checking?: boolean;
  checked?: boolean;
  saving?: boolean;
  checkError?: string;
  submitError?: string;
}

interface Options {
  storage: {
    submitReviewFeedback: (project: ReviewProject, feedback: Feedback) => Promise<Feedback>;
  };
  showItem: (item: ReviewItem) => void;
  describeItem: (item: ReviewItem, project: ReviewProject) => string;
  setView: SetViewerView;
}

export interface ReviewNavigationItem {
  id: string;
  label: string;
  title: string;
  hasComment: boolean;
}

export interface ReviewView {
  title: string;
  itemTitle: string;
  position: string;
  index: number;
  items: ReviewNavigationItem[];
  submitted: boolean;
  saving: boolean;
  status: string;
  comment: string;
  recordedComment: string;
  draftStatus: string;
  error: string;
  invalid: boolean;
  canSubmit: boolean;
}

export interface SummaryView {
  entries: FeedbackEntry[];
  title: string;
  description: string;
  submitted: boolean;
  saving: boolean;
  submitLabel: string;
  error: string;
}

export interface ReviewActions {
  select: (index: number, focusItem?: boolean) => void;
  changeComment: (value: string) => void;
  openSummary: () => void;
  editComment: (index: number) => void;
  submit: () => Promise<void>;
}

function downloadFeedback(feedback: Feedback) {
  const file = new Blob([`${JSON.stringify(feedback, null, 2)}\n`], { type: "application/json" });
  const url = URL.createObjectURL(file);
  const link = document.createElement("a");
  link.href = url;
  link.download = `feedback-${feedback.review_id}.json`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 30_000);
}

function errorMessage(error: unknown) {
  return error instanceof Error ? error.message : "Unable to save or read feedback.";
}

export function createReviewSession({ storage, showItem, describeItem, setView }: Options) {
  const dialog = document.querySelector<HTMLDialogElement>("#review-summary")!;
  let current: Session | undefined;

  function persistDraft(session: Session) {
    session.draftError = !saveDraft(
      session.key,
      session.review.items[session.index].id,
      session.comments,
    );
  }

  function renderSummary(session: Session) {
    const { review, project, submitted, comments } = session;
    const snapshot = project.mode !== "live";
    setView("summary", {
      title: submitted ? "Submitted feedback" : "Review your feedback",
      description: submitted
        ? submittedDate(submitted)
        : snapshot
          ? "Download your feedback and share the file with your agent."
          : "Feedback is saved to the project folder. Once submitted, it can’t be edited.",
      entries: review.items.map(({ id }, index) => ({
        label: session.labels[index],
        comment: submitted?.comments[index].comment ?? comments.get(id),
      })),
      submitted: Boolean(submitted),
      saving: Boolean(session.saving),
      submitLabel: session.saving
        ? "Submitting…"
        : snapshot
          ? "Download feedback"
          : "Submit feedback",
      error: session.submitError ?? "",
    });
  }

  function render(session: Session) {
    const { review, index, submitted, comments, checked } = session;
    const item = review.items[index];
    const invalidItems = submitted
      ? []
      : review.items.flatMap(({ id }, index) =>
          commentByteLength(comments.get(id) ?? "") > MAX_COMMENT_BYTES ? [index] : [],
        );
    const invalid = invalidItems.includes(index);
    const commentError = invalid
      ? "Shorten this comment before submitting. The limit is 4 KB of text."
      : invalidItems.length
        ? `Shorten the comment on revision ${invalidItems[0] + 1} before submitting.`
        : "";
    const labelCounts = new Map<string, number>();
    for (const label of session.labels) labelCounts.set(label, (labelCounts.get(label) ?? 0) + 1);
    setView("feedback", {
      title: review.title?.trim() || "Photo review",
      itemTitle: session.labels[index],
      position: `Revision ${index + 1} of ${review.items.length}`,
      index,
      items: review.items.map(({ id }, position) => {
        const label = session.labels[position];
        return {
          id,
          label: (labelCounts.get(label) ?? 0) > 1 ? `${label} · ${position + 1}` : label,
          title: `Revision ${position + 1}, ${label}`,
          hasComment: Boolean((submitted?.comments[position].comment ?? comments.get(id))?.trim()),
        };
      }),
      submitted: Boolean(submitted),
      saving: Boolean(session.saving),
      status: submitted ? "Submitted" : session.saving ? "Submitting…" : "",
      comment: comments.get(item.id) ?? "",
      recordedComment: submitted?.comments[index].comment || "No comment on this revision.",
      draftStatus: submitted
        ? submittedDate(submitted)
        : session.draftError
          ? "Draft is available until you close this tab."
          : comments.size
            ? "Draft saved on this device"
            : "",
      error: commentError || session.checkError || "",
      invalid,
      canSubmit: Boolean(checked && !session.saving && !session.checkError && !invalidItems.length),
    });
  }

  function select(index: number, focusItem = false) {
    if (!current || current.saving || index < 0 || index >= current.review.items.length) return;
    if (index !== current.index) {
      current.index = index;
      if (!current.submitted) persistDraft(current);
      showItem(current.review.items[index]);
    }
    render(current);
    if (focusItem) {
      document
        .querySelector<HTMLElement>(`#review-items > :nth-child(${index + 1})`)
        ?.focus({ preventScroll: true });
    }
  }

  async function checkFeedback(session: Session) {
    if (session.checking || session.saving || session.submitted) return;
    session.checking = true;
    try {
      const feedback = await session.project.reader.readReviewFeedback(session.review.id);
      if (current !== session || session.saving) return;
      session.submitted = feedback;
      if (feedback) clearDraft(session.key);
      session.checkError = undefined;
    } catch (error) {
      if (current !== session || session.saving) return;
      session.checkError = errorMessage(error);
    } finally {
      session.checking = false;
      if (current === session && !session.saving) {
        session.checked = true;
        render(session);
        if (dialog.open && session.submitted) renderSummary(session);
      }
    }
  }

  function sync(project: ReviewProject | null, review: Review | null) {
    if (!review || !project) {
      current = undefined;
      if (dialog.open) dialog.close();
      return null;
    }
    if (current?.review.id === review.id && current.project.key === project.key) {
      if (current.project.manifest.revisions !== project.manifest.revisions) {
        current.labels = current.review.items.map((item) => describeItem(item, project));
      }
      current.project = project;
      void checkFeedback(current);
      return null;
    }
    if (dialog.open) dialog.close();
    const key = reviewDraftKey(project.manifest.project_id, review.id);
    current = {
      review,
      project,
      key,
      comments: new Map(),
      index: 0,
      labels: review.items.map((item) => describeItem(item, project)),
      ...savedDraft(key, review),
    };
    void checkFeedback(current);
    return review.items[current.index];
  }

  const actions: ReviewActions = {
    select,
    changeComment(value) {
      const session = current;
      if (!session || session.submitted || session.saving) return;
      const item = session.review.items[session.index];
      if (value) session.comments.set(item.id, cleanComment(value));
      else session.comments.delete(item.id);
      persistDraft(session);
      render(session);
    },
    openSummary() {
      if (!current) return;
      renderSummary(current);
      dialog.showModal();
    },
    editComment(index) {
      dialog.close();
      select(index);
      document.getElementById("review-comment")?.focus();
    },
    async submit() {
      const session = current;
      if (!session || session.saving || session.submitted) return;
      const feedback: Feedback = {
        version: 1,
        project_id: session.project.manifest.project_id,
        review_id: session.review.id,
        submitted_at_ms: Date.now(),
        comments: reviewComments(session.review, session.comments),
      };
      if (session.project.mode === "snapshot") {
        downloadFeedback(feedback);
        setView("summary", "error", "");
        setView(
          "summary",
          "description",
          "Your feedback file was downloaded. Share it with your agent.",
        );
        return;
      }
      session.saving = true;
      session.submitError = undefined;
      renderSummary(session);
      render(session);
      try {
        session.submitted = await storage.submitReviewFeedback(session.project, feedback);
        clearDraft(session.key);
        if (current === session) dialog.close();
      } catch (error) {
        session.submitError = errorMessage(error);
        if (
          error &&
          typeof error === "object" &&
          "code" in error &&
          error.code === "feedback_exists"
        ) {
          session.saving = false;
          await checkFeedback(session);
        }
      } finally {
        session.saving = false;
        if (current === session) {
          render(session);
          if (dialog.open) renderSummary(session);
          else if (session.submitted)
            document.getElementById("review-feedback-heading")?.focus({ preventScroll: true });
        }
      }
    },
  };

  return {
    sync,
    render: () => {
      if (current) render(current);
    },
    actions,
  };
}
