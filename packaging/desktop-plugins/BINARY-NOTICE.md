# Quanta desktop plugin binaries

The bundled Quanta MCP server incorporates rawler 0.8.0 under the GNU Lesser
General Public License version 2.1. See `RAWLER-LGPL-2.1.txt`. Recipients may
modify Quanta for their own use and reverse engineer it for debugging
modifications to the LGPL library. Third-party works retain their licenses.

Download the corresponding source and its checksum from the same release.
The archive contains the application source, build scripts, locked dependency
sources, build configuration, and copyright and license notices. Rawler's
source, copyright information and license are in `vendor/rawler-0.8.0/`.

- [Corresponding source](@SOURCE_URL@)
- [SHA-256 checksum](@SOURCE_URL@.sha256)

The bundled lens calibrations are adapted from Lensfun data under CC BY-SA 3.0.
The source archive contains their sources, attribution, coefficients and
change record under `crates/quanta-core/calibrations/`. See
`licenses/lensfun-calibration-CC-BY-SA-3.0.txt`.

The embedded Display P3 profile is the CC0 Compact ICC Profiles version. The FOGRA39 coated proof profile is fitted from Fogra characterization data. Profile provenance, data notices and licenses accompany the source in `crates/quanta-io/profiles/README.md`.

## Rebuild with a modified decoder

Extract the source archive. In its root, copy `vendor/rawler-0.8.0/` to
`third_party/rawler/` and modify the copy. Append this override to `Cargo.toml`.

```toml
[patch.crates-io]
rawler = { path = "third_party/rawler" }
```

With the pinned Rust toolchain installed, run `cargo update --offline -p rawler`
then `cargo build --release --frozen -p quanta-mcp`. This relinks the server
with your modified library. Replace `server/quanta-mcp` in the extracted
plugin with `target/release/quanta-mcp` and reinstall or reload it. To
reinstall a modified MCP bundle, ZIP the contents of its extracted directory
with `manifest.json` at the archive root and use the `.mcpb` extension.

A locally modified renderer needs a distinct version before it creates
documents intended for reproducible replay. `BUILDINFO` records the original
compiler, revision, and build-host libc or macOS version.
