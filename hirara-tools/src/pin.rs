//! HTTP fetch that dials the already-validated address and re-checks every redirect.
use crate::ssrf::{public_http_url, validated_ip};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::Duration;

pub fn fetch_text(url: &str) -> Result<(String, IpAddr), String> {
    let mut current = url.to_string();
    let mut pinned = None;
    for _ in 0..4 {
        if !public_http_url(&current) {
            return Err("url is not a public http(s) address".into());
        }
        if !current.starts_with("http://") {
            return Err("pinned fetch in this tool is http; https stays on web_fetch".into());
        }
        let (host, port, path) = split_http(&current)?;
        let ip = validated_ip(host)?;
        pinned = Some(ip);
        let (status, location, body) = http_exchange(ip, host, port, &path)?;
        if (300..400).contains(&status) {
            let Some(location) = location else {
                return Err("redirect with no location".into());
            };
            current = join_url(&current, &location);
            continue;
        }
        if status >= 400 {
            return Err(format!("HTTP {status}"));
        }
        return Ok((body, ip));
    }
    let _ = pinned;
    Err("too many redirects".into())
}

pub(crate) fn http_exchange(
    ip: IpAddr,
    host: &str,
    port: u16,
    path: &str,
) -> Result<(u16, Option<String>, String), String> {
    let mut stream =
        TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_millis(800))
            .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_millis(800)))
        .map_err(|e| e.to_string())?;
    let request = format!(
        "GET {path} HTTP/1.0\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: hirara-pin\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_ref(), ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let location = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("location") {
            Some(value.trim().to_string())
        } else {
            None
        }
    });
    Ok((status, location, body.to_string()))
}

fn split_http(url: &str) -> Result<(&str, u16, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or("only http is pinned here")?;
    let (hostport, path) = rest.split_once('/').unwrap_or((rest, ""));
    let hostport = hostport.rsplit('@').next().unwrap_or(hostport);
    let (host, port) = if let Some(inner) = hostport.strip_prefix('[') {
        let (host, tail) = inner.split_once(']').unwrap_or((inner, ""));
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(80);
        (host, port)
    } else if let Some((host, port)) = hostport.rsplit_once(':')
        && port.chars().all(|c| c.is_ascii_digit())
    {
        (host, port.parse().unwrap_or(80))
    } else {
        (hostport, 80)
    };
    Ok((host, port, format!("/{path}")))
}

fn join_url(current: &str, location: &str) -> String {
    if location.starts_with("http://") || location.starts_with("https://") {
        return location.to_string();
    }
    let base = current.split(['?', '#']).next().unwrap_or(current);
    if location.starts_with('/') {
        let scheme_host = base.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
        return format!("{scheme_host}{location}");
    }
    let prefix = base.rsplit_once('/').map(|(p, _)| p).unwrap_or(base);
    format!("{prefix}/{location}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn dials_the_given_ip_and_a_private_redirect_is_refused() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            let Ok((mut sock, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 512];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(
                b"HTTP/1.0 302 Found\r\nLocation: http://evil.example/secret\r\nContent-Length: 0\r\n\r\n",
            );
        });
        let (status, location, _) =
            http_exchange(IpAddr::from([127, 0, 0, 1]), "example.test", port, "/").unwrap();
        assert_eq!(status, 302);
        crate::ssrf::set_host_fixture("evil.example", &[IpAddr::from([10, 1, 1, 1])]);
        let next = join_url("http://example.test/", location.unwrap().as_str());
        assert!(fetch_text(&next).is_err());
        assert!(fetch_text("http://127.0.0.1/").is_err());
    }
}
