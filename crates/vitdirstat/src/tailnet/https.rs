//! A small HTTPS client for GitHub's release list and downloads. GitHub
//! sends a release file from another host, so it follows redirects, but only
//! to GitHub's own hosts.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::ServerName;
use rustls::{CertificateError, ClientConfig, ClientConnection, RootCertStore, StreamOwned};

const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_REDIRECTS: usize = 4;
const MAX_HEAD: u64 = 64 << 10;
const CHUNK: usize = 32 << 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// No answer, a cut connection, or a status other than 200.
    NoAnswer,
    /// The certificate isn't valid at the Vita's date.
    Clock,
    /// More bytes than the caller expects.
    TooBig,
    /// The card didn't take the bytes.
    Card,
    Cancelled,
}

/// Where the bytes of a `GET` go. The trait lets the tests stand in for GitHub.
pub trait Fetch {
    /// Sends the body of `url` to `sink`, at most `max` bytes. `sink`
    /// returns an error to stop.
    fn get(&self, url: &str, max: u64, sink: &mut dyn FnMut(&[u8]) -> Result<(), FetchError>) -> Result<(), FetchError>;
}

pub fn get_bytes(fetch: &dyn Fetch, url: &str, max: u64) -> Result<Vec<u8>, FetchError> {
    let mut out = Vec::new();
    fetch.get(url, max, &mut |b| {
        out.extend_from_slice(b);
        Ok(())
    })?;
    Ok(out)
}

pub struct Github {
    config: Arc<ClientConfig>,
}

impl Github {
    pub fn new() -> Github {
        let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        // deprecated for its missing post-quantum exchange, which the Vita's ring has no code for
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring supports TLS 1.2 and 1.3")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Github { config: Arc::new(config) }
    }

    fn connect(&self, host: &str) -> Result<StreamOwned<ClientConnection, TcpStream>, FetchError> {
        let no_answer = |_| FetchError::NoAnswer;
        // the Vita has no IPv6, so only the IPv4 addresses are worth a try
        let addrs = (host, 443).to_socket_addrs().map_err(no_answer)?.filter(|a| a.is_ipv4());
        let sock = addrs.into_iter().find_map(|a| TcpStream::connect_timeout(&a, TIMEOUT).ok()).ok_or(FetchError::NoAnswer)?;
        sock.set_read_timeout(Some(TIMEOUT)).map_err(no_answer)?;
        sock.set_write_timeout(Some(TIMEOUT)).map_err(no_answer)?;
        let name = ServerName::try_from(host.to_string()).map_err(|_| FetchError::NoAnswer)?;
        let conn = ClientConnection::new(Arc::clone(&self.config), name).map_err(|_| FetchError::NoAnswer)?;
        Ok(StreamOwned::new(conn, sock))
    }
}

impl Fetch for Github {
    fn get(&self, url: &str, max: u64, sink: &mut dyn FnMut(&[u8]) -> Result<(), FetchError>) -> Result<(), FetchError> {
        let mut url = url.to_string();
        for _ in 0..=MAX_REDIRECTS {
            let (host, path) = split(&url).ok_or(FetchError::NoAnswer)?;
            let mut stream = self.connect(host)?;
            let request = format!(
                "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: VitDirStat/{}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
                env!("CARGO_PKG_VERSION")
            );
            stream.write_all(request.as_bytes()).map_err(|e| io_error(&e))?;
            let mut reader = BufReader::with_capacity(CHUNK, stream);
            match answer(&mut reader, max, sink)? {
                Some(next) => url = next,
                None => return Ok(()),
            }
        }
        Err(FetchError::NoAnswer)
    }
}

/// The host and path of an https URL on one of GitHub's hosts.
fn split(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    let is_github = matches!(host, "github.com" | "api.github.com") || host.ends_with(".githubusercontent.com");
    let is_clean = url.bytes().all(|b| b.is_ascii_graphic());
    (is_github && is_clean).then_some((host, path))
}

fn io_error(e: &io::Error) -> FetchError {
    let tls = e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>());
    match tls {
        Some(rustls::Error::InvalidCertificate(
            CertificateError::Expired
            | CertificateError::ExpiredContext { .. }
            | CertificateError::NotValidYet
            | CertificateError::NotValidYetContext { .. },
        )) => FetchError::Clock,
        _ => FetchError::NoAnswer,
    }
}

/// How long the body is.
enum Length {
    Known(u64),
    Chunked,
    UntilClose,
}

