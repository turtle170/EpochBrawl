//! Optional "play in a browser" on this computer only: the desktop game is streamed as pictures and
//! clicks come back. Off unless the player turns it on. Other web pages and other machines must not
//! be able to use it: it listens on 127.0.0.1, wants a secret token, and checks Host and Origin.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

const PORT: u16 = 7878;
const MAX_CONNECTIONS: usize = 8;
const MAX_HEAD: usize = 8 * 1024;
const MAX_BODY: usize = 4 * 1024;
const PAGE: &str = include_str!("web.html");
/// Game controls only. Nothing that touches files or settings.
const ALLOWED: [&str; 14] =
    ["pointer", "zoom", "tool", "select", "side", "squad", "building", "pause", "mute", "speed", "mode", "map", "clear", "start"];

struct Picture {
    number: u64,
    bgra: Arc<Vec<u8>>,
    width: u16,
    height: u16,
}

struct Shared {
    token: String,
    port: u16,
    picture: Mutex<Picture>,
    fresh: Condvar,
    state: Mutex<String>,
    viewers: AtomicUsize,
    connections: AtomicUsize,
    stop: AtomicBool,
    commands: SyncSender<String>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Dropping this closes the port.
pub struct Web {
    pub url: String,
    shared: Arc<Shared>,
    commands: Receiver<String>,
}

impl Web {
    pub fn start() -> Result<Self, String> {
        Self::on(PORT)
    }

    fn on(port: u16) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .map_err(|e| format!("could not open a local port: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let mut secret = [0u8; 16];
        getrandom::fill(&mut secret).map_err(|e| format!("no random numbers: {e}"))?;
        let token: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        let (sender, commands) = sync_channel(256);
        let shared = Arc::new(Shared {
            token: token.clone(),
            port,
            picture: Mutex::new(Picture { number: 0, bgra: Arc::default(), width: 0, height: 0 }),
            fresh: Condvar::new(),
            state: Mutex::new("{}".into()),
            viewers: AtomicUsize::new(0),
            connections: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            commands: sender,
        });
        let server = shared.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if server.stop.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                if server.connections.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
                    server.connections.fetch_sub(1, Ordering::Relaxed);
                    continue;
                }
                let shared = server.clone();
                std::thread::spawn(move || {
                    let _ = serve(&shared, stream);
                    shared.connections.fetch_sub(1, Ordering::Relaxed);
                });
            }
        });
        Ok(Self { url: format!("http://127.0.0.1:{port}/?t={token}"), shared, commands })
    }

    /// True while a browser is watching, so frames are only copied then.
    pub fn watched(&self) -> bool {
        self.shared.viewers.load(Ordering::Relaxed) > 0
    }

    pub fn publish(&self, bgra: Vec<u8>, width: u32, height: u32, state: String) {
        *lock(&self.shared.state) = state;
        let mut picture = lock(&self.shared.picture);
        picture.number += 1;
        picture.bgra = Arc::new(bgra);
        (picture.width, picture.height) = (width.min(u16::MAX as u32) as u16, height.min(u16::MAX as u32) as u16);
        self.shared.fresh.notify_all();
    }

    pub fn commands(&self) -> impl Iterator<Item = String> + '_ {
        self.commands.try_iter()
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        self.shared.fresh.notify_all();
        // Wake the listener so it can notice and close.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.shared.port));
    }
}

struct Request {
    method: String,
    path: String,
    token: String,
    host: String,
    origin: String,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 1024];
    let end = loop {
        if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break at;
        }
        if data.len() > MAX_HEAD {
            return None;
        }
        let n = stream.read(&mut chunk).ok().filter(|n| *n > 0)?;
        data.extend_from_slice(&chunk[..n]);
    };
    let head = std::str::from_utf8(&data[..end]).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let token = query.split('&').find_map(|p| p.strip_prefix("t=")).unwrap_or("").to_string();
    let (mut host, mut origin, mut length) = (String::new(), String::new(), 0usize);
    for line in lines {
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "host" => host = value.to_string(),
            "origin" => origin = value.to_string(),
            "content-length" => length = value.parse().ok()?,
            _ => {}
        }
    }
    if length > MAX_BODY {
        return None;
    }
    let mut body = data[end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).ok().filter(|n| *n > 0)?;
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    Some(Request { method, path: path.to_string(), token, host, origin, body })
}

fn reply(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}

fn serve(shared: &Shared, mut stream: TcpStream) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let Some(request) = read_request(&mut stream) else {
        return reply(&mut stream, "400 Bad Request", "text/plain", b"bad request");
    };
    let ours = |value: &str, prefix: &str| {
        ["127.0.0.1", "localhost"].iter().any(|h| value == format!("{prefix}{h}:{}", shared.port))
    };
    // A wrong Host means a name that was pointed at this machine from outside.
    if !ours(&request.host, "") || request.token != shared.token {
        return reply(&mut stream, "403 Forbidden", "text/plain", b"forbidden");
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => reply(&mut stream, "200 OK", "text/html; charset=utf-8", PAGE.as_bytes()),
        ("GET", "/state") => {
            let state = lock(&shared.state).clone();
            reply(&mut stream, "200 OK", "application/json", state.as_bytes())
        }
        ("GET", "/stream") => {
            shared.viewers.fetch_add(1, Ordering::Relaxed);
            let result = stream_pictures(shared, &mut stream);
            shared.viewers.fetch_sub(1, Ordering::Relaxed);
            result
        }
        ("POST", "/command") => {
            let allowed = ours(&request.origin, "http://")
                && serde_json::from_slice::<serde_json::Value>(&request.body)
                    .ok()
                    .and_then(|v| v["cmd"].as_str().map(|c| ALLOWED.contains(&c)))
                    .unwrap_or(false);
            match String::from_utf8(request.body) {
                Ok(body) if allowed => {
                    let _ = shared.commands.try_send(body);
                    reply(&mut stream, "204 No Content", "text/plain", b"")
                }
                _ => reply(&mut stream, "403 Forbidden", "text/plain", b"forbidden"),
            }
        }
        _ => reply(&mut stream, "404 Not Found", "text/plain", b"not found"),
    }
}

