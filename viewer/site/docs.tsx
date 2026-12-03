import { createSignal, onCleanup } from "solid-js";
import { render } from "solid-js/web";

function CopyButton(props: { code: HTMLElement; label: string }) {
  const [status, setStatus] = createSignal("");
  let reset: ReturnType<typeof setTimeout> | undefined;

  async function copy() {
    clearTimeout(reset);
    try {
      await navigator.clipboard.writeText(props.code.textContent);
      setStatus("Copied");
    } catch {
      setStatus("Copy failed");
    }
    reset = setTimeout(() => setStatus(""), 2400);
  }

  onCleanup(() => clearTimeout(reset));

  return (
    <>
      <button class="copy-button" type="button" aria-label={`Copy ${props.label}`} onClick={copy}>
        {status() || "Copy"}
      </button>
      <span class="visually-hidden" role="status">
        {status()}
      </span>
    </>
  );
}

if (navigator.clipboard) {
  for (const mount of document.querySelectorAll<HTMLElement>(".copy-mount")) {
    const code = mount.nextElementSibling?.querySelector("code");
    const label = mount.dataset.copyLabel;
    if (code && label) render(() => <CopyButton code={code} label={label} />, mount);
  }
}
