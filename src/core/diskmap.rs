//! What fills a drive: every folder added up, by what it is for.

use super::elevate;
use super::paths::Paths;
use super::scan::Control;
use crate::win::dirs;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Kind {
    Games,
    Dev,
    Productivity,
    Photos,
    Music,
    Documents,
    Downloads,
    Chat,
    Browsers,
    Cloud,
    Machines,
    Models,
    Archives,
    Apps,
    Windows,
    System,
    Other,
}

pub const KINDS: usize = 17;
/// Bytes per kind, in the order of `Kind::ALL`.
pub type Sizes = [u64; KINDS];

impl Kind {
    pub const ALL: [Kind; KINDS] = [
        Kind::Games,
        Kind::Dev,
        Kind::Productivity,
        Kind::Photos,
        Kind::Music,
        Kind::Documents,
        Kind::Downloads,
        Kind::Chat,
        Kind::Browsers,
        Kind::Cloud,
        Kind::Machines,
        Kind::Models,
        Kind::Archives,
        Kind::Apps,
        Kind::Windows,
        Kind::System,
        Kind::Other,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Kind::Games => "Games",
            Kind::Dev => "Development",
            Kind::Productivity => "Productivity",
            Kind::Photos => "Photos & video",
            Kind::Music => "Music",
            Kind::Documents => "Documents",
            Kind::Downloads => "Downloads",
            Kind::Chat => "Chat apps",
            Kind::Browsers => "Browsers",
            Kind::Cloud => "Cloud folders",
            Kind::Machines => "Virtual PCs",
            Kind::Models => "AI models",
            Kind::Archives => "Archives",
            Kind::Apps => "Other apps",
            Kind::Windows => "Windows",
            Kind::System => "System files",
            Kind::Other => "Other files",
        }
    }
    /// What counts as this kind.
    pub fn about(self) -> &'static str {
        match self {
            Kind::Games => "Steam, Epic, Xbox and other game folders",
            Kind::Dev => "Code projects, compilers, packages and their caches",
            Kind::Productivity => "Office, design and note programs, and folders named after work",
            Kind::Photos => "Pictures and videos, wherever they are",
            Kind::Music => "Songs, recordings and music programs",
            Kind::Documents => "The Documents folder, and PDF and office files elsewhere",
            Kind::Downloads => "Everything in your Downloads folder",
            Kind::Chat => "Discord, Teams, WhatsApp and similar, with their caches",
            Kind::Browsers => "Browsers with their profiles and caches",
            Kind::Cloud => "Files from OneDrive, Dropbox or Google Drive that are stored on this PC",
            Kind::Machines => "Disks of virtual machines, Docker and Linux on Windows",
            Kind::Models => "Language and picture models that run on this PC",
            Kind::Archives => "Zip files, disk images and installers outside Downloads",
            Kind::Apps => "Installed programs and their data that fit nowhere else",
            Kind::Windows => "The Windows folder",
            Kind::System => "Page file, hibernation, restore points, recovery and the recycle bin",
            Kind::Other => "Your files that fit nowhere else",
        }
    }
    /// Holds a mix, so folders and files inside can still belong to another kind.
    fn mixed(self) -> bool {
        matches!(self, Kind::Other | Kind::Apps | Kind::Documents | Kind::Photos | Kind::Music)
    }
}

