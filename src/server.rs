use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{json, Value};
use tiny_http::{Header, Request, Response, Server, StatusCode};

use crate::user_themes::Kind;
use crate::{alerts, chat, config_file, fonts, log_msg, lookups, twitch, user_themes};

const FIRST_PORT: u16 = 47831;
const PORT_TRIES: u16 = 20;

// Largest custom picture, video or sound file the alerts page may load.
const MAX_MEDIA_BYTES: u64 = 100 * 1024 * 1024;

pub const THEMES: [(&str, &str); 12] = [
    ("classic", "Classic"),
    ("glass", "Glass"),
    ("card", "Card"),
    ("minimal", "Minimal"),
    ("neon", "Neon sign"),
    ("terminal", "Terminal"),
    ("win98", "Windows 98"),
    ("pirate", "Pirate"),
    ("phasmo", "Evidence board"),
    ("pill", "Midnight"),
    ("ocean", "Ocean"),
    ("finals", "THE FINALS"),
];

/// Built-in styles followed by the user's own (from the themes folders), as (id, label).
pub fn all_themes(kind: Kind) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = THEMES
        .iter()
        .map(|(id, label)| (id.to_string(), label.to_string()))
        .collect();
    all.extend(
        user_themes::list_for(kind)
            .into_iter()
            .map(|t| (t.id, t.label)),
    );
    for (id, label) in user_themes::imported_for(kind) {
        if !all.iter().any(|(known, _)| *known == id) {
            all.push((id, label));
        }
    }
    all
}

/// True for a built-in style id or the id of a user style that currently loads.
pub fn theme_exists(kind: Kind, id: &str) -> bool {
    THEMES.iter().any(|(built_in, _)| *built_in == id) || user_themes::exists(kind, id)
}

const BAR_HTML: &str = include_str!("../assets/bar.html");
const GALLERY_HTML: &str = include_str!("../assets/gallery.html");
const CONNECT_HTML: &str = include_str!("../assets/connect.html");
const CHAT_HTML: &str = include_str!("../assets/chat.html");
const ALERTS_HTML: &str = include_str!("../assets/alerts.html");
const BAR_JS: &str = include_str!("../assets/bar.js");
const CHAT_JS: &str = include_str!("../assets/chat.js");
const ALERTS_JS: &str = include_str!("../assets/alerts.js");
const BAR_CSS: &str = include_str!(concat!(env!("OUT_DIR"), "/infobar.css"));
const CHAT_CSS: &str = include_str!(concat!(env!("OUT_DIR"), "/chatoverlay.css"));
const ALERTS_CSS: &str = include_str!(concat!(env!("OUT_DIR"), "/alertsoverlay.css"));
const EXTRA_CSS: &str = include_str!("../assets/bar-extra.css");
const STARGATE_LINES: &str = include_str!("../assets/stargate-lines.svg");
const STARGATE_STARS: &str = include_str!("../assets/stargate-stars.svg");

static PORT: AtomicU16 = AtomicU16::new(0);
static STOP: AtomicBool = AtomicBool::new(false);
static NEXT_ID: AtomicU32 = AtomicU32::new(1);
static WORKER: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

struct Bar {
    settings: Value,
    version: u64,
}

static BARS: OnceLock<Mutex<HashMap<u32, Bar>>> = OnceLock::new();

fn bars() -> &'static Mutex<HashMap<u32, Bar>> {
    BARS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn default_settings() -> Value {
    json!({
        "theme": "classic",
        "colors": {},
        "font": null,
        "fontSize": null,
        "googleFonts": true,
        "rotateSeconds": 10,
        "train": { "enabled": true, "type": "subscriber", "seconds": 30 },
        "stats": { "followers": true, "subs": true, "viewers": false },
        "latest": { "follower": true, "subscriber": true, "cheer": true, "streaker": true }
    })
}

pub fn default_chat_settings() -> Value {
    json!({
        "theme": "classic",
        "colors": {},
        "font": null,
        "fontSize": null,
        "googleFonts": true,
        "maxMessages": 12,
        "lifetimeSeconds": 0,
        "twitchColors": true,
        "badges": true,
        "avatars": true,
        "thirdParty": true,
        "blocklist": ["streamelements", "streamlabs"]
    })
}

