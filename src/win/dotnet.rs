//! From a .NET method to its file and line, with the PDB next to its program.
//!
//! Two kinds exist: "portable" ones, read here, and the older Windows ones, read by DbgHelp.
//! Format: ECMA-335 part II.24 and the "Portable PDB" specification of the .NET runtime.

use object::Object;
use std::path::{Path, PathBuf};

struct Cut<'a>(&'a [u8]);

impl<'a> Cut<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn num(&mut self, n: usize) -> Option<usize> {
        Some(self.take(n)?.iter().rev().fold(0, |a, b| a << 8 | *b as usize))
    }
    /// A number that takes one, two or four bytes.
    fn packed(&mut self) -> Option<(u32, u32)> {
        let a = self.num(1)? as u32;
        Some(match a {
            0..0x80 => (a, 7),
            0x80..0xC0 => ((a & 0x3F) << 8 | self.num(1)? as u32, 14),
            _ => ((a & 0x1F) << 24 | (self.num(1)? as u32) << 16 | (self.num(1)? as u32) << 8 | self.num(1)? as u32, 29),
        })
    }
    fn unsigned(&mut self) -> Option<u32> {
        Some(self.packed()?.0)
    }
    /// The sign is the lowest bit.
    fn signed(&mut self) -> Option<i64> {
        let (n, bits) = self.packed()?;
        let v = (n >> 1) as i64;
        Some(if n & 1 == 1 { v - (1 << (bits - 1)) } else { v })
    }
}

/// Where the statement at `il` of a method begins. `token` is the number of the method in its module,
/// and `id` that of the build. A PDB of another build would name wrong lines.
pub fn line(pdb: &[u8], id: [u8; 16], token: u32, il: u32) -> Option<(PathBuf, u32)> {
    let mut c = Cut(pdb);
    if c.take(4)? != b"BSJB" {
        return None;
    }
    c.take(8)?;
    let n = c.num(4)?;
    c.take(n)?;
    c.take(2)?;
    let (mut tables, mut blobs) = (None, None);
    for _ in 0..c.num(2)? {
        let (at, size) = (c.num(4)?, c.num(4)?);
        let end = c.0.iter().position(|b| *b == 0)?;
        let name = c.take(end)?;
        c.take(4 - end % 4)?;
        let data = pdb.get(at..at.checked_add(size)?)?;
        match name {
            b"#~" => tables = Some(data),
            b"#Blob" => blobs = Some(data),
            b"#Pdb" if data.get(..16)? != id => return None,
            _ => {}
        }
    }
    let blobs = blobs?;
    let blob = |at: usize| -> Option<Cut> {
        let mut c = Cut(blobs.get(at..)?);
        let n = c.unsigned()? as usize;
        Some(Cut(c.take(n)?))
    };
    let mut t = Cut(tables?);
    t.take(6)?;
    let heaps = t.num(1)?;
    t.take(1)?;
    let valid = t.num(8)? as u64;
    t.take(8)?;
    let mut rows = [0usize; 64];
    for (i, r) in rows.iter_mut().enumerate() {
        if valid >> i & 1 == 1 {
            *r = t.num(4)?;
        }
    }
    const DOCUMENT: usize = 0x30;
    const METHOD: usize = 0x31;
    // A PDB on its own has none of the tables that would come before these two.
    if rows[..DOCUMENT].iter().any(|r| *r > 0) {
        return None;
    }
    let (blob_size, guid_size) = (if heaps & 4 != 0 { 4 } else { 2 }, if heaps & 2 != 0 { 4 } else { 2 });
    let documents = t.take(rows[DOCUMENT].checked_mul(2 * blob_size + 2 * guid_size)?)?;
    let doc_size = if rows[DOCUMENT] < 1 << 16 { 2 } else { 4 };
    // Tokens count from 1, and the first byte names the table of methods.
    let row = (token & 0xFF_FFFF).checked_sub(1).filter(|r| token >> 24 == 6 && (*r as usize) < rows[METHOD])? as usize;
    t.take(row * (doc_size + blob_size))?;
    let (document, points) = (t.num(doc_size)?, t.num(blob_size)?);
    let mut c = blob(points).filter(|_| points > 0)?;
    c.unsigned()?;
    let mut file = if document == 0 { c.unsigned()? as usize } else { document };
    let (mut offset, mut line, mut first) = (0u32, 0i64, true);
    let mut begun = false;
    let mut best: Option<(usize, i64)> = None;
    while !c.0.is_empty() {
        let step = c.unsigned()?;
        if step == 0 && begun {
            file = c.unsigned()? as usize;
            continue;
        }
        offset = offset.checked_add(step)?;
        begun = true;
        let lines = c.unsigned()?;
        let columns = if lines == 0 { c.unsigned()? as i64 } else { c.signed()? };
        let hidden = lines == 0 && columns == 0;
        if !hidden {
            line = if first { c.unsigned()? as i64 } else { line + c.signed()? };
            if first {
                c.unsigned()?;
            } else {
                c.signed()?;
            }
            first = false;
        }
        if offset > il && best.is_some() {
            break;
        }
        if !hidden {
            best = Some((file, line));
        }
    }
    let (file, line) = best?;
    let row = documents.chunks(2 * blob_size + 2 * guid_size).nth(file.checked_sub(1)?)?;
    let mut name = blob(Cut(row).num(blob_size)?)?;
    let sep = String::from_utf8_lossy(name.take(1)?).into_owned();
    let mut parts = Vec::new();
    while !name.0.is_empty() {
        parts.push(String::from_utf8_lossy(blob(name.unsigned()? as usize)?.0).into_owned());
    }
    Some((parts.join(if sep == "\0" { "" } else { &sep }).into(), u32::try_from(line).ok()?))
}

