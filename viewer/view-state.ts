import type { ViewingOptions, ZoomDirection, ZoomView } from "./PreviewZoom";
import type { ComparisonActions, ComparisonView } from "./ComparisonControls";
import type { ReviewActions, ReviewView, SummaryView } from "./review-session";
import { createStore } from "solid-js/store";

export interface ViewerActions {
  dispose: () => void;
  viewPhoto: {
    zoom: (fullscreen: boolean, direction: ZoomDirection) => void;
    setProof: (proof: string) => void;
    togglePixelInspection: () => void;
    closeFullscreen: () => void;
  };
  rail: {
    setFullTree: (fullTree: boolean) => void;
    goUp: () => void;
    roots: () => void;
    selectParent: () => void;
    toggle: () => void;
  };
  review: ReviewActions;
  comparison: ComparisonActions;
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

function initialZoom(): ZoomView {
  return {
    canZoomOut: false,
    canZoomIn: false,
    canFit: false,
    isFit: false,
    level: "—",
    visible: true,
  };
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
    zoom: { preview: initialZoom(), fullscreen: initialZoom() },
    viewing: {
      surround: "neutral",
      alpha: "neutral",
      alphaColor: "#777777",
    } satisfies ViewingOptions,
    comparison: {
      a: { role: "Baseline", label: "", prefix: "" },
      b: { role: "Candidate", label: "", prefix: "" },
      mode: "b",
      parent: { enabled: false, selected: false },
      saved: { enabled: false, selected: false },
      baseline: "",
      alternatives: [],
    } as ComparisonView,
    feedback: {
      title: "",
      itemTitle: "",
      position: "",
      index: 0,
      items: [],
      submitted: false,
      saving: false,
      status: "",
      comment: "",
      recordedComment: "",
      draftStatus: "",
      error: "",
      invalid: false,
      canSubmit: false,
    } as ReviewView,
    summary: {
      entries: [],
      title: "Submit feedback",
      description: "",
      submitted: false,
      saving: false,
      submitLabel: "Submit feedback",
      error: "",
    } as SummaryView,
    toast: "",
  });
}

export type ViewerView = ReturnType<typeof createViewerView>[0];
export type SetViewerView = ReturnType<typeof createViewerView>[1];
