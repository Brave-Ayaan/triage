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

/// Compiles the shaders of Triage Mark with the compiler that is part of Windows, so the exe carries
/// finished ones and needs no compiler on the PC it runs on. Called by hand: a build script would
/// need its own copy of the whole `windows` crate for this one function.
fn shaders(out: &Path) {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::{null, null_mut};
    type Compile = unsafe extern "system" fn(
        *const u8,
        usize,
        *const c_char,
        *const c_void,
        *const c_void,
        *const c_char,
        *const c_char,
        u32,
        u32,
        *mut *mut Blob,
        *mut *mut Blob,
    ) -> i32;
    /// ID3DBlob, a COM object: the three functions of IUnknown, then its own two.
    #[repr(C)]
    struct Blob(*const Table);
    #[repr(C)]
    struct Table {
        unknown: [*const c_void; 3],
        data: unsafe extern "system" fn(*mut Blob) -> *const u8,
        size: unsafe extern "system" fn(*mut Blob) -> usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExA(name: *const c_char, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *const c_void;
    }
    const SYSTEM32_ONLY: u32 = 0x800;
    /// IEEE strictness, warnings are errors, highest optimization.
    const FLAGS: u32 = 1 << 13 | 1 << 18 | 1 << 15;
    const FILE: &str = "src/win/mark.hlsl";
    println!("cargo:rerun-if-changed={FILE}");
    let text = fs::read(Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join(FILE)).unwrap();
    // SAFETY: the name and the signature are those of D3DCompile, every string ends with a zero, and
    // a blob is only read after it was checked.
    unsafe {
        let module = LoadLibraryExA(c"d3dcompiler_47.dll".as_ptr(), null_mut(), SYSTEM32_ONLY);
        assert!(!module.is_null(), "d3dcompiler_47.dll is missing. It is part of Windows 8.1 and newer");
        let address = GetProcAddress(module, c"D3DCompile".as_ptr());
        assert!(!address.is_null(), "d3dcompiler_47.dll has no D3DCompile");
        let compile: Compile = std::mem::transmute(address);
        let bytes = |b: *mut Blob| if b.is_null() { &[][..] } else { std::slice::from_raw_parts(((*(*b).0).data)(b), ((*(*b).0).size)(b)) };
        for name in [c"compute", c"fill", c"read"] {
            let (mut code, mut errors) = (null_mut(), null_mut());
            let target: &CStr = c"cs_5_0";
            let r = compile(
                text.as_ptr(),
                text.len(),
                null(),
                null(),
                null(),
                name.as_ptr(),
                target.as_ptr(),
                FLAGS,
                0,
                &mut code,
                &mut errors,
            );
            assert!(r >= 0 && !code.is_null(), "{FILE}: {}", String::from_utf8_lossy(bytes(errors)));
            fs::write(out.join(format!("mark-{}.cso", name.to_str().unwrap())), bytes(code)).unwrap();
        }
    }
}

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    write(&out.join("checks.rs"), &modules("src/checks"));
    write(&out.join("rules.rs"), &modules("src/cleaner"));
    shaders(&out);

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
