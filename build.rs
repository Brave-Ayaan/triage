//! Generates the module lists for checks and cleaner rules, so adding one means adding a file,
//! and includes the optional `personal/` folder when it exists.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// `mod area { #[path = "..."] pub mod check; }` for every file two levels below `root`.
fn modules(root: &str) -> String {
    let base = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join(root);
    println!("cargo:rerun-if-changed={root}");
    let mut out = String::new();
    for area in sorted(&base).into_iter().filter(|p| p.is_dir()) {
        println!("cargo:rerun-if-changed={}", area.display());
        writeln!(out, "pub mod {} {{", area.file_name().unwrap().to_string_lossy()).unwrap();
        for f in sorted(&area).into_iter().filter(|p| p.extension().is_some_and(|e| e == "rs")) {
            let name = f.file_stem().unwrap().to_string_lossy().into_owned();
            writeln!(out, "  #[path = {:?}] pub mod {name};", f.display().to_string()).unwrap();
        }
        out += "}\n";
    }
    out
}

fn sorted(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    v
}

/// Leaves a file with the same content alone, so nothing is compiled again for it.
fn write(file: &Path, text: &str) {
    if fs::read_to_string(file).is_ok_and(|old| old == text) {
        return;
    }
    fs::write(file, text).unwrap();
}

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    write(&out.join("checks.rs"), &modules("src/checks"));
    write(&out.join("rules.rs"), &modules("src/cleaner"));

    println!("cargo:rustc-check-cfg=cfg(personal)");
    println!("cargo:rerun-if-changed=personal");
    let folder = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("personal");
    let personal = folder.join("src/mod.rs");
    let mut module = String::new();
    // `release.sh` builds without it, so nothing personal ends up in a shared exe.
    println!("cargo:rerun-if-env-changed=TRIAGE_PUBLIC");
    let public = env::var_os("TRIAGE_PUBLIC").is_some();
    if folder.is_dir() && !personal.exists() && !public {
        println!("cargo:warning=personal/ has no src/mod.rs, so nothing in it is built in, not even its protected folders");
    }
    if personal.exists() && !public {
        assert!(folder.join("defaults.toml").is_file(), "personal/defaults.toml is missing. Create it; an empty file is fine");
        println!("cargo:rustc-cfg=personal");
        module = format!("#[path = {:?}] mod personal;", personal.display().to_string());
    }
    write(&out.join("personal.rs"), &module);

    // Without a console window of its own; see `src/main.rs`. An assembler reads a backslash as an escape.
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("src/triage.manifest").display().to_string();
    println!("cargo:rerun-if-changed=src/triage.manifest");
    println!("cargo:rustc-env=TRIAGE_MANIFEST={}", manifest.replace('\\', "/"));

    // Load DLLs named in the import table from System32 only (MSVC linker feature).
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{manifest}");
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    } else {
        println!("cargo:warning=Only the MSVC toolchain can protect the exe from DLLs planted next to it. Keep this one out of Downloads");
    }
}
