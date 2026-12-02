use std::{env, fs, path::Path, process::Command};

use sha2::{Digest, Sha256};

fn main() {
    let mut namespace = Sha256::new();
    for key in [
        "TARGET",
        "PROFILE",
        "OPT_LEVEL",
        "CARGO_CFG_TARGET_FEATURE",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_FEATURE_NATIVE",
    ] {
        namespace.update(key);
        namespace.update([0]);
        namespace.update(env::var(key).unwrap_or_default());
        namespace.update([0]);
    }
    let compiler = Command::new(env::var_os("RUSTC").expect("Cargo sets RUSTC"))
        .arg("-vV")
        .output()
        .expect("read compiler fingerprint");
    assert!(compiler.status.success(), "read compiler fingerprint");
    namespace.update(compiler.stdout);
    for path in [
        "build.rs",
        "Cargo.toml",
        "src",
        "../quanta-io/Cargo.toml",
        "../quanta-io/src",
        "../quanta-io/profiles",
        "../quanta-core/Cargo.toml",
        "../quanta-core/src",
        "../quanta-core/calibrations",
        "../../Cargo.toml",
        "../../Cargo.lock",
    ] {
        println!("cargo:rerun-if-changed={path}");
        fingerprint(Path::new(path), &mut namespace);
    }
    println!(
        "cargo:rustc-env=QUANTA_EXECUTION_NAMESPACE={:x}",
        namespace.finalize()
    );
}

fn fingerprint(path: &Path, namespace: &mut Sha256) {
    if path.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(path)
            .expect("read kernel sources")
            .map(|entry| entry.expect("read kernel source").path())
            .collect();
        entries.sort();
        for entry in entries {
            fingerprint(&entry, namespace);
        }
    } else {
        let bytes = fs::read(path).expect("read execution namespace input");
        namespace.update(path.to_string_lossy().as_bytes());
        namespace.update([0]);
        namespace.update((bytes.len() as u64).to_le_bytes());
        namespace.update(bytes);
    }
}
