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

We're still working on the exact interface for the user to interact with Quanta. I've created [Quanta Viewer](https://cyruscook.github.io/quanta/) which allows the user to see previews and export each revision, and the agent can create deep links into specific revisions. I have a lot more ideas for this I will be implementing. 

## Installation

Using my [Homebrew Tap](https://github.com/cyruscook/homebrew-tap) run `brew install cyruscook/tap/quanta`.

Or download the latest release for your architecture from [the GitHub Releases](https://github.com/cyruscook/quanta/releases).

## Usage

Point your agent to the [Quanta Agent Skill](skills/quanta/SKILL.md), and ask it to edit an image. Give it a brief, or just ask it to generate prototypes that you can pick from.

View revisions in your browser by opening the `.quanta` project folder in [Quanta Viewer](https://cyruscook.github.io/quanta/). Copy the revision IDs you like and give them to your agent with feedback. Then ask your agent to export, or export yourself via Quanta Viewer.
