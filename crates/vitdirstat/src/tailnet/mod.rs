//! Tailvita MCP: its releases, its start and its local API, as tailvita-mcp's
//! `tailnet/API.md` describes them. The API is HTTP on `127.0.0.1:41112`
//! with a bearer token from a file the service writes at every start.
//!
//! The app never reads the service's own config, which can hold an auth key.

pub mod flow;
pub mod https;
pub mod release;
pub mod start;

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

use serde_json::Value;

use crate::ftp::Server;

pub const API: SocketAddr = SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), 41112);
pub const TOKEN_PATH: &str = "ux0:data/tailscale-vita-api/token";
/// Tailvita MCP's app, and the service in the same package.
pub const APP_ID: &str = "TVIT00013";
pub const SERVICE_ID: &str = "TVIT00014";
pub const APP_DIR: &str = "ux0:app/TVIT00013";
/// Where the service keeps its files.
pub const SERVICE_DIR: &str = "ux0:data/tailnet-listener";
/// VitDirStat, as the service counts its users.
const OWN_ID: &str = "VDST00001";
/// Where the forwarded port is kept while a session runs, so the next
/// launch can take back a forward that a quit from the home screen left.
pub const SAVED_FORWARD: &str = "ux0:data/VitDirStat/tailnet-forward";
/// Loopback connects at once or not at all.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(400);
const READ_TIMEOUT: Duration = Duration::from_secs(2);
/// The daemon answers a POST once the port is bound, waiting up to 3 s for
/// the bind (API.md, "Answer time").
const POST_TIMEOUT: Duration = Duration::from_secs(4);
/// Signing out waits for Tailscale to confirm it.
const LOGOUT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No token file, a refused connection or a 401: the daemon is off,
    /// restarting, or a build without the API.
    NotRunning,
    /// The daemon answered with this status.
    Status(u16),
}

/// The tailnet as `GET /node` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub up: bool,
    pub ip: Option<Ipv4Addr>,
    pub name: Option<String>,
}

impl Node {
    /// What a peer connects to: the MagicDNS name when there is one.
    pub fn host(&self) -> Option<String> {
        self.name.clone().or_else(|| self.ip.map(|ip| ip.to_string()))
    }
}

/// `tailnet.state` in `GET /state`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    SignedOut { expired: bool },
    /// The link shows as a QR code; `None` until Tailscale sends it.
    SigningIn { url: Option<String> },
    Connecting,
    Up,
    Offline,
    Error(String),
}

/// `GET /state`, as far as the app uses it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub link: Link,
    pub name: Option<String>,
    pub companion_running: bool,
    pub shared: bool,
    pub setup: Setup,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setup {
    /// `none`, `installing`, `ready`, `restarting` or `done`.
    pub step: String,
    pub url: Option<String>,
    pub files_missing: bool,
    pub config_missing: bool,
    pub install: Option<Install>,
}

/// `setup.install`: the VitaCompanion install the service runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Install {
    pub version: String,
    /// `running`, `ready`, `done` or `failed`.
    pub state: String,
    pub steps: Vec<InstallStep>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallStep {
    /// `download`, `copy`, `config` or `restart`.
    pub id: String,
    /// `waiting`, `running`, `done` or `failed`.
    pub state: String,
    /// What the running step is doing now.
    pub detail: Option<String>,
    pub error: Option<String>,
}

impl Setup {
    fn parse(v: &Value) -> Setup {
        Setup {
            step: v["step"].as_str().unwrap_or("none").to_string(),
            url: text(&v["url"]),
            files_missing: v["files"] == "missing",
            config_missing: v["config"] == "missing",
            install: Install::parse(&v["install"]),
        }
    }
}

impl Install {
    fn parse(v: &Value) -> Option<Install> {
        let steps = v["steps"].as_array()?;
        Some(Install {
            version: text(&v["version"]).unwrap_or_default(),
            state: text(&v["state"])?,
            steps: steps
                .iter()
                .filter_map(|s| Some(InstallStep { id: text(&s["id"])?, state: text(&s["state"])?, detail: text(&s["detail"]), error: text(&s["error"]) }))
                .collect(),
        })
    }

    /// Steps 1 to 3 done, waiting for the restart, as a launch after "Later"
    /// finds it once the service has forgotten the run.
    pub fn ready(version: &str) -> Install {
        let step = |id: &str, state: &str| InstallStep { id: id.into(), state: state.into(), detail: None, error: None };
        let steps = vec![step("download", "done"), step("copy", "done"), step("config", "done"), step("restart", "waiting")];
        Install { version: version.into(), state: "ready".into(), steps }
    }
}

impl State {
    fn parse(body: &str) -> Option<State> {
        let v: Value = serde_json::from_str(body).ok()?;
        let t = &v["tailnet"];
        let link = match t["state"].as_str()? {
            "signed_out" => Link::SignedOut { expired: t["expired"] == true },
            "signing_in" => Link::SigningIn { url: text(&t["login_url"]) },
            "connecting" => Link::Connecting,
            "up" => Link::Up,
            "offline" => Link::Offline,
            _ => Link::Error(text(&t["error"]).unwrap_or_default()),
        };
        Some(State {
            link,
            name: text(&t["name"]),
            companion_running: v["companion"]["running"] == true,
            shared: v["companion"]["shared"] == true,
            setup: Setup::parse(&v["setup"]),
        })
    }
}

