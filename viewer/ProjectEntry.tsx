import type { ViewerActions, ViewerView } from "./view-state";

export function ProjectEntry({ view, actions }: { view: ViewerView; actions: () => ViewerActions }) {
  return (
    <>
      <header class="topbar">
        <a class="brand" href="../" aria-label="Quanta Viewer, go to Quanta home"><span class="brand-mark" aria-hidden="true"></span>Quanta <span class="brand-subtitle">Viewer</span></a>
        <div class="project-context" id="project-context" hidden={!view.project.isOpen}>
          <h1 id="project-name" title={view.project.name}>{view.project.name}</h1>
          <span id="project-mode" class="mode" hidden={view.project.inReview}>{view.project.mode}</span>
        </div>
        <div class="top-indicator" id="update-status" role="status" aria-live="polite">{view.project.update}</div>
        <div class="top-actions">
          <button id="leave-review" onClick={() => actions().leaveReview()} type="button" hidden={!view.project.canLeaveReview}>Exit review</button>
          <button id="open-folder" onClick={() => actions().openFolder()} type="button" hidden={!view.project.showFolderAction}>Open folder</button>
          <button id="import-snapshot" onClick={() => actions().importSnapshot()} type="button" hidden={!view.project.showSnapshotAction}>Import snapshot</button>
          <button id="refresh" onClick={() => actions().refresh()} type="button" hidden={!view.project.canRefresh}>{view.project.refreshLabel}</button>
          <button id="new-project" onClick={() => actions().createProject()} type="button" hidden={!view.authoring.canCreate || !view.project.isOpen}>New project</button>
          <button id="edit-copy" onClick={() => actions().makeEditable()} type="button" hidden={!view.authoring.canMakeEditable}>Make editable copy</button>
          <button id="save-project" onClick={() => actions().saveProject()} type="button" class="primary" hidden={!view.authoring.editable} disabled={!view.authoring.canSave}>Save revision</button>
          <button id="download-project" onClick={() => actions().downloadProject()} type="button" hidden={!view.authoring.canDownload}>Export project</button>
          <button id="export-folder" onClick={() => actions().exportToFolder()} type="button" hidden={!view.authoring.canExportToFolder} disabled={view.authoring.exportingToFolder}>Export to folder</button>
          <button id="cancel-folder-export" onClick={() => actions().cancelFolderExport()} type="button" hidden={!view.authoring.exportingToFolder}>Cancel folder export</button>
          <button id="install-model" onClick={() => actions().chooseModel()} type="button" hidden={!view.authoring.canInstallModel || !view.project.isOpen}>Install model pack</button>
          <a id="download-model" class="button-link" rel="noopener noreferrer" href={view.authoring.modelDownload || undefined} hidden={!view.authoring.modelDownload || !view.project.isOpen}>Download grade pack</a>
          <button id="show-export" onClick={() => actions().openExport()} type="button" hidden={!view.project.canExport}>Export image</button>
          <a class="button-link" href="../docs/">Docs</a>
          <button id="show-help" onClick={() => actions().openHelp()} type="button" hidden={view.project.canLeaveReview} aria-label="Viewer help" class="icon-button">?</button>
        </div>
      </header>

      <input id="snapshot-input" type="file" ref={(input) => input.setAttribute("webkitdirectory", "")} multiple hidden />
      <input id="linked-source-input" type="file" hidden />
      <input id="new-project-input" type="file" accept=".jpg,.jpeg,.png,.tif,.tiff,.dng,.cr2,image/jpeg,image/png,image/tiff" hidden />
      <input id="archive-input" type="file" accept=".zip,application/zip" hidden />
      <input id="model-input" type="file" multiple accept=".zip,.json,.onnx" hidden />

      <div class="notice" id="notice" hidden={!view.notice.visible}>
        <span id="notice-message" role="alert">{view.notice.message}</span>
        <div class="notice-actions">
          <button id="reconnect" onClick={() => actions().reconnect()} type="button" hidden={!view.notice.canReconnect}>Reconnect folder</button>
          <button id="choose-linked-source" onClick={() => actions().chooseSource()} type="button" hidden={!view.notice.canChooseSource}>Choose original photograph</button>
          <button id="clear-review-link" onClick={() => actions().leaveReview()} type="button" hidden={!view.notice.canLeave}>Leave linked review</button>
        </div>
      </div>

      <main id="welcome" class="welcome" hidden={view.project.isOpen}>
        <section class="welcome-card" aria-labelledby="welcome-title">
          <div class="welcome-art" aria-hidden="true"><span></span></div>
          <h1 id="welcome-title">{view.welcome.title}</h1>
          <p id="welcome-description">{view.welcome.description}</p>
          <div class="welcome-actions">
            <button id="welcome-new" onClick={() => actions().createProject()} class="primary" type="button" hidden={!view.authoring.canCreate}>Import photograph</button>
            <button id="welcome-open" onClick={() => actions().openFolder()} type="button" hidden={!view.project.canOpenFolder}>Open folder</button>
            <button id="welcome-import" onClick={() => actions().importSnapshot()} type="button" hidden={!view.project.canImportSnapshot}>Import snapshot</button>
            <button id="welcome-archive" onClick={() => actions().openArchive()} type="button" hidden={!view.authoring.canOpenArchive}>Open project archive</button>
            <button id="welcome-model" onClick={() => actions().chooseModel()} type="button" hidden={!view.authoring.canInstallModel}>Install model pack</button>
            <a id="welcome-download-model" class="button-link" rel="noopener noreferrer" href={view.authoring.modelDownload || undefined} hidden={!view.authoring.modelDownload}>Download grade pack</a>
          </div>
          <p class="welcome-footnote" id="welcome-footnote" hidden={view.project.canLeaveReview}>{typeof window.showDirectoryPicker === "function"
            ? "Browser projects are saved on this device. Export a project archive to keep a portable copy."
            : "Photographs and edits stay on this device. Export project archives to keep portable copies."}</p>
        </section>
        <p class="welcome-footnote"><a href="../THIRD-PARTY.html">Third-party notices</a></p>
        <span class="build build-welcome" id="version-welcome" title={view.build.commit}>{view.build.label}</span>
      </main>
    </>
  );
}
