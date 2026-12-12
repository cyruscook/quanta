<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./viewer/site/assets/Quanta-Wordmark-Dark.svg">
  <img src="./viewer/site/assets/Quanta-Wordmark.svg" alt="Quanta logo">
</picture>


An agent-first photo editor. Quanta is NOT designed to be used by humans - but rather it enables agents to edit photos under a user's directive with tight feedback loops.

Under the hood, Quanta is a deterministic, incremental image compiler. Quanta projects are represented as directories on disk, which takes a lot of inspiration from git. Quanta projects can be locked, and contain a cache, blobs (content-addressed binary dependencies such as materialised masks), and a manifest which contains a content-addressed revision tree. Each revision has a parent, and a recipe.

Revisions contain their parent an a recipe, which contains the entire processing pipeline. Operations in the pipeline look like:

```json
{
  "id": "olive_foliage",
  "type": "hue_grade",
  "version": 1,
  "params": {
    "center_degrees": 150.0,
    "chroma_factor": 0.76,
    "shift_degrees": -20.0,
    "width_degrees": 125.0
  }
}
```

Because child revisions contain an entire pipeline, rather than just extra operations to apply on top of the parent's pipeline, revisions can act across the entire rendering pipeline, placing new operations at the right part of the pipeline, or editing an existing operation.

Agents interact with Quanta projects via the CLI or MCP. The idea is that they can easily create multiple prototype revisions, display them to the user, collect feedback from the user, and iterate on individual revisions.

Your agent can send you a link to a specific revision or comparison in [Quanta Studio](https://quantaedit.com/studio/local). You don't need an account, and your photos stay on your device.

## Installation

Using my [Homebrew Tap](https://github.com/cyruscook/homebrew-tap) run `brew install cyruscook/tap/quanta`.

Or download the latest release for your architecture from [the GitHub Releases](https://github.com/cyruscook/quanta/releases).

## Usage

Point your agent to the [Quanta Agent Skill](skills/quanta/SKILL.md), and ask it to edit an image. Give it a brief, or just ask it to generate prototypes that you can pick from.

Open your agent's review link and choose the matching `.quanta` project folder. Compare the edits, download your feedback and give it to your agent. Then ask your agent to export the revision you chose.
