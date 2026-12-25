//! The network checks. They run when the user starts an [online] check, send DNS questions for a few
//! well-known names, and open a few empty connections. Nothing about the PC is sent. The only other
//! code that uses the network is `win/symserver.rs`, for an investigation with [online] ticked.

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
        if let Some(good) = answer(&buf[..n], id) {
            return good.then(|| start.elapsed().as_secs_f32() * 1000.0);
        }
    }
    None
}

/// Whether a packet answers question `id` with an address. `None` when it is not our answer at
/// all. Some networks reply to every other server with an error, which must not look fast.
fn answer(p: &[u8], id: u16) -> Option<bool> {
    (p.len() >= 12 && p[..2] == id.to_be_bytes() && p[2] & 0x80 != 0).then(|| p[3] & 0x0f == 0 && p[6..8] != [0, 0])
}

fn median(mut v: Vec<f32>) -> Option<f32> {
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

pub fn measure(adapters: &[Adapter], ctl: &Control) -> Option<Online> {
    let mine = adapters.iter().filter(|a| a.up).flat_map(|a| &a.dns).find(|d| d.parse::<IpAddr>().is_ok());
    let mut servers: Vec<(String, String)> = mine.map(|m| (Online::MINE.into(), m.clone())).into_iter().collect();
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
        // Lost questions make a server useless, however fast the rest was. One can be chance.
        let ms = if times.len() + 1 >= NAMES.len() * 2 { median(times) } else { None };
        o.dns.push((name, ip, ms));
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

    #[test]
    fn only_real_answers_count() {
        let packet = |flags: u8, answers: u8| [0, 9, 0x81, flags, 0, 1, 0, answers, 0, 0, 0, 0];
        assert_eq!(answer(&packet(0x80, 1), 9), Some(true));
        assert_eq!(answer(&packet(0x85, 0), 9), Some(false), "refused");
        assert_eq!(answer(&packet(0x80, 0), 9), Some(false), "no address in it");
        assert_eq!(answer(&packet(0x80, 1), 8), None, "somebody else's answer");
    }

    /// Against a local server, so tests never use the network.
    #[test]
    fn a_silent_server_gives_no_answer() {
        assert_eq!(ask("127.0.0.1".parse().unwrap(), 1, "x"), None);
        assert_eq!(median(vec![3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(vec![]), None);
    }
}
