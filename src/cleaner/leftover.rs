//! Decides whether a folder name belongs to something that is still installed.

use super::Ctx;

/// Folders that belong to Windows or are shared by many programs.
const SHARED: [&str; 40] = [
    "microsoft",
    "packages",
    "programs",
    "temp",
    "windows",
    "common files",
    "windowsapps",
    "windowspowershell",
    "connecteddevicesplatform",
    "comms",
    "d3dscache",
    "publishers",
    "virtualstore",
    "crashdumps",
    "history",
    "temporary internet files",
    "application data",
    "placeholdertilelogofolder",
    "peerdistrepub",
    "elevateddiagnostics",
    "diagnostics",
    "identitynexusintegration",
    "tileddatalayer",
    "nvidia",
    "nvidia corporation",
    "intel",
    "amd",
    "realtek",
    "google",
    "mozilla",
    "dotnet",
    "msbuild",
    "reference assemblies",
    "modifiablewindowsapps",
    "internet explorer",
    "uninstall information",
    "installshield installation information",
    "package cache",
    "fonts",
    "triage",
];

fn letters(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Generous on purpose: a folder counts as known on any partial match, so only clear strangers
/// are ever offered.
pub fn known(ctx: &Ctx, folder: &str) -> bool {
    let n = letters(folder);
    if n.len() < 3
        || folder.starts_with('.')
        || folder.starts_with('{')
        || SHARED.iter().any(|s| letters(s) == n)
        || n.starts_with("windows")
        || n.starts_with("microsoft")
    {
        return true;
    }
    ctx.apps.iter().any(|a| {
        let (name, publisher) = (letters(&a.name), letters(&a.publisher));
        name.contains(&n)
            || publisher.contains(&n)
            || (name.len() > 3 && n.contains(&name))
            || (publisher.len() > 3 && n.contains(&publisher))
            || letters(&a.location).contains(&n)
    })
}
