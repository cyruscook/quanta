import { createStore } from "solid-js/store";
import type { FeedbackEntry } from "../review/FeedbackSummary";

interface RecentReview {
  id: string;
  project: string;
  projectName: string;
  title?: string;
  count: number;
}

interface Workflow {
  uri: string;
  name: string;
  description: string;
}

interface ProjectReview {
  id: string;
  title?: string;
}

export type ComparisonMode = "pair" | "wipe" | "baseline" | "candidate";

export interface PhotoPreview {
  label: string;
  revision?: string;
  url?: string;
}

export function createMcpView() {
  return createStore({
    screen: "connecting" as "connecting" | "studio" | "review",
    connectionMessage: "Waiting for a photo review…",
    viewerLink: undefined as string | undefined,
    hasStudio: false,
    studio: {
      busy: false,
      allReviews: false,
      reviews: [] as RecentReview[],
      visibleReviews: [] as RecentReview[],
      workflow: "",
      workflows: [] as Workflow[],
      workflowDescription: "",
      workflowGuidance: "",
      workflowAction: "Add to chat draft",
      canUseWorkflow: false,
    },
    review: {
      title: "",
      projectName: "",
      position: "",
      index: 0,
      labels: [] as string[],
      notice: "",
      status: "",
      error: "",
      comment: "",
      draftStatus: "",
      recordedComment: "",
      submitted: false,
      saving: false,
      canEdit: false,
      canSubmit: false,
      invalid: false,
      canShare: false,
      shareDisabled: false,
      shareLabel: "Send to chat",
      shareStatus: "",
    },
    project: {
      reviews: [] as ProjectReview[],
      decision: { active: false, saved: false, busy: false, description: "", status: "" },
    },
    comparison: {
      mode: "pair" as ComparisonMode,
      a: { label: "" } as PhotoPreview,
      b: { label: "" } as PhotoPreview,
      hasPair: false,
      canWipe: false,
      inspecting: false,
      message: "",
      retry: false,
      busy: false,
      detail: "",
      zoom: {
        readout: "—",
        canIn: false,
        canOut: false,
        canFit: false,
        canActual: false,
        actual: false,
      },
    },
    summary: {
      title: "Review your feedback",
      description: "",
      entries: [] as FeedbackEntry[],
      submitted: false,
      saving: false,
      canSubmit: false,
      error: "",
    },
  });
}

export type McpView = ReturnType<typeof createMcpView>[0];
export type SetMcpView = ReturnType<typeof createMcpView>[1];

export interface McpActions {
  select: (index: number) => void;
  comparison: {
    changeMode: (mode: ComparisonMode) => void;
    inspect: () => void;
    zoom: (direction: 1 | -1) => void;
    fit: () => void;
    actual: () => void;
    retry: () => void;
  };
  changeComment: (comment: string) => void;
  openSummary: () => void;
  closeSummary: () => void;
  editComment: (index: number) => void;
  submit: () => Promise<void>;
  share: () => Promise<void>;
  openViewer: (event: MouseEvent) => void;
  backToStudio: () => void;
  selectWorkflow: (uri: string) => void;
  useWorkflow: () => void;
  toggleReviews: () => void;
  resumeReview: (review: RecentReview) => void;
  project: {
    openReview: (id: string) => void;
    approve: () => void;
    export: () => void;
    refine: () => void;
  };
}
