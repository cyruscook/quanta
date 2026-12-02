import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { matchesReviewLink } from "../review-link.js";
import original from "./assets/coast-original.webp";
import lifted from "./assets/coast-lifted.webp";

function Comparison() {
  const [split, setSplit] = createSignal(50);

  return (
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
      <div class="photo-label original-label" aria-hidden="true">Original</div>
      <div class="photo-label lifted-label" aria-hidden="true">Edited</div>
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
