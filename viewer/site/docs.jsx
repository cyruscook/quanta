import { createSignal, onCleanup } from "solid-js";
import { render } from "solid-js/web";

function CopyButton(props) {
  const [status, setStatus] = createSignal("");
  let reset;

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
      <button
        class="copy-button"
        type="button"
        aria-label={`Copy ${props.label}`}
        onClick={copy}
      >
        {status() || "Copy"}
      </button>
      <span class="visually-hidden" role="status">{status()}</span>
    </>
  );
}

if (navigator.clipboard) {
  for (const mount of document.querySelectorAll(".copy-mount")) {
    const code = mount.nextElementSibling.querySelector("code");
    render(() => <CopyButton code={code} label={mount.dataset.copyLabel} />, mount);
  }
}
