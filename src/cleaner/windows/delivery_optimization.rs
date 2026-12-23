//! Delivery Optimization files.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "delivery_optimization",
    category: Category::Windows,
    name: "Delivery Optimization files",
    safe: true,
    explain: "Update files Windows keeps to share with other PCs.",
    effect: "Windows downloads them again if it needs them. Windows' own command does the work, so there is no undo.",
    source: "https://learn.microsoft.com/windows/deployment/do/waas-delivery-optimization-reference",
    admin: true,
    method: Method::DeliveryOptimization,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        // The cache folder is private to a system account, so its size is only known to administrators.
        let dir = ctx.windows.join(r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache");
        ctx.item(&ctx.windows, &dir, "Delivery Optimization cache").into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn finds_only_its_own_files() {
        let t = TempDir::new();
        t.file(r"Windows\ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache\x\y", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 1, "{v:?}");
    }
}
