//! Read-only loopback dashboard. Status publication never waits for the HTTP worker.
use crate::{config::Config, feedback::State};
use anyhow::Result;
use serde::Serialize;
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, PartialEq)]
struct Component {
    name: String,
    state: String,
    detail: String,
}
#[derive(Clone, Serialize)]
struct Event {
    seconds: u64,
    message: String,
}
#[derive(Clone, Serialize)]
struct Deck {
    number: usize,
    title: String,
    loaded: Option<bool>,
    playing: Option<bool>,
    bpm: Option<f32>,
}
#[derive(Clone, Serialize)]
struct Model {
    mode: String,
    command_destination: String,
    feedback_bind: String,
    root: String,
    uptime_seconds: u64,
    snapshot_age_seconds: f64,
    #[serde(skip)]
    last_update: Instant,
    controls_ready: bool,
    feedback_age_seconds: Option<f64>,
    input_generation: u64,
    components: Vec<Component>,
    decks: Vec<Deck>,
    events: VecDeque<Event>,
}
#[derive(Clone)]
pub struct Status {
    model: Arc<Mutex<Model>>,
    start: Instant,
}
impl Status {
    pub fn new(config: &Config, live: bool) -> Self {
        let components = [
            ("midi", "Push MIDI"),
            ("app", "Syndicate feedback"),
            ("display", "USB display"),
            ("leds", "Pad LEDs"),
            ("eject", "Eject MIDI"),
        ]
        .into_iter()
        .map(|(id, name)| Component {
            name: format!("{id}:{name}"),
            state: "waiting".into(),
            detail: "Starting".into(),
        })
        .collect();
        Self {
            start: Instant::now(),
            model: Arc::new(Mutex::new(Model {
                mode: if live { "Live" } else { "Dry run" }.into(),
                command_destination: config.command_destination.to_string(),
                feedback_bind: config.feedback_bind.to_string(),
                root: config.address_root.clone(),
                uptime_seconds: 0,
                snapshot_age_seconds: 0.0,
                last_update: Instant::now(),
                controls_ready: false,
                feedback_age_seconds: None,
                input_generation: 0,
                components,
                decks: vec![],
                events: VecDeque::new(),
            })),
        }
    }
    pub fn register(&self, id: &str, name: &str) {
        let mut model = self.model.lock().unwrap_or_else(|e| e.into_inner());
        if !model
            .components
            .iter()
            .any(|c| c.name.split_once(':').is_some_and(|(key, _)| key == id))
        {
            model.components.push(Component {
                name: format!("{id}:{name}"),
                state: "waiting".into(),
                detail: "Starting".into(),
            });
        }
    }
    pub fn component(&self, id: &str, state: &str, detail: &str) {
        // Drop a status update rather than block MIDI; owners publish again on the next tick.
        let Ok(mut model) = self.model.try_lock() else {
            return;
        };
        let Some(component) = model
            .components
            .iter_mut()
            .find(|c| c.name.split_once(':').is_some_and(|(key, _)| key == id))
        else {
            return;
        };
        let detail: String = detail.chars().take(500).collect();
        if component.state == state && component.detail == detail {
            return;
        }
        component.state = state.into();
        component.detail = detail;
        let name = component.name.split_once(':').unwrap().1;
        let message = format!("{name}: {state} — {}", component.detail);
        if model.events.len() == 40 {
            model.events.pop_front();
        }
        model.events.push_back(Event {
            seconds: self.start.elapsed().as_secs(),
            message,
        });
    }
    pub fn update(
        &self,
        state: &State,
        ready: bool,
        generation: u64,
        last_feedback: Option<Instant>,
    ) {
        let Ok(mut model) = self.model.try_lock() else {
            return;
        };
        model.uptime_seconds = self.start.elapsed().as_secs();
        model.last_update = Instant::now();
        model.controls_ready = ready;
        model.input_generation = generation;
        model.feedback_age_seconds = last_feedback.map(|t| t.elapsed().as_secs_f64());
        model.decks = state
            .decks
            .iter()
            .enumerate()
            .map(|(i, d)| Deck {
                number: i + 1,
                title: d.title.clone(),
                loaded: d.loaded,
                playing: d.playing,
                bpm: d.bpm,
            })
            .collect();
    }
    fn json(&self) -> Result<Vec<u8>> {
        // Clone under the lock; serialize outside it.
        let mut model = self.model.lock().unwrap_or_else(|e| e.into_inner()).clone();
        model.snapshot_age_seconds = model.last_update.elapsed().as_secs_f64();
        Ok(serde_json::to_vec(&model)?)
    }
}

