//! Background graphics use.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "background_gpu",
        area: Area::Gpu,
        name: "Background graphics use",
        explain: "Programs without a window that used the graphics card during the watch: overlays, wallpapers, recorders.",
        why: "They take graphics power from games and keep a laptop's dedicated card awake.",
        fix: "Guided: close the program or turn off its overlay.",
        source: "https://devblogs.microsoft.com/directx/gpus-in-the-task-manager/",
    },
    run,
)
.watches();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(w) = &s.watch else { return vec![] };
    // The desktop itself is drawn by this program; it is not a hog.
    let dwm = |a: &AppWatch| a.path.to_lowercase().ends_with(r"\dwm.exe") || a.name == "dwm";
    let mut hogs: Vec<_> =
        w.apps.iter().filter(|a| !a.windowed && !crate::core::sampler::part_of_windows(&a.name) && a.gpu >= 3.0 && !dwm(a)).collect();
    hogs.sort_by(|a, b| b.gpu.total_cmp(&a.gpu));
    let Some(top) = hogs.first() else { return Finding::fine(i, "Nothing uses the GPU in the background") };
    let sev = if top.gpu >= 10.0 { Severity::Warn } else { Severity::Info };
    let mut f = Finding::new(i, sev, format!("{} uses the GPU in the background", top.name))
        .impact(format!("{:.0}% of the graphics card (measured)", top.gpu))
        .guided(
            &[
                "Close it before playing, or select it on the Dashboard and press k.",
                "For browsers: turn off \"run in the background when closed\" in the settings.",
                "Turn off overlays you do not use in the app's own settings.",
            ],
            "",
            None,
        );
    for a in hogs.iter().take(5) {
        f = f.ev(a.name.clone(), format!("{:.0}%", a.gpu));
    }
    vec![f]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn wallpaper_counts_dwm_does_not() {
        assert_eq!(sample::run("background_gpu", &sample::healthy())[0].severity, Severity::Fine);
        let mut s = sample::troubled();
        assert!(sample::run("background_gpu", &s)[0].title.contains("Wallpaper"));
        s.watch.as_mut().unwrap().apps.iter_mut().for_each(|a| a.path = r"C:\Windows\System32\dwm.exe".into());
        assert_eq!(sample::run("background_gpu", &s)[0].severity, Severity::Fine);
    }
}