pub fn default_alerts_settings() -> Value {
    json!({
        "theme": "classic",
        "colors": {},
        "font": null,
        "fontSize": null,
        "googleFonts": true,
        "durationSeconds": 8,
        "media": {},
        "durations": {},
        "soundVolume": 70,
        "showText": true,
        "types": { "follow": true, "sub": true, "gift": true, "cheer": true, "raid": true },
        "minBits": 1,
        "minRaiders": 1,
        "showMessage": true
    })
}

pub fn register_bar() -> u32 {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut all) = bars().lock() {
        all.insert(
            id,
            Bar {
                settings: default_settings(),
                version: 1,
            },
        );
    }
    id
}

pub fn update_bar(id: u32, settings: Value) {
    if let Ok(mut all) = bars().lock() {
        if let Some(bar) = all.get_mut(&id) {
            bar.settings = settings;
            bar.version += 1;
        }
    }
}

pub fn remove_bar(id: u32) {
    if let Ok(mut all) = bars().lock() {
        all.remove(&id);
    }
}

pub fn port() -> u16 {
    PORT.load(Ordering::SeqCst)
}

pub fn bar_url(id: u32) -> String {
    format!("http://127.0.0.1:{}/bar/{id}", port())
}

pub fn chat_url(id: u32) -> String {
    format!("http://127.0.0.1:{}/chat/{id}", port())
}

pub fn alerts_url(id: u32) -> String {
    format!("http://127.0.0.1:{}/alerts/{id}", port())
}

pub fn start() {
    STOP.store(false, Ordering::SeqCst);

    let mut server = None;
    for offset in 0..PORT_TRIES {
        let port = FIRST_PORT + offset;
        if let Ok(found) = Server::http(("127.0.0.1", port)) {
            PORT.store(port, Ordering::SeqCst);
            server = Some(found);
            break;
        }
    }
    let Some(server) = server else {
        log_msg("[neko-overlays-plugin] could not start the local server: ports 47831-47850 are all busy");
        return;
    };
    log_msg(&format!(
        "[neko-overlays-plugin] local server on http://127.0.0.1:{0}  (style gallery: http://127.0.0.1:{0}/)",
        port()
    ));

    match thread::Builder::new()
        .name("neko-server".into())
        .spawn(move || serve(server))
    {
        Ok(handle) => {
            if let Ok(mut worker) = WORKER.lock() {
                *worker = Some(handle);
            }
        }
        Err(_) => log_msg("[neko-overlays-plugin] could not start the server thread"),
    }
}

// Must run before OBS unloads the plugin.
pub fn stop() {
    STOP.store(true, Ordering::SeqCst);
    let handle = WORKER.lock().ok().and_then(|mut worker| worker.take());
    if let Some(handle) = handle {
        let _ = handle.join();
    }
    PORT.store(0, Ordering::SeqCst);
}

fn serve(server: Server) {
    while !STOP.load(Ordering::SeqCst) {
        match server.recv_timeout(Duration::from_millis(250)) {
            Ok(Some(request)) => handle(request),
            Ok(None) => {}
            Err(_) => thread::sleep(Duration::from_millis(250)),
        }
    }
}

fn reply(request: Request, status: u16, content_type: &str, body: Vec<u8>) {
    let mut response = Response::from_data(body).with_status_code(StatusCode(status));
    if let Ok(header) = Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()) {
        response.add_header(header);
    }
    if let Ok(header) = Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]) {
        response.add_header(header);
    }
    let _ = request.respond(response);
}

fn reply_text(request: Request, content_type: &str, body: &str) {
    reply(request, 200, content_type, body.as_bytes().to_vec());
}

fn not_found(request: Request) {
    reply(
        request,
        404,
        "text/plain; charset=utf-8",
        b"Not found".to_vec(),
    );
}

// Only answer requests addressed to this computer (guards against DNS rebinding).
fn host_is_local(request: &Request) -> bool {
    request.headers().iter().any(|header| {
        if !header.field.equiv("Host") {
            return false;
        }
        let host = header.value.as_str();
        let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
        name == "127.0.0.1" || name == "localhost"
    })
}