/// Where the PDB of a module was made, and the number of that build.
pub fn embedded(module: &Path) -> Option<(String, [u8; 16])> {
    let data = std::fs::read(module).ok()?;
    let f = object::File::parse(&*data).ok()?;
    let c = f.pdb_info().ok()??;
    Some((String::from_utf8_lossy(c.path()).into_owned(), c.guid()))
}

/// The PDB of a module and the number of its build: next to it, or where it was built. Never on
/// another PC.
pub fn pdb_of(module: &Path) -> Option<(PathBuf, [u8; 16])> {
    let (made, id) = embedded(module)?;
    let near = module.with_extension("pdb");
    if near.is_file() {
        return Some((near, id));
    }
    let p = PathBuf::from(&made);
    (p.is_absolute() && !super::remote(&made) && p.is_file()).then_some((p, id))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::process::Command;

    pub const CODE: &str = r#"using System;
namespace Feed {
    public static class Disk {
        public static long Refresh(int n) {
            long sum = 0;

            for (int i = 0; i < n; i++)
                sum += i * 7;
            return sum;
        }
        public static void Main() { Console.WriteLine(Refresh(9)); }
    }
}
"#;

    /// Builds the program above. `None` when this PC has no compiler for it.
    pub fn build(t: &TempDir, portable: bool) -> Option<PathBuf> {
        let src = t.path().join("feed.cs");
        std::fs::write(&src, CODE).unwrap();
        let out = t.path().join(if portable { "feed.dll" } else { "feed.exe" });
        if !portable {
            let csc = crate::core::paths::env_dir("SystemRoot").join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
            let o = Command::new(csc).arg("/nologo").arg("/debug:full").arg(format!("/out:{}", out.display())).arg(&src).output().ok()?;
            return o.status.success().then_some(out);
        }
        // PowerShell 7 brings the compiler of .NET along.
        let script = r#"
$ErrorActionPreference = 'Stop'
Add-Type -Path "$PSHOME\Microsoft.CodeAnalysis.dll"
Add-Type -Path "$PSHOME\Microsoft.CodeAnalysis.CSharp.dll"
$text = [Microsoft.CodeAnalysis.Text.SourceText]::From([IO.File]::ReadAllText($args[0]), [Text.Encoding]::UTF8)
$tree = [Microsoft.CodeAnalysis.CSharp.CSharpSyntaxTree]::ParseText($text, $null, $args[0])
$refs = [Microsoft.CodeAnalysis.MetadataReference[]]@([object].Assembly.Location, [Console].Assembly.Location, (Join-Path (Split-Path ([object].Assembly.Location)) 'System.Runtime.dll') | % { [Microsoft.CodeAnalysis.MetadataReference]::CreateFromFile($_) })
$opt = [Microsoft.CodeAnalysis.CSharp.CSharpCompilationOptions]::new([Microsoft.CodeAnalysis.OutputKind]::DynamicallyLinkedLibrary)
$c = [Microsoft.CodeAnalysis.CSharp.CSharpCompilation]::Create('feed', [Microsoft.CodeAnalysis.SyntaxTree[]]@($tree), $refs, $opt)
$pe = [IO.File]::Create($args[1]); $pdb = [IO.File]::Create([IO.Path]::ChangeExtension($args[1], 'pdb'))
$emit = [Microsoft.CodeAnalysis.Emit.EmitOptions]::new($false, [Microsoft.CodeAnalysis.Emit.DebugInformationFormat]::PortablePdb)
$r = $c.Emit($pe, $pdb, $null, $null, $null, $emit, [Threading.CancellationToken]::None)
$pe.Close(); $pdb.Close()
if (-not $r.Success) { $r.Diagnostics | % { [Console]::Error.WriteLine($_) }; exit 1 }
"#;
        let ps = t.path().join("build.ps1");
        std::fs::write(&ps, script).unwrap();
        let o = Command::new("pwsh")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&ps)
            .arg(&src)
            .arg(&out)
            .output()
            .ok()?;
        if !o.status.success() {
            eprintln!("no test with a portable PDB here: {}", String::from_utf8_lossy(&o.stderr));
        }
        o.status.success().then_some(out)
    }

    #[test]
    fn a_portable_pdb_leads_to_file_and_line() {
        let t = TempDir::new();
        let Some(dll) = build(&t, true) else { return };
        let (pdb, id) = pdb_of(&dll).unwrap();
        let pdb = std::fs::read(pdb).unwrap();
        // The first method in the file is Refresh.
        let at = |il| line(&pdb, id, 0x0600_0001, il).unwrap();
        assert!(at(0).0.ends_with("feed.cs"), "{:?}", at(0));
        let lines: Vec<u32> = (0..40).map(|il| at(il).1).collect();
        assert!([4, 5, 7, 8, 9].iter().all(|n| lines.contains(n)) && lines.iter().all(|n| (4..=10).contains(n)), "{lines:?}");
        assert_eq!((line(&pdb, id, 0x0600_0099, 0), line(&pdb, id, 0, 0)), (None, None));
        assert_eq!(line(&pdb, [7; 16], 0x0600_0001, 0), None, "the PDB of another build");
        // Damaged files are no reason to stop.
        for n in 0..pdb.len().min(600) {
            let mut bad = pdb.clone();
            bad[n] ^= 0xFF;
            let _ = line(&bad, id, 0x0600_0001, 9);
            let _ = line(&pdb[..n], id, 0x0600_0001, 9);
        }
    }
}
