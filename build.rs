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

/// Medi, for the icon: shell, light, dark, eyes, mouth, and what is pink.
const FACE: [&str; 16] = [
    "................",
    ".......pp.......",
    ".......ss.......",
    "...llllllllll...",
    "..ssssssssssss..",
    "..s##########s..",
    "..s##ww##ww##s..",
    "..s##ww##ww##s..",
    "..s##########s..",
    "..s###gggg###s..",
    "...ssssssssss...",
    "....dddppddd....",
    "..s.ddppppdd.s..",
    "..s.dddppddd.s..",
    "....dddddddd....",
    ".....ss..ss.....",
];

/// The icon at the sizes Windows asks for: the width, and the picture as a resource holds it.
fn icon() -> Vec<(u8, Vec<u8>)> {
    let color = |c: u8| -> [u8; 4] {
        let [r, g, b] = match c {
            b's' => [0xA1, 0xA1, 0xAA],
            b'l' => [0xD4, 0xD4, 0xD8],
            b'd' => [0x71, 0x71, 0x7A],
            b'#' => [0x0E, 0x0E, 0x10],
            b'w' => [0xFA, 0xFA, 0xFA],
            b'g' => [0x8D, 0xBF, 0x9A],
            b'p' => [0xDF, 0x8C, 0xA3],
            _ => return [0; 4],
        };
        [b, g, r, 255]
    };
    let one = |k: usize| {
        let n = 16 * k as u32;
        let mut b = Vec::new();
        // BITMAPINFOHEADER. The height counts the picture and the mask behind it.
        for v in [40, n, n * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        // From the bottom up.
        for line in FACE.iter().rev().flat_map(|l| std::iter::repeat_n(l, k)) {
            line.bytes().flat_map(|c| std::iter::repeat_n(color(c), k)).for_each(|c| b.extend(c));
        }
        // The mask is empty: the picture has its own opacity.
        b.extend(vec![0; (n.div_ceil(32) * 4 * n) as usize]);
        (n as u8, b)
    };
    [1, 2, 3, 4, 8].map(one).into()
}

/// The list of the sizes, which is a resource of its own.
fn group(images: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut g: Vec<u8> = [0, 1, images.len() as u16].iter().flat_map(|v| v.to_le_bytes()).collect();
    for (i, (n, b)) in images.iter().enumerate() {
        g.extend([*n, *n, 0, 0, 1, 0, 32, 0]);
        g.extend((b.len() as u32).to_le_bytes());
        g.extend((i as u16 + 1).to_le_bytes());
    }
    g
}

const ICON: u32 = 3;
const GROUP: u32 = 14;
const MANIFEST: u32 = 24;
const ENGLISH: u32 = 1033;

/// The icon as a .res file, which Microsoft's linker takes as it is.
/// https://learn.microsoft.com/windows/win32/menurc/resourceheader
fn compiled(images: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut f = Vec::new();
    let mut add = |kind: u32, name: u32, lang: u32, data: &[u8]| {
        for v in [data.len() as u32, 32, 0xFFFF | kind << 16, 0xFFFF | name << 16, 0, lang << 16, 0, 0] {
            f.extend(v.to_le_bytes());
        }
        f.extend(data);
        f.resize(f.len().next_multiple_of(4), 0);
    };
    // The first one is empty and marks the format.
    add(0, 0, 0, &[]);
    images.iter().enumerate().for_each(|(i, (_, b))| add(ICON, i as u32 + 1, ENGLISH, b));
    add(GROUP, 1, ENGLISH, &group(images));
    f
}

/// The icon and the manifest as a section for the assembler.
/// https://learn.microsoft.com/windows/win32/debug/pe-format#the-rsrc-section
fn assembled(out: &Path, images: &[(u8, Vec<u8>)], manifest: &str) -> String {
    let path = |p: &str| p.replace('\\', "/");
    let file = |name: String, b: &[u8]| {
        let p = out.join(name);
        fs::write(&p, b).unwrap();
        path(&p.display().to_string())
    };
    let icons: Vec<(u32, String)> = images.iter().enumerate().map(|(i, x)| (i as u32 + 1, file(format!("icon{i}.bin"), &x.1))).collect();
    let types = [(ICON, icons), (GROUP, vec![(1, file("group.bin".into(), &group(images)))]), (MANIFEST, vec![(1, path(manifest))])];
    let all: Vec<&String> = types.iter().flat_map(|t| t.1.iter().map(|n| &n.1)).collect();
    // Three levels of folders (kind, name, language), then where each one's bytes are.
    const FOLDER: u32 = 16;
    const LINE: u32 = 8;
    const INSIDE: u32 = 1 << 31;
    let names = FOLDER + LINE * types.len() as u32;
    let langs = names + types.iter().map(|t| FOLDER + LINE * t.1.len() as u32).sum::<u32>();
    let data = langs + (FOLDER + LINE) * all.len() as u32;
    let mut s = String::from(".section .rsrc,\"dr\"\n.balign 4\n");
    let folder = |s: &mut String, n: usize| writeln!(s, ".long 0, 0, 0, {}", n << 16).unwrap();
    let (mut at, mut n) = (names, 0);
    folder(&mut s, types.len());
    for (kind, list) in &types {
        writeln!(s, ".long {kind}, {}", at | INSIDE).unwrap();
        at += FOLDER + LINE * list.len() as u32;
    }
    for (_, list) in &types {
        folder(&mut s, list.len());
        for (name, _) in list {
            writeln!(s, ".long {name}, {}", (langs + (FOLDER + LINE) * n) | INSIDE).unwrap();
            n += 1;
        }
    }
    for i in 0..all.len() as u32 {
        folder(&mut s, 1);
        writeln!(s, ".long {ENGLISH}, {}", data + 16 * i).unwrap();
    }
    for i in 0..all.len() {
        writeln!(s, ".rva triage_r{i}\n.long triage_r{i}_end - triage_r{i}, 0, 0").unwrap();
    }
    for (i, f) in all.iter().enumerate() {
        writeln!(s, ".balign 4\ntriage_r{i}:\n.incbin \"{f}\"\ntriage_r{i}_end:").unwrap();
    }
    s + ".text\n"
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
    let images = icon();
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let file = out.join("icon.res");
        fs::write(&file, compiled(&images)).unwrap();
        println!("cargo:rustc-link-arg-bins={}", file.display());
    } else {
        write(&out.join("resources.s"), &assembled(&out, &images, &manifest));
    }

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
