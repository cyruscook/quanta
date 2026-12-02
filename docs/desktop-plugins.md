# Edit and review in ChatGPT Desktop or Claude Desktop

Install Quanta once, then give your agent the local path to a photograph and the look you want. Quanta runs on your computer. The agent develops retained revisions in a `.quanta` project and opens an interactive review in the conversation. Your desktop host receives the rendered review images and the feedback you choose to share.

Download the bundle for your host and computer from the same Quanta release. Each includes the native editing engine and its adaptive grading runtime. [Quanta releases](https://github.com/cyruscook/quanta/releases/latest)

| Desktop host | Qualified platform | Download |
| --- | --- | --- |
| ChatGPT Desktop, local Work environment | macOS 15, Apple Silicon | `chatgpt-marketplace-macos-arm64.zip` for personal installation, or `chatgpt-macos-arm64.zip` for workspace import |
| Claude Desktop | macOS 15, Apple Silicon | `claude-macos-arm64.mcpb` |
| Claude Desktop for Linux (beta) | Ubuntu 24.04, x86-64 | `claude-linux-x86_64.mcpb` |

Asset names start with `quanta-<version>-`. Each has a matching SHA-256 file. To verify a download, place both files in a directory, change to that directory, and run `shasum -a 256 -c <filename>.sha256`.

## Install in ChatGPT Desktop

1. Extract the **chatgpt-marketplace** ZIP to a folder you intend to keep. It contains a directory named `quanta-marketplace`.
2. In ChatGPT Desktop’s local Work environment, open `quanta-marketplace` as the project folder. Open **Plugins**, select **Quanta Local**, and install **Quanta**.
3. Open a local Work conversation and select Quanta from your plugins.

If you use the Codex CLI, you can register the marketplace for your account and install from the terminal. Restart ChatGPT Desktop after installation.

```sh
codex plugin marketplace add "/absolute/path/to/quanta-marketplace"
codex plugin add quanta@quanta-local
```

Workspace administrators with plugin uploads enabled can instead upload the **chatgpt** ZIP in **Admin Console → Plugins → Add → Upload plugin**. Members can then install the plugin for use in their local desktop environment. [OpenAI local plugin installation](https://developers.openai.com/plugins/build/plugins#install-a-local-plugin-manually) · [Plugins in ChatGPT](https://help.openai.com/en/articles/20001256-plugins-in-chatgpt)

## Open Quanta Studio

Select **Quanta** in the Work sidebar, or add Quanta as a tab in a conversation. Under **Start an edit**, choose a photographic workflow and add it to your chat draft. Attach your photograph or give its local path. You can also search for a workflow by mentioning Quanta in the composer. Local marketplace links can open a particular workflow, for example [Refine detail](codex://plugins/quanta@quanta-local/app/quanta_studio?path=%2Fworkflows%2Frefine_detail).

**Recent reviews** lists comparisons opened with the installed plugin. Quanta keeps up to 128 project locations in a local history file. Choose one to inspect the photographs and submit feedback. Reviews reopen from the project after restarting. If you move a project, ask Quanta to open the review at its new location. Set the initial comparison mode in the plugin’s **Review preferences**.

In a compatible desktop host, open a JPEG or PNG with **Quanta Photo** to compose an edit request beside the image. A plain-text file with the extension `.quantabrief` holds notes for an edit. The studio can read the notes into a draft and save changes when the host grants versioned write access.

## Install in Claude Desktop

1. Open **Settings → Desktop app → Extensions → Manage → Advanced settings → Install Extension**.
2. Select the **.mcpb** for your platform, review the local extension details, and choose **Install**. Open a new chat and enable Quanta.

To update, download the bundle from the new Quanta release and install it through the same settings. [Anthropic desktop extension guide](https://support.claude.com/en/articles/10949351-getting-started-with-local-mcp-servers-on-claude-desktop)

## Make a first edit

> Use Quanta to open the photograph at `/absolute/path/to/portrait.jpg`. Make a natural-light version and a warmer version with restrained highlights. Label each one and show me both against the original before saving.

The review opens on the first comparison. Switch between revisions, inspect each pair together or individually, and use **Wipe** to compare aligned versions. Choose **Inspect** for more room or **1:1** to see each rendered preview pixel at one device pixel. Pan to the detail you care about. Write a comment for each version you want to discuss, review your comments, and submit. Feedback stays with the project, so you can return to it later in either desktop host or in Quanta Viewer.

![Quanta Photo Review comparing two espresso exposures with a draggable wipe and a comment on the selected revision](images/desktop-review.png)

Photograph by Rachel Michetti at Pikolo Espresso Bar (CC0). [Image source and credit](https://github.com/scikit-image/scikit-image/blob/e8a42ba85aaf5fd9322ef9ca51bc21063b22fcae/skimage/data/_fetchers.py#L912-L928)

For example, after submitting, ask “Use my comments to refine the warm version, then show me the result.” Ask the agent to save your choice or export it to a local file when you are ready.

If the host displays a text result, open its Quanta Viewer link and select the corresponding local project. To revisit an embedded review, ask the agent to reopen that review for the same project. If the original was linked, give the agent its local path so Quanta can verify it.