fn handle(request: Request) {
    if !host_is_local(&request) {
        reply(
            request,
            403,
            "text/plain; charset=utf-8",
            b"Forbidden".to_vec(),
        );
        return;
    }

    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or("/").to_string();

    match path.as_str() {
        "/" | "/styles" => reply_text(request, "text/html; charset=utf-8", GALLERY_HTML),
        "/bar.js" => reply_text(request, "text/javascript; charset=utf-8", BAR_JS),
        "/chat.js" => reply_text(request, "text/javascript; charset=utf-8", CHAT_JS),
        "/bar.css" => {
            let css = format!("{BAR_CSS}\n{EXTRA_CSS}\n{}", user_themes::css(Kind::Bar));
            reply_text(request, "text/css; charset=utf-8", &css);
        }
        "/chat.css" => {
            let css = format!("{CHAT_CSS}\n{}", user_themes::css(Kind::Chat));
            reply_text(request, "text/css; charset=utf-8", &css);
        }
        "/alerts.js" => reply_text(request, "text/javascript; charset=utf-8", ALERTS_JS),
        "/alerts.css" => {
            let css = format!("{ALERTS_CSS}\n{}", user_themes::css(Kind::Alerts));
            reply_text(request, "text/css; charset=utf-8", &css);
        }
        "/stargate-lines.svg" => reply_text(request, "image/svg+xml", STARGATE_LINES),
        "/stargate-stars.svg" => reply_text(request, "image/svg+xml", STARGATE_STARS),
        "/fonts.css" => {
            reply(
                request,
                200,
                "text/css; charset=utf-8",
                fonts::combined_css(),
            );
        }
        "/api/font" => {
            let family = query_value(&url, "family").unwrap_or_default();
            let status = fonts::request(&family);
            let body = json!({ "status": status.as_str(), "generation": fonts::generation() });
            reply_text(request, "application/json", &body.to_string());
        }
        "/api/badges" => {
            let room = query_value(&url, "room").unwrap_or_default();
            reply_text(
                request,
                "application/json",
                &lookups::badges(&room).to_string(),
            );
        }
        "/api/avatars" => {
            let logins = query_value(&url, "logins").unwrap_or_default();
            let list: Vec<&str> = logins.split(',').collect();
            reply_text(
                request,
                "application/json",
                &lookups::avatars(&list).to_string(),
            );
        }
        "/connect" => reply_text(request, "text/html; charset=utf-8", CONNECT_HTML),
        "/api/login" => reply_text(
            request,
            "application/json",
            &twitch::state_json().to_string(),
        ),
        "/api/style" => {
            // A style that a source's properties point at by URL; the page asks by key, never by address.
            // The server answers one request at a time, and a download can take seconds, so this one gets its own thread.
            let key = query_value(&url, "k").unwrap_or_default();
            thread::spawn(move || match user_themes::remote_css(&key) {
                Some(css) => reply_text(request, "text/css; charset=utf-8", &css),
                None => not_found(request),
            });
        }
        "/api/themes" => {
            let kind = match query_value(&url, "kind").as_deref() {
                Some("chat") => Kind::Chat,
                Some("alerts") => Kind::Alerts,
                _ => Kind::Bar,
            };
            let list: Vec<Value> = all_themes(kind)
                .iter()
                .map(|(id, label)| json!({ "id": id, "label": label }))
                .collect();
            reply_text(request, "application/json", &Value::Array(list).to_string());
        }
        _ => {
            if let Some(name) = path.strip_prefix("/fonts/") {
                match read_font_file(name) {
                    Some(bytes) => reply(request, 200, font_type(name), bytes),
                    None => not_found(request),
                }
            } else if path.starts_with("/bar/") {
                reply_text(request, "text/html; charset=utf-8", BAR_HTML);
            } else if path.starts_with("/chat/") {
                reply_text(request, "text/html; charset=utf-8", CHAT_HTML);
            } else if path.starts_with("/alerts/") {
                reply_text(request, "text/html; charset=utf-8", ALERTS_HTML);
            } else if let Some(rest) = path
                .strip_prefix("/api/alerts/")
                .filter(|rest| rest.contains("/media/"))
            {
                match alert_media(rest) {
                    Some((bytes, content_type)) => reply(request, 200, content_type, bytes),
                    None => not_found(request),
                }
            } else if let Some(id) = path
                .strip_prefix("/api/alerts/")
                .and_then(|rest| rest.strip_suffix("/state"))
            {
                match alerts_state(id) {
                    Some(state) => reply_text(request, "application/json", &state.to_string()),
                    None => not_found(request),
                }
            } else if let Some(id) = path
                .strip_prefix("/api/chat/")
                .and_then(|rest| rest.strip_suffix("/state"))
            {
                match chat_state(id) {
                    Some(state) => reply_text(request, "application/json", &state.to_string()),
                    None => not_found(request),
                }
            } else if let Some(id) = path
                .strip_prefix("/api/bar/")
                .and_then(|rest| rest.strip_suffix("/state"))
            {
                match bar_state(id) {
                    Some(state) => reply_text(request, "application/json", &state.to_string()),
                    None => not_found(request),
                }
            } else {
                not_found(request);
            }
        }
    }
}

