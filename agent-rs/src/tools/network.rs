//! tools/network.py: read-only network checks: open connections, traffic, ping, Wi-Fi
//! (IP Helper instead of psutil; ping and netsh as Python runs them).

use std::collections::{BTreeSet, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr, ToSocketAddrs};
use std::os::windows::process::CommandExt;
use std::time::Duration;

use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GetExtendedTcpTable, GetIfEntry2, IP_ADAPTER_ADDRESSES_LH, MIB_IF_ROW2, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    TCP_TABLE_OWNER_PID_ALL,
};

use super::win::{from_wide, process_names};
use super::{data, fail, ok, Outcome, NO_WINDOW};

fn units(n: f64, units: &[&str]) -> String {
    let mut n = n;
    for (i, u) in units.iter().enumerate() {
        if n < 1024.0 || i == units.len() - 1 {
            return if i == 0 { format!("{n:.0} {u}") } else { format!("{n:.1} {u}") };
        }
        n /= 1024.0;
    }
    unreachable!()
}

fn rate(n: f64) -> String {
    units(n, &["B/s", "KB/s", "MB/s"])
}

fn total(n: f64) -> String {
    units(n, &["B", "KB", "MB", "GB"])
}

// --- connections ---------------------------------------------------------------------------------
const LISTEN: u32 = 2;
const ESTABLISHED: u32 = 5;

/// One TCP connection: state, owning pid, local port, remote "ip:port" (None when unset).
pub struct Conn {
    state: u32,
    pid: u32,
    lport: u16,
    remote: Option<String>,
}

fn port(p: u32) -> u16 {
    u16::from_be((p & 0xffff) as u16)
}

fn table<T: Copy>(family: u32) -> Vec<T> {
    let mut size = 0u32;
    unsafe {
        GetExtendedTcpTable(std::ptr::null_mut(), &mut size, 0, family, TCP_TABLE_OWNER_PID_ALL, 0);
        for _ in 0..4 {
            let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
            if GetExtendedTcpTable(buf.as_mut_ptr().cast(), &mut size, 0, family, TCP_TABLE_OWNER_PID_ALL, 0) == 0 {
                let n = *(buf.as_ptr() as *const u32) as usize;
                // the rows follow dwNumEntries, aligned to the row's alignment (4)
                let rows = (buf.as_ptr() as *const u8).add(4) as *const T;
                return (0..n).map(|i| std::ptr::read_unaligned(rows.add(i))).collect();
            }
        }
    }
    Vec::new()
}

/// psutil.net_connections(kind="tcp"): IPv4 then IPv6.
fn tcp_connections() -> Vec<Conn> {
    let mut out: Vec<Conn> = table::<MIB_TCPROW_OWNER_PID>(2).iter().map(|r| Conn {
        state: r.dwState,
        pid: r.dwOwningPid,
        lport: port(r.dwLocalPort),
        remote: (r.dwRemoteAddr != 0 || port(r.dwRemotePort) != 0)
            .then(|| format!("{}:{}", Ipv4Addr::from(r.dwRemoteAddr.to_ne_bytes()), port(r.dwRemotePort))),
    }).collect();
    out.extend(table::<MIB_TCP6ROW_OWNER_PID>(23).iter().map(|r| Conn {
        state: r.dwState,
        pid: r.dwOwningPid,
        lport: port(r.dwLocalPort),
        remote: (r.ucRemoteAddr != [0; 16] || port(r.dwRemotePort) != 0)
            .then(|| format!("{}:{}", Ipv6Addr::from(r.ucRemoteAddr), port(r.dwRemotePort))),
    }));
    out
}

pub fn connections(process: &str, conns: &[Conn], names: &HashMap<u32, String>) -> String {
    let process = process.to_lowercase();
    let (mut est, mut listen): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for c in conns {
        let name = names.get(&c.pid).map(String::as_str).unwrap_or("?");
        if !process.is_empty() && !name.to_lowercase().contains(&process) {
            continue;
        }
        if c.state == LISTEN {
            listen.push(format!("{name} listening on port {}", c.lport));
        } else if c.state == ESTABLISHED {
            if let Some(r) = &c.remote {
                est.push(format!("{name} -> {r}"));
            }
        }
    }
    // Counter(...).most_common(6): by count, ties in first-seen order
    let mut by_proc: Vec<(String, usize)> = Vec::new();
    for line in &est {
        let k = line.split(" -> ").next().unwrap_or("").to_string();
        match by_proc.iter_mut().find(|(n, _)| *n == k) {
            Some(e) => e.1 += 1,
            None => by_proc.push((k, 1)),
        }
    }
    by_proc.sort_by(|a, b| b.1.cmp(&a.1));
    let mut head = format!("{} open connections", est.len());
    if !est.is_empty() {
        head.push_str(&format!(" ({})", by_proc.iter().take(6).map(|(k, n)| format!("{n} {k}")).collect::<Vec<_>>().join(", ")));
    }
    let mut lines = vec![head];
    lines.extend(est.iter().take(25).cloned());
    if est.len() > 25 {
        lines.push("...".into());
    }
    let tail: Vec<String> = listen.into_iter().collect::<BTreeSet<_>>().into_iter().take(15).collect();
    if !tail.is_empty() {
        lines.push("Listening:".into());
        lines.extend(tail);
    }
    lines.join("\n")
}

