import { For, Show } from "solid-js";
import type { ViewerActions, ViewerView } from "./view-state";

type Props = Pick<ViewerView, "panels" | "rail"> & { actions: () => ViewerActions };

export function RevisionHistory({ panels, rail, actions }: Props) {
  return (
    <aside class="history" id="history" aria-labelledby="history-heading" hidden={!panels.history}>
      <div class="panel-heading">
        <h2 id="history-heading">Revisions</h2>
        <span class="muted" id="revision-count">
          {rail.total}
        </span>
      </div>
      <div class="segmented rail-tabs" role="group" aria-label="Revision view">
        <button
          id="revision-level"
          type="button"
          onClick={() => actions().rail.setFullTree(false)}
          aria-pressed={!rail.fullTree}
          aria-controls="revision-list"
        >
          By level
        </button>
        <button
          id="all-revisions"
          type="button"
          onClick={() => actions().rail.setFullTree(true)}
          aria-pressed={rail.fullTree}
          aria-controls="revision-list"
        >
          Full tree
        </button>
      </div>
      <div class="rail-context">
        <div
          class="rail-navigation"
          id="rail-navigation"
          role="group"
          aria-label="Navigate revision levels"
          hidden={!rail.parent}
        >
          <button
            id="revision-up"
            type="button"
            onClick={() => actions().rail.goUp()}
            aria-controls="revision-list"
          >
            ↑ Up one level
          </button>
          <button
            id="revision-roots"
            type="button"
            onClick={() => actions().rail.roots()}
            aria-controls="revision-list"
            hidden={!rail.parent?.hasParent}
          >
            Roots
          </button>
        </div>
        <h3 id="rail-level-heading" tabindex={-1}>
          {rail.heading}
        </h3>
        <button
          id="revision-level-parent"
          onClick={() => actions().rail.selectParent()}
          class="rail-parent"
          type="button"
          hidden={!rail.parent}
          title={rail.parent ? `View ${rail.parent.name} (${rail.parent.id})` : undefined}
          aria-label={rail.parent ? `View ${rail.parent.name} (${rail.parent.prefix})` : undefined}
          aria-current={rail.parent?.id === rail.selected}
        >
          <span id="rail-parent-name">{rail.parent?.name}</span>
          <code id="rail-parent-id">{rail.parent?.prefix}</code>
        </button>
        <p class="muted" id="rail-level-status" aria-live="polite" aria-atomic="true">
          {rail.status}
        </p>
      </div>
      <ul
        class="revision-list"
        id="revision-list"
        role="list"
        aria-labelledby={
          rail.parent ? "rail-level-heading rail-parent-name rail-parent-id" : "rail-level-heading"
        }
      >
        <For each={rail.rows}>
          {(row) => {
            const viewed = () => row.id === rail.selected;
            const tags = () =>
              [viewed() && "Viewed", row.id === rail.saved && "Saved"].filter(Boolean).join(" · ");
            const copyLabel = () => `Copy revision ID ${row.prefix}`;
            const descendLabel = () =>
              `Browse children of ${row.summary} (${row.prefix}), ${row.descendants} ${row.descendants === 1 ? "descendant" : "descendants"}`;
            return (
              <li
                class="revision-card"
                data-revision={row.id}
                aria-current={viewed()}
                title={row.firstSeen}
                style={{ "--indent": `${Math.min(6, row.depth) * 7}px` }}
              >
                <button
                  class="revision-select"
                  type="button"
                  aria-current={viewed()}
                  onClick={() => actions().selectRevision(row.id)}
                >
                  <span class="revision-thumb" data-revision={row.id} aria-hidden="true">
                    <span class="revision-placeholder" title="Preview">
                      —
                    </span>
                  </span>
                  <span class="revision-text">
                    <span class="revision-summary">{row.summary}</span>
                    <code class="revision-reference" title={row.id}>
                      {row.prefix}
                    </code>
                    <Show when={row.parentPrefix}>
                      <span class="revision-parent">Parent {row.parentPrefix}</span>
                    </Show>
                    <span class="revision-tags">{tags()}</span>
                  </span>
                </button>
                <div class="revision-actions">
                  <button
                    class="icon-button copy"
                    type="button"
                    aria-label={copyLabel()}
                    title={copyLabel()}
                    onClick={() => actions().copyRevision(row.id)}
                  >
                    <span class="copy-symbol" />
                  </button>
                  <Show when={row.descendants}>
                    <button
                      class="revision-descend"
                      type="button"
                      aria-controls="revision-list"
                      aria-label={descendLabel()}
                      title={descendLabel()}
                      onClick={() => actions().browseLevel(row.id)}
                    >
                      {row.descendants} ›
                    </button>
                  </Show>
                </div>
              </li>
            );
          }}
        </For>
      </ul>
    </aside>
  );
}