/// (kind, whole names, beginnings of names), all in lower case.
type Names = (Kind, &'static [&'static str], &'static [&'static str]);
const NAMES: [Names; 11] = [
    (
        Kind::Games,
        &[
            "steam",
            "steamapps",
            "steamlibrary",
            "epic games",
            "xboxgames",
            "riot games",
            "gog games",
            "gog galaxy",
            "ea games",
            "electronic arts",
            "ubisoft",
            "ubisoft game launcher",
            "battle.net",
            "rockstar games",
            ".minecraft",
            "minecraft",
            "roblox",
            "games",
            "saved games",
            "my games",
            "modrinthapp",
            "curseforge",
            "prismlauncher",
            "heroic",
        ],
        &["microsoft.minecraft", "epicgames"],
    ),
    (
        Kind::Dev,
        &[
            "node_modules",
            ".cargo",
            ".rustup",
            ".nuget",
            ".gradle",
            ".m2",
            "go-build",
            ".vscode",
            ".git",
            ".android",
            ".dotnet",
            ".npm",
            "npm-cache",
            "npm",
            "pnpm",
            "yarn",
            "pip",
            ".cache",
            "jetbrains",
            "windows kits",
            "dotnet",
            "nodejs",
            "git",
            "cmake",
            "java",
            "unity",
            "android",
            "code",
            "cursor",
            ".cursor",
            "repos",
            "source",
            "github",
            "githubdesktop",
            "reference assemblies",
            "msbuild",
            "microsoft sdks",
            "nvidia gpu computing toolkit",
            "scoop",
            "msys64",
        ],
        &["microsoft visual studio", "microsoft vs code", "python", "llvm", "mingw", "msys", "conda", "miniconda", "anaconda"],
    ),
    (
        Kind::Productivity,
        &[
            "productivity",
            "work",
            "office",
            "adobe",
            "libreoffice",
            "obsidian",
            "notion",
            "figma",
            "autodesk",
            "blender foundation",
            "blackmagic design",
            "obs-studio",
            "affinity",
            "zotero",
            "onenote",
            "todoist",
            "evernote",
            "wondershare",
            "canva",
        ],
        &["microsoft office", "davinci resolve"],
    ),
    (Kind::Photos, &["pictures", "videos", "dcim", "camera roll", "screenshots"], &[]),
    (Kind::Music, &["music", "spotify", "itunes", "ableton", "fl studio", "image-line"], &["spotifyab"]),
    (Kind::Documents, &["documents"], &[]),
    (Kind::Downloads, &["downloads"], &[]),
    (
        Kind::Chat,
        &["discord", "slack", "telegram desktop", "whatsapp", "zoom", "signal", "teams", "msteams", "skype"],
        &["5319275a.whatsapp", "msteams_", "telegrammessenger"],
    ),
    (
        Kind::Browsers,
        &[
            "chrome",
            "mozilla firefox",
            "mozilla",
            "firefox",
            "bravesoftware",
            "edge",
            "edgewebview",
            "edgecore",
            "opera software",
            "vivaldi",
            "zen browser",
            "ms-playwright",
        ],
        &[],
    ),
    (Kind::Models, &[".ollama", "ollama", "huggingface", ".lmstudio", "lm studio"], &["models--"]),
    (
        Kind::Machines,
        &["virtual machines", "virtualbox vms", "vmware", "hyper-v", "docker", "wsl"],
        &["canonicalgrouplimited", "thedebianproject"],
    ),
];

/// The kind of a folder, given its parent's kind and how deep below the drive it lies.
fn folder(name: &str, parent: Kind, depth: u32) -> Kind {
    let n = name.to_lowercase();
    if depth == 0 {
        match n.as_str() {
            "windows" | "windows.old" | "$winreagent" | "$windows.~bt" | "$windows.~ws" => return Kind::Windows,
            "recovery" | "system volume information" | "$recycle.bin" | "perflogs" | "config.msi" => return Kind::System,
            "program files" | "program files (x86)" | "programdata" => return Kind::Apps,
            "users" => return Kind::Other,
            _ => {}
        }
    }
    // A work folder can hold code or music as well; its loose files stay with it.
    if !parent.mixed() && !matches!(parent, Kind::Productivity | Kind::Dev) {
        return parent;
    }
    if parent == Kind::Dev {
        return by_name(&n).filter(|k| *k == Kind::Models).unwrap_or(parent);
    }
    if n == "appdata" {
        return Kind::Apps;
    }
    if n.starts_with("onedrive") || matches!(n.as_str(), "dropbox" | "google drive" | "my drive" | "icloud drive" | "iclouddrive") {
        return if parent == Kind::Apps { Kind::Apps } else { Kind::Cloud };
    }
    by_name(&n).unwrap_or(parent)
}

