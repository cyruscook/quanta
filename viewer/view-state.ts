import { createStore } from "solid-js/store";

export interface ViewerActions {
  openFolder: () => void;
  createProject: () => void;
  openArchive: () => void;
  chooseModel: () => void;
  saveProject: () => void;
  downloadProject: () => void;
  exportToFolder: () => void;
  cancelFolderExport: () => void;
  importSnapshot: () => void;
  refresh: () => void;
  leaveReview: () => void;
  reconnect: () => void;
  chooseSource: () => void;
  openHelp: () => void;
  openExport: () => void;
  selectRevision: (id: string) => void;
  copyRevision: (id: string) => void;
  browseLevel: (id: string) => void;
}

interface RevisionRow {
  id: string;
  depth: number;
  prefix: string;
  parentPrefix: string;
  summary: string;
  descendants: number;
  firstSeen?: string;
}

interface RevisionParent {
  id: string;
  name: string;
  prefix: string;
  hasParent: boolean;
}

export function createViewerView() {
  return createStore({
    project: {
      name: "",
      mode: "",
      isOpen: false,
      inReview: false,
      canOpenFolder: typeof window.showDirectoryPicker === "function",
      canImportSnapshot: true,
      canExport: false,
      canRefresh: false,
      canLeaveReview: false,
      showFolderAction: false,
      showSnapshotAction: false,
      refreshLabel: "Refresh",
      update: "",
    },
    authoring: {
      canCreate: true,
      canOpenArchive: true,
      editable: false,
      canSave: false,
      canDownload: false,
      canExportToFolder: false,
      exportingToFolder: false,
      canInstallModel: false,
      modelDownload: "",
      canGrade: false,
    },
    welcome: {
      importing: false,
      title: "Edit a photograph",
      description: "Drop a photograph or project ZIP here, or choose a file to get started.",
    },
    notice: {
      message: "",
      visible: false,
      canReconnect: false,
      canChooseSource: false,
      canLeave: false,
    },
    panels: {
      history: false,
      reviewing: false,
    },
    rail: {
      rows: [] as RevisionRow[],
      parent: null as RevisionParent | null,
      fullTree: false,
      heading: "Root revisions",
      total: 0,
      status: "",
      selected: null as string | null,
      saved: null as string | null,
    },
    build: {
      label: "",
      commit: "",
    },
    toast: "",
  });
}

export type ViewerView = ReturnType<typeof createViewerView>[0];
export type SetViewerView = ReturnType<typeof createViewerView>[1];
