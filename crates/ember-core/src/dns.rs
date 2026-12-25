//! DNS providers: switch adapters natively and measure which resolver answers fastest.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
    pub v4: [&'static str; 2],
    pub v6: [&'static str; 2],
}

pub const PROVIDERS: &[Provider] = &[
    Provider {
        id: "cloudflare",
        name: "Cloudflare",
        note: "Rápido y sin registros de navegación",
        v4: ["1.1.1.1", "1.0.0.1"],
        v6: ["2606:4700:4700::1111", "2606:4700:4700::1001"],
    },
    Provider {
        id: "cloudflare-malware",
        name: "Cloudflare (bloquea malware)",
        note: "Igual que Cloudflare, pero bloquea dominios maliciosos",
        v4: ["1.1.1.2", "1.0.0.2"],
        v6: ["2606:4700:4700::1112", "2606:4700:4700::1002"],
    },
    Provider {
        id: "cloudflare-family",
        name: "Cloudflare (familiar)",
        note: "Bloquea malware y contenido para adultos",
        v4: ["1.1.1.3", "1.0.0.3"],
        v6: ["2606:4700:4700::1113", "2606:4700:4700::1003"],
    },
    Provider {
        id: "google",
        name: "Google",
        note: "Muy estable y con servidores en todo el mundo",
        v4: ["8.8.8.8", "8.8.4.4"],
        v6: ["2001:4860:4860::8888", "2001:4860:4860::8844"],
    },
    Provider {
        id: "quad9",
        name: "Quad9",
        note: "Sin ánimo de lucro, bloquea dominios maliciosos",
        v4: ["9.9.9.9", "149.112.112.112"],
        v6: ["2620:fe::fe", "2620:fe::9"],
    },
    Provider {
        id: "opendns",
        name: "OpenDNS",
        note: "De Cisco, con filtrado opcional",
        v4: ["208.67.222.222", "208.67.220.220"],
        v6: ["2620:119:35::35", "2620:119:53::53"],
    },
    Provider {
        id: "adguard",
        name: "AdGuard DNS",
        note: "Bloquea anuncios y rastreadores en toda la red",
        v4: ["94.140.14.14", "94.140.15.15"],
        v6: ["2a10:50c0::ad1:ff", "2a10:50c0::ad2:ff"],
    },
];

pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// The provider whose addresses an adapter uses, if any.
pub fn identify(servers: &[IpAddr]) -> Option<&'static Provider> {
    let first = servers.first()?;
    PROVIDERS.iter().find(|p| {
        p.v4.iter()
            .chain(p.v6.iter())
            .any(|s| s.parse::<IpAddr>().ok().as_ref() == Some(first))
    })
}

/// A network adapter that is up, with the DNS servers it uses right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Adapter {
    /// `{GUID}` as Windows names the interface.
    pub guid: String,
    pub name: String,
    pub servers: Vec<IpAddr>,
    /// DNS set by hand (true) or handed out by DHCP (false).
    pub manual: bool,
}

/// What each adapter had before Ember changed its DNS for the first time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsBackup {
    pub adapters: Vec<Adapter>,
}

/// A DNS query for an A record, with the given transaction id.
pub fn query_packet(id: u16, domain: &str) -> Vec<u8> {
    let mut p = Vec::with_capacity(32);
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&[0x01, 0x00]); // standard query, recursion desired
    p.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]); // 1 question
    for label in domain.split('.').filter(|l| !l.is_empty()) {
        p.push(label.len() as u8);
        p.extend_from_slice(label.as_bytes());
    }
    p.push(0);
    p.extend_from_slice(&[0, 1, 0, 1]); // type A, class IN
    p
}

/// True when `reply` answers the query with this id.
pub fn is_reply(reply: &[u8], id: u16) -> bool {
    reply.len() >= 12 && reply[..2] == id.to_be_bytes() && reply[2] & 0x80 != 0
}

const PROBES: &[&str] = &[
    "google.com",
    "microsoft.com",
    "wikipedia.org",
    "amazon.com",
    "github.com",
];

/// Median round trip of a few queries to one resolver, or `None` if it never answers.
pub fn measure(server: SocketAddr, timeout: Duration) -> Option<Duration> {
    let bind: SocketAddr = if server.is_ipv4() {
        "0.0.0.0:0".parse().unwrap()
    } else {
        "[::]:0".parse().unwrap()
    };
    let sock = UdpSocket::bind(bind).ok()?;
    sock.set_read_timeout(Some(timeout)).ok()?;
    let seed = Instant::now().elapsed().subsec_nanos() as u16 ^ std::process::id() as u16;
    let mut times = Vec::new();
    let mut buf = [0u8; 512];
    for (i, domain) in PROBES.iter().enumerate() {
        let id = seed.wrapping_add(i as u16 * 7919);
        let start = Instant::now();
        if sock.send_to(&query_packet(id, domain), server).is_err() {
            continue;
        }
        // Skip stray replies to earlier, timed-out queries.
        while let Ok((n, from)) = sock.recv_from(&mut buf) {
            if from == server && is_reply(&buf[..n], id) {
                times.push(start.elapsed());
                break;
            }
        }
    }
    if times.is_empty() {
        return None;
    }
    times.sort();
    Some(times[times.len() / 2])
}

