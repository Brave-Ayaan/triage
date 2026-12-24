//! Error reports.

use crate::cleaner::*;

struct Rule;
inventory::submit!(RuleEntry(&Rule));

static INFO: RuleInfo = RuleInfo {
    id: "error_reports",
    category: Category::Windows,
    name: "Error reports",
    safe: true,
    explain: "Reports about crashes that Windows collected to send to Microsoft.",
    effect: "Nothing breaks. Reports that were not sent yet are lost.",
    source: "https://learn.microsoft.com/windows/win32/wer/windows-error-reporting",
    admin: false,
    method: Method::Move,
};

impl CleanRule for Rule {
    fn info(&self) -> &RuleInfo {
        &INFO
    }
    fn find(&self, ctx: &Ctx) -> Vec<Item> {
        // The shared folder belongs to Windows. Only the reports of the user's own programs can go.
        let shared = ["ReportArchive", "ReportQueue"].map(|d| ctx.contents(&ctx.program_data.join(r"Microsoft\Windows\WER").join(d)));
        let mut out = ctx.folders(&ctx.local, &[r"Microsoft\Windows\WER\ReportArchive", r"Microsoft\Windows\WER\ReportQueue"]);
        out.extend(shared.into_iter().flatten());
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
        t.file(r"home\AppData\Local\Microsoft\Windows\WER\ReportArchive\a\r.wer", 10);
        t.file(r"home\AppData\Local\Microsoft\Windows\WER\ReportQueue\b\r.wer", 10);
        t.file(r"ProgramData\Microsoft\Windows\WER\ReportArchive\c\r.wer", 10);
        let v = Rule.find(&Ctx::test(t.path()));
        assert_eq!(v.len(), 3, "{v:?}");
    }
}
