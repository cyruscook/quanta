import { For, Show } from "solid-js";

export interface FeedbackEntry {
  label: string;
  comment?: string;
}

interface Props {
  entries: readonly FeedbackEntry[];
  editable: boolean;
  busy: boolean;
  emptyClass: string;
  edit: (index: number) => void;
}

export function FeedbackSummary(props: Props) {
  return (
    <For each={props.entries}>
      {(entry, index) => {
        const hasComment = () => Boolean(entry.comment?.trim());
        return (
          <li>
            <h3>{entry.label}</h3>
            <p class={hasComment() ? undefined : props.emptyClass}>
              {hasComment() ? entry.comment : "No comment"}
            </p>
            <Show when={props.editable}>
              <button
                type="button"
                aria-label={`Edit comment for revision ${index() + 1}`}
                disabled={props.busy}
                onClick={() => props.edit(index())}
              >
                Edit
              </button>
            </Show>
          </li>
        );
      }}
    </For>
  );
}
