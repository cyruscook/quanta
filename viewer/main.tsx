import { createSignal, onCleanup, onMount, Show, type JSX } from "solid-js";
import { render } from "solid-js/web";
import { Dialogs } from "./Dialogs";
import { PhotoReview } from "./PhotoReview";
import { ProjectEntry } from "./ProjectEntry";
import { ReviewFeedback } from "./ReviewFeedback";
import { RevisionHistory } from "./RevisionHistory";
import { startViewer } from "./app.js";
import { pagesIdentity, workspaceStorage } from "./pages-identity";
import { createViewerView, type ViewerActions } from "./view-state";
import "./styles.css";

function Viewer(props: { profile?: string | null; identityControls?: JSX.Element }) {
  const [view, setView] = createViewerView();
  let actions: ViewerActions;
  onMount(() => {
    actions = startViewer(setView, workspaceStorage(props.profile ?? null));
    onCleanup(actions.dispose);
  });

  return (
    <>
      <ProjectEntry view={view} actions={() => actions} identityControls={props.identityControls} />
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

function PagesViewer(props: { identity: NonNullable<ReturnType<typeof pagesIdentity>> }) {
  const [workspace, setWorkspace] = createSignal<{ profile: string | null }>();
  const [status, setStatus] = createSignal("");
  onMount(() => {
    void props.identity.profile().then((profile) => setWorkspace({ profile }));
  });

  async function signOut() {
    setWorkspace({ profile: null });
    const signedOut = await props.identity.signOut();
    setStatus(
      signedOut ? "" : "Device workspace open. The sign-in service could not complete sign-out.",
    );
  }

  return (
    <>
      <p role="status" hidden={!status()}>
        {status()}
      </p>
      <Show keyed when={workspace()} fallback={<p role="status">Opening local workspace…</p>}>
        {(selection) => (
          <Viewer
            profile={selection.profile}
            identityControls={
              selection.profile ? (
                <button type="button" onClick={() => void signOut()}>
                  Sign out
                </button>
              ) : (
                <a
                  class="button-link"
                  href={props.identity.signIn}
                  onClick={props.identity.prepareSignIn}
                >
                  Sign in with ChatGPT
                </a>
              )
            }
          />
        )}
      </Show>
    </>
  );
}

const root = document.getElementById("app");
if (root) {
  const identity = pagesIdentity(
    import.meta.env.VITE_QUANTA_PAGES_EDITOR_ORIGIN,
    import.meta.env.VITE_QUANTA_PAGES_AUTH_ORIGIN,
  );
  render(() => (identity ? <PagesViewer identity={identity} /> : <Viewer />), root);
}