fn text(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// The firmware versions Tailvita MCP's SceShell module knows.
const FIRMWARE: [u32; 4] = [0x0360, 0x0365, 0x0367, 0x0368];

/// Tailvita MCP as the app last saw it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The Vita's real firmware, as `0x0365` for 3.65.
    pub firmware: u32,
    pub installed: Option<release::Installed>,
    /// `None` while the service isn't running.
    pub link: Option<Link>,
    pub name: Option<String>,
    /// `None` until the service has run since VitDirStat saw it.
    pub signed_in: Option<bool>,
    pub shared: bool,
    pub companion_running: bool,
}

impl Seen {
    pub fn is_supported(&self) -> bool {
        FIRMWARE.contains(&self.firmware)
    }

    pub fn firmware_name(&self) -> String {
        format!("{:x}.{:02x}", self.firmware >> 8, self.firmware & 0xff)
    }

    pub fn is_up(&self) -> bool {
        self.link == Some(Link::Up)
    }

    pub fn is_too_new(&self) -> bool {
        self.installed.as_ref().is_some_and(release::Installed::is_too_new)
    }

    /// Takes in what the service says, or that it isn't running.
    pub fn read(&mut self, client: &Client) {
        let state = match client.state() {
            // a build from before API 2 only says whether the tailnet is up
            Err(Error::Status(404)) => client.node().map(|n| State {
                link: if n.up { Link::Up } else { Link::Offline },
                name: n.name,
                companion_running: self.companion_running,
                shared: self.shared,
                setup: Setup::default(),
            }),
            state => state,
        };
        let Ok(state) = state else {
            (self.link, self.name) = (None, None);
            return;
        };
        match state.link {
            Link::Up => self.signed_in = Some(true),
            Link::SignedOut { .. } | Link::SigningIn { .. } => self.signed_in = Some(false),
            _ => {}
        }
        (self.link, self.name) = (Some(state.link), state.name);
        (self.shared, self.companion_running) = (state.shared, state.companion_running);
    }

    /// For the trace line, which never names the sign-in link.
    pub fn trace(&self) -> &'static str {
        match (&self.installed, &self.link) {
            (None, _) => "absent",
            (_, None) => "NotRunning",
            (_, Some(Link::Up)) => "Up",
            (_, Some(Link::Offline)) => "Offline",
            (_, Some(Link::Connecting)) => "Connecting",
            (_, Some(Link::SignedOut { .. })) => "SignedOut",
            (_, Some(Link::SigningIn { .. })) => "SigningIn",
            (_, Some(Link::Error(_))) => "Error",
        }
    }
}

/// Asks the service to end. Builds from before API 2 only watch two files.
pub fn ask_to_stop(client: &Client, dir: &str) {
    if client.stop().is_err() {
        let _ = std::fs::remove_file(format!("{dir}/keepalive"));
        let _ = std::fs::write(format!("{dir}/stop"), b"");
    }
}

/// Whether VitaCompanion's command port answers, for when the service isn't
/// there to ask.
pub fn is_companion_running() -> bool {
    let addr = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 1338);
    let Ok(mut sock) = TcpStream::connect_timeout(&addr, READ_TIMEOUT) else { return false };
    let _ = sock.set_read_timeout(Some(READ_TIMEOUT));
    sock.write_all(b"version\n").is_ok() && sock.read(&mut [0; 64]).is_ok_and(|n| n > 0)
}

/// What `POST /forward` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Added {
    Listening,
    /// Added, but the tailnet isn't up yet.
    Pending,
}

#[derive(Clone)]
pub struct Client {
    pub addr: SocketAddr,
    pub token_path: String,
}

impl Default for Client {
    fn default() -> Client {
        Client { addr: API, token_path: TOKEN_PATH.into() }
    }
}

impl Client {
    /// Reads the token again for every request: it changes whenever the
    /// daemon restarts.
    fn token(&self) -> Result<String, Error> {
        let t = std::fs::read_to_string(&self.token_path).map_err(|_| Error::NotRunning)?;
        let t = t.trim();
        if t.is_empty() { Err(Error::NotRunning) } else { Ok(t.to_string()) }
    }