fn by_name(n: &str) -> Option<Kind> {
    NAMES.iter().find(|(_, whole, begins)| whole.contains(&n) || begins.iter().any(|b| n.starts_with(b))).map(|x| x.0)
}

/// The kind of a file in a folder that holds a mix.
fn file(name: &str, parent: Kind, depth: u32) -> Kind {
    if depth == 0 && matches!(name.to_lowercase().as_str(), "pagefile.sys" | "hiberfil.sys" | "swapfile.sys") {
        return Kind::System;
    }
    let end = name.rsplit_once('.').map(|e| e.1.to_lowercase()).unwrap_or_default();
    if parent.mixed() && matches!(end.as_str(), "vhd" | "vhdx" | "vmdk" | "vdi" | "qcow2") {
        return Kind::Machines;
    }
    if parent != Kind::Games && matches!(end.as_str(), "gguf" | "safetensors" | "ggml") {
        return Kind::Models;
    }
    if !parent.mixed() || parent == Kind::Apps {
        return parent;
    }
    match end.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" | "wmv" | "jpg" | "jpeg" | "png" | "heic" | "raw" | "cr2" | "nef" | "arw"
        | "dng" | "gif" | "psd" | "tif" | "tiff" | "webp" | "bmp" => Kind::Photos,
        "mp3" | "flac" | "wav" | "m4a" | "ogg" | "opus" | "aac" | "aiff" | "flp" => Kind::Music,
        "zip" | "7z" | "rar" | "gz" | "xz" | "tar" | "iso" | "img" | "msi" | "exe" => Kind::Archives,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "epub" | "one" => Kind::Documents,
        _ => parent,
    }
}

/// Whether a folder is a game, wherever it lies: these come with the engines and stores.
fn is_game(list: &[dirs::Entry]) -> bool {
    let has = |f: &dyn Fn(&str, bool) -> bool| list.iter().any(|e| f(&e.name.to_lowercase(), e.dir));
    has(&|n, dir| match dir {
        true => n == ".egstore",
        false => matches!(n, "steam_api64.dll" | "steam_api.dll" | "steam_appid.txt" | "unityplayer.dll") || n.starts_with("goggame-"),
    }) || has(&|n, dir| dir && n == "engine") && has(&|n, dir| !dir && n.ends_with(".exe"))
}

/// A folder with everything in it. Small folders are part of their parent's sizes only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub by: Sizes,
    /// Largest first.
    pub kids: Vec<Folder>,
}