// --- traffic -------------------------------------------------------------------------------------
/// psutil.net_io_counters(pernic=True): adapter friendly name -> (bytes sent, bytes received).
fn counters() -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    unsafe {
        let mut size = 16_384u32;
        for _ in 0..4 {
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let p = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
            match GetAdaptersAddresses(0, 0, std::ptr::null(), p, &mut size) {
                0 => {
                    let mut a = p as *const IP_ADAPTER_ADDRESSES_LH;
                    while !a.is_null() {
                        let mut row: MIB_IF_ROW2 = std::mem::zeroed();
                        row.InterfaceIndex = (*a).Anonymous1.Anonymous.IfIndex;
                        if GetIfEntry2(&mut row) == 0 {
                            let name = (*a).FriendlyName;
                            let mut n = 0;
                            while *name.add(n) != 0 {
                                n += 1;
                            }
                            out.push((from_wide(std::slice::from_raw_parts(name, n)), row.OutOctets, row.InOctets));
                        }
                        a = (*a).Next;
                    }
                    return out;
                }
                111 => continue, // ERROR_BUFFER_OVERFLOW: `size` is now big enough
                _ => return out,
            }
        }
    }
    out
}

pub fn traffic_text(a: &[(String, u64, u64)], b: &[(String, u64, u64)], secs: f64) -> String {
    let mut lines: Vec<(f64, String)> = Vec::new();
    for (nic, sent, recv) in b {
        let Some((_, sent0, recv0)) = a.iter().find(|(n, ..)| n == nic) else { continue };
        if nic.to_lowercase().contains("loopback") {
            continue;
        }
        let up = sent.saturating_sub(*sent0) as f64 / secs;
        let down = recv.saturating_sub(*recv0) as f64 / secs;
        if up != 0.0 || down != 0.0 || *recv != 0 {
            lines.push((down + up, format!("{nic}: down {}, up {}  (since boot: {} down, {} up)",
                                           rate(down), rate(up), total(*recv as f64), total(*sent as f64))));
        }
    }
    lines.sort_by(|x, y| y.0.partial_cmp(&x.0).unwrap().then_with(|| y.1.cmp(&x.1)));
    let out: Vec<String> = lines.into_iter().take(6).map(|(_, l)| l).collect();
    if out.is_empty() { "No network traffic.".into() } else { out.join("\n") }
}

fn traffic() -> String {
    let a = counters();
    std::thread::sleep(Duration::from_secs(2));
    traffic_text(&a, &counters(), 2.0)
}

// --- ping and Wi-Fi ------------------------------------------------------------------------------
/// A command's stdout, or Err after `secs` (subprocess.run's timeout).
fn run(cmd: &str, args: &[&str], secs: u64) -> Result<String, String> {
    let child = std::process::Command::new(cmd).args(args).creation_flags(NO_WINDOW)
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let _ = tx.send(child.wait_with_output()); });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(Ok(o)) => Ok(String::from_utf8_lossy(&o.stdout).to_string()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!("Command '{cmd}' timed out after {secs} seconds")),
    }
}

