import { MAX_COMMENT_BYTES } from "./storage.js";

const element = (id) => document.getElementById(id);
const utf8 = new TextEncoder();
const decoder = new TextDecoder("utf-8", { ignoreBOM: true });

function savedDraft(key, review) {
  try {
    const stored = JSON.parse(localStorage.getItem(key));
    if (!stored || !Array.isArray(stored.comments)) return {};
    const itemIds = new Set(review.items.map(({ id }) => id));
    const comments = new Map(stored.comments.filter((entry) => Array.isArray(entry)
      && itemIds.has(entry[0]) && typeof entry[1] === "string").map(([id, comment]) => [id, cleanComment(comment)]));
    const index = review.items.findIndex(({ id }) => id === stored.item);
    return { comments, index: Math.max(0, index) };
  } catch {
    return {};
  }
}

function cleanComment(comment) {
  return comment.toWellFormed?.() ?? decoder.decode(utf8.encode(comment));
}

function clearDraft(session) {
  try {
    localStorage.removeItem(session.key);
  } catch {
    // The recorded submission takes precedence over any local draft.
  }
}

function downloadFeedback(feedback) {
  const file = new Blob([`${JSON.stringify(feedback, null, 2)}\n`], { type: "application/json" });
  const url = URL.createObjectURL(file);
  const link = document.createElement("a");
  link.href = url;
  link.download = `feedback-${feedback.review_id}.json`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 30_000);
}

function submittedDate(feedback) {
  const date = new Date(feedback?.submitted_at_ms);
  return feedback?.submitted_at_ms && Number.isFinite(date.valueOf()) ? new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium", timeStyle: "short",
  }).format(date) : "";
}

