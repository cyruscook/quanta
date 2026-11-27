# Source distribution

`scripts/package-source` archives the current commit, copies every locked Rust dependency into a pristine vendor directory, installs the matching Cargo source configuration, and builds the prepared tree with Cargo networking disabled. The archive includes its notices and a SHA-256 sidecar in `dist/`. Extract the archive and use `cargo build --workspace --frozen` with the toolchain from `rust-toolchain.toml`.

The RAW adapter uses the unmodified rawler source. The source archive includes its Cargo package, authorship, license text and camera data under `vendor/rawler-*/`. The upstream project publishes the library under LGPL-2.1. The upstream URL, selected version and checksum travel in the package metadata and lockfile. A downstream binary distributor needs to account for the library's license, including the recipient's ability to modify the library and relink. Quanta's initial release packaging distributes source. [dnglab / rawler](https://github.com/dnglab/dnglab/tree/main/rawler)

The optional SAM 3.1 worker uses a separately installed inference environment. Obtain model weights from the model publisher under its access terms. The source bundle contains the integration and reference fixtures. Fixture credits and redistribution terms are recorded alongside each corpus.