fn bar_state(id: &str) -> Option<Value> {
    let id: u32 = id.parse().ok()?;
    let (settings, version) = if id == 0 {
        (default_settings(), 1)
    } else {
        let all = bars().lock().ok()?;
        let bar = all.get(&id)?;
        (bar.settings.clone(), bar.version)
    };
    let mut state = twitch::state_json();
    state["v"] = json!(version);
    state["settings"] = settings;
    Some(state)
}

fn chat_state(id: &str) -> Option<Value> {
    let id: u32 = id.parse().ok()?;
    let (settings, version) = if id == 0 {
        (default_chat_settings(), 1)
    } else {
        let all = bars().lock().ok()?;
        let bar = all.get(&id)?;
        (bar.settings.clone(), bar.version)
    };
    let mut state = chat::state_json();
    state["v"] = json!(version);
    state["settings"] = settings;
    state["status"] = twitch::state_json()["status"].clone();
    Some(state)
}

fn alerts_state(id: &str) -> Option<Value> {
    let id: u32 = id.parse().ok()?;
    let (settings, version) = if id == 0 {
        (default_alerts_settings(), 1)
    } else {
        let all = bars().lock().ok()?;
        let bar = all.get(&id)?;
        (bar.settings.clone(), bar.version)
    };
    // The file paths are for this server only; the page just gets what kind of file each slot holds.
    let mut settings = settings;
    if let Some(map) = settings.as_object_mut() {
        map.remove("_files");
    }
    let mut state = alerts::state_json();
    state["v"] = json!(version);
    state["settings"] = settings;
    state["status"] = twitch::state_json()["status"].clone();
    Some(state)
}

/// Serves a custom file for an alert. `rest` is "<source id>/media/<alert type>/<visual|sound>". The file is looked up by
/// what the user picked in that source's properties, never by a path from the request, so the page cannot ask for any
/// other file on the computer.
fn alert_media(rest: &str) -> Option<(Vec<u8>, &'static str)> {
    let mut parts = rest.split('/');
    let (id, marker, kind, slot) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if marker != "media" || parts.next().is_some() {
        return None;
    }
    if !["follow", "sub", "gift", "cheer", "raid"].contains(&kind)
        || !["visual", "sound"].contains(&slot)
    {
        return None;
    }
    let id: u32 = id.parse().ok()?;
    let path = {
        let all = bars().lock().ok()?;
        let bar = all.get(&id)?;
        bar.settings["_files"][kind][slot].as_str()?.to_string()
    };
    let (_, content_type) = alerts::media_kind(&path)?;
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_MEDIA_BYTES {
        return None;
    }
    Some((std::fs::read(&path).ok()?, content_type))
}

fn query_value(url: &str, key: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    let raw = query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key).then_some(value)
    })?;
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 2;
            }
            other => out.push(other),
        }
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn font_type(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => "application/octet-stream",
    }
}

fn read_font_file(name: &str) -> Option<Vec<u8>> {
    let plain = !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_');
    if !plain {
        return None;
    }
    std::fs::read(config_file(&format!("fonts/{name}"))?).ok()
}

pub fn open_connect_page() {
    let port = port();
    if port == 0 {
        return;
    }
    let url = format!("http://127.0.0.1:{port}/connect");

    #[cfg(windows)]
    let started = std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url.as_str()])
        .spawn();
    #[cfg(not(windows))]
    let started = std::process::Command::new("xdg-open")
        .arg(url.as_str())
        .spawn();

    match started {
        Ok(mut child) => {
            thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(_) => log_msg(&format!(
            "[neko-overlays-plugin] could not open a browser: open {url} yourself"
        )),
    }
}