/// Measures every provider's primary IPv4 resolver at once.
pub fn benchmark(timeout: Duration) -> Vec<(&'static str, Option<Duration>)> {
    let handles: Vec<_> = PROVIDERS
        .iter()
        .map(|p| {
            let addr = SocketAddr::new(p.v4[0].parse().unwrap(), 53);
            (p.id, std::thread::spawn(move || measure(addr, timeout)))
        })
        .collect();
    handles
        .into_iter()
        .map(|(id, h)| (id, h.join().ok().flatten()))
        .collect()
}

#[cfg(windows)]
pub use win::{adapters, flush_cache, set_servers};

#[cfg(windows)]
mod win {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};
    use windows::core::{GUID, PWSTR};

    use super::{Adapter, Provider};
    use crate::Error;
    use crate::model::RegValue;
    use crate::registry::{Registry, WinSystem};

    fn err(what: &str, msg: String) -> Error {
        Error::Dns {
            what: what.to_string(),
            msg,
        }
    }

    #[link(name = "dnsapi")]
    unsafe extern "system" {
        /// Exported by dnsapi.dll and used by `ipconfig /flushdns`; not in the SDK headers.
        fn DnsFlushResolverCache() -> i32;
    }

    /// Clears Windows' DNS cache so the new resolver is used right away.
    pub fn flush_cache() -> bool {
        unsafe { DnsFlushResolverCache() != 0 }
    }

    fn manual_dns(guid: &str) -> bool {
        let path = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{guid}");
        let Ok(path) = path.parse() else { return false };
        matches!(
            WinSystem.get(&path, "NameServer").ok().flatten().and_then(|v| v.decode()),
            Some(RegValue::String(s)) if !s.trim().is_empty()
        )
    }

    /// Adapters that are up and have a gateway, skipping loopback, tunnels and VPNs.
    pub fn adapters() -> Result<Vec<Adapter>, Error> {
        let flags = GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_UNICAST
            | GAA_FLAG_INCLUDE_GATEWAYS;
        let mut size = 16 * 1024u32;
        let mut buf: Vec<u64>;
        loop {
            buf = vec![0u64; (size as usize).div_ceil(8)];
            let code = unsafe {
                GetAdaptersAddresses(
                    AF_UNSPEC.0 as u32,
                    flags,
                    None,
                    Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                    &mut size,
                )
            };
            match WIN32_ERROR(code) {
                ERROR_SUCCESS => break,
                ERROR_BUFFER_OVERFLOW => continue,
                e => {
                    return Err(err(
                        "GetAdaptersAddresses",
                        windows::core::Error::from(e.to_hresult()).message(),
                    ));
                }
            }
        }

        let mut out = Vec::new();
        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let a = unsafe { &*cur };
            cur = a.Next;
            // Only adapters that reach the internet: VPN and mesh adapters such as
            // Tailscale have no gateway and rely on their own DNS (MagicDNS).
            if a.OperStatus != IfOperStatusUp
                || a.IfType == IF_TYPE_SOFTWARE_LOOPBACK
                || a.IfType == IF_TYPE_TUNNEL
                || a.FirstGatewayAddress.is_null()
            {
                continue;
            }
            let guid = unsafe { a.AdapterName.to_string() }.unwrap_or_default();
            let name = unsafe { a.FriendlyName.to_string() }.unwrap_or_default();
            let mut servers = Vec::new();
            let mut dns = a.FirstDnsServerAddress;
            while !dns.is_null() {
                let d = unsafe { &*dns };
                dns = d.Next;
                let sa = d.Address.lpSockaddr;
                if sa.is_null() {
                    continue;
                }
                let family = unsafe { (*sa).sa_family };
                if family == AF_INET {
                    let v4 = unsafe { &*(sa as *const SOCKADDR_IN) };
                    let b = unsafe { v4.sin_addr.S_un.S_addr }.to_ne_bytes();
                    servers.push(IpAddr::V4(Ipv4Addr::from(b)));
                } else if family == AF_INET6 {
                    let v6 = unsafe { &*(sa as *const SOCKADDR_IN6) };
                    let ip = Ipv6Addr::from(unsafe { v6.sin6_addr.u.Byte });
                    // Site-local fec0:: addresses are Windows' placeholder when no v6 DNS is set.
                    if ip.segments()[0] != 0xfec0 {
                        servers.push(IpAddr::V6(ip));
                    }
                }
            }
            out.push(Adapter {
                manual: manual_dns(&guid),
                guid,
                name,
                servers,
            });
        }
        Ok(out)
    }

    fn parse_guid(s: &str) -> Result<GUID, Error> {
        let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        u128::from_str_radix(&hex, 16)
            .ok()
            .filter(|_| hex.len() == 32)
            .map(GUID::from_u128)
            .ok_or_else(|| err("GUID", format!("invalid adapter GUID {s}")))
    }

    fn set_family(guid: &GUID, ipv6: bool, servers: &str) -> Result<(), Error> {
        let mut wide: Vec<u16> = servers.encode_utf16().chain(Some(0)).collect();
        let settings = DNS_INTERFACE_SETTINGS {
            Version: DNS_INTERFACE_SETTINGS_VERSION1,
            Flags: (DNS_SETTING_NAMESERVER | if ipv6 { DNS_SETTING_IPV6 } else { 0 }) as u64,
            NameServer: PWSTR(wide.as_mut_ptr()),
            ..Default::default()
        };
        let code = unsafe { SetInterfaceDnsSettings(*guid, &settings) };
        if code == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(err(
                "SetInterfaceDnsSettings",
                windows::core::Error::from(code.to_hresult()).message(),
            ))
        }
    }

    /// Points one adapter at a provider, or back to DHCP with `None`.
    pub fn set_servers(adapter_guid: &str, provider: Option<&Provider>) -> Result<(), Error> {
        let g = parse_guid(adapter_guid)?;
        let (v4, v6) = match provider {
            Some(p) => (p.v4.join(","), p.v6.join(",")),
            None => (String::new(), String::new()),
        };
        set_family(&g, false, &v4)?;
        // Some adapters have IPv6 turned off; IPv4 is what matters there.
        let _ = set_family(&g, true, &v6);
        Ok(())
    }

    /// Restores the exact servers an adapter had, as recorded in a backup.
    pub fn restore(adapter: &Adapter) -> Result<(), Error> {
        let g = parse_guid(&adapter.guid)?;
        if !adapter.manual {
            set_family(&g, false, "")?;
            let _ = set_family(&g, true, "");
            return Ok(());
        }
        let join = |v6: bool| {
            adapter
                .servers
                .iter()
                .filter(|s| s.is_ipv6() == v6)
                .map(|s| s.to_string())
                .collect::<Vec<_>>()
                .join(",")
        };
        set_family(&g, false, &join(false))?;
        let _ = set_family(&g, true, &join(true));
        Ok(())
    }
}

