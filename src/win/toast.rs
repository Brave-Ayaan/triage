//! Windows notifications, and what Windows has to know about Triage for them: a name to show, and
//! who opens `triage:` links. Both are keys of this user alone and go when the watcher goes.

use super::reg;
use crate::core::settings::{Hive, Value};
use crate::core::watch::control::SCHEME;
use crate::core::watch::store::{Act, Alert};

/// How Windows tells the notifications of programs apart.
const APP: &str = "Triage.Watcher";
const APPS: &str = r"Software\Classes\AppUserModelId";
const CLASSES: &str = r"Software\Classes";
/// What Windows itself keeps about the notifications of a program, such as "turned off".
const CHOICES: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const TITLE: &str = "URL:Triage notification";

/// Every value `register` writes: (key, name, text).
fn values(exe: &str) -> Vec<(String, &'static str, String)> {
    let link = format!(r"{CLASSES}\{SCHEME}");
    vec![
        (format!(r"{APPS}\{APP}"), "DisplayName", "Triage".into()),
        (link.clone(), "", TITLE.into()),
        (link.clone(), "URL Protocol", String::new()),
        // The link is one argument in quotes, and `watch link` takes exactly one and looks it up.
        (format!(r"{link}\shell\open\command"), "", format!("\"{exe}\" watch link \"%1\"")),
    ]
}

pub fn register(exe: &str) -> Result<(), String> {
    let link = format!(r"{CLASSES}\{SCHEME}");
    let owner = reg::text(Hive::User, &link, "");
    if !owner.is_empty() && owner != TITLE {
        return Err(format!("another program already uses {SCHEME}: links"));
    }
    values(exe).into_iter().try_for_each(|(k, n, v)| reg::write(Hive::User, &k, n, &Value::Text(v)))
}

/// Takes all of it back. What is not there, or belongs to another program, is left alone.
pub fn unregister() -> Result<(), String> {
    use windows::UI::Notifications::ToastNotificationManager;
    let link = format!(r"{CLASSES}\{SCHEME}");
    // Fails when nothing was ever shown.
    let _ = ToastNotificationManager::History().and_then(|h| h.ClearWithId(&APP.into()));
    let ours = reg::text(Hive::User, &link, "") == TITLE;
    // Every key is tried, and the first problem told.
    let keys = [ours.then_some(link), Some(format!(r"{APPS}\{APP}")), Some(format!(r"{CHOICES}\{APP}"))];
    keys.into_iter().flatten().map(|k| reg::remove_key(&k)).fold(Ok(()), Result::and)
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out += "&amp;",
            '<' => out += "&lt;",
            '>' => out += "&gt;",
            '"' => out += "&quot;",
            '\'' => out += "&apos;",
            // XML has no way to write these, and names of programs can hold them.
            c if c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// The notification as Windows wants it. Its buttons carry links and nothing else.
fn xml(a: &Alert) -> String {
    let link = |id: &str| format!("{SCHEME}:{id}");
    let mut text = escape(&a.title);
    text = format!("<text>{text}</text><text>{}</text>", escape(&a.text));
    if let Some(b) = a.before.first() {
        text += &format!("<text placement=\"attribution\">Before: {}</text>", escape(b));
    }
    let button = |(act, id): &(Act, String)| {
        format!("<action content=\"{}\" activationType=\"protocol\" arguments=\"{}\"/>", escape(act.label()), link(id))
    };
    let buttons: String = a.links.iter().map(button).collect();
    format!(
        "<toast launch=\"{}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\">{text}</binding></visual>\
         <actions>{buttons}</actions><audio silent=\"true\"/></toast>",
        link(a.id())
    )
}

pub fn show(a: &Alert) -> Result<(), String> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    let go = || -> windows::core::Result<()> {
        let d = XmlDocument::new()?;
        d.LoadXml(&xml(a).into())?;
        ToastNotificationManager::CreateToastNotifierWithId(&APP.into())?.Show(&ToastNotification::CreateToastNotification(&d)?)
    };
    go().map_err(|e| format!("Windows did not show the notification: {}", e.message()))?;
    // Windows takes it over in the background.
    std::thread::sleep(std::time::Duration::from_secs(2));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::watch::Rule;
    use windows::Data::Xml::Dom::XmlDocument;

    #[test]
    fn names_of_programs_cannot_break_out_of_the_text() {
        let evil = "a\"/><action content=\"x\" arguments=\"file:///c:/evil.exe\" & <b>\u{1}\u{FFFE}";
        let mut a = Alert::new(1, Some(Rule::Busy), evil, evil.into(), evil.into());
        a.before = vec![evil.into()];
        let a = a.link();
        let x = xml(&a);
        // Read by the same parser that Windows uses for it.
        let d = XmlDocument::new().unwrap();
        d.LoadXml(&x.as_str().into()).unwrap();
        let actions = d.GetElementsByTagName(&"action".into()).unwrap();
        assert_eq!(actions.Length().unwrap(), 3);
        for (i, (_, id)) in a.links.iter().enumerate() {
            let e = actions.Item(i as u32).unwrap().Attributes().unwrap();
            let get = |n: &str| e.GetNamedItem(&n.into()).unwrap().InnerText().unwrap().to_string_lossy();
            assert_eq!((get("arguments"), get("activationType")), (format!("triage:{id}"), "protocol".to_string()));
        }
        assert!(!x.contains("evil.exe\""));
    }

    #[test]
    fn only_keys_of_triage_and_this_user_are_written() {
        for (k, _, v) in values(r"C:\My Tools\triage.exe") {
            assert!(k.starts_with(r"Software\Classes\triage") || k == r"Software\Classes\AppUserModelId\Triage.Watcher", "{k}");
            assert!(!v.contains("%1") || v == "\"C:\\My Tools\\triage.exe\" watch link \"%1\"");
        }
    }
}