/// Reads one answer. Returns where a redirect points, or `None` once the
/// whole body went to `sink`.
fn answer(r: &mut impl BufRead, max: u64, sink: &mut dyn FnMut(&[u8]) -> Result<(), FetchError>) -> Result<Option<String>, FetchError> {
    let mut head = r.by_ref().take(MAX_HEAD);
    let status = line(&mut head)?;
    let status: u16 = status.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or(FetchError::NoAnswer)?;
    let (mut length, mut location) = (Length::UntilClose, None);
    loop {
        let header = line(&mut head)?;
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else { continue };
        match (name.to_ascii_lowercase().as_str(), value.trim()) {
            ("content-length", v) if !matches!(length, Length::Chunked) => {
                length = Length::Known(v.parse().map_err(|_| FetchError::NoAnswer)?);
            }
            ("transfer-encoding", v) if v.eq_ignore_ascii_case("chunked") => length = Length::Chunked,
            ("location", v) => location = Some(v.to_string()),
            _ => {}
        }
    }
    match status {
        200 => {}
        301 | 302 | 303 | 307 | 308 => return location.map(Some).ok_or(FetchError::NoAnswer),
        _ => return Err(FetchError::NoAnswer),
    }
    let mut left = max;
    match length {
        Length::Known(n) if n > max => Err(FetchError::TooBig),
        Length::Known(n) => pass(r, n, &mut left, sink, true),
        Length::UntilClose => pass(r, u64::MAX, &mut left, sink, false),
        Length::Chunked => loop {
            let size = line(&mut r.by_ref().take(MAX_HEAD))?;
            let size = u64::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16).map_err(|_| FetchError::NoAnswer)?;
            if size == 0 {
                break Ok(());
            }
            pass(r, size, &mut left, sink, true)?;
            line(&mut r.by_ref().take(MAX_HEAD))?;
        },
    }?;
    Ok(None)
}

/// Passes `n` bytes on, or all until the end when `is_exact` is false.
fn pass(
    r: &mut impl BufRead,
    n: u64,
    left: &mut u64,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), FetchError>,
    is_exact: bool,
) -> Result<(), FetchError> {
    let mut n = n;
    while n > 0 {
        let buf = match r.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_error(&e)),
        };
        if buf.is_empty() {
            return if is_exact { Err(FetchError::NoAnswer) } else { Ok(()) };
        }
        let take = (buf.len() as u64).min(n) as usize;
        *left = left.checked_sub(take as u64).ok_or(FetchError::TooBig)?;
        sink(&buf[..take])?;
        r.consume(take);
        n -= take as u64;
    }
    Ok(())
}

fn line(r: &mut impl BufRead) -> Result<String, FetchError> {
    let mut s = String::new();
    r.read_line(&mut s).map_err(|e| io_error(&e))?;
    match s.strip_suffix('\n') {
        Some(l) => Ok(l.trim_end_matches('\r').to_string()),
        None => Err(FetchError::NoAnswer),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(raw: &str, max: u64) -> Result<(Option<String>, String), FetchError> {
        let mut out = Vec::new();
        let next = answer(&mut raw.as_bytes(), max, &mut |b| {
            out.extend_from_slice(b);
            Ok(())
        })?;
        Ok((next, String::from_utf8(out).unwrap()))
    }

    #[test]
    fn bodies_with_a_length_chunks_or_neither() {
        assert_eq!(read("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello", 99), Ok((None, "hello".into())));
        let chunked = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nhel\r\n2;x=y\r\nlo\r\n0\r\n\r\n";
        assert_eq!(read(chunked, 99), Ok((None, "hello".into())));
        assert_eq!(read("HTTP/1.1 200 OK\r\n\r\nhello", 99), Ok((None, "hello".into())));
    }

    #[test]
    fn a_cut_or_oversized_body_is_an_error() {
        assert_eq!(read("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello", 99), Err(FetchError::NoAnswer));
        assert_eq!(read("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello", 4), Err(FetchError::TooBig));
        assert_eq!(read("HTTP/1.1 200 OK\r\n\r\nhello", 4), Err(FetchError::TooBig));
        assert_eq!(read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel", 99), Err(FetchError::NoAnswer));
    }

    #[test]
    fn refusals_and_redirects() {
        for status in [403, 404, 429, 500] {
            assert_eq!(read(&format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\n\r\n"), 9), Err(FetchError::NoAnswer));
        }
        let moved = "HTTP/1.1 302 Found\r\nLocation: https://github.com/x\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(read(moved, 9).unwrap().0.as_deref(), Some("https://github.com/x"));
    }

    #[test]
    fn only_githubs_hosts_over_https() {
        assert_eq!(split("https://api.github.com/repos?x=1"), Some(("api.github.com", "/repos?x=1")));
        assert!(split("https://release-assets.githubusercontent.com/a").is_some());
        for bad in ["http://github.com/a", "https://github.com.evil.example/a", "https://evilgithubusercontent.com/a", "https://github.com", "https://github.com/a\r\nX: y"] {
            assert_eq!(split(bad), None, "{bad}");
        }
    }

    /// Talks to GitHub, so it runs only by name.
    #[test]
    #[ignore]
    fn reads_a_real_release_list_and_follows_a_real_redirect() {
        let g = Github::new();
        let list = get_bytes(&g, "https://api.github.com/repos/cli/cli/releases?per_page=1", 1 << 20).unwrap();
        assert!(serde_json::from_slice::<serde_json::Value>(&list).unwrap().is_array());
        let sums = get_bytes(&g, "https://github.com/cli/cli/releases/download/v2.40.0/gh_2.40.0_checksums.txt", 1 << 20).unwrap();
        assert!(String::from_utf8(sums).unwrap().contains("gh_2.40.0_"));
    }
}
