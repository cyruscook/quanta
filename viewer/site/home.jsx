import { createSignal } from "solid-js";
import { Portal, render } from "solid-js/web";
import { matchesReviewLink } from "../review-link.js";
import original from "./assets/coast-original.webp";
import lifted from "./assets/coast-lifted.webp";

function Comparison() {
  const [split, setSplit] = createSignal(50);

  return (
    <>
      <div class="photo-comparison" style={{ "--split": `${split()}%` }}>
        <img
          class="hero-image"
          src={original}
          width="1200"
          height="800"
          alt="Original exposure of sea stacks and breaking waves at dusk."
          fetchpriority="high"
        />
        <img
          class="hero-image lifted-image"
          src={lifted}
          width="1200"
          height="800"
          alt="The same photograph after lifting exposure by 0.85 EV."
          fetchpriority="high"
        />
        <div class="photo-label original-label" hidden={split() < 20} aria-hidden="true">Original</div>
        <div class="photo-label lifted-label" hidden={split() > 80} aria-hidden="true">Edited</div>
        <input
          class="comparison-input"
          type="range"
          min="0"
          max="100"
          value={split()}
          aria-label="Before and after comparison"
          aria-valuetext={`${split()} percent original, ${100 - split()} percent edited`}
          onInput={(event) => setSplit(event.currentTarget.valueAsNumber)}
        />
        <span class="comparison-handle" aria-hidden="true"><span>‹</span><span>›</span></span>
      </div>
      <Portal mount={document.getElementById("comparison-choices")}>
        <div class="comparison-choices" role="group" aria-label="Example photograph view">
          <button type="button" aria-pressed={split() === 100} onClick={() => setSplit(100)}>Original</button>
          <button type="button" aria-pressed={split() > 0 && split() < 100} onClick={() => setSplit(50)}>Split view</button>
          <button type="button" aria-pressed={split() === 0} onClick={() => setSplit(0)}>Edited</button>
        </div>
      </Portal>
    </>
  );
}

function forwardLegacyReviewLink() {
  if (!matchesReviewLink(location.hash)) return false;
  location.replace(`./viewer/${location.search}${location.hash}`);
  return true;
}

if (!forwardLegacyReviewLink()) {
  window.addEventListener("hashchange", forwardLegacyReviewLink);
  const comparison = document.getElementById("comparison");
  comparison.replaceChildren();
  render(() => <Comparison />, comparison);
}
