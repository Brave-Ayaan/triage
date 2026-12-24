//! DNS speed.

use crate::core::prelude::*;

static CHECK: Simple = Simple::new(
    Info {
        id: "dns_speed",
        area: Area::Network,
        name: "DNS speed",
        explain: "How fast names such as example.com turn into addresses, with your DNS server and well-known public ones.",
        why: "Every new site starts with a DNS lookup. It affects how quickly pages begin to load, not download speed.",
        fix: "One click, optional: switches this adapter to the fastest server. Needs admin. Undo puts the old servers back.",
        source: "https://learn.microsoft.com/windows/win32/api/netioapi/nf-netioapi-setinterfacednssettings",
    },
    run,
)
.online();
inventory::submit!(CheckEntry(&CHECK));

fn run(i: &Info, s: &Snapshot, _: &Config) -> Vec<Finding> {
    let Some(o) = &s.online else { return vec![] };
    if o.dns.iter().all(|d| d.2.is_none()) {
        return Finding::skipped(i, "No DNS server answered the test. Check the internet connection.");
    }
    let Some((_, my_ip, mine)) = o.dns.iter().find(|d| d.0 == Online::MINE) else {
        return Finding::skipped(i, "Windows reports no IPv4 DNS server for this connection, so there is nothing to compare.");
    };
    let ms = |v: f32| format!("{v:.0} ms");
    let best = o.dns.iter().filter(|d| d.0 != Online::MINE).filter_map(|d| Some((&d.0, &d.1, d.2?))).min_by(|a, b| a.2.total_cmp(&b.2));
    let evidence = |mut f: Finding| {
        for (n, ip, t) in &o.dns {
            f = f.ev(format!("{n} ({ip})"), t.map_or("no reliable answer".into(), ms));
        }
        f
    };
    let Some(mine) = *mine else {
        let f = Finding::new(i, Severity::Info, "Your DNS server did not answer the test")
            .impact("not a fault if websites open normally")
            .what("Some servers ignore quick test questions or only talk encrypted, so there is nothing to compare.");
        return vec![evidence(f)];
    };
    let mut f = evidence(Finding::new(i, Severity::Fine, format!("DNS answers in {}", ms(mine))));
    let adapter = s.adapters.iter().find(|a| a.up && a.dns.contains(my_ip));
    let (Some((name, ip, t)), Some(a)) = (best.filter(|b| b.2 * 2.0 < mine && b.2 + 15.0 < mine), adapter) else {
        return vec![f];
    };
    f.severity = Severity::Info;
    f.title = format!("{name} answers DNS {}x faster", dec((mine / t).min(99.0) as f64, 0));
    vec![f.impact(format!("{} less per new site (measured)", ms(mine - t))).toggle(
        Change {
            label: format!("DNS server of {}", a.name),
            setting: Setting::Dns { adapter: a.guid.clone() },
            new: Value::Text(servers(ip)),
            new_text: format!("{name} ({ip})"),
            old_text: my_ip.clone(),
        },
        "That company then sees which sites you look up, instead of your internet provider. It counts for every network this adapter \
         joins: names of devices at home, work or VPN sites, and a router's ad blocking or parental controls can stop working.",
    )]
}

/// The resolver plus its documented second address.
fn servers(ip: &str) -> String {
    match ip {
        "1.1.1.1" => "1.1.1.1,1.0.0.1",
        "8.8.8.8" => "8.8.8.8,8.8.4.4",
        "9.9.9.9" => "9.9.9.9,149.112.112.112",
        x => x,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::sample;

    #[test]
    fn clearly_faster_only() {
        let mut s = sample::healthy();
        assert_eq!(sample::run("dns_speed", &s)[0].severity, Severity::Fine);
        s.online.as_mut().unwrap().dns[0].2 = None;
        let f = &sample::run("dns_speed", &s)[0];
        assert!(!f.to_fix() && f.fix == Fix::None, "no answer is no number");
        s.online.as_mut().unwrap().dns[0].2 = Some(80.0);
        let f = &sample::run("dns_speed", &s)[0];
        let Fix::OneClick { changes, .. } = &f.fix else { panic!() };
        assert_eq!(changes[0].new, Value::Text("1.1.1.1,1.0.0.1".into()));
        s.online.as_mut().unwrap().dns.iter_mut().for_each(|d| d.2 = None);
        assert_eq!(sample::run("dns_speed", &s)[0].severity, Severity::Skipped, "offline is not fine");
        s.online.as_mut().unwrap().dns = vec![("Cloudflare".into(), "1.1.1.1".into(), Some(9.0))];
        assert_eq!(sample::run("dns_speed", &s)[0].severity, Severity::Skipped, "that is not this PC's server");
        s.online = None;
        assert!(sample::run("dns_speed", &s)[0].what.contains("[online]"));
    }
}
