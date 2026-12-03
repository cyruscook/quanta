import { onCleanup, onMount } from "solid-js";
import { render } from "solid-js/web";
import { ExportDialog, FeedbackDialog, ProjectDecision } from "./ProjectDialogs";
import { Review } from "./Review";
import { Studio } from "./Studio";
import { startReviewApp } from "./app.js";
import { createMcpView, type McpActions } from "./view-state";

export function ReviewApp(props: { examplePhoto: string }) {
  const [view, setView] = createMcpView();
  let controller: { actions: McpActions; dispose: () => void };
  const actions = () => controller.actions;
  onMount(() => {
    controller = startReviewApp(setView);
    onCleanup(controller.dispose);
  });

  return (
    <>
      <main class="review-app">
        <header class="masthead">
          <div class="brand">
            <span class="brand-wordmark" role="img" aria-label="Quanta"></span>
            <span class="brand-product">
              {view.screen === "studio" ? "Studio" : "Photo Review"}
            </span>
          </div>
          <a
            id="open-viewer"
            class="viewer-link"
            target="_blank"
            rel="noopener noreferrer"
            href={view.viewerLink}
            hidden={!view.viewerLink}
            onClick={(event) => actions().openViewer(event)}
          >
            Open in Viewer <span class="external-icon" aria-hidden="true"></span>
          </a>
        </header>

        <section
          id="connection"
          class="connection"
          role="status"
          hidden={view.screen !== "connecting"}
        >
          <p id="connection-message">{view.connectionMessage}</p>
        </section>
        <Studio
          examplePhoto={props.examplePhoto}
          active={view.screen === "studio"}
          view={view.studio}
          project={view.project}
          actions={actions}
        />
        <p id="studio-status" role="status" hidden></p>
        <button
          id="studio-back"
          type="button"
          hidden={view.screen !== "review" || !view.hasStudio}
          onClick={() => actions().backToStudio()}
        >
          ‹ Back to studio
        </button>
        <Review
          active={view.screen === "review"}
          view={view.review}
          comparison={view.comparison}
          actions={actions}
        />
        <ProjectDecision view={view.project.decision} actions={() => actions().project} />
        <ExportDialog />
      </main>
      <FeedbackDialog view={view.summary} actions={actions} />
    </>
  );
}

const root = document.querySelector<HTMLDivElement>("#app");
if (root) render(() => <ReviewApp examplePhoto={root.dataset.examplePhoto ?? ""} />, root);