export function createReviewSession({ storage, showItem, describeItem }) {
  const dialog = element("review-summary");
  const editor = element("review-comment");
  const nav = element("review-items");
  const summaryButton = element("review-summary-open");
  const submit = element("review-submit");
  let current;

  function draftStatus(session) {
    return session.draftError ? "Draft is available until you close this tab." :
      session.comments.size ? "Draft saved on this device" : "";
  }

  function saveDraft(session) {
    try {
      localStorage.setItem(session.key, JSON.stringify({
        item: session.review.items[session.index].id, comments: [...session.comments],
      }));
      session.draftError = false;
    } catch {
      session.draftError = true;
    }
  }

  function showError(id, message) {
    const node = element(id);
    if (node.textContent !== (message || "")) node.textContent = message || "";
    node.hidden = !message;
  }

  function renderNavigation(session) {
    const { review, index, submitted, comments, labels, labelCounts } = session;
    for (const [position, button] of Array.from(nav.children).entries()) {
      const label = labels[position];
      const text = labelCounts.get(label) > 1 ? `${label} · ${position + 1}` : label;
      const title = `Revision ${position + 1}, ${label}`;
      const hasComment = Boolean((submitted?.comments[position].comment ?? comments.get(review.items[position].id))?.trim());
      if (button.textContent !== text) button.textContent = text;
      button.title = title;
      button.setAttribute("aria-label", hasComment ? `${title}, has feedback` : title);
      button.dataset.hasComment = String(hasComment);
      button.tabIndex = position === index ? 0 : -1;
      if (position === index) button.setAttribute("aria-current", "step");
      else button.removeAttribute("aria-current");
    }
    const active = nav.children[index];
    if (!active || nav.hidden) return;
    const { offsetLeft: left, offsetTop: top, offsetWidth: width, offsetHeight: height } = active;
    if (left <= nav.scrollLeft) nav.scrollLeft = left - 3;
    else if (left + width >= nav.scrollLeft + nav.clientWidth) nav.scrollLeft = left + width - nav.clientWidth + 3;
    if (top <= nav.scrollTop) nav.scrollTop = top - 3;
    else if (top + height >= nav.scrollTop + nav.clientHeight) nav.scrollTop = top + height - nav.clientHeight + 3;
  }

  function openSummary() {
    if (!current) return;
    renderSummary(current);
    dialog.showModal();
  }

  function renderSummary(session) {
    const { review, project, submitted, comments } = session;
    const snapshot = project.mode !== "live";
    element("review-summary-heading").textContent = submitted ? "Submitted feedback" : "Review your feedback";
    element("review-summary-description").textContent = submitted ? submittedDate(submitted) : snapshot
      ? "Download your feedback and share the file with your agent."
      : "Feedback is saved to the project folder. Once submitted, it can’t be edited.";
    const entries = review.items.map((item, index) => {
      const row = document.createElement("li");
      const heading = document.createElement("h3");
      heading.textContent = session.labels[index];
      const note = document.createElement("p");
      const comment = submitted?.comments[index].comment ?? comments.get(item.id);
      note.textContent = comment?.trim() ? comment : "No comment";
      note.classList.toggle("review-summary-empty", !comment?.trim());
      row.append(heading, note);
      if (!submitted) {
        const edit = document.createElement("button");
        edit.type = "button";
        edit.textContent = "Edit";
        edit.disabled = session.saving;
        edit.setAttribute("aria-label", `Edit comment for revision ${index + 1}`);
        edit.addEventListener("click", () => {
          dialog.close();
          select(index);
          editor.focus();
        });
        row.append(edit);
      }
      return row;
    });
    element("review-summary-items").replaceChildren(...entries);
    submit.hidden = Boolean(submitted);
    submit.disabled = Boolean(session.saving);
    submit.textContent = session.saving ? "Submitting…" : snapshot ? "Download feedback" : "Submit feedback";
    showError("review-submit-error", session.submitError);
  }

  function render(session, { focusItem = false } = {}) {
    const { review, index, submitted, comments, checked } = session;
    const item = review.items[index];
    element("review-title").textContent = review.title?.trim() || "Photo review";
    element("review-item-title").textContent = session.labels[index];
    element("review-position").textContent = `Revision ${index + 1} of ${review.items.length}`;
    element("review-state").textContent = submitted ? "Submitted" : session.saving ? "Submitting…" : "";
    element("review-feedback-heading").textContent = submitted ? "Submitted feedback" : "Your feedback";
    element("review-comment-label").hidden = Boolean(submitted);
    editor.hidden = Boolean(submitted);
    editor.disabled = Boolean(session.saving);
    const comment = comments.get(item.id) ?? "";
    if (editor.value !== comment) editor.value = comment;
    const invalidItems = submitted ? [] : review.items.flatMap(({ id }, index) =>
      utf8.encode(comments.get(id) ?? "").length > MAX_COMMENT_BYTES ? [index] : []);
    const invalidItem = invalidItems.includes(index);
    editor.setAttribute("aria-invalid", String(invalidItem));
    element("review-draft-state").textContent = submitted ? submittedDate(submitted) : draftStatus(session);
    const recorded = element("review-recorded-comment");
    recorded.hidden = !submitted;
    recorded.textContent = submitted?.comments[index].comment || "No comment on this revision.";
    const hasNext = index < review.items.length - 1;
    nav.hidden = review.items.length === 1;
    element("review-step-actions").hidden = review.items.length === 1;
    element("review-previous").disabled = index === 0 || session.saving;
    element("review-next").disabled = !hasNext || session.saving;
    element("review-next").classList.toggle("primary", hasNext && !submitted);
    summaryButton.classList.toggle("primary", !hasNext || Boolean(submitted));
    summaryButton.textContent = submitted ? "View all feedback" : "Review & submit";
    summaryButton.disabled = !checked || session.saving || Boolean(session.checkError) || Boolean(invalidItems.length);
    const commentError = invalidItem ? "Shorten this comment before submitting. The limit is 4 KB of text."
      : invalidItems.length ? `Shorten the comment on revision ${invalidItems[0] + 1} before submitting.` : "";
    showError("review-feedback-error", commentError || session.checkError);
    renderNavigation(session);
    if (focusItem) nav.children[index]?.focus({ preventScroll: true });
  }

  function select(index, focusItem = false) {
    if (!current || current.saving || index < 0 || index >= current.review.items.length) return;
    if (index !== current.index) {
      current.index = index;
      if (!current.submitted) saveDraft(current);
      showItem(current.review.items[index]);
    }
    render(current, { focusItem });
  }

  async function checkFeedback(session) {
    if (session.checking || session.saving || session.submitted) return;
    session.checking = true;
    try {
      const feedback = await session.project.reader.readReviewFeedback(session.review.id);
      if (current !== session || session.saving) return;
      session.submitted = feedback;
      if (feedback) clearDraft(session);
      session.checkError = undefined;
    } catch (error) {
      if (current !== session || session.saving) return;
      session.checkError = error.message;
    } finally {
      session.checking = false;
      if (current === session && !session.saving) {
        const firstCheck = !session.checked;
        session.checked = true;
        if (firstCheck || session.checkError || session.submitted || summaryButton.disabled) render(session);
        if (dialog.open && session.submitted) renderSummary(session);
      }
    }
  }

  function setLabels(session, project) {
    session.labels = session.review.items.map((item) => describeItem(item, project));
    session.labelCounts = new Map();
    for (const label of session.labels) session.labelCounts.set(label, (session.labelCounts.get(label) ?? 0) + 1);
  }


  function sync(project, review) {
    if (!review) {
      current = undefined;
      if (dialog.open) dialog.close();
      return null;
    }
    if (current?.review.id === review.id && current.project.key === project.key) {
      if (current.project.manifest.revisions !== project.manifest.revisions) setLabels(current, project);
      current.project = project;
      void checkFeedback(current);
      return null;
    }
    if (dialog.open) dialog.close();
    const key = `quanta-review-draft:${project.manifest.project_id}:${review.id}`;
    current = { review, project, key, comments: new Map(), index: 0, ...savedDraft(key, review) };
    setLabels(current, project);
    nav.replaceChildren(...review.items.map((_, index) => {
      const button = document.createElement("button");
      button.type = "button";
      button.addEventListener("click", () => select(index));
      return button;
    }));
    void checkFeedback(current);
    return review.items[current.index];
  }

  editor.addEventListener("input", () => {
    const session = current;
    if (!session || session.submitted) return;
    const item = session.review.items[session.index];
    if (editor.value) session.comments.set(item.id, cleanComment(editor.value));
    else session.comments.delete(item.id);
    saveDraft(session);
    render(session);
  });
  nav.addEventListener("keydown", (event) => {
    if (!current) return;
    const { index, review } = current;
    const last = review.items.length - 1;
    const target = { ArrowDown: index + 1, ArrowRight: index + 1, ArrowUp: index - 1, ArrowLeft: index - 1,
      Home: 0, End: last }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    select(Math.min(last, Math.max(0, target)), true);
  });
  element("review-previous").addEventListener("click", () => select(current.index - 1, true));
  element("review-next").addEventListener("click", () => select(current.index + 1, true));
  summaryButton.addEventListener("click", openSummary);
  submit.addEventListener("click", async () => {
    const session = current;
    if (!session || session.saving || session.submitted) return;
    const feedback = {
      version: 1,
      project_id: session.project.manifest.project_id,
      review_id: session.review.id,
      submitted_at_ms: Date.now(),
      comments: session.review.items.map(({ id }) => ({ item_id: id, comment: session.comments.get(id) ?? "" })),
    };
    if (session.project.mode === "snapshot") {
      downloadFeedback(feedback);
      showError("review-submit-error", "");
      element("review-summary-description").textContent = "Your feedback file was downloaded. Share it with your agent.";
      return;
    }
    session.saving = true;
    session.submitError = undefined;
    renderSummary(session);
    render(session);
    try {
      session.submitted = await storage.submitReviewFeedback(session.project, feedback);
      clearDraft(session);
      if (current === session) dialog.close();
    } catch (error) {
      session.submitError = error.message;
      if (error.code === "feedback_exists") {
        session.saving = false;
        await checkFeedback(session);
      }
    } finally {
      session.saving = false;
      if (current === session) {
        render(session);
        if (dialog.open) renderSummary(session);
        else if (session.submitted) element("review-feedback-heading").focus({ preventScroll: true });
      }
    }
  });

  return { sync, render: () => { if (current) render(current); }, select };
}
