//! Graphics shader caches.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "gpu_shaders",
    category: Category::Apps,
    name: "Graphics shader caches",
    safe: false,
    explain: "Graphics code prepared by the NVIDIA, AMD and Windows drivers.",
    effect: "Games may stutter for a while until it is built again. Clearing it can fix graphics glitches after a driver update.",
    source: "https://learn.microsoft.com/windows/win32/direct3d12/shader-cache",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        let local = [r"D3DSCache", r"NVIDIA\DXCache", r"NVIDIA\GLCache", r"AMD\DxCache", r"AMD\DxcCache", r"AMD\VkCache"];
        let mut out = ctx.folders(&ctx.local, &local);
        out.extend(ctx.folders(&ctx.local.with_file_name("LocalLow"), &[r"NVIDIA\PerDriverVersion\DXCache"]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"home\AppData\Local\D3DSCache\a\b", 10);
        t.file(r"home\AppData\Local\NVIDIA\DXCache\c", 10);
        t.file(r"home\AppData\Local\NVIDIA\settings.ini", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|i| !t.path().join(r"home\AppData\Local\NVIDIA\settings.ini").starts_with(&i.path)));
    }
}