pub struct Server {
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    pub address: std::net::SocketAddr,
}
impl Server {
    pub fn start(port: u16, status: Status) -> Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let worker = thread::Builder::new()
            .name("synctl-status".into())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, peer)) if peer.ip().is_loopback() => {
                            let _ = serve(&mut stream, &status, address.port());
                        }
                        Ok(_) => (),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(25))
                        }
                        Err(e) => {
                            eprintln!("Status UI accept failed: {e}");
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            })?;
        Ok(Self {
            stop,
            worker: Some(worker),
            address,
        })
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
fn route(request: &str, port: u16) -> (&'static str, &'static str) {
    let mut lines = request.split("\r\n");
    let parts: Vec<_> = lines.next().unwrap_or("").split_whitespace().collect();
    if parts.len() != 3 {
        return ("400 Bad Request", "");
    }
    let local = format!("127.0.0.1:{port}");
    let localhost = format!("localhost:{port}");
    let mut host_ok = false;
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim();
            if key.eq_ignore_ascii_case("Host") {
                host_ok = value == local || value == localhost;
            }
            if key.eq_ignore_ascii_case("Origin")
                && value != format!("http://{local}")
                && value != format!("http://{localhost}")
            {
                return ("403 Forbidden", "");
            }
        }
    }
    if !host_ok {
        return ("403 Forbidden", "");
    }
    if parts[0] != "GET" {
        return ("405 Method Not Allowed", "");
    }
    match parts[1] {
        "/" => ("200 OK", "html"),
        "/api/status" => ("200 OK", "json"),
        _ => ("404 Not Found", ""),
    }
}
fn serve(stream: &mut TcpStream, status: &Status, port: u16) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(100)))?;
    stream.set_write_timeout(Some(Duration::from_millis(200)))?;
    let start = Instant::now();
    let mut request = Vec::new();
    let mut buf = [0; 1024];
    while request.len() < 8192 && start.elapsed() < Duration::from_millis(300) {
        let count = stream.read(&mut buf)?;
        if count == 0 {
            return Ok(());
        }
        request.extend_from_slice(&buf[..count]);
        if request.windows(4).any(|s| s == b"\r\n\r\n") {
            break;
        }
    }
    if request.len() >= 8192 || !request.ends_with(b"\r\n\r\n") {
        return Ok(());
    }
    let (code, kind) = route(std::str::from_utf8(&request).unwrap_or(""), port);
    let (content_type, body) = match kind {
        "html" => (
            "text/html; charset=utf-8",
            include_bytes!("../assets/status.html").to_vec(),
        ),
        "json" => ("application/json", status.json()?),
        _ => ("text/plain; charset=utf-8", code.as_bytes().to_vec()),
    };
    let header = format!(
        "HTTP/1.1 {code}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(&body)?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn status() -> Status {
        Status::new(
            &toml::from_str(include_str!("../config/default.toml")).unwrap(),
            true,
        )
    }
    #[test]
    fn events_are_bounded_and_duplicate_reports_are_ignored() {
        let s = status();
        s.component("midi", "online", "Connected");
        s.component("midi", "online", "Connected");
        assert_eq!(s.model.lock().unwrap().events.len(), 1);
        for i in 0..100 {
            s.component("midi", "waiting", &i.to_string());
        }
        assert_eq!(s.model.lock().unwrap().events.len(), 40);
        assert!(serde_json::from_slice::<serde_json::Value>(&s.json().unwrap()).is_ok());
    }
    #[test]
    fn status_publication_never_waits_for_a_reader() {
        let s = status();
        let guard = s.model.lock().unwrap();
        s.component("midi", "online", "Skipped while reader holds lock");
        s.update(&State::default(), true, 1, None);
        assert!(!guard.controls_ready);
        drop(guard);
        s.update(&State::default(), true, 1, None);
        assert!(s.model.lock().unwrap().controls_ready);
    }
    #[test]
    fn routes_reject_remote_hosts_origins_and_mutation() {
        assert_eq!(
            route(
                "GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:9097\r\n\r\n",
                9097
            ),
            ("200 OK", "json")
        );
        for req in [
            "GET /api/status HTTP/1.1\r\nHost: evil.test:9097\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: localhost:9097\r\nOrigin: https://evil.test\r\n\r\n",
        ] {
            assert_eq!(route(req, 9097).0, "403 Forbidden");
        }
        assert_eq!(
            route("POST / HTTP/1.1\r\nHost: localhost:9097\r\n\r\n", 9097).0,
            "405 Method Not Allowed"
        );
    }
    #[test]
    fn server_is_loopback_only_and_serves_real_json() {
        let s = status();
        let server = Server::start(0, s).unwrap();
        assert!(server.address.ip().is_loopback());
        let mut socket = TcpStream::connect(server.address).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        write!(
            socket,
            "GET /api/status HTTP/1.1\r\nHost: {}\r\n\r\n",
            server.address
        )
        .unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        let (_, body) = response.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(body).unwrap()["controls_ready"],
            false
        );
    }
}
