import { For, Show } from "solid-js";
import type { ViewerView } from "./view-state";

function formatValue(value: unknown) {
  if (value === undefined) return "—";
  return typeof value === "string" ? value : JSON.stringify(value);
}

export function Inspector({ panels, changes }: Pick<ViewerView, "panels" | "changes">) {
  return (
    <aside class="inspector" id="inspector" aria-labelledby="inspector-heading" hidden={!panels.inspector}>
      <div class="panel-heading"><h2 id="inspector-heading">Inspector</h2></div>
      <div class="segmented inspector-tabs" role="group" aria-label="Inspector view">
        <button id="show-changes" type="button" aria-controls="changes" aria-pressed={!panels.masks}>Changes</button>
        <button id="show-masks" type="button" aria-controls="masks" aria-pressed={panels.masks}>Masks</button>
      </div>
      <div class="inspector-body" id="changes" hidden={panels.masks}>
        <Show when={changes.context}>
          <p class="inspector-detail">{changes.context}</p>
        </Show>
        <For each={changes.operations} fallback={
          <Show when={changes.emptyMessage}>
            <p class="inspector-detail">{changes.emptyMessage}</p>
          </Show>
        }>
          {(change) => (
            <section class="change-card">
              <h3>{change.action} {change.label}</h3>
              <Show when={change.nodeId}>
                <code class="change-id">{change.nodeId}</code>
              </Show>
              <Show when={change.fields.length}>
                <dl class="change-fields">
                  <For each={change.fields}>
                    {(field) => (
                      <div>
                        <dt>{field.name.replaceAll("_", " ")}</dt>
                        <dd>
                          <Show when={change.action !== "Added"}>
                            <code>{formatValue(field.before)}</code>
                          </Show>
                          <Show when={change.action === "Changed"}>
                            <span class="change-arrow">→</span>
                          </Show>
                          <Show when={change.action !== "Removed"}>
                            <code>{formatValue(field.after)}</code>
                          </Show>
                        </dd>
                      </div>
                    )}
                  </For>
                </dl>
              </Show>
            </section>
          )}
        </For>
      </div>
      <div class="inspector-body" id="masks" hidden={!panels.masks}>
        <p class="inspector-detail" id="mask-context"></p>
        <label for="mask-select">Stored mask</label>
        <select id="mask-select"></select>
        <p class="inspector-detail" id="mask-type"></p>
        <label for="mask-style">Display</label>
        <select id="mask-style">
          <option value="outline">Outline</option><option value="tint">Tint</option><option value="coverage">Coverage</option>
        </select>
        <label class="opacity" id="mask-opacity-label" for="mask-opacity" hidden>
          <span>Opacity <output id="mask-opacity-value">45%</output></span>
          <input id="mask-opacity" type="range" min="0" max="100" value="45" />
        </label>
        <button id="hide-mask" type="button" disabled>Hide mask</button>
        <p class="inspector-detail" id="mask-status" role="status"></p>
      </div>
    </aside>
  );
}
