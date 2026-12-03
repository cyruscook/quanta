import { For } from "solid-js";

export type Side = "a" | "b";

export interface RevisionReference {
  role: string;
  label: string;
  id?: string;
  prefix: string;
}

export interface ComparisonView {
  a: RevisionReference;
  b: RevisionReference;
  mode: Side | "pair";
  parent: { enabled: boolean; selected: boolean };
  saved: { enabled: boolean; selected: boolean };
  baseline: string;
  alternatives: { id: string; label: string }[];
}

export interface ComparisonActions {
  selectSide: (side: Side) => void;
  copySide: (side: Side) => void;
  togglePair: () => void;
  showPair: () => void;
  compareParent: () => void;
  compareSaved: () => void;
  compareRevision: (id: string) => void;
  openFullscreen: () => void;
}

interface Props {
  reviewing: boolean;
  view: ComparisonView;
  actions: () => ComparisonActions;
}

function Reference(props: {
  side: Side;
  reference: RevisionReference;
  viewed: boolean;
  actions: () => ComparisonActions;
}) {
  const upper = props.side.toUpperCase();
  const copyLabel = `Copy ${upper} revision ID`;
  const reference = () => props.reference;
  const accessibleName = () =>
    [upper, reference().role, reference().label, reference().id && `revision ${reference().prefix}`]
      .filter(Boolean)
      .join(", ");

  return (
    <div class="reference" id={`reference-${props.side}`}>
      <button
        id={`view-${props.side}`}
        class="reference-view"
        type="button"
        aria-label={accessibleName()}
        aria-pressed={props.viewed}
        disabled={!reference().id}
        onClick={() => props.actions().selectSide(props.side)}
      >
        <span class="side-key" aria-hidden="true">
          {upper}
        </span>
        <span class="reference-text">
          <span id={`name-${props.side}`}>{reference().role}</span>
          <span
            class="assigned-name"
            id={`name-${props.side}-assigned`}
            hidden={!reference().label}
            title={reference().label}
          >
            {reference().label}
          </span>
          <code id={`id-${props.side}`} title={reference().id}>
            {reference().prefix}
          </code>
        </span>
      </button>
      <button
        id={`copy-${props.side}`}
        class="icon-button copy"
        type="button"
        aria-label={copyLabel}
        title={copyLabel}
        disabled={!reference().id}
        onClick={() => props.actions().copySide(props.side)}
      >
        <span class="copy-symbol" aria-hidden="true"></span>
      </button>
    </div>
  );
}

export function ComparisonControls(props: Props) {
  const view = props.view;
  return (
    <div
      class="comparison"
      id="comparison"
      hidden={props.reviewing}
      aria-label="Comparison controls"
    >
      <div class="reference-group" role="group" aria-label="A/B comparison">
        <Reference side="a" reference={view.a} viewed={view.mode === "a"} actions={props.actions} />
        <Reference side="b" reference={view.b} viewed={view.mode === "b"} actions={props.actions} />
        <button
          id="side-by-side"
          type="button"
          aria-controls="comparison-photos"
          aria-pressed={view.mode === "pair"}
          disabled={!view.a.id}
          onClick={() => props.actions().togglePair()}
        >
          Side by side
        </button>
      </div>
      <div class="baseline-controls" role="group" aria-label="Select comparison baseline">
        <button
          id="compare-parent"
          type="button"
          aria-pressed={view.parent.selected}
          disabled={!view.parent.enabled}
          onClick={() => props.actions().compareParent()}
        >
          Compare with Parent
        </button>
        <button
          id="compare-saved"
          type="button"
          aria-pressed={view.saved.selected}
          disabled={!view.saved.enabled}
          onClick={() => props.actions().compareSaved()}
        >
          Compare with Saved
        </button>
        <label class="visually-hidden" for="baseline">
          Other baseline
        </label>
        <select
          id="baseline"
          title="Select another baseline"
          disabled={!view.alternatives.length}
          onChange={(event) => props.actions().compareRevision(event.currentTarget.value)}
        >
          <option value="" disabled selected={view.baseline === ""}>
            Other baseline…
          </option>
          <For each={view.alternatives}>
            {(revision) => (
              <option value={revision.id} selected={revision.id === view.baseline}>
                {revision.label}
              </option>
            )}
          </For>
        </select>
      </div>
    </div>
  );
}
