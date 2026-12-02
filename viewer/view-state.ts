import { createStore } from "solid-js/store";

export interface ViewerActions {
  openFolder: () => void;
  createProject: () => void;
  openArchive: () => void;
  chooseModel: () => void;
  makeEditable: () => void;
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

interface RecipeChange {
  action: string;
  label: string;
  nodeId?: string;
  fields: { name: string; before: unknown; after: unknown }[];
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
      canMakeEditable: false,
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
      inspector: false,
      clean: false,
      reviewing: false,
      masks: false,
    },
    changes: {
      context: "",
      emptyMessage: "",
      operations: [] as RecipeChange[],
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
