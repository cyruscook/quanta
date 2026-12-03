import { onCleanup, onMount } from "solid-js";
import { render } from "solid-js/web";
import { Dialogs } from "./Dialogs";
import { PhotoReview } from "./PhotoReview";
import { ProjectEntry } from "./ProjectEntry";
import { ReviewFeedback } from "./ReviewFeedback";
import { RevisionHistory } from "./RevisionHistory";
import { startViewer } from "./app.js";
import { createViewerView, type ViewerActions } from "./view-state";
import "./styles.css";

function Viewer() {
  const [view, setView] = createViewerView();
  let actions: ViewerActions;
  onMount(() => {
    actions = startViewer(setView);
    onCleanup(actions.dispose);
  });

  return (
    <>
      <ProjectEntry view={view} actions={() => actions} />
      <main
        id="workspace"
        class="workspace"
        hidden={!view.project.isOpen}
        classList={{
          "is-reviewing": view.panels.reviewing,
          "has-overlay-panel": view.panels.history,
        }}
      >
        <RevisionHistory panels={view.panels} rail={view.rail} actions={() => actions} />
        <PhotoReview
          panels={view.panels}
          build={view.build}
          authoring={view.authoring}
          feedback={view.feedback}
          comparison={view.comparison}
          zoom={view.zoom}
          viewing={view.viewing}
          setViewing={(options) => setView("viewing", options)}
          viewPhoto={() => actions.viewPhoto}
          actions={() => actions.comparison}
          toggleHistory={() => actions.rail.toggle()}
        />
        <ReviewFeedback
          active={view.panels.reviewing}
          review={view.feedback}
          actions={() => actions.review}
        />
      </main>
      <Dialogs
        summary={view.summary}
        reviewActions={() => actions.review}
        zoom={view.zoom.fullscreen}
        viewing={view.viewing}
        viewPhoto={() => actions.viewPhoto}
      />
      <span id="preview-pan-help" hidden>
        Use the arrow keys to pan the zoomed photograph.
      </span>
      <div id="toast" class="toast" role="status" aria-live="polite" hidden={!view.toast}>
        {view.toast}
      </div>
    </>
  );
}

const root = document.getElementById("app");
if (root) render(() => <Viewer />, root);