#[cfg(windows)]
pub use win::restore;

fn backup_file(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join("dns.json")
}

/// The DNS setup from before Ember's first change, if one was saved.
pub fn load_backup(dir: &std::path::Path) -> Option<DnsBackup> {
    let bytes = std::fs::read(backup_file(dir)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Saves the current setup unless an older backup exists: the oldest one is
/// the state before Ember touched anything.
pub fn save_backup_once(dir: &std::path::Path, adapters: &[Adapter]) -> Result<(), crate::Error> {
    if backup_file(dir).exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let b = DnsBackup {
        adapters: adapters.to_vec(),
    };
    std::fs::write(backup_file(dir), serde_json::to_vec_pretty(&b)?)?;
    Ok(())
}

pub fn remove_backup(dir: &std::path::Path) -> Result<(), crate::Error> {
    match std::fs::remove_file(backup_file(dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_valid_query() {
        let p = query_packet(0xabcd, "google.com");
        assert_eq!(&p[..2], &[0xab, 0xcd]);
        assert_eq!(&p[12..24], b"\x06google\x03com\x00");
        assert_eq!(&p[p.len() - 4..], &[0, 1, 0, 1]);
    }

    #[test]
    fn provider_addresses_parse_and_identify() {
        for p in PROVIDERS {
            for s in p.v4.iter().chain(p.v6.iter()) {
                let ip: IpAddr = s.parse().unwrap_or_else(|_| panic!("{}: {s}", p.id));
                assert_eq!(identify(&[ip]).map(|x| x.id), Some(p.id));
            }
        }
        assert!(identify(&["192.168.1.1".parse().unwrap()]).is_none());
    }

    #[test]
    fn measures_a_local_fake_resolver() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut buf = [0u8; 512];
            while let Ok((n, from)) = server.recv_from(&mut buf) {
                buf[2] |= 0x80; // mark as a reply
                let _ = server.send_to(&buf[..n], from);
            }
        });
        let rtt = measure(addr, Duration::from_millis(500)).expect("answered");
        assert!(rtt < Duration::from_millis(200));
    }

    #[test]
    fn backup_keeps_the_oldest_state() {
        let dir = std::env::temp_dir().join(format!("ember-dns-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = vec![Adapter {
            guid: "{1}".into(),
            name: "Wi-Fi".into(),
            servers: vec!["10.0.0.1".parse().unwrap()],
            manual: true,
        }];
        save_backup_once(&dir, &first).unwrap();
        save_backup_once(&dir, &[]).unwrap();
        assert_eq!(load_backup(&dir).unwrap().adapters, first);
        remove_backup(&dir).unwrap();
        assert!(load_backup(&dir).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn silent_resolver_times_out() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        assert_eq!(measure(addr, Duration::from_millis(50)), None);
        drop(server);
    }
}
