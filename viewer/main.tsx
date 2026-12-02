import { onMount } from "solid-js";
import { render } from "solid-js/web";
import { Dialogs } from "./Dialogs";
import { Inspector } from "./Inspector";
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
  onMount(() => { actions = startViewer(setView); });

  return (
    <>
      <ProjectEntry view={view} actions={() => actions} />
      <main
        id="workspace"
        class="workspace"
        hidden={!view.project.isOpen}
        classList={{
          "is-reviewing": view.panels.reviewing,
          "is-clean": view.panels.clean,
          "has-overlay-panel": view.panels.history || view.panels.inspector,
        }}
      >
        <RevisionHistory panels={view.panels} rail={view.rail} actions={() => actions} />
        <PhotoReview panels={view.panels} build={view.build} authoring={view.authoring} />
        <ReviewFeedback panels={view.panels} />
        <Inspector panels={view.panels} changes={view.changes} />
      </main>
      <Dialogs />
      <span id="preview-pan-help" hidden>Use the arrow keys to pan the zoomed photograph.</span>
      <div id="toast" class="toast" role="status" aria-live="polite" hidden={!view.toast}>{view.toast}</div>
    </>
  );
}

const root = document.getElementById("app");
if (root) render(() => <Viewer />, root);