pub fn ping_text(host: &str, ip: &str, out: &str) -> String {
    let dns = if ip != host { format!("{host} is {ip}.") } else { String::new() };
    let loss = regex::Regex::new(r"\((\d+)% loss\)").unwrap().captures(out).map(|c| c[1].to_string());
    let avg = regex::Regex::new(r"Average = (\d+)ms").unwrap().captures(out).map(|c| c[1].to_string());
    let res = match avg {
        Some(a) => format!("{host} answers: average {a} ms, {}% lost.", loss.as_deref().unwrap_or("?")),
        None => format!("{host} doesn't answer ping ({}% lost).", loss.as_deref().unwrap_or("100")),
    };
    [dns, res].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

fn ping(host: &str) -> Result<String, String> {
    let host = host.trim();
    let host = if host.is_empty() { "1.1.1.1" } else { host };
    if !regex::Regex::new(r"^[A-Za-z0-9.\-:]+$").unwrap().is_match(host) {
        return Ok(format!("'{host}' is not a host name or address."));
    }
    // socket.gethostbyname: IPv4 only
    let ip = (host, 0).to_socket_addrs().ok().and_then(|mut a| a.find(|s| s.is_ipv4())).map(|s| s.ip().to_string());
    let Some(ip) = ip else {
        return Ok(format!("{host} doesn't resolve: no DNS answer (check the name or the connection)."));
    };
    let out = run("ping", &["-n", "4", "-w", "1500", host], 15)?;
    Ok(ping_text(host, &ip, &out))
}

pub fn wifi_text(out: &str) -> String {
    const WANT: &[&str] = &["SSID", "State", "Signal", "Band", "Radio type", "Receive rate (Mbps)", "Transmit rate (Mbps)"];
    let mut vals: Vec<(String, String)> = Vec::new();
    for line in out.lines() {
        if let Some((k, v)) = line.split_once(':') {
            let (k, v) = (k.trim(), v.trim());
            if WANT.contains(&k) && !vals.iter().any(|(x, _)| x == k) {
                vals.push((k.to_string(), v.to_string()));
            }
        }
    }
    if vals.is_empty() {
        return "No Wi-Fi adapter (or it's off).".into();
    }
    vals.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(", ")
}

pub fn network(action: &str, target: &str) -> Outcome {
    let res = match action.to_lowercase().as_str() {
        "connections" => return data(connections(target, &tcp_connections(), &process_names())),
        "traffic" => return ok(traffic()),
        "ping" => ping(target).map(ok),
        "wifi" => run("netsh", &["wlan", "show", "interfaces"], 10).map(|o| data(wifi_text(&o))),
        _ => return ok("Use action connections, traffic, ping or wifi."),
    };
    res.unwrap_or_else(|e| fail(format!("The network check failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_like_python() {
        let names: HashMap<u32, String> = [(10, "chrome.exe".to_string()), (20, "ollama.exe".to_string())].into();
        let c = |state, pid, lport, remote: Option<&str>| Conn { state, pid, lport, remote: remote.map(String::from) };
        let conns = vec![
            c(ESTABLISHED, 10, 50000, Some("1.2.3.4:443")),
            c(LISTEN, 20, 11434, None),
            c(ESTABLISHED, 99, 50001, Some("5.6.7.8:80")),
            c(ESTABLISHED, 10, 50002, Some("9.9.9.9:443")),
            c(LISTEN, 20, 11434, None),
        ];
        assert_eq!(connections("", &conns, &names),
                   "3 open connections (2 chrome.exe, 1 ?)\nchrome.exe -> 1.2.3.4:443\n? -> 5.6.7.8:80\nchrome.exe -> 9.9.9.9:443\n\
                    Listening:\nollama.exe listening on port 11434");
        assert_eq!(connections("OLLAMA", &conns, &names), "0 open connections\nListening:\nollama.exe listening on port 11434");
    }

    #[test]
    fn traffic_like_python() {
        let a = vec![("Wi-Fi".to_string(), 1000, 2_000_000), ("Loopback Pseudo-Interface 1".to_string(), 0, 0), ("Ethernet".to_string(), 0, 0)];
        let b = vec![("Wi-Fi".to_string(), 3048, 2_204_800), ("Loopback Pseudo-Interface 1".to_string(), 5, 5), ("Ethernet".to_string(), 0, 0)];
        assert_eq!(traffic_text(&a, &b, 2.0), "Wi-Fi: down 100.0 KB/s, up 1.0 KB/s  (since boot: 2.1 MB down, 3.0 KB up)");
        assert_eq!(traffic_text(&a[2..], &b[2..], 2.0), "No network traffic.");
    }

    #[test]
    fn ping_and_wifi_parsing() {
        let out = "Packets: Sent = 4, Received = 4, Lost = 0 (0% loss),\n    Minimum = 10ms, Maximum = 14ms, Average = 12ms\n";
        assert_eq!(ping_text("one.one.one.one", "1.1.1.1", out), "one.one.one.one is 1.1.1.1. one.one.one.one answers: average 12 ms, 0% lost.");
        assert_eq!(ping_text("10.0.0.9", "10.0.0.9", "Packets: Sent = 4, Received = 0, Lost = 4 (100% loss),"), "10.0.0.9 doesn't answer ping (100% lost).");
        assert_eq!(ping("bad host!").unwrap(), "'bad host!' is not a host name or address.");
        let netsh = "    Name                   : Wi-Fi\n    State                  : connected\n    SSID                   : Home\n    BSSID                  : aa:bb\n    Signal                 : 90%\n";
        assert_eq!(wifi_text(netsh), "State: connected, SSID: Home, Signal: 90%");
        assert_eq!(wifi_text("There is no wireless interface on the system."), "No Wi-Fi adapter (or it's off).");
    }
}