impl Folder {
    pub fn bytes(&self) -> u64 {
        self.by.iter().sum()
    }
    /// What most of it is.
    pub fn kind(&self) -> Kind {
        Kind::ALL.into_iter().max_by_key(|k| self.by[*k as usize]).unwrap_or(Kind::Other)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Map {
    pub taken: i64,
    pub total: u64,
    pub free: u64,
    pub root: Folder,
    /// Folders nobody but administrators can read, which are missing.
    pub locked: usize,
}

impl Map {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
    /// Used space that no folder accounts for: locked folders and the drive's own tables.
    pub fn unknown(&self) -> u64 {
        self.used().saturating_sub(self.root.bytes())
    }

    /// Folders below this size are only part of their parent.
    pub fn least(&self) -> u64 {
        least(self.root.bytes())
    }

    /// The folder at a list of positions.
    pub fn at(&self, path: &[usize]) -> Option<&Folder> {
        path.iter().try_fold(&self.root, |f, i| f.kids.get(*i))
    }

    /// The names on the way to a folder.
    pub fn names(&self, path: &[usize]) -> Vec<&str> {
        (1..=path.len()).filter_map(|n| self.at(&path[..n])).map(|f| f.name.as_str()).collect()
    }

    /// The folders that make up a kind, largest first: big ones are opened until there are
    /// enough to be useful.
    pub fn of(&self, k: Kind) -> Vec<(Vec<usize>, u64)> {
        const ENOUGH: usize = 24;
        let k = k as usize;
        let mut v: Vec<(Vec<usize>, u64)> = vec![(vec![], self.root.by[k])];
        let mut shut = Vec::new();
        while v.len() + shut.len() < ENOUGH {
            let Some(i) = (0..v.len()).max_by_key(|i| v[*i].1) else { break };
            let (path, bytes) = v.swap_remove(i);
            let Some(f) = self.at(&path) else { break };
            let kids: Vec<_> = f.kids.iter().enumerate().filter(|(_, c)| c.by[k] > 0).collect();
            let inside: u64 = kids.iter().map(|c| c.1.by[k]).sum();
            // Opening a folder whose files lie loose in it tells nothing.
            if inside * 10 < bytes * 7 {
                shut.push((path, bytes));
                continue;
            }
            v.extend(kids.into_iter().map(|(i, c)| ([&path[..], &[i]].concat(), c.by[k])));
        }
        v.extend(shut);
        // A folder that is all its parent holds says less than the parent's name.
        for (path, bytes) in &mut v {
            let named = |p: &[usize]| self.at(p).and_then(|f| by_name(&f.name.to_lowercase())).is_some_and(|n| n as usize == k);
            while path.len() > 1 && !named(path) && self.at(&path[..path.len() - 1]).is_some_and(|f| f.bytes() <= *bytes / 1000 * 1001) {
                path.pop();
            }
        }
        v.retain(|x| !x.0.is_empty() && x.1 > 0);
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        v
    }

    fn path(paths: &Paths, drive: char) -> PathBuf {
        paths.data.join(format!("disk-{drive}.json"))
    }
    pub fn load(paths: &Paths, drive: char) -> Option<Map> {
        serde_json::from_str(&std::fs::read_to_string(Self::path(paths, drive)).ok()?).ok()
    }
    pub fn save(&self, paths: &Paths, drive: char) -> Result<(), String> {
        let text = serde_json::to_string(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(&paths.data)
            .and_then(|_| super::paths::replace_file(&Self::path(paths, drive), &text))
            .map_err(|e| format!("could not save the disk map: {e}"))
    }
}

/// A folder to add up.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub path: PathBuf,
    pub kind: Kind,
    pub depth: u32,
}

struct Node {
    name: String,
    parent: usize,
    by: Sizes,
}

#[derive(Default)]
struct Queue {
    todo: Vec<(Start, usize)>,
    busy: usize,
    stop: bool,
}

#[derive(Default)]
struct Walk {
    nodes: Vec<Node>,
    locked: Vec<(Start, usize)>,
    total: Sizes,
    /// (node, kind, bytes) of files that count under another of their names after all.
    back: Vec<(usize, usize, u64)>,
}

/// Which of its names a file counts under: the folder with the lowest number, made from its path. Which
/// thread came first is chance, and would look like folders that grow and shrink.
type Owner = (u64, usize, usize);

fn folder_number(p: &Path) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

/// Adds up folders with several threads. Folders above `keep` levels get a node of their own.
/// `each` sees the total now and then, and returns false to stop.
fn walk(starts: Vec<Start>, keep: u32, each: &mut dyn FnMut(&Sizes) -> bool) -> Option<Walk> {
    let nodes = starts.iter().map(|_| Node { name: String::new(), parent: usize::MAX, by: [0; KINDS] }).collect();
    let out = Mutex::new(Walk { nodes, ..Default::default() });
    let queue = Mutex::new(Queue { todo: starts.into_iter().zip(0..).collect(), ..Default::default() });
    let more = Condvar::new();
    // Files with several names count once. Split up, so the threads rarely wait for each other.
    // Some file systems have no numbers and say 0 or -1.
    let seen: Vec<Mutex<HashMap<i64, Owner>>> = (0..64).map(|_| Mutex::default()).collect();
    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(PoisonError::into_inner)
    }
    let work = || {
        loop {
            let (s, node) = {
                let mut q = lock(&queue);
                loop {
                    if q.stop {
                        return;
                    }
                    if let Some(x) = q.todo.pop() {
                        q.busy += 1;
                        break x;
                    }
                    if q.busy == 0 {
                        more.notify_all();
                        return;
                    }
                    q = more.wait(q).unwrap_or_else(PoisonError::into_inner);
                }
            };
            let mut kids = Vec::new();
            match dirs::list(&s.path) {
                None => lock(&out).locked.push((s, node)),
                Some(list) => {
                    // A folder with a project file is code, whatever its name.
                    let project = |n: &str| matches!(n, ".git" | "Cargo.toml" | "package.json" | "pyproject.toml" | "go.mod" | "pom.xml");
                    let open = s.kind.mixed() || s.kind == Kind::Productivity;
                    let code = s.depth > 2 && open && s.kind != Kind::Apps && list.iter().any(|e| project(&e.name));
                    let kind = match s.kind {
                        _ if code => Kind::Dev,
                        k if k.mixed() && s.depth > 1 && is_game(&list) => Kind::Games,
                        k => k,
                    };
                    // The names of the people who use this PC say nothing about their files.
                    let people = s.depth == 1 && s.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("users"));
                    let (mut by, mut back) = ([0; KINDS], vec![]);
                    let number = folder_number(&s.path);
                    for e in list {
                        if e.dir {
                            if !e.link {
                                let kind = if people { Kind::Other } else { folder(&e.name, kind, s.depth) };
                                let start = Start { path: s.path.join(&e.name), kind, depth: s.depth + 1 };
                                kids.push((start, e.name));
                            }
                        } else if e.bytes > 0 {
                            let k = file(&e.name, kind, s.depth) as usize;
                            let me = (number, node, k);
                            let count = [0, -1].contains(&e.id)
                                || match lock(&seen[(e.id as usize) % 64]).entry(e.id) {
                                    Entry::Vacant(v) => {
                                        v.insert(me);
                                        true
                                    }
                                    Entry::Occupied(mut o) if number < o.get().0 => {
                                        let old = o.insert(me);
                                        back.push((old.1, old.2, e.bytes));
                                        true
                                    }
                                    _ => false,
                                };
                            if count {
                                by[k] += e.bytes;
                            }
                        }
                    }
                    let mut o = lock(&out);
                    o.back.append(&mut back);
                    for (i, b) in by.iter().enumerate() {
                        o.nodes[node].by[i] += b;
                        o.total[i] += b;
                    }
                    let own = s.depth < keep;
                    let new: Vec<_> = kids
                        .into_iter()
                        .map(|(start, name)| {
                            if own {
                                o.nodes.push(Node { name, parent: node, by: [0; KINDS] });
                            }
                            (start, if own { o.nodes.len() - 1 } else { node })
                        })
                        .collect();
                    drop(o);
                    lock(&queue).todo.extend(new);
                }
            }
            lock(&queue).busy -= 1;
            more.notify_all();
        }
    };
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 8);
    let ok = std::thread::scope(|s| {
        let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        let mut ok = true;
        while !all.iter().all(|t| t.is_finished()) {
            std::thread::sleep(Duration::from_millis(60));
            let total = lock(&out).total;
            if ok && !each(&total) {
                ok = false;
                lock(&queue).stop = true;
                more.notify_all();
            }
        }
        ok
    });
    ok.then(|| {
        let mut w = out.into_inner().unwrap_or_else(PoisonError::into_inner);
        for (node, k, bytes) in std::mem::take(&mut w.back) {
            // Saturating: a file may have grown between its two names.
            let n = &mut w.nodes[node].by[k];
            *n = n.saturating_sub(bytes);
        }
        w
    })
}

