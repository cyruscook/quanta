# Quanta binaries

The archive contains the Quanta command-line program, its stdio MCP server, the complete corresponding source archive, and the dependency license inventory. The bundled source archive carries the application source, build scripts, dependency sources, copyright notices and license texts required to rebuild and relink these binaries.

Both executables incorporate rawler 0.8.0 under the GNU Lesser General Public License version 2.1. Its source and copyright information and a copy of that license are in `vendor/rawler-0.8.0/` inside the source archive. Recipients may modify Quanta for their own use and reverse engineer it for debugging modifications to the LGPL library. Third-party works retain their own licenses. The optional SAM runtime and weights are obtained separately.

The bundled lens calibrations are adapted from Lensfun data under CC BY-SA 3.0. Their sources, attribution, coefficients and change record are included under `crates/quanta-core/calibrations/` in the source archive. The license is also included in the binary archive.

The embedded Display P3 profile is the CC0 Compact ICC Profiles version. The FOGRA39 coated proof profile is fitted from Fogra characterization data. Profile provenance, data notices and licenses accompany the source in `crates/quanta-io/profiles/README.md`.

## Rebuild with a modified decoder

Extract the included source archive. In its root, copy `vendor/rawler-0.8.0/` to `third_party/rawler/`. Modify the copy. Append this override to the workspace Cargo.toml.

```toml
[patch.crates-io]
rawler = { path = "third_party/rawler" }
```

With the pinned toolchain installed, run `cargo update --offline -p rawler` followed by `cargo build --release --frozen -p quanta-cli -p quanta-mcp`. This relinks both executables with the modified library. The outputs are in `target/release/`. A locally modified renderer needs a distinct version before it creates documents intended for reproducible replay.

The executable targets are `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin` with Rust's baseline CPU flags. BUILDINFO records the compiler, revision, and build-host libc or macOS version. The release workflow checks the downloads on Ubuntu 24.04 x86-64 and macOS 15 on Apple Silicon. The source distribution supports a pinned offline build on either platform.