fn stream_pictures(shared: &Shared, stream: &mut TcpStream) -> std::io::Result<()> {
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\n\
          Cache-Control: no-store\r\nConnection: close\r\n\r\n",
    )?;
    let mut last = 0;
    let mut jpeg = Vec::new();
    while !shared.stop.load(Ordering::Relaxed) {
        let (bgra, width, height) = {
            let picture = lock(&shared.picture);
            let (picture, _) = shared
                .fresh
                .wait_timeout_while(picture, Duration::from_secs(1), |p| p.number == last)
                .unwrap_or_else(|e| e.into_inner());
            if picture.number == last {
                // Nothing new (the window is not drawing): send a blank line to notice a closed tab.
                drop(picture);
                stream.write_all(b"\r\n")?;
                continue;
            }
            last = picture.number;
            (picture.bgra.clone(), picture.width, picture.height)
        };
        jpeg.clear();
        if jpeg_encoder::Encoder::new(&mut jpeg, 75).encode(&bgra, width, height, jpeg_encoder::ColorType::Bgra).is_err() {
            continue;
        }
        write!(stream, "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", jpeg.len())?;
        stream.write_all(&jpeg)?;
        stream.write_all(b"\r\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(port: u16, text: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(text.as_bytes()).unwrap();
        let mut out = Vec::new();
        let _ = stream.read_to_end(&mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    #[test]
    fn only_the_holder_of_the_link_can_play() {
        let web = Web::on(0).unwrap();
        let port = web.shared.port;
        let token = web.shared.token.clone();
        assert_eq!(token.len(), 32);
        let host = format!("Host: 127.0.0.1:{port}");
        let own = format!("Origin: http://127.0.0.1:{port}");
        let get = |target: &str, host: &str| ask(port, &format!("GET {target} HTTP/1.1\r\n{host}\r\n\r\n"));
        let post = |origin: &str, body: &str| {
            ask(port, &format!("POST /command?t={token} HTTP/1.1\r\n{host}\r\n{origin}\r\nContent-Length: {}\r\n\r\n{body}", body.len()))
        };
        assert!(get(&format!("/?t={token}"), &host).starts_with("HTTP/1.1 200"));
        assert!(get("/", &host).starts_with("HTTP/1.1 403"), "no token");
        assert!(get("/?t=00", &host).starts_with("HTTP/1.1 403"), "wrong token");
        assert!(get(&format!("/?t={token}"), "Host: evil.example").starts_with("HTTP/1.1 403"), "rebound name");
        let pause = r#"{"cmd":"pause","on":true}"#;
        assert!(post("Origin: http://evil.example", pause).starts_with("HTTP/1.1 403"));
        assert!(post("X: y", pause).starts_with("HTTP/1.1 403"), "no origin");
        for forbidden in [r#"{"cmd":"import","path":"/"}"#, r#"{"cmd":"brain","action":"reset"}"#, r#"{"cmd":"browser","on":false}"#, r#"{"cmd":"unleash","on":true}"#, "junk"] {
            assert!(post(&own, forbidden).starts_with("HTTP/1.1 403"), "{forbidden}");
        }
        assert_eq!(web.commands().count(), 0);
        assert!(post(&own, pause).starts_with("HTTP/1.1 204"));
        assert_eq!(web.commands().collect::<Vec<_>>(), [pause]);
        let _ = ask(port, &"A".repeat(MAX_HEAD + 2000));
        assert!(get(&format!("/?t={token}"), &host).starts_with("HTTP/1.1 200"), "still serving");
    }

    #[test]
    fn watchers_receive_pictures() {
        let web = Web::on(0).unwrap();
        let mut stream = TcpStream::connect(("127.0.0.1", web.shared.port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(stream, "GET /stream?t={} HTTP/1.1\r\nHost: localhost:{}\r\n\r\n", web.shared.token, web.shared.port).unwrap();
        let start = std::time::Instant::now();
        while !web.watched() && start.elapsed().as_secs() < 5 {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(web.watched());
        web.publish(vec![128; 16 * 16 * 4], 16, 16, "{}".into());
        let mut seen = Vec::new();
        let mut chunk = [0u8; 4096];
        while !seen.windows(2).any(|w| w == [0xff, 0xd9]) {
            let n = stream.read(&mut chunk).unwrap();
            assert!(n > 0, "closed early");
            seen.extend_from_slice(&chunk[..n]);
        }
        assert!(String::from_utf8_lossy(&seen).contains("image/jpeg"));
    }
}
