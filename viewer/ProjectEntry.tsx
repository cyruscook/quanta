import { createEffect, createSignal, type JSX } from "solid-js";
import type { ViewerActions, ViewerView } from "./view-state";

export function ProjectEntry({
  view,
  actions,
  identityControls,
}: {
  view: ViewerView;
  actions: () => ViewerActions;
  identityControls?: JSX.Element;
}) {
  let projectTools!: HTMLDialogElement;
  let storageDialog!: HTMLDialogElement;
  const [space, setSpace] = createSignal<{ usage?: number; quota?: number; persistent?: boolean }>(
    {},
  );
  const [storageStatus, setStorageStatus] = createSignal("");
  const canPersist = typeof navigator.storage?.persist === "function";
  const lowSpace = () => {
    const { usage, quota } = space();
    return usage !== undefined && quota !== undefined && quota > 0 && usage / quota >= 0.8;
  };
  const mib = (bytes: number) =>
    new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 }).format(bytes / (1024 * 1024));
  async function readSpace() {
    const [estimate, persistent] = await Promise.all([
      navigator.storage?.estimate?.().catch(() => undefined),
      navigator.storage?.persisted?.().catch(() => undefined),
    ]);
    setSpace({ usage: estimate?.usage, quota: estimate?.quota, persistent });
  }
  createEffect(() => {
    if (view.authoring.canCreate) {
      void view.project.name;
      void view.project.update;
      void readSpace();
    }
  });
  function openStorage() {
    if (projectTools.open) projectTools.close();
    storageDialog.showModal();
    void readSpace();
  }
  async function requestPersistence() {
    if (!canPersist) return;
    setStorageStatus("");
    try {
      const granted = await navigator.storage.persist();
      setStorageStatus(
        granted
          ? "This browser granted persistent storage."
          : "This browser did not grant persistent storage.",
      );
      await readSpace();
    } catch {
      setStorageStatus("This browser could not change its storage setting.");
    }
  }
  function chooseTool(action: () => void) {
    projectTools.close();
    action();
  }
  return (
    <>
      <header class="topbar">
        <a class="brand" href="../" aria-label="Quanta Viewer, go to Quanta home">
          <span class="brand-mark" aria-hidden="true"></span>Quanta{" "}
          <span class="brand-subtitle">Viewer</span>
        </a>
        <div class="project-context" id="project-context" hidden={!view.project.isOpen}>
          <h1 id="project-name" title={view.project.name}>
            {view.project.name}
          </h1>
          <span id="project-mode" class="mode" hidden={view.project.inReview}>
            {view.project.mode}
          </span>
        </div>
        <div class="top-indicator" id="update-status" role="status" aria-live="polite">
          {view.project.update}
        </div>
        <div class="top-actions">
          {identityControls}
          <button
            id="leave-review"
            onClick={() => actions().leaveReview()}
            type="button"
            hidden={!view.project.canLeaveReview}
          >
            Exit review
          </button>
          <button
            id="project-tools"
            type="button"
            aria-haspopup="dialog"
            aria-controls="project-tools-dialog"
            hidden={!view.project.isOpen || view.project.inReview}
            onClick={() => projectTools.showModal()}
          >
            Project tools
          </button>
          <button
            id="refresh"
            onClick={() => actions().refresh()}
            type="button"
            hidden={!view.project.canRefresh}
          >
            {view.project.refreshLabel}
          </button>
          <button
            id="save-project"
            onClick={() => actions().saveProject()}
            type="button"
            class="primary"
            hidden={!view.authoring.editable}
            disabled={!view.authoring.canSave}
          >
            Save revision
          </button>
          <button
            id="cancel-folder-export"
            onClick={() => actions().cancelFolderExport()}
            type="button"
            hidden={!view.authoring.exportingToFolder}
          >
            Cancel folder export
          </button>
          <button
            id="show-export"
            onClick={() => actions().openExport()}
            type="button"
            hidden={!view.project.canExport}
          >
            Export image
          </button>
          <a
            class="button-link"
            href="../docs/"
            hidden={view.project.isOpen && !view.project.inReview}
          >
            Docs
          </a>
          <button
            id="show-help"
            onClick={() => actions().openHelp()}
            type="button"
            hidden={view.project.canLeaveReview || (view.project.isOpen && !view.project.inReview)}
            aria-label="Viewer help"
          >
            Help
          </button>
        </div>
      </header>

      <dialog ref={(element) => (storageDialog = element)} aria-labelledby="browser-storage-title">
        <header class="dialog-heading">
          <h2 id="browser-storage-title">Browser storage</h2>
          <form method="dialog">
            <button type="submit" autofocus>
              Close
            </button>
          </form>
        </header>
        <p>
          {space().usage !== undefined && space().quota
            ? `${mib(space().usage ?? 0)} MiB used of an estimated ${mib(space().quota ?? 0)} MiB for this site.`
            : "This browser did not report a storage estimate."}
        </p>
        <p hidden={!lowSpace()}>
          Browser storage is nearly full. Export a project backup before clearing site data or
          importing more photographs.
        </p>
        <p>
          {space().persistent
            ? "Persistent storage is active."
            : "This browser can evict local data when it needs space."}{" "}
          Keep a project backup before changing browser profiles, devices or site addresses.
        </p>
        <div class="tool-actions">
          <button
            type="button"
            hidden={!canPersist || space().persistent}
            onClick={() => void requestPersistence()}
          >
            Request persistent storage
          </button>
          <button
            type="button"
            hidden={!view.authoring.canDownload}
            onClick={() => {
              storageDialog.close();
              actions().downloadProject();
            }}
          >
            Export project backup
          </button>
        </div>
        <p role="status">{storageStatus()}</p>
      </dialog>
      <dialog
        ref={(element) => (projectTools = element)}
        id="project-tools-dialog"
        aria-labelledby="project-tools-title"
      >
        <header class="dialog-heading">
          <h2 id="project-tools-title">Project tools</h2>
          <form method="dialog">
            <button type="submit" autofocus>
              Close
            </button>
          </form>
        </header>
        <section
          hidden={
            !view.authoring.canCreate &&
            !view.project.showFolderAction &&
            !view.project.showSnapshotAction &&
            !view.authoring.canOpenArchive
          }
        >
          <h3>Open</h3>
          <div class="tool-actions">
            <button
              id="new-project"
              onClick={() => chooseTool(actions().createProject)}
              type="button"
              hidden={!view.authoring.canCreate || !view.project.isOpen}
            >
              New project
            </button>
            <button
              id="open-folder"
              onClick={() => chooseTool(actions().openFolder)}
              type="button"
              hidden={!view.project.showFolderAction}
            >
              Open folder
            </button>
            <button
              id="import-snapshot"
              onClick={() => chooseTool(actions().importSnapshot)}
              type="button"
              hidden={!view.project.showSnapshotAction}
            >
              Import snapshot
            </button>
            <button
              type="button"
              hidden={!view.authoring.canOpenArchive}
              onClick={() => chooseTool(actions().openArchive)}
            >
              Open project archive
            </button>
          </div>
        </section>
        <section hidden={!view.authoring.canDownload && !view.authoring.canExportToFolder}>
          <h3>Back up project</h3>
          <div class="tool-actions">
            <button
              id="download-project"
              onClick={() => chooseTool(actions().downloadProject)}
              type="button"
              hidden={!view.authoring.canDownload}
            >
              Export project
            </button>
            <button
              id="export-folder"
              onClick={() => chooseTool(actions().exportToFolder)}
              type="button"
              hidden={!view.authoring.canExportToFolder}
              disabled={view.authoring.exportingToFolder}
            >
              Export to folder
            </button>
          </div>
        </section>
        <section hidden={!view.authoring.canInstallModel && !view.authoring.modelDownload}>
          <h3>Model packs</h3>
          <div class="tool-actions">
            <button
              id="install-model"
              onClick={() => chooseTool(actions().chooseModel)}
              type="button"
              hidden={!view.authoring.canInstallModel || !view.project.isOpen}
            >
              Install model pack
            </button>
            <a
              id="download-model"
              onClick={() => projectTools.close()}
              class="button-link"
              rel="noopener noreferrer"
              href={view.authoring.modelDownload || undefined}
              hidden={!view.authoring.modelDownload || !view.project.isOpen}
            >
              Download grade pack
            </a>
          </div>
        </section>
        <p role="status" hidden={!lowSpace()}>
          Browser storage is nearly full. Export a project backup.
        </p>
        <div class="tool-actions tool-help">
          <button type="button" hidden={!view.authoring.canCreate} onClick={openStorage}>
            Browser storage
          </button>
          <a href="../docs/">Documentation</a>
          <button type="button" onClick={() => chooseTool(actions().openHelp)}>
            Viewer help
          </button>
        </div>
      </dialog>

      <input
        id="snapshot-input"
        type="file"
        ref={(input) => input.setAttribute("webkitdirectory", "")}
        multiple
        hidden
      />
      <input id="linked-source-input" type="file" hidden />
      <input
        id="new-project-input"
        type="file"
        accept=".jpg,.jpeg,.png,.tif,.tiff,.dng,.cr2,image/jpeg,image/png,image/tiff"
        hidden
      />
      <input id="archive-input" type="file" accept=".zip,application/zip" hidden />
      <input id="model-input" type="file" multiple accept=".zip,.json,.onnx" hidden />

      <div class="notice" id="notice" hidden={!view.notice.visible}>
        <span id="notice-message" role="alert">
          {view.notice.message}
        </span>
        <div class="notice-actions">
          <button
            id="reconnect"
            onClick={() => actions().reconnect()}
            type="button"
            hidden={!view.notice.canReconnect}
          >
            Reconnect folder
          </button>
          <button
            id="choose-linked-source"
            onClick={() => actions().chooseSource()}
            type="button"
            hidden={!view.notice.canChooseSource}
          >
            Choose original photograph
          </button>
          <button
            id="clear-review-link"
            onClick={() => actions().leaveReview()}
            type="button"
            hidden={!view.notice.canLeave}
          >
            Leave linked review
          </button>
        </div>
      </div>

      <main id="welcome" class="welcome" hidden={view.project.isOpen}>
        <section
          class="welcome-card"
          aria-labelledby="welcome-title"
          aria-busy={view.welcome.importing}
        >
          <div class="welcome-art" aria-hidden="true"></div>
          <div class="welcome-content">
            <h1 id="welcome-title">{view.welcome.title}</h1>
            <p id="welcome-description">{view.welcome.description}</p>
            <div class="welcome-actions">
              <button
                disabled={view.welcome.importing}
                id="welcome-new"
                onClick={() => actions().createProject()}
                class="primary"
                type="button"
                hidden={!view.authoring.canCreate}
              >
                {view.welcome.importing ? "Opening file…" : "Import photograph"}
              </button>
              <button type="button" hidden={!view.authoring.canCreate} onClick={openStorage}>
                Browser storage
              </button>
            </div>
            <p role="status" hidden={!view.authoring.canCreate || !lowSpace()}>
              Browser storage is nearly full. Back up existing projects before clearing site data.
            </p>
            <div
              class="welcome-group"
              hidden={
                !view.project.canOpenFolder &&
                !view.project.canImportSnapshot &&
                !view.authoring.canOpenArchive
              }
            >
              <h2>Open a project</h2>
              <div class="welcome-actions">
                <button
                  id="welcome-open"
                  onClick={() => actions().openFolder()}
                  type="button"
                  hidden={!view.project.canOpenFolder}
                >
                  Open folder
                </button>
                <button
                  id="welcome-import"
                  onClick={() => actions().importSnapshot()}
                  type="button"
                  hidden={!view.project.canImportSnapshot}
                >
                  Import snapshot
                </button>
                <button
                  disabled={view.welcome.importing}
                  id="welcome-archive"
                  onClick={() => actions().openArchive()}
                  type="button"
                  hidden={!view.authoring.canOpenArchive}
                >
                  Open project archive
                </button>
              </div>
            </div>
            <div
              class="welcome-group model-tools"
              hidden={!view.authoring.canInstallModel && !view.authoring.modelDownload}
            >
              <h2>Model packs</h2>
              <div class="welcome-actions">
                <button
                  id="welcome-model"
                  onClick={() => actions().chooseModel()}
                  type="button"
                  hidden={!view.authoring.canInstallModel}
                >
                  Install model pack
                </button>
                <a
                  id="welcome-download-model"
                  class="button-link"
                  rel="noopener noreferrer"
                  href={view.authoring.modelDownload || undefined}
                  hidden={!view.authoring.modelDownload}
                >
                  Download grade pack
                </a>
              </div>
            </div>
            <p class="welcome-footnote" id="welcome-footnote" hidden={view.project.canLeaveReview}>
              {typeof window.showDirectoryPicker === "function"
                ? "Browser projects are saved on this device. Export a project archive to keep a portable copy."
                : "Photographs and edits stay on this device. Export project archives to keep portable copies."}
            </p>
          </div>
        </section>
        <footer class="welcome-footer">
          <a href="../THIRD-PARTY.html">Third-party notices</a>
          <span class="build" id="version-welcome" title={view.build.commit}>
            {view.build.label}
          </span>
        </footer>
      </main>
    </>
  );
}
