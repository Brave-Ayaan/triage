//! The only code that uses the network. It runs when the user starts an [online] check, sends
//! DNS questions for a few well-known names, and opens a few empty connections. Nothing about
//! the PC is sent.

use super::scan::Control;
use super::snapshot::{Adapter, Online};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

const PUBLIC: [(&str, &str); 3] = [("Cloudflare", "1.1.1.1"), ("Google", "8.8.8.8"), ("Quad9", "9.9.9.9")];
const NAMES: [&str; 5] = ["example.com", "wikipedia.org", "microsoft.com", "github.com", "iana.org"];
const WAIT: Duration = Duration::from_millis(1000);

/// A DNS question for the IPv4 address of `name`.
fn question(id: u16, name: &str) -> Vec<u8> {
    let mut q = id.to_be_bytes().to_vec();
    q.extend([1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
    for part in name.split('.') {
        q.push(part.len() as u8);
        q.extend(part.as_bytes());
    }
    q.extend([0, 0, 1, 0, 1]);
    q
}

/// Milliseconds until the server answers.
fn ask(server: IpAddr, id: u16, name: &str) -> Option<f32> {
    let any: SocketAddr = if server.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
    let s = UdpSocket::bind(any).ok()?;
    s.connect((server, 53)).ok()?;
    s.set_read_timeout(Some(WAIT)).ok()?;
    let start = Instant::now();
    s.send(&question(id, name)).ok()?;
    let mut buf = [0u8; 1500];
    while start.elapsed() < WAIT {
        let n = s.recv(&mut buf).ok()?;
        // The id must match, and it must be an answer.
        if n >= 12 && buf[..2] == id.to_be_bytes() && buf[2] & 0x80 != 0 {
            return Some(start.elapsed().as_secs_f32() * 1000.0);
        }
    }
    None
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

pub fn measure(adapters: &[Adapter], ctl: &Control) -> Option<Online> {
    let mine = adapters.iter().filter(|a| a.up).flat_map(|a| &a.dns).find(|d| d.parse::<IpAddr>().is_ok());
    let mut servers: Vec<(String, String)> = mine.map(|m| ("your DNS".into(), m.clone())).into_iter().collect();
    servers.extend(PUBLIC.iter().filter(|p| Some(&p.1.to_string()) != mine).map(|p| (p.0.into(), p.1.into())));
    let mut o = Online::default();
    let mut id = std::process::id() as u16;
    for (name, ip) in servers {
        let addr: IpAddr = ip.parse().ok()?;
        let mut times = Vec::new();
        for n in NAMES.iter().chain(&NAMES) {
            if ctl.cancelled() {
                return None;
            }
            id = id.wrapping_add(7919);
            times.extend(ask(addr, id, n));
        }
        // Lost questions make a server useless, however fast the rest was.
        let ms = if times.len() >= NAMES.len() { median(times) } else { None };
        o.dns.push((name, ip, ms.unwrap_or(9999.0)));
    }
    let target: SocketAddr = ([1, 1, 1, 1], 443).into();
    let mut times = Vec::new();
    for _ in 0..10 {
        if ctl.cancelled() {
            return None;
        }
        let start = Instant::now();
        o.sent += 1;
        match TcpStream::connect_timeout(&target, WAIT) {
            Ok(_) => times.push(start.elapsed().as_secs_f32() * 1000.0),
            Err(_) => o.lost += 1,
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let steps: Vec<f32> = times.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    o.jitter_ms = steps.iter().sum::<f32>() / steps.len().max(1) as f32;
    o.latency_ms = median(times);
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn question_format() {
        let q = question(0x1234, "ab.c");
        assert_eq!(&q[..2], [0x12, 0x34]);
        assert_eq!(&q[12..], [2, b'a', b'b', 1, b'c', 0, 0, 1, 0, 1]);
    }

    /// Against a local server, so tests never use the network.
    #[test]
    fn a_silent_server_gives_no_answer() {
        assert_eq!(ask("127.0.0.1".parse().unwrap(), 1, "x"), None);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![]), None);
    }
}
