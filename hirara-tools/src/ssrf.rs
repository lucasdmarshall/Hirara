//! Same accept/reject decision as `hirara-native` `guard::reason`. A hostname
//! is resolved and refused when any address is not globally routable.
use std::cell::RefCell;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

thread_local! {
    static HOST_FIXTURE: RefCell<HashMap<String, Vec<IpAddr>>> = RefCell::new(HashMap::new());
}

/// Test seam. Production calls do not set this; a hostname is resolved for real.
pub fn set_host_fixture(host: &str, addresses: &[IpAddr]) {
    HOST_FIXTURE.with(|map| {
        map.borrow_mut().insert(
            host.trim_end_matches('.').to_ascii_lowercase(),
            addresses.to_vec(),
        );
    });
}

pub fn public_http_url(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let hostport = rest.split(['/', '?', '#']).next().unwrap_or("");
    let hostport = hostport.rsplit('@').next().unwrap_or(hostport);
    if hostport.is_empty() {
        return false;
    }
    let host = if let Some(inner) = hostport.strip_prefix('[') {
        inner.split(']').next().unwrap_or("")
    } else {
        hostport.split(':').next().unwrap_or(hostport)
    };
    if host.is_empty() {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower == "metadata.google.internal"
    {
        return false;
    }
    match host.parse::<IpAddr>() {
        Ok(ip) => reason(ip).is_none(),
        Err(_) => {
            if lower.chars().all(|c| c.is_ascii_digit() || c == '.') {
                return false;
            }
            addresses_are_public(&lower)
        }
    }
}

fn lookup_host(host: &str) -> Result<Vec<IpAddr>, String> {
    if let Some(addresses) = HOST_FIXTURE.with(|map| map.borrow().get(host).cloned()) {
        return Ok(addresses);
    }
    (host, 0)
        .to_socket_addrs()
        .map(|found| found.map(|addr| addr.ip()).collect())
        .map_err(|e| e.to_string())
}

fn addresses_are_public(host: &str) -> bool {
    validated_ip(host).is_ok()
}

/// First address, only when every resolved address is globally routable.
pub fn validated_ip(host: &str) -> Result<IpAddr, String> {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let addresses = lookup_host(&host)?;
    if addresses.is_empty() || addresses.iter().any(|ip| reason(*ip).is_some()) {
        return Err("host is not globally routable".into());
    }
    Ok(addresses[0])
}

fn reason(ip: IpAddr) -> Option<&'static str> {
    let ip = unwrap_ip(ip);
    if !is_global(&ip) {
        return Some("not globally routable");
    }
    if let IpAddr::V6(v6) = ip {
        let s = v6.segments();
        if s[0] == 0x64 && s[1] == 0xff9b && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0 {
            return Some("NAT64");
        }
    }
    None
}

fn unwrap_ip(ip: IpAddr) -> IpAddr {
    let IpAddr::V6(v6) = ip else {
        return ip;
    };
    if let Some(v4) = v6.to_ipv4_mapped() {
        return IpAddr::V4(v4);
    }
    let s = v6.segments();
    if s[0] == 0x2002 {
        return IpAddr::V4(Ipv4Addr::new(
            (s[1] >> 8) as u8,
            s[1] as u8,
            (s[2] >> 8) as u8,
            s[2] as u8,
        ));
    }
    if s[0] == 0x2001 && s[1] == 0 {
        let client =
            !u32::from_be_bytes([(s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8]);
        let b = client.to_be_bytes();
        return IpAddr::V4(Ipv4Addr::new(b[0], b[1], b[2], b[3]));
    }
    ip
}

fn is_global(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !in_net_v4(*v4, 100, 64, 0, 0, 10) && !v4_private(*v4),
        IpAddr::V6(v6) => !v6_private(*v6),
    }
}

fn v4_private(ip: Ipv4Addr) -> bool {
    const NETS: &[(u8, u8, u8, u8, u8)] = &[
        (0, 0, 0, 0, 8),
        (10, 0, 0, 0, 8),
        (127, 0, 0, 0, 8),
        (169, 254, 0, 0, 16),
        (172, 16, 0, 0, 12),
        (192, 0, 0, 0, 24),
        (192, 0, 0, 170, 31),
        (192, 0, 2, 0, 24),
        (192, 168, 0, 0, 16),
        (198, 18, 0, 0, 15),
        (198, 51, 100, 0, 24),
        (203, 0, 113, 0, 24),
        (240, 0, 0, 0, 4),
        (255, 255, 255, 255, 32),
    ];
    if ip == Ipv4Addr::new(192, 0, 0, 9) || ip == Ipv4Addr::new(192, 0, 0, 10) {
        return false;
    }
    NETS.iter()
        .any(|(a, b, c, d, p)| in_net_v4(ip, *a, *b, *c, *d, *p))
}

fn in_net_v4(ip: Ipv4Addr, a: u8, b: u8, c: u8, d: u8, prefix: u8) -> bool {
    let ip = u32::from(ip);
    let net = u32::from(Ipv4Addr::new(a, b, c, d));
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    ip & mask == net & mask
}

fn v6_private(ip: Ipv6Addr) -> bool {
    let in_net = |net: [u16; 8], prefix: u32| -> bool {
        let bits = u128::from(ip);
        let n = u128::from(Ipv6Addr::new(
            net[0], net[1], net[2], net[3], net[4], net[5], net[6], net[7],
        ));
        let mask = if prefix == 0 {
            0
        } else {
            u128::MAX << (128 - prefix)
        };
        bits & mask == n & mask
    };
    let private = [
        ([0, 0, 0, 0, 0, 0, 0, 1], 128u32),
        ([0, 0, 0, 0, 0, 0, 0, 0], 128),
        ([0, 0, 0, 0, 0, 0xffff, 0, 0], 96),
        ([0x64, 0xff9b, 1, 0, 0, 0, 0, 0], 48),
        ([0x100, 0, 0, 0, 0, 0, 0, 0], 64),
        ([0x2001, 0, 0, 0, 0, 0, 0, 0], 23),
        ([0x2001, 0xdb8, 0, 0, 0, 0, 0, 0], 32),
        ([0x2002, 0, 0, 0, 0, 0, 0, 0], 16),
        ([0xfc00, 0, 0, 0, 0, 0, 0, 0], 7),
        ([0xfe80, 0, 0, 0, 0, 0, 0, 0], 10),
    ];
    let except = [
        ([0x2001, 1, 0, 0, 0, 0, 0, 1], 128u32),
        ([0x2001, 1, 0, 0, 0, 0, 0, 2], 128),
        ([0x2001, 3, 0, 0, 0, 0, 0, 0], 32),
        ([0x2001, 4, 0x112, 0, 0, 0, 0, 0], 48),
        ([0x2001, 0x20, 0, 0, 0, 0, 0, 0], 28),
        ([0x2001, 0x30, 0, 0, 0, 0, 0, 0], 28),
    ];
    private.iter().any(|(n, p)| in_net(*n, *p)) && except.iter().all(|(n, p)| !in_net(*n, *p))
}
