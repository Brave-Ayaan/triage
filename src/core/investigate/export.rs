//! The report as text: for the command line, and as Markdown or HTML.

use super::Report;
use super::findings::Found;
use crate::core::fmt::{dec, size, thousands};
use crate::core::report::{HEAD, Secrets, esc, md};
use crate::win::locale;
use std::fmt::Write;

/// The spot a finding leads to, or how far the evidence went.
pub fn spot(f: &Found) -> String {
    match &f.place {
        Some(p) => p.label.clone(),
        None if f.pid != 0 => format!("process {}", f.pid),
        None => "the whole PC".into(),
    }
}

/// Everything about a finding besides its title, spot and cost. Lines of files only with `excerpts`.
pub fn details(f: &Found, excerpts: bool) -> Vec<(&'static str, String)> {
    let mut v = vec![("what it means", f.explain.clone())];
    v.extend(f.chain.iter().map(|c| ("evidence", c.clone())));
    v.push(("confidence", f.confidence.word().into()));
    if let Some(p) = f.place.as_ref().filter(|p| excerpts && !p.excerpt.is_empty()) {
        v.push(("the line", p.excerpt.clone()));
    }
    v.extend(f.others.iter().map(|p| ("also possible", format!("{}: {}", p.label, p.reason))));
    v.push(("what helps", f.help.clone()));
    v.extend(f.saving.clone().map(|s| ("saving", s)));
    v
}

pub fn cost(f: &Found) -> String {
    let v = f.cost.words();
    if v.is_empty() { "hardly anything".into() } else { v.join(" · ") }
}

/// How it was measured, in a few lines.
pub fn method(r: &Report) -> Vec<String> {
    let t = &r.recording;
    let mut v = vec![format!(
        "{} s, {} looks at {} processes. Triage itself used {}% of the processor meanwhile, which is in no number here. Working it out took {} s.",
        dec(t.seconds as f64, 0),
        t.looks,
        t.total.processes,
        dec(t.own_cpu as f64, 2),
        dec(r.thinking as f64, 0)
    )];
    if let Some(t) = &r.trace {
        v.push(format!(
            "The deep trace saw {} events in {} s. The recording took {} and was deleted after {} s of reading.",
            thousands(t.events),
            dec(t.seconds as f64, 0),
            size(t.size),
            dec(t.reading as f64, 0)
        ));
        if t.lost > 0 {
            v.push(format!(
                "Windows lost {} events because the PC was busy, so the counts of the trace are a little low.",
                thousands(t.lost as u64)
            ));
        }
    }
    let gap =
        if r.trace.is_some() { "" } else { "Without the deep trace: no functions by processor time, and no proof of which file was read." };
    v.extend(r.survey.gaps.iter().cloned().chain([gap.to_string()]).filter(|g| !g.is_empty()));
    v.push("Watts are estimates: the measured power, split by the share of the work.".into());
    v
}

/// A copy that is safe to pass on: no names, and no lines of files unless wanted.
pub fn clean(r: &Report, excerpts: bool, x: &Secrets) -> Result<Report, String> {
    let mut r = r.clone();
    for f in &mut r.findings {
        // Both hold whole lines of files, or how a program was started.
        f.edit = None;
        if !excerpts {
            f.place.iter_mut().chain(&mut f.others).for_each(|p| p.excerpt.clear());
        }
    }
    if !excerpts {
        r.survey.tasks.iter_mut().for_each(|t| t.arguments.clear());
        r.survey.subscriptions.iter_mut().flatten().for_each(|s| s.1.clear());
    }
    let mut v = serde_json::to_value(&r).map_err(|e| e.to_string())?;
    x.remove_json(&mut v);
    serde_json::from_value(v).map_err(|e| e.to_string())
}

fn title(r: &Report) -> String {
    r.app.as_ref().map_or("Investigation".into(), |a| format!("Investigation of {a}"))
}

pub fn markdown(r: &Report, excerpts: bool) -> String {
    let mut o = format!("# {}\n\n{}\n\n{}\n", md(&title(r)), locale::date(r.at), md(&r.summary));
    for (i, f) in r.findings.iter().enumerate() {
        write!(o, "\n## {}. {}\n\n- where: {}\n- cost: {}\n", i + 1, md(&f.title), md(&spot(f)), md(&cost(f))).unwrap();
        for (k, v) in details(f, excerpts) {
            writeln!(o, "- {k}: {}", md(&v)).unwrap();
        }
    }
    o += "\n## How it was measured\n\n";
    method(r).iter().for_each(|l| writeln!(o, "- {}", md(l)).unwrap());
    o
}

pub fn html(r: &Report, excerpts: bool) -> String {
    let mut o = format!("{HEAD}<h1>{}</h1><p class=dim>{}<p>{}", esc(&title(r)), esc(&locale::date(r.at)), esc(&r.summary));
    for f in &r.findings {
        write!(o, "<details class=s3><summary>{} <span>{}</span></summary><table>", esc(&f.title), esc(&cost(f))).unwrap();
        write!(o, "<tr><th>where<td>{}", esc(&spot(f))).unwrap();
        for (k, v) in details(f, excerpts) {
            write!(o, "<tr><th>{k}<td>{}", esc(&v)).unwrap();
        }
        o += "</table></details>";
    }
    o += "<h2>How it was measured</h2>";
    method(r).iter().for_each(|l| write!(o, "<p class=dim>{}", esc(l)).unwrap());
    o + "</main></html>"
}

#[cfg(test)]
mod tests {
    use super::super::findings::{self, Place, Spot, tests::*};
    use super::*;

    #[test]
    fn reports_hide_names_and_lines_of_files() {
        let mut i = item("Bar", 2);
        (i.cpu, i.wakes, i.beats) = (0.8, 400.0, vec![beat(2.0, 0.6)]);
        let recording = recording(vec![i]);
        let mut findings = findings::find(&recording, &Default::default(), None, false);
        findings[0].place = Some(Place {
            spot: Spot::Config,
            label: r"D:\home\casey\bar.toml, line 3".into(),
            file: Some(r"D:\home\casey\bar.toml".into()),
            line: Some(3),
            excerpt: "every = 2 # <b>token".into(),
            reason: String::new(),
            score: 1.0,
        });
        let r = Report { summary: "Your PC".into(), findings, recording, ..Default::default() };
        let x = Secrets::of("DESK-1", "", &["casey"], r"D:\home\casey", "~");
        let c = clean(&r, false, &x).unwrap();
        for t in [markdown(&c, false), html(&c, false), serde_json::to_string(&c).unwrap()] {
            assert!(!t.contains("casey") && !t.contains("token") && t.contains("bar.toml, line 3") && t.contains('~'), "{t}");
        }
        assert!(html(&clean(&r, true, &x).unwrap(), true).contains("every = 2 # &lt;b&gt;token"));
    }
}
