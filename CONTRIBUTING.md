# Contributing

## Build and test

You need stable Rust on Windows.

```
cargo build --release
cargo test
cargo clippy --all-targets -- -D warnings
sh fmt.sh --check        # Git Bash. Plain `cargo fmt` misses the check and rule files
```

Tests use temporary folders and made-up data. They never change the PC they run on. Keep it that way.

`TRIAGE_UPDATE=1 cargo test` rewrites `CHECKS.md`, the list in `README.md`, `THIRD-PARTY-LICENSES` and the pictures in
`docs/screens`. Look at the difference before you commit it.

## Safety rules

1. A check only reads. A fix is a list of settings with their new values; the engine shows it, writes the old values
   to the changes log, applies it and undoes it. No check changes anything itself.
2. Only `src/core/delete.rs` moves or deletes the user's files. (Triage replaces and removes temporary files of its own elsewhere.) It never follows links and refuses system and protected folders.
3. Every fix can be undone. What cannot be undone says so before it runs and is never ticked for the user.
   The one exception is the Delivery Optimization cache: Windows downloads it again when it needs to, so it is ticked.
4. No drivers, no services, no telemetry. Nothing runs in the background except the watcher, and only after the user
   turned it on. What it may change by itself is the fixed list in `src/core/watch/guard.rs`. The network is used only by checks marked
   `.online()` and by an investigation with [online] ticked, and only when the user starts them.
5. Nothing that uses location. Windows counts reading Wi-Fi names, bands or signal as location access.
6. No registry cleaning, no RAM boosters, no weaker security, no "tweaks" without a documented effect.
7. Administrator rights go through the helper in `src/core/elevate.rs`, which accepts a fixed list of settings.

## Add a check

Add one file, `src/checks/<area>/<id>.rs`. The build finds it by itself. Copy a small one such as
`src/checks/storage/trim.rs`: an `Info` with plain words and a **source link**, a function from a `Snapshot` to
findings, and tests with made-up data. A new fact about the PC goes into `src/core/collect.rs`.

## Add a cleaner rule

Add `src/cleaner/<category>/<id>.rs`, for example like `src/cleaner/developer/pip_cache.rs`. Set `safe: true` only when
the files come back by themselves. The test must show what the rule finds **and what it leaves alone**.

## Private extensions

A `personal/` folder is ignored by git. When `personal/src/mod.rs` exists, the build includes it, and
`personal/defaults.toml` (it may be empty, but must exist) becomes a settings layer under the user's own file:

```rust
use crate::cleaner::*;

struct Old;
inventory::submit!(RuleEntry(&Old));
static INFO: RuleInfo = RuleInfo {
    id: "render_cache", category: Category::Apps, name: "Render cache", safe: false,
    explain: "Old renders.", effect: "Rendered again when needed.", source: "https://example.com",
    admin: false, method: Method::Move,
};
impl CleanRule for Old {
    fn info(&self) -> &RuleInfo { &INFO }
    fn find(&self, ctx: &Ctx) -> Vec<Item> { ctx.folders(&ctx.home, &["RenderCache"]) }
}
```

Words that must never be published, such as your name, go into `personal/private-words.txt`, one per line. The tests
look for them in every file git would publish.

Checks (`CheckEntry`) and `ConfigHook`, which adjusts the finished settings, work the same way.

## Sharing an exe

Only share exe files made by the release workflow or by `sh release.sh`. An ordinary `cargo build`
contains your `personal/` folder and the names of folders on your PC. The script leaves both out and
stops when it still finds the name of your home folder in the result.

## Release

1. Fill in `[YEAR] [AUTHOR]` in `LICENSE` and replace `[PLACEHOLDER]` in `README.md` with a recording. The release
   workflow stops while one of them is left.
2. Set the version in `Cargo.toml`, run `cargo build` so `Cargo.lock` follows, and date the entry in `CHANGELOG.md`.
3. Run `cargo test` with and without `TRIAGE_PUBLIC=1`, and `sh release.sh`.
4. Push the tag `v<version>`. The workflow checks that it matches, builds both exe files and publishes them with
   `triage.json`, the manifest Scoop installs from.