/// Only the sizes, for the elevated helper.
pub fn sizes(starts: Vec<Start>, go: &mut dyn FnMut() -> bool) -> Vec<Sizes> {
    walk(starts, 0, &mut |_| go()).map(|w| w.nodes.into_iter().map(|n| n.by).collect()).unwrap_or_default()
}

/// Whether the helper may add up this folder: only on this PC, never over the network.
pub fn local(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    let mut c = p.components();
    matches!(c.next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_)))
        && c.next() == Some(Component::RootDir)
        && c.all(|c| matches!(c, Component::Normal(_)))
}

/// Adds up a drive. With an administrator session, locked folders are read as well. `each` sees
/// the total now and then. `None` when it was cancelled or the drive went away.
pub fn measure(root: &Path, ctl: &Control, each: &mut dyn FnMut(&Sizes)) -> Option<Map> {
    /// How many levels can be opened.
    const LEVELS: u32 = 7;
    let start = Start { path: root.into(), kind: Kind::Other, depth: 0 };
    let mut w = walk(vec![start], LEVELS, &mut |s| {
        each(s);
        !ctl.cancelled()
    })?;
    let mut locked = std::mem::take(&mut w.locked);
    let mut all = locked.len();
    if !locked.is_empty() && elevate::active() {
        locked.truncate(3000);
        let ask = elevate::Action::Sizes(locked.iter().map(|l| l.0.clone()).collect());
        if let Ok(r) = elevate::run(&Default::default(), vec![ask], ctl, &mut |_| ())
            && r.sizes.len() == locked.len()
        {
            for ((_, node), by) in locked.drain(..).zip(r.sizes) {
                by.iter().enumerate().for_each(|(i, b)| w.nodes[node].by[i] += b);
                all -= 1;
            }
        }
    }
    // Without the administrators' part the map would look finished.
    if ctl.cancelled() {
        return None;
    }
    // Without it the drive is gone, and what was read is only a part.
    let (free, total) = crate::win::disks::space(&root.display().to_string())?;
    Some(Map { taken: crate::win::now(), total, free, locked: all, root: tree(w.nodes) })
}

