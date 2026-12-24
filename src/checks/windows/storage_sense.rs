//! Storage Sense.

use crate::core::prelude::*;

static CHECK: Toggle = Toggle {
    info: Info {
        id: "storage_sense",
        area: Area::Windows,
        name: "Storage Sense",
        explain: "Windows' own cleaner: removes temporary files, and after a while old Recycle Bin items, when the drive gets full.",
        why: "It keeps the drive from filling up without you thinking about it.",
        fix: "One click, optional. Undo puts the old value back.",
        source: "https://support.microsoft.com/windows/manage-drive-space-with-storage-sense-654f6ada-7bfc-45e5-966b-e24aded96ad5",
    },
    settings,
    on: 1,
    off: 0,
    default_on: false,
    needs: None,
    quiet_when: true,
    note: "It deletes for good, also from the Recycle Bin, without Triage's undo. Check its options in Settings, Storage.",
};
inventory::submit!(CheckEntry(&CHECK));

fn settings() -> Vec<Setting> {
    vec![Setting::user(r"Software\Microsoft\Windows\CurrentVersion\StorageSense\Parameters\StoragePolicy", "01")]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn switches_both_ways() {
        let mut s = sample::healthy();
        for (value, quiet) in [(1, true), (0, false)] {
            for set in settings() {
                s.settings.retain(|(k, _)| *k != set);
                s.settings.push((set, Value::Dword(value)));
            }
            let f = &sample::run("storage_sense", &s)[0];
            assert_eq!(f.severity == Severity::Fine, quiet);
            let Fix::OneClick { changes, optional: true, .. } = &f.fix else { panic!("no switch") };
            assert_eq!(changes.len(), settings().len());
            assert_ne!(changes[0].new, Value::Dword(value));
        }
    }
}
