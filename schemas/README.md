# Quanta public schemas

Run `quanta --schemas` to print the public API catalog. The current release snapshot is in [v3/commands.json](v3/commands.json).

| Catalog field | Contents |
| --- | --- |
| `contract_version` | Major version of Quanta's command contract. The renderer and MCP protocol have their own versions. |
| `commands` | Each CLI command's MCP tool name and Draft 2020-12 JSON Schemas for its request and successful reply. |
| `error_schema` | The application error envelope, including its stable code and retryability indicator. |
| `operations` | Versioned operation parameters, units, defaults, ranges, stages, and input and output signal contracts. |
| `intent_recipes` | Photographic workflows available in the current renderer, including command arguments and follow-up edits. |

The CLI writes the reply or error envelope as JSON. MCP advertises the same command schemas through `tools/list` and returns the same application payload in `structuredContent`. For a failed command, MCP sets `isError`. A render or comparison tool can also include inline preview images. Use `describe` to inspect the resolved execution plan and supported operations of a particular revision. Call `discover` to find intent recipes, optionally filtered by a retained revision's renderer.

Use `review-create` to return a viewer link for one or more candidate and baseline pairs. Use `review-read` to read one review by ID or list the project's review history. Use `review-wait` to wait for one submission. It defaults to 30 seconds and returns `submission: null` if the timeout elapses. MCP clients can supply `params._meta.progressToken` on `tools/call` to receive a `notifications/progress` event when a submission is ready. The completed tool result contains the feedback. [Review examples](../skills/quanta/SKILL.md#review-a-candidate-with-someone)

To change an earlier operation, select the revision in `describe` and read its `revision.recipe.operations`. Send its ID as `base_revision` in `apply` and use the operation's `id` as `node_id` in a `set`, `move`, or `remove` edit. An `insert` takes a new node ID and optionally a same-stage `after` anchor. With `after` omitted, `insert` appends within its stage and `move` repositions a node at the start of its stage. [Editing examples](../skills/quanta/SKILL.md#revise-an-earlier-step)

The snapshot conformance test compares both transports against the checked-in contract. After an intentional, reviewed API change, refresh the snapshot from the updated source under the locked toolchain.

```sh
cargo run --locked -p quanta-cli -- --schemas \
  | python3 -m json.tool --indent 2 > schemas/v3/commands.json
cargo test --locked -p quanta-conformance --test schema
```