/// How many folders of one parent are kept, the largest.
pub const MOST_KIDS: usize = 60;

/// Smaller folders of a drive with this many bytes in files get no entry.
fn least(all: u64) -> u64 {
    all / 5000
}

/// Adds every folder to its parent and keeps what is large enough to see.
fn tree(mut nodes: Vec<Node>) -> Folder {
    // Parents come before their children.
    for i in (1..nodes.len()).rev() {
        let (by, p) = (nodes[i].by, nodes[i].parent);
        by.iter().enumerate().for_each(|(k, b)| nodes[p].by[k] += b);
    }
    let least = least(nodes.first().map_or(0, |n| n.by.iter().sum()));
    let mut kids: Vec<Vec<Folder>> = nodes.iter().map(|_| vec![]).collect();
    for i in (1..nodes.len()).rev() {
        let mut f = Folder { name: std::mem::take(&mut nodes[i].name), by: nodes[i].by, kids: std::mem::take(&mut kids[i]) };
        if f.bytes() > least {
            f.kids.sort_by_key(|k| std::cmp::Reverse(k.bytes()));
            f.kids.truncate(MOST_KIDS);
            kids[nodes[i].parent].push(f);
        }
    }
    let mut top = kids.into_iter().next().unwrap_or_default();
    top.sort_by_key(|k| std::cmp::Reverse(k.bytes()));
    Folder { name: String::new(), by: nodes.first().map_or([0; KINDS], |n| n.by), kids: top }
}

#[cfg(test)]
mod tests {
    use super::*;

    const K: usize = 100_000;