    fn request(&self, method: &str, path: &str, body: &str) -> Result<(u16, String), Error> {
        let token = self.token()?;
        let send = || -> io::Result<(u16, String)> {
            let read = match (method, path) {
                ("POST", "/logout") => LOGOUT_TIMEOUT,
                ("GET", _) => READ_TIMEOUT,
                _ => POST_TIMEOUT,
            };
            let mut s = TcpStream::connect_timeout(&self.addr, CONNECT_TIMEOUT)?;
            s.set_read_timeout(Some(read))?;
            s.set_write_timeout(Some(READ_TIMEOUT))?;
            let req = format!(
                "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            s.write_all(req.as_bytes())?;
            let mut reply = Vec::new();
            s.read_to_end(&mut reply)?;
            let reply = String::from_utf8_lossy(&reply);
            let status = reply.split(' ').nth(1).and_then(|c| c.parse().ok()).ok_or(io::ErrorKind::InvalidData)?;
            let body = reply.split_once("\r\n\r\n").map_or("", |(_, b)| b).to_string();
            Ok((status, body))
        };
        match send() {
            Ok((401, _)) | Err(_) => Err(Error::NotRunning),
            Ok(r) => Ok(r),
        }
    }

    pub fn node(&self) -> Result<Node, Error> {
        match self.request("GET", "/node", "")? {
            (200, body) => Ok(Node {
                up: field(&body, "tailnet").as_deref() == Some("up"),
                ip: field(&body, "ip").and_then(|ip| ip.parse().ok()),
                name: field(&body, "name").filter(|n| !n.is_empty()),
            }),
            (status, _) => Err(Error::Status(status)),
        }
    }

    /// `Status(404)` means a build from before API version 2.
    pub fn state(&self) -> Result<State, Error> {
        match self.request("GET", "/state", "")? {
            (200, body) => State::parse(&body).ok_or(Error::Status(500)),
            (status, _) => Err(Error::Status(status)),
        }
    }

    fn ask(&self, method: &str, path: &str, body: &str) -> Result<String, Error> {
        match self.request(method, path, body)? {
            (200..=299, body) => Ok(body),
            (status, _) => Err(Error::Status(status)),
        }
    }

    pub fn login(&self) -> Result<(), Error> {
        self.ask("POST", "/login", "").map(drop)
    }

    pub fn cancel_login(&self) -> Result<(), Error> {
        self.ask("DELETE", "/login", "").map(drop)
    }

    pub fn logout(&self) -> Result<(), Error> {
        self.ask("POST", "/logout", "").map(drop)
    }

    pub fn share(&self, on: bool) -> Result<(), Error> {
        self.ask("PUT", "/companion", &format!("{{\"shared\":{on}}}")).map(drop)
    }

    /// Starts the VitaCompanion install, or finds it running or done.
    pub fn install_companion(&self) -> Result<Setup, Error> {
        let body = self.ask("POST", "/setup/install", "")?;
        serde_json::from_str(&body).map(|v| Setup::parse(&v)).map_err(|_| Error::Status(500))
    }

    /// Serves the "Connect a computer" page and returns its address.
    pub fn begin_setup(&self) -> Result<Setup, Error> {
        let body = self.ask("POST", "/setup", "")?;
        serde_json::from_str(&body).map(|v| Setup::parse(&v)).map_err(|_| Error::Status(500))
    }

    pub fn end_setup(&self) -> Result<(), Error> {
        self.ask("DELETE", "/setup", "").map(drop)
    }

    /// Notes the restart on the card. A 409 means a check says something is
    /// missing, which `GET /state` names.
    pub fn note_restart(&self) -> Result<(), Error> {
        self.ask("POST", "/setup/restart", "").map(drop)
    }

    /// Keeps the service running while a screen of this app needs it.
    pub fn hold(&self) -> Result<(), Error> {
        self.ask("POST", "/app", &format!("{{\"app\":\"{OWN_ID}\"}}")).map(drop)
    }

    pub fn let_go(&self) -> Result<(), Error> {
        self.ask("DELETE", &format!("/app?app={OWN_ID}"), "").map(drop)
    }

    pub fn stop(&self) -> Result<(), Error> {
        self.ask("POST", "/stop", "").map(drop)
    }

    pub fn add(&self, port: u16) -> Result<Added, Error> {
        match self.request("POST", "/forward", &format!("{{\"port\":{port},\"kind\":\"ftp\",\"app\":\"{OWN_ID}\"}}"))? {
            (200 | 201, _) => Ok(Added::Listening),
            (202, _) => Ok(Added::Pending),
            (status, _) => Err(Error::Status(status)),
        }
    }

    pub fn remove(&self, port: u16) -> Result<(), Error> {
        match self.request("DELETE", &format!("/forward?port={port}"), "")? {
            (200 | 404, _) => Ok(()),
            (status, _) => Err(Error::Status(status)),
        }
    }

    /// Whether the daemon has a working forward for `port`: listed as
    /// `listening` or `pending`. A `failed` one carries nothing.
    pub fn has(&self, port: u16) -> Result<bool, Error> {
        match self.request("GET", "/forward", "")? {
            (200, body) => Ok(forward_state(&body, port).is_some_and(|s| s == "listening" || s == "pending")),
            (status, _) => Err(Error::Status(status)),
        }
    }
}

/// The string value of `"key"` in a flat JSON object; `None` for `null`
/// or a missing key. The daemon's values hold no escapes.
fn field(body: &str, key: &str) -> Option<String> {
    let at = body.find(&format!("\"{key}\""))?;
    let rest = body[at + key.len() + 2..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

/// The `state` of the forward for `port` in a `GET /forward` answer.
fn forward_state(body: &str, port: u16) -> Option<String> {
    body.split('{')
        .find(|obj| numbers(obj, "port").first() == Some(&(port as u64)))
        .and_then(|obj| field(obj, "state"))
}

/// Every number after `"key":` in `body`.
fn numbers(body: &str, key: &str) -> Vec<u64> {
    let pat = format!("\"{key}\"");
    body.match_indices(&pat)
        .filter_map(|(i, _)| {
            let rest = body[i + pat.len()..].trim_start().strip_prefix(':')?.trim_start();
            let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            rest[..end].parse().ok()
        })
        .collect()
}

/// Why Tailnet mode can't start, as the dialog says it.
pub fn failure(e: &Error) -> &'static str {
    match e {
        Error::NotRunning => "Tailvita MCP isn't running",
        Error::Status(400) => "This port can't go over Tailnet",
        Error::Status(409) => "Tailnet has no free forward",
        Error::Status(_) => "Tailnet couldn't open the port",
    }
}

/// Starts FTP over Tailnet: checks the tailnet is up, starts the server
/// with `start`, and asks the daemon to forward its port. Returns the
/// server and the tailnet's state, which has an address, or the dialog's
/// reason.
pub fn open(client: &Client, port: u16, start: impl FnOnce() -> io::Result<Server>) -> Result<(Server, Node), String> {
    let node = client.node().map_err(|e| failure(&e).to_string())?;
    if !node.up || node.host().is_none() {
        return Err("Tailnet offline".into());
    }
    let server = start().map_err(|_| format!("Port {port} is busy"))?;
    match client.add(port) {
        Ok(Added::Listening) => Ok((server, node)),
        // The tailnet went down since /node answered; a pending forward
        // would open later with nobody watching, so take it back.
        Ok(Added::Pending) => {
            let _ = client.remove(port);
            server.stop_in_background();
            Err("Tailnet offline".into())
        }
        Err(e) => {
            // After a timeout or a broken connection the forward may exist
            // anyway and hold one of the daemon's two places.
            if !matches!(e, Error::Status(400 | 409)) {
                let _ = client.remove(port);
            }
            server.stop_in_background();
            Err(failure(&e).to_string())
        }
    }
}

/// Puts the forward back if the daemon lost it, as it does when it
/// restarts, or holds it as failed. Returns whether it's there now.
/// `wanted` is asked again after an add: if the session stopped meanwhile,
/// its DELETE may have come first, so the forward this added goes again.
pub fn keep(client: &Client, port: u16, wanted: impl Fn() -> bool) -> bool {
    if client.has(port) == Ok(true) {
        return true;
    }
    let added = client.add(port).is_ok();
    if !wanted() {
        let _ = client.remove(port);
        return false;
    }
    added
}

/// Notes `port` as forwarded, for [`clear_saved`] after a quit the app
/// didn't see.
pub fn save(path: &str, port: u16) {
    let _ = std::fs::write(path, port.to_string());
}

/// Takes back a forward a previous run left, as noted at `path`, then
/// forgets it. Leaves the note when the daemon can't be asked yet.
pub fn clear_saved(client: &Client, path: &str) {
    let Some(port) = std::fs::read_to_string(path).ok().and_then(|t| t.trim().parse::<u16>().ok()) else {
        let _ = std::fs::remove_file(path);
        return;
    };
    match client.remove(port) {
        Ok(()) => {
            let _ = std::fs::remove_file(path);
        }
        // The daemon restarted since, which dropped the forward already.
        Err(Error::NotRunning) if std::fs::metadata(&client.token_path).is_ok() => {
            let _ = std::fs::remove_file(path);
        }
        Err(_) => {}
    }
}

#[cfg(test)]
pub(crate) mod mock {
    //! A stand-in for the daemon's API on a host loopback port, with
    //! made-up values.

    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[derive(Default)]
    pub struct State {
        pub up: bool,
        pub forwards: Vec<u16>,
        /// Answer every request with this status instead.
        pub status: Option<u16>,
        /// Answer POSTs only with this status, after adding the forward.
        pub post_status: Option<u16>,
        /// How long a POST takes, as a bind does.
        pub post_delay: Option<std::time::Duration>,
        /// Forwards listed as failed.
        pub failed: Vec<u16>,
        pub requests: Vec<String>,
        pub bodies: Vec<String>,
        /// What `GET /state` answers; `None` is a build from before API 2.
        pub v2: Option<V2>,
    }

    /// The parts of API version 2 the mock acts out.
    #[derive(Clone, Default)]
    pub struct V2 {
        pub link: &'static str,
        /// Reads of `/state` until a sign-in or a connection is done.
        pub polls: u32,
        pub url: Option<&'static str>,
        pub companion: bool,
        pub shared: bool,
        pub step: &'static str,
        pub files_missing: bool,
        pub users: Vec<String>,
        pub stopped: bool,
        /// Steps of the VitaCompanion install done so far, while one runs.
        pub installed: Option<usize>,
        /// The install step that fails, with its reason.
        pub install_fails: Option<(usize, &'static str)>,
    }

    pub struct Mock {
        pub client: super::Client,
        pub state: Arc<Mutex<State>>,
        pub dir: std::path::PathBuf,
    }

    impl Mock {
        pub fn start(token: Option<&str>) -> Mock {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let dir = std::env::temp_dir().join(format!("vdst-tailnet-{}-{}", std::process::id(), addr.port()));
            std::fs::create_dir_all(&dir).unwrap();
            // The app reads `token`; the mock checks against `daemon-token`,
            // so a test can leave the app with a stale one.
            let token_path = dir.join("token");
            let daemon_token = dir.join("daemon-token");
            if let Some(t) = token {
                std::fs::write(&token_path, t).unwrap();
                std::fs::write(&daemon_token, t).unwrap();
            }
            let state = Arc::new(Mutex::new(State { up: true, ..State::default() }));
            let (st, tp) = (Arc::clone(&state), daemon_token);
            thread::spawn(move || {
                for conn in listener.incoming() {
                    let Ok(mut conn) = conn else { continue };
                    let mut r = BufReader::new(conn.try_clone().unwrap());
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    let mut auth = String::new();
                    let mut len = 0;
                    loop {
                        let mut h = String::new();
                        r.read_line(&mut h).unwrap();
                        if h == "\r\n" || h.is_empty() {
                            break;
                        }
                        let lower = h.to_ascii_lowercase();
                        if lower.starts_with("authorization:") {
                            auth = h["authorization:".len()..].trim().to_string();
                        }
                        if lower.starts_with("content-length:") {
                            len = h["content-length:".len()..].trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; len];
                    r.read_exact(&mut body).unwrap();
                    let token = std::fs::read_to_string(&tp).unwrap_or_default();
                    let (status, out) = answer(&st, line.trim(), &auth, &token, &String::from_utf8_lossy(&body));
                    // a stopped service is gone with its token
                    if st.lock().unwrap().v2.as_mut().is_some_and(|v| std::mem::take(&mut v.stopped)) {
                        let _ = std::fs::remove_file(tp.with_file_name("token"));
                    }
                    let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{out}");
                }
            });
            Mock { client: super::Client { addr, token_path: token_path.to_string_lossy().into_owned() }, state, dir }
        }
    }

    fn answer(st: &Mutex<State>, line: &str, auth: &str, token: &str, body: &str) -> (u16, String) {
        let mut s = st.lock().unwrap();
        s.requests.push(line.to_string());
        s.bodies.push(body.to_string());
        if auth != format!("Bearer {token}") || token.is_empty() {
            return (401, "{\"error\":\"unauthorized\"}".into());
        }
        if let Some(status) = s.status {
            return (status, "{}".into());
        }
        let mut parts = line.split(' ');
        let (method, path) = (parts.next().unwrap(), parts.next().unwrap());
        if let Some(reply) = s.v2.as_mut().and_then(|v| answer_v2(v, method, path, body)) {
            return reply;
        }
        match (method, path) {
            ("GET", "/node") if s.up => (200, "{\"tailnet\":\"up\",\"ip\":\"100.64.0.7\",\"name\":\"vita.example.ts.net\"}".into()),
            ("GET", "/node") => (200, "{\"tailnet\":\"down\",\"ip\":null,\"name\":null}".into()),
            (_, "/node") => (405, "{}".into()),
            ("POST", "/forward") => {
                let port: u16 = super::numbers(body, "port")[0] as u16;
                if let Some(d) = s.post_delay {
                    drop(s);
                    std::thread::sleep(d);
                    s = st.lock().unwrap();
                }
                if port < 1024 {
                    return (400, "{}".into());
                }
                s.failed.retain(|&p| p != port);
                if s.forwards.contains(&port) {
                    return (200, "{}".into());
                }
                s.forwards.push(port);
                if let Some(status) = s.post_status {
                    return (status, "{}".into());
                }
                if s.up { (201, "{}".into()) } else { (202, "{}".into()) }
            }
            ("DELETE", path) => {
                let port: u16 = path.rsplit('=').next().unwrap().parse().unwrap();
                let had = s.forwards.contains(&port);
                s.forwards.retain(|&p| p != port);
                if had { (200, "{}".into()) } else { (404, "{}".into()) }
            }
            ("GET", "/forward") => {
                let list: Vec<String> = s
                    .forwards
                    .iter()
                    .map(|p| {
                        let state = if s.failed.contains(p) { "failed" } else { "listening" };
                        format!("{{\"port\":{p},\"kind\":\"ftp\",\"state\":\"{state}\"}}")
                    })
                    .collect();
                (200, format!("{{\"forwards\":[{}]}}", list.join(",")))
            }
            _ => (404, "{}".into()),
        }
    }

    fn answer_v2(v: &mut V2, method: &str, path: &str, body: &str) -> Option<(u16, String)> {
        let setup = |v: &V2| {
            let url = if v.step == "page" || v.step == "done" { "\"http://192.168.1.5:8080\"" } else { "null" };
            let files = if v.files_missing { "missing" } else { "ok" };
            let install = v.installed.map_or("null".to_string(), |n| {
                let failed = v.install_fails.filter(|(at, _)| *at == n);
                let steps: Vec<String> = ["download", "copy", "config", "restart"]
                    .iter()
                    .enumerate()
                    .map(|(i, id)| {
                        let (state, detail, error) = match failed {
                            Some((at, why)) if i == at => ("failed", "null".into(), format!("\"{why}\"")),
                            _ if i < n => ("done", "null".into(), "null".into()),
                            _ if i == n && n < 3 => ("running", format!("\"Working on {id}\""), "null".into()),
                            _ => ("waiting", "null".into(), "null".into()),
                        };
                        format!("{{\"id\":\"{id}\",\"state\":\"{state}\",\"detail\":{detail},\"error\":{error}}}")
                    })
                    .collect();
                let state = if failed.is_some() { "failed" } else if n >= 3 { "ready" } else { "running" };
                format!("{{\"version\":\"1.08\",\"state\":\"{state}\",\"steps\":[{}]}}", steps.join(","))
            });
            format!("{{\"step\":\"{}\",\"url\":{url},\"files\":\"{files}\",\"config\":\"ok\",\"install\":{install}}}", v.step)
        };
        Some(match (method, path) {
            ("GET", "/state") => {
                let is_waiting = v.link == "connecting" || (v.link == "signing_in" && v.url.is_some());
                let shown = v.link;
                if is_waiting {
                    if v.polls == 0 {
                        v.link = "up";
                    }
                    v.polls = v.polls.saturating_sub(1);
                }
                // one install step a read, as the service finishes them
                if let Some(n) = v.installed.filter(|n| *n < 3 && v.install_fails.is_none_or(|(at, _)| at != *n)) {
                    v.installed = Some(n + 1);
                    if n + 1 == 3 {
                        v.step = "ready";
                    }
                }
                let url = v.url.filter(|_| shown == "signing_in").map_or("null".into(), |u| format!("\"{u}\""));
                let body = format!(
                    "{{\"version\":\"1.0.0\",\"api\":2,\"tailnet\":{{\"state\":\"{shown}\",\"ip\":null,\"name\":\"vita.example.ts.net\",\"login_url\":{url},\"expired\":false,\"error\":null}},\"companion\":{{\"running\":{},\"version\":null,\"shared\":{},\"ports\":\"closed\"}},\"setup\":{},\"users\":[]}}",
                    v.companion, v.shared, setup(v)
                );
                (200, body)
            }
            ("POST", "/login") => {
                v.link = "signing_in";
                (202, "{}".into())
            }
            ("DELETE", "/login") => {
                v.link = "signed_out";
                (200, "{}".into())
            }
            ("POST", "/logout") if v.link == "up" => {
                (v.link, v.shared) = ("signed_out", false);
                (200, "{}".into())
            }
            ("POST", "/logout") => (409, "{}".into()),
            ("PUT", "/companion") => {
                let on = body.contains("true");
                if on && !v.companion {
                    return Some((409, "{}".into()));
                }
                v.shared = on;
                (200, "{}".into())
            }
            ("POST", "/setup/install") if v.companion => {
                v.step = "done";
                (200, setup(v))
            }
            ("POST", "/setup/install") => {
                let is_failed = v.install_fails.is_some_and(|(at, _)| v.installed == Some(at));
                if v.installed.is_none() || is_failed {
                    (v.step, v.installed) = ("installing", Some(0));
                }
                if is_failed {
                    v.install_fails = None;
                }
                (202, setup(v))
            }
            ("POST", "/setup") => {
                if v.step == "none" {
                    v.step = "page";
                }
                (200, setup(v))
            }
            ("DELETE", "/setup") => {
                (v.step, v.installed) = ("none", None);
                (200, "{}".into())
            }
            ("POST", "/setup/restart") if v.files_missing => (409, "{\"missing\":[\"files\"]}".into()),
            ("POST", "/setup/restart") => {
                v.step = "restarting";
                (200, setup(v))
            }
            ("POST", "/app") => {
                v.users.push(body.to_string());
                (200, "{}".into())
            }
            ("DELETE", "/app?app=VDST00001") => {
                v.users.clear();
                (200, "{}".into())
            }
            ("POST", "/stop") => {
                v.stopped = true;
                (200, "{}".into())
            }
            _ => return None,
        })
    }

    impl Drop for Mock {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mock::Mock;
    use super::*;

    #[test]
    fn node_reads_state_and_address() {
        let m = Mock::start(Some("0123abcd"));
        let node = m.client.node().unwrap();
        assert_eq!(node, Node { up: true, ip: Some(Ipv4Addr::new(100, 64, 0, 7)), name: Some("vita.example.ts.net".into()) });
        assert_eq!(node.host().as_deref(), Some("vita.example.ts.net"));
        m.state.lock().unwrap().up = false;
        assert_eq!(m.client.node().unwrap(), Node { up: false, ip: None, name: None });
        assert_eq!(Node { up: true, ip: Some(Ipv4Addr::new(100, 64, 0, 7)), name: None }.host().as_deref(), Some("100.64.0.7"));
    }

    #[test]
    fn forwards_add_list_and_remove() {
        let m = Mock::start(Some("0123abcd"));
        assert_eq!(m.client.add(2121), Ok(Added::Listening));
        assert_eq!(m.client.add(2121), Ok(Added::Listening));
        assert_eq!(m.client.has(2121), Ok(true));
        assert_eq!(m.client.remove(2121), Ok(()));
        assert_eq!(m.client.has(2121), Ok(false));
        assert_eq!(m.client.remove(2121), Ok(()));
        m.state.lock().unwrap().up = false;
        assert_eq!(m.client.add(2122), Ok(Added::Pending));
        assert_eq!(m.client.add(21), Err(Error::Status(400)));
        m.state.lock().unwrap().status = Some(409);
        assert_eq!(m.client.add(2121), Err(Error::Status(409)));
        let sent = m.state.lock().unwrap().requests.clone();
        assert!(sent.iter().all(|r| r.ends_with("HTTP/1.1")), "{sent:?}");
    }

    #[test]
    fn missing_token_stale_token_and_no_daemon_read_as_not_running() {
        let m = Mock::start(None);
        assert_eq!(m.client.node(), Err(Error::NotRunning));
        assert!(m.state.lock().unwrap().requests.is_empty(), "sent a request without a token");
        std::fs::write(m.dir.join("daemon-token"), "new").unwrap();
        std::fs::write(&m.client.token_path, "stale").unwrap();
        assert_eq!(m.client.node(), Err(Error::NotRunning));
        let gone = Client { addr: "127.0.0.1:9".parse().unwrap(), token_path: m.client.token_path.clone() };
        assert_eq!(gone.node(), Err(Error::NotRunning));
    }

    #[test]
    fn a_restart_changes_the_token_and_the_next_request_reads_it() {
        let m = Mock::start(Some("first"));
        assert!(m.client.node().is_ok());
        for f in ["token", "daemon-token"] {
            std::fs::write(m.dir.join(f), "second").unwrap();
        }
        assert!(m.client.node().is_ok());
    }

    #[test]
    fn json_fields() {
        assert_eq!(field("{\"a\" : \"x\", \"b\":null}", "a").as_deref(), Some("x"));
        assert_eq!(field("{\"b\":null}", "b"), None);
        assert_eq!(numbers("[{\"port\":2121},{\"port\": 2122}]", "port"), vec![2121, 2122]);
    }

    fn server(port: u16) -> io::Result<Server> {
        use crate::ftp::{Config, HostFs, Ur0Access};
        let cfg = Config { bind: Ipv4Addr::LOCALHOST, port, pin: Some("123456".into()), devices: vec![], ur0: Ur0Access::Hidden };
        Server::start(cfg, std::sync::Arc::new(HostFs { roots: vec![] }), std::sync::Arc::new(vitdirstat_core::Rules::builtin()))
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    #[test]
    fn open_forwards_the_port_and_reports_the_name() {
        let m = Mock::start(Some("0123abcd"));
        let port = free_port();
        let (server, node) = open(&m.client, port, || server(port)).unwrap();
        assert_eq!(node.host().as_deref(), Some("vita.example.ts.net"));
        assert_eq!(m.state.lock().unwrap().forwards, vec![port]);
        // The server listens on loopback only, where the forward lands.
        assert!(TcpStream::connect(("127.0.0.1", port)).is_ok());
        server.stop();
    }

    #[test]
    fn open_refuses_when_the_tailnet_is_down_or_the_daemon_is_off() {
        let m = Mock::start(Some("0123abcd"));
        m.state.lock().unwrap().up = false;
        let mut started = false;
        assert_eq!(open(&m.client, 2121, || { started = true; server(free_port()) }).err().as_deref(), Some("Tailnet offline"));
        assert!(!started, "started a server for an offline tailnet");
        let off = Mock::start(None);
        assert_eq!(open(&off.client, 2121, || server(free_port())).err().as_deref(), Some("Tailvita MCP isn't running"));
    }

    #[test]
    fn a_pending_or_refused_forward_stops_the_server_again() {
        let m = Mock::start(Some("0123abcd"));
        let port = free_port();
        m.state.lock().unwrap().status = Some(409);
        assert_eq!(open(&m.client, port, || server(port)).err().as_deref(), Some("Tailnet has no free forward"));
        std::thread::sleep(Duration::from_millis(400));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err(), "the server kept running");
        m.state.lock().unwrap().status = Some(500);
        assert_eq!(open(&m.client, 2121, || server(free_port())).err().as_deref(), Some("Tailnet couldn't open the port"));
    }

    #[test]
    fn keep_puts_a_lost_forward_back() {
        let m = Mock::start(Some("0123abcd"));
        assert!(keep(&m.client, 2121, || true));
        assert_eq!(m.state.lock().unwrap().forwards, vec![2121]);
        // The daemon restarted: new token, no forwards.
        m.state.lock().unwrap().forwards.clear();
        for f in ["token", "daemon-token"] {
            std::fs::write(m.dir.join(f), "restarted").unwrap();
        }
        assert!(keep(&m.client, 2121, || true));
        assert_eq!(m.state.lock().unwrap().forwards, vec![2121]);
        std::fs::remove_file(&m.client.token_path).unwrap();
        assert!(!keep(&m.client, 2121, || true));
    }

    #[test]
    fn a_slow_bind_still_gets_its_answer() {
        let m = Mock::start(Some("0123abcd"));
        m.state.lock().unwrap().post_delay = Some(Duration::from_millis(1500));
        assert_eq!(m.client.add(2121), Ok(Added::Listening));
    }

    #[test]
    fn a_failed_add_takes_the_forward_back() {
        let m = Mock::start(Some("0123abcd"));
        m.state.lock().unwrap().post_status = Some(500);
        let port = free_port();
        assert!(open(&m.client, port, || server(port)).is_err());
        assert!(m.state.lock().unwrap().forwards.is_empty(), "the forward kept one of the two places");
        let sent = m.state.lock().unwrap().requests.clone();
        assert!(sent.iter().any(|r| r.starts_with("DELETE")), "{sent:?}");
    }

    #[test]
    fn a_failed_forward_counts_as_missing() {
        let m = Mock::start(Some("0123abcd"));
        assert!(keep(&m.client, 2121, || true));
        m.state.lock().unwrap().failed.push(2121);
        assert_eq!(m.client.has(2121), Ok(false));
        assert!(keep(&m.client, 2121, || true));
        assert!(m.state.lock().unwrap().failed.is_empty(), "keep didn't ask again");
    }

    #[test]
    fn keep_takes_its_add_back_when_the_session_stopped_meanwhile() {
        let m = Mock::start(Some("0123abcd"));
        assert!(!keep(&m.client, 2121, || false));
        assert!(m.state.lock().unwrap().forwards.is_empty());
    }

    #[test]
    fn a_saved_forward_is_cleared_at_the_next_start() {
        let m = Mock::start(Some("0123abcd"));
        let saved = m.dir.join("tailnet-forward").to_string_lossy().into_owned();
        m.client.add(2122).unwrap();
        save(&saved, 2122);
        clear_saved(&m.client, &saved);
        assert!(m.state.lock().unwrap().forwards.is_empty());
        assert!(std::fs::metadata(&saved).is_err());
        // Nothing to clear: no request, no error.
        let before = m.state.lock().unwrap().requests.len();
        clear_saved(&m.client, &saved);
        assert_eq!(m.state.lock().unwrap().requests.len(), before);
    }

    #[test]
    fn a_saved_forward_waits_while_the_daemon_is_off() {
        let m = Mock::start(Some("0123abcd"));
        let saved = m.dir.join("tailnet-forward").to_string_lossy().into_owned();
        save(&saved, 2122);
        std::fs::remove_file(&m.client.token_path).unwrap();
        clear_saved(&m.client, &saved);
        assert!(std::fs::metadata(&saved).is_ok(), "forgot a forward it couldn't take back");
    }

    #[test]
    fn state_reads_what_the_app_shows() {
        let m = Mock::start(Some("0123abcd"));
        assert_eq!(m.client.state(), Err(Error::Status(404)), "an API 1 build");
        m.state.lock().unwrap().v2 = Some(mock::V2 { link: "up", companion: true, shared: true, step: "none", ..Default::default() });
        let s = m.client.state().unwrap();
        assert_eq!((s.link, s.name.as_deref()), (Link::Up, Some("vita.example.ts.net")));
        assert!(s.companion_running && s.shared && s.setup.url.is_none() && !s.setup.files_missing);
        let parse = |t: &str| State::parse(&format!("{{\"tailnet\":{t}}}")).map(|s| s.link);
        assert_eq!(parse(r#"{"state":"signed_out","expired":true}"#), Some(Link::SignedOut { expired: true }));
        assert_eq!(parse(r#"{"state":"signing_in","login_url":null}"#), Some(Link::SigningIn { url: None }));
        assert_eq!(parse(r#"{"state":"error","error":"why"}"#), Some(Link::Error("why".into())));
        assert_eq!(State::parse("nonsense"), None);
    }

    #[test]
    fn seen_follows_the_service_and_remembers_the_sign_in() {
        let m = Mock::start(Some("0123abcd"));
        let mut seen = Seen { firmware: 0x0365, ..Seen::default() };
        assert!(seen.is_supported() && !Seen { firmware: 0x0374, ..Seen::default() }.is_supported());
        assert_eq!((seen.firmware_name(), seen.trace()), ("3.65".into(), "absent"));
        seen.read(&m.client);
        assert!(seen.is_up(), "an API 1 build answers /node only");
        m.state.lock().unwrap().v2 = Some(mock::V2 { link: "signed_out", shared: true, step: "none", ..Default::default() });
        seen.read(&m.client);
        assert_eq!((seen.signed_in, seen.shared), (Some(false), true));
        std::fs::remove_file(&m.client.token_path).unwrap();
        seen.read(&m.client);
        assert_eq!((seen.link.clone(), seen.signed_in), (None, Some(false)));
    }

    #[test]
    fn a_forward_names_this_app() {
        let m = Mock::start(Some("0123abcd"));
        m.client.add(2121).unwrap();
        assert!(m.state.lock().unwrap().bodies.iter().any(|b| b.contains("\"app\":\"VDST00001\"")));
    }

    #[test]
    fn forward_states() {
        let body = r#"{"forwards":[{"port":2121,"kind":"ftp","state":"failed","error":"x"},{"port":2122,"kind":"ftp","state":"pending"}]}"#;
        assert_eq!(forward_state(body, 2121).as_deref(), Some("failed"));
        assert_eq!(forward_state(body, 2122).as_deref(), Some("pending"));
        assert_eq!(forward_state(body, 21), None);
    }
}