    #[test]
    fn sorts_files_by_kind() {
        let t = crate::testutil::TempDir::new();
        for (f, n) in [
            (r"Windows\System32\a.dll", 1),
            (r"Program Files\X\a.exe", 2),
            (r"Program Files (x86)\Steam\steamapps\common\g\a.pak", 4),
            (r"Users\me\Documents\letter.txt", 1),
            (r"Users\me\Documents\work\plan.txt", 3),
            (r"Users\me\Documents\work\app\Cargo.toml", 1),
            (r"Users\me\Desktop\v.MP4", 5),
            (r"Users\me\things\tool\package.json", 1),
            (r"Users\me\things\tool\src\b\c.js", 6),
            (r"Users\me\AppData\Local\Google\Chrome\cache.bin", 7),
            (r"Users\me\AppData\Roaming\discord\x.bin", 2),
            (r"Users\me\Downloads\film.mkv", 8),
            (r"Users\me\Documents\copied game\Engine\a.pak", 2),
            (r"Users\me\Documents\copied game\Play.exe", 1),
            (r"Users\me\.x\models--big\blobs\0", 3),
            (r"Users\Steam\notes.txt", 1),
            ("pagefile.sys", 9),
        ] {
            t.file(f, n * K);
        }
        // A second name for the same file takes no space.
        std::fs::hard_link(t.path().join("pagefile.sys"), t.path().join("second.zip")).unwrap();
        crate::testutil::junction(&t.path().join("jump"), &t.path().join("Users"));
        let m = measure(t.path(), Control::new(), &mut |_| ()).unwrap();
        let rounded: Vec<_> =
            Kind::ALL.into_iter().filter(|k| m.root.by[*k as usize] > 0).map(|k| (k, m.root.by[k as usize] / K as u64)).collect();
        let all = rounded.iter().map(|x| x.1).sum::<u64>();
        assert!((57..61).contains(&all), "{rounded:?}");
        for (k, n) in [
            (Kind::Windows, 1),
            (Kind::Apps, 2),
            (Kind::Games, 7),
            (Kind::Models, 3),
            (Kind::Documents, 1),
            (Kind::Productivity, 3),
            (Kind::Photos, 5),
            (Kind::Dev, 8),
            (Kind::Browsers, 7),
            (Kind::System, 9),
            (Kind::Chat, 2),
            (Kind::Downloads, 8),
        ] {
            assert!(rounded.contains(&(k, n)), "{k:?} {rounded:?}");
        }
        // The largest place of each kind can be found and opened.
        let (path, _) = &m.of(Kind::Browsers)[0];
        assert!(m.names(path).join(r"\").ends_with(r"Google\Chrome"), "{:?}", m.names(path));
        assert!(m.root.kids.windows(2).all(|w| w[0].bytes() >= w[1].bytes()));
        let p = Paths { config: t.path().join("c"), data: t.path().join("d") };
        m.save(&p, 'C').unwrap();
        assert_eq!(Map::load(&p, 'C').unwrap(), m);
        let stop = Control::new();
        stop.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(measure(t.path(), stop, &mut |_| ()).is_none());
    }

    #[test]
    fn the_helper_only_adds_up_local_folders() {
        for bad in [r"\\server\share\x", r"\\?\C:\x", "C:x", r"C:\a\..\b", r"\\.\pipe\x", "x"] {
            assert!(!local(Path::new(bad)), "{bad}");
        }
        assert!(local(Path::new(r"C:\Users\x")));
    }

    /// Read-only, on the real drive: `cargo test --release real_drive -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the whole drive"]
    fn real_drive() {
        let start = std::time::Instant::now();
        let m = measure(Path::new(r"C:\"), Control::new(), &mut |_| ()).unwrap();
        println!("{:?}, {} locked, used {} GB, unknown {} GB", start.elapsed(), m.locked, m.used() >> 30, m.unknown() >> 30);
        for k in Kind::ALL {
            println!("{:>8.1} GB  {}", m.root.by[k as usize] as f64 / 1073741824.0, k.title());
            for (p, b) in m.of(k).into_iter().take(9).filter(|x| x.1 > 1 << 29) {
                println!("{:>18.1} GB  {}", b as f64 / 1073741824.0, m.names(&p).join(r"\"));
            }
        }
        assert!(m.root.bytes() <= m.used() * 103 / 100);
    }
}
