// Location: neko-overlays-plugin/src/user_themes.rs
//
// Your own styles. Every `.css` or `.scss` file in a themes folder becomes one extra entry in the "Style" list of the
// Neko Info Bar, Neko Chat and Neko Alerts. The file name (without extension) is the style's id.
//
// Folders that are scanned, in this order (the first file with a given id wins):
//   1. <OBS plugins>/neko-overlays-plugin/themes/        (next to bin/ and data/)
//   2. <OBS plugin_config>/neko-overlays-plugin/themes/  (survives deleting the plugin folder)
//
// The files are read again on every request of the overlay CSS, so after saving a file you only have to refresh the
// browser source (OBS: source properties > "Refresh cache of current page"), and reopen the properties to see a new
// name in the list.

use std::collections::HashMap;
use std::ffi::{c_void, CStr, CString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::ffi::*;
use crate::{config_file, log_msg};

/// How long a downloaded style is reused before it is downloaded again (a failure is retried sooner).
const REMOTE_FRESH: Duration = Duration::from_secs(300);
const REMOTE_RETRY: Duration = Duration::from_secs(30);
/// Most different style URLs that can be in use at once.
const MAX_REMOTE: usize = 32;

/// Largest theme file that is read. Anything bigger is skipped.
const MAX_FILE_BYTES: u64 = 512 * 1024;
/// Most themes that are loaded, so a folder full of files cannot make every request slow.
const MAX_THEMES: usize = 64;

/// Which source a style file is for. The file name says it: `sunset.infobar.scss` or `sunset_infobar.scss`, and the
/// same with `chat` and `alerts`. A file without one of those endings (`sunset.scss`) is offered to all three sources.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Bar,
    Chat,
    Alerts,
}

impl Kind {
    const SUFFIXES: [(&'static str, Kind); 3] = [
        ("infobar", Kind::Bar),
        ("chat", Kind::Chat),
        ("alerts", Kind::Alerts),
    ];

    pub fn from_name(name: &str) -> Option<Kind> {
        Self::SUFFIXES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, k)| *k)
    }
}

/// "sunset.chat" or "sunset_chat" -> ("sunset", Some(Chat)); "sunset" -> ("sunset", None).
fn split_stem(stem: &str) -> (&str, Option<Kind>) {
    for separator in ['.', '_'] {
        if let Some((id, ending)) = stem.rsplit_once(separator) {
            if let Some(kind) = Kind::from_name(&ending.to_ascii_lowercase()) {
                return (id, Some(kind));
            }
        }
    }
    (stem, None)
}

#[derive(Clone)]
pub struct UserTheme {
    pub id: String,
    pub label: String,
    /// None = the file is for every source.
    pub kind: Option<Kind>,
    css: String,
}

struct Cached {
    modified: Option<SystemTime>,
    len: u64,
    theme: Option<UserTheme>,
}

static CACHE: OnceLock<Mutex<HashMap<PathBuf, Cached>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<PathBuf, Cached>> {
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The folders to scan (they may not exist).
pub fn folders() -> Vec<PathBuf> {
    let mut out = Vec::new();

    // obs_get_module_data_path gives <plugins>/neko-overlays-plugin/data; the themes folder sits beside it.
    let data = unsafe {
        let raw = obs_get_module_data_path(crate::obs_current_module());
        if raw.is_null() {
            None
        } else {
            Some(PathBuf::from(
                CStr::from_ptr(raw).to_string_lossy().into_owned(),
            ))
        }
    };
    if let Some(parent) = data.as_deref().and_then(Path::parent) {
        out.push(parent.join("themes"));
    }
    if let Some(dir) = config_file("themes") {
        out.push(dir);
    }
    out
}

/// Makes the folders and a short how-to the first time, so people can find them.
pub fn prepare() {
    for dir in folders() {
        if std::fs::create_dir_all(&dir).is_err() {
            continue;
        }
        // Starts with "_", so it is not listed as a style. Copy it, rename the copy, edit it.
        let template = dir.join("_template.scss");
        if !template.exists() {
            let _ = std::fs::write(&template, TEMPLATE);
        }
        let readme = dir.join("README.txt");
        if !readme.exists() {
            let _ = std::fs::write(&readme, README);
        }
    }
    let found = list();
    log_msg(&format!(
        "[neko-overlays-plugin] {} custom style(s) found in {}",
        found.len(),
        folders()
            .iter()
            .map(|d| d.display().to_string())
            .collect::<Vec<_>>()
            .join(" and ")
    ));
}

const TEMPLATE: &str = include_str!("../assets/themes/_template.scss");

const README: &str = "Put your own styles here.\r\n\
\r\n\
One file per source, so styles never collide. The ending of the file name says which source it is for:\r\n\
    sunset.infobar.scss   -> Style list of the Neko Info Bar\r\n\
    sunset.chat.scss      -> Style list of Neko Chat\r\n\
    sunset.alerts.scss    -> Style list of Neko Alerts\r\n\
(.css works the same as .scss. An underscore works as well: sunset_chat.scss, sunset_infobar.css, ...)\r\n\
The part before the ending is the style's id: \"sunset\". Letters, digits, - and _ only.\r\n\
Use the same id for the three files to get one matching style in all three sources. A file without an ending\r\n\
(sunset.scss) is offered to all three sources.\r\n\
\r\n\
Names must not be one of the built-in ids (classic, glass, card, ...). _template.scss is a ready-made starting point: copy it and rename the copy. Files starting with _ are partials that you can\r\n\
@import from a .scss file; they are not styles by themselves.\r\n\
\r\n\
Give the style a nicer name in the list with a first line like:   /* name: My Style */   or   // name: My Style\r\n\
\r\n\
Select the elements of the style like the built-in ones do:\r\n\
    #info-bar[data-theme='sunset']        the Neko Info Bar\r\n\
    #chat-overlay[data-theme='sunset']    Neko Chat\r\n\
    #alerts-overlay[data-theme='sunset']  Neko Alerts\r\n\
In .scss files you also get   $theme   (the id as a string) so you can write  #info-bar[data-theme='#{$theme}'] { ... }\r\n\
\r\n\
The colors, font and font size chosen in the source's properties arrive as CSS variables on those same elements,\r\n\
for example --background-color, --accent-color, --text-color, --text-accent-color, --font, --font-size.\r\n\
Look at the built-in styles in the plugin's source (assets/styles/*.scss) for every class that can be styled.\r\n\
\r\n\
In a source\'s properties, \"Import style from a file\" picks a .css or .scss file anywhere on your computer, and \"Import style from a URL\" takes a\r\n\
https:// address of one (for example a raw GitHub link). The imported style is added to the Style list and selected.\r\n\
A URL is downloaded again every few minutes. Tick \"Remove the imported style\" to empty both boxes and go back to Classic.\r\n\
\r\n\
After saving a file: in OBS open the source's properties and click \"Refresh cache of current page\" on the browser\r\n\
source (or just toggle the source); reopen the properties to see a new style in the list.\r\n\
A .scss file with an error is skipped, and the reason is written in the OBS log (lines starting with\r\n\
[neko-overlays-plugin]).\r\n";

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && !id.starts_with(|c: char| c == '-' || c == '_')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The ids that the file's own selectors use: [data-theme='cheyenne'] gives "cheyenne". Selectors that are built with
/// SCSS interpolation (#{$theme}) are skipped, because they follow the file name by themselves.
fn theme_ids_in(source: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    let mut rest = source;
    while let Some(pos) = rest.find("data-theme") {
        rest = &rest[pos + "data-theme".len()..];
        let Some(t) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let t = t.trim_start();
        let Some(quote) = t.chars().next().filter(|c| *c == '\'' || *c == '"') else {
            continue;
        };
        let t = &t[1..];
        let Some(end) = t.find(quote) else {
            continue;
        };
        let id = &t[..end];
        if !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && !ids.iter().any(|known| known == id)
        {
            ids.push(id.to_string());
        }
    }
    ids
}

/// A file whose selectors all use one id that is not the file's name (theme.css with [data-theme='cheyenne']) is made to
/// follow the name, so that the style that gets selected is the one the file styles.
fn retarget(source: String, id: &str) -> String {
    let ids = theme_ids_in(&source);
    if ids.len() == 1 && ids[0] != id {
        let from = &ids[0];
        return source
            .replace(
                &format!("data-theme='{from}'"),
                &format!("data-theme='{id}'"),
            )
            .replace(
                &format!("data-theme=\"{from}\""),
                &format!("data-theme=\"{id}\""),
            );
    }
    source
}

fn pretty(id: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in id.chars() {
        if c == '-' || c == '_' {
            out.push(' ');
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// `/* name: Foo */` or `// name: Foo` somewhere in the first lines.
fn label_from(source: &str) -> Option<String> {
    for line in source.lines().take(8) {
        let line = line.trim();
        let line = line
            .trim_start_matches("/*")
            .trim_start_matches("//")
            .trim_end_matches("*/")
            .trim();
        let Some(rest) = line.strip_prefix("name:") else {
            continue;
        };
        let name: String = rest
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(40)
            .collect();
        let name = name.trim().to_string();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

fn load_file(path: &Path, id: &str, kind: Option<Kind>, is_scss: bool) -> Option<UserTheme> {
    let source = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => {
            log_msg(&format!(
                "[neko-overlays-plugin] custom style {}: cannot read it ({e})",
                path.display()
            ));
            return None;
        }
    };
    let label = label_from(&source).unwrap_or_else(|| pretty(id));
    let source = retarget(source, id);

    let css = if is_scss {
        // $theme is the file's id, so one file can be renamed without editing it.
        let prepared = format!("$theme: '{id}';\n{source}");
        let mut options = grass::Options::default();
        if let Some(dir) = path.parent() {
            options = options.load_path(dir);
        }
        match grass::from_string(prepared, &options) {
            Ok(css) => css,
            Err(e) => {
                log_msg(&format!(
                    "[neko-overlays-plugin] custom style {} has an error and is skipped: {e}",
                    path.display()
                ));
                return None;
            }
        }
    } else {
        source
    };

    // The CSS goes inside a <link> stylesheet, so nothing here can escape it. Only the string below matters.
    Some(UserTheme {
        id: id.to_string(),
        label,
        kind,
        css,
    })
}

/// Every usable user style, built-in ids excluded.
pub fn list() -> Vec<UserTheme> {
    let mut themes: Vec<UserTheme> = Vec::new();

    for dir in folders() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<(String, Option<Kind>, PathBuf, bool)> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            let is_scss = match ext.to_ascii_lowercase().as_str() {
                "scss" => true,
                "css" => false,
                _ => continue,
            };
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let (id, kind) = split_stem(stem);
            if !valid_id(id) {
                continue;
            }
            files.push((id.to_string(), kind, path, is_scss));
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));

        for (id, kind, path, is_scss) in files {
            if themes.len() >= MAX_THEMES {
                break;
            }
            if crate::server::THEMES
                .iter()
                .any(|(built_in, _)| *built_in == id)
                || themes.iter().any(|t| t.id == id && t.kind == kind)
            {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let modified = meta.modified().ok();

            // Re-read (and re-compile) only when the file changed. An @import-ed partial that changes alone is only
            // noticed when the main file is saved too, or after restarting OBS.
            let cached = cache().lock().ok().and_then(|all| {
                all.get(&path).and_then(|c| {
                    (c.modified == modified && c.len == meta.len()).then(|| c.theme.clone())
                })
            });
            let theme = match cached {
                Some(theme) => theme,
                None => {
                    let theme = load_file(&path, &id, kind, is_scss);
                    if let Ok(mut all) = cache().lock() {
                        all.insert(
                            path.clone(),
                            Cached {
                                modified,
                                len: meta.len(),
                                theme: theme.clone(),
                            },
                        );
                    }
                    theme
                }
            };
            if let Some(theme) = theme {
                themes.push(theme);
            }
        }
    }
    themes
}

// ───────────── styles from a URL ─────────────
//
// A web address typed or pasted in the "Style from a file" box (http:// or https://, a .css or .scss file, for example
// a raw GitHub or gist link). The page asks this plugin for it at /api/style?k=<key>; the download happens there, on the
// web server's thread, so OBS itself never waits for the network. Only URLs that are set in a source's properties can
// be asked for, and the key (not the URL) is what the page sends.

struct Remote {
    url: String,
    fetched: Option<(Instant, Result<String, String>)>,
}

static REMOTE: OnceLock<Mutex<HashMap<String, Remote>>> = OnceLock::new();

fn remote() -> &'static Mutex<HashMap<String, Remote>> {
    REMOTE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn is_url(text: &str) -> bool {
    let text = text.trim().to_ascii_lowercase();
    text.starts_with("http://") || text.starts_with("https://")
}

/// A GitHub "blob" page shows the file inside a web page; the raw address is the file itself.
fn normalize_url(url: &str) -> String {
    let url = url.trim();
    for prefix in ["https://github.com/", "http://github.com/"] {
        if let Some(rest) = url.strip_prefix(prefix) {
            let parts: Vec<&str> = rest.splitn(5, '/').collect();
            if parts.len() == 5 && parts[2] == "blob" {
                return format!(
                    "https://raw.githubusercontent.com/{}/{}/{}/{}",
                    parts[0], parts[1], parts[3], parts[4]
                );
            }
        }
    }
    url.to_string()
}

fn url_key(url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The part of the URL's path after the last slash, without ?query and #fragment.
fn url_file_name(url: &str) -> String {
    let without = url.split(['?', '#']).next().unwrap_or("");
    let after_scheme = without.split_once("://").map_or(without, |(_, rest)| rest);
    let path = after_scheme.split_once('/').map_or("", |(_, path)| path);
    path.rsplit('/').next().unwrap_or("").to_string()
}

fn url_is_scss(url: &str) -> bool {
    url_file_name(url).to_ascii_lowercase().ends_with(".scss")
}

/// The id for a URL style: the file name without extension and ending, else "custom".
fn url_id(url: &str) -> String {
    let name = url_file_name(url);
    let stem = name
        .rsplit_once('.')
        .map_or(name.as_str(), |(stem, _)| stem);
    let (stem, _) = split_stem(stem);
    // A built-in id is fine here: the imported file is loaded after the built-in styles, so it adds to or overrides them.
    if valid_id(stem) {
        stem.to_string()
    } else {
        String::from("custom")
    }
}

fn compile_scss(source: &str, id: &str, dir: Option<&Path>) -> Result<String, String> {
    let prepared = format!("$theme: '{id}';\n{source}");
    let mut options = grass::Options::default();
    if let Some(dir) = dir {
        options = options.load_path(dir);
    }
    grass::from_string(prepared, &options).map_err(|e| e.to_string())
}

fn download(url: &str) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", "neko-overlays-plugin")
        .set("Accept", "text/css, text/x-scss, text/plain, */*")
        .call()
        .map_err(|error| match error {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            other => other.to_string(),
        })?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(String::from("bigger than 512 KB"));
    }
    let source = String::from_utf8(bytes).map_err(|_| String::from("not UTF-8 text"))?;
    if source.trim_start().starts_with('<') {
        return Err(String::from(
            "that address is a web page, not a stylesheet (for GitHub or a gist use the Raw link)",
        ));
    }
    let ids = theme_ids_in(&source);
    log_msg(&format!(
        "[neko-overlays-plugin] style from URL {url}: downloaded {} bytes; its selectors use data-theme: {}",
        source.len(),
        if ids.is_empty() { String::from("(none written out)") } else { ids.join(", ") }
    ));
    let source = retarget(source, &url_id(url));
    if url_is_scss(url) {
        // an @import of other files cannot work here: only the one downloaded file is known
        compile_scss(&source, &url_id(url), None)
    } else {
        Ok(source)
    }
}

/// Remember a URL from the properties and forget what was downloaded for it, so pressing OK downloads it again.
/// Returns the key the page uses to ask for it, or None when too many different URLs are in use.
fn register_url(url: &str) -> Option<String> {
    let key = url_key(url);
    let mut all = remote().lock().ok()?;
    if !all.contains_key(&key) && all.len() >= MAX_REMOTE {
        return None;
    }
    all.insert(
        key.clone(),
        Remote {
            url: url.to_string(),
            fetched: None,
        },
    );
    Some(key)
}

/// The CSS for a registered key (downloading and compiling it when needed). A failure comes back as a CSS comment
/// that says why, so it shows up in the browser's tools, and it is written to the OBS log once per attempt.
pub fn remote_css(key: &str) -> Option<String> {
    let url = {
        let all = remote().lock().ok()?;
        let entry = all.get(key)?;
        if let Some((when, result)) = &entry.fetched {
            let limit = if result.is_ok() {
                REMOTE_FRESH
            } else {
                REMOTE_RETRY
            };
            if when.elapsed() < limit {
                return Some(match result {
                    Ok(css) => css.clone(),
                    Err(why) => format!("/* style from URL failed: {why} */"),
                });
            }
        }
        entry.url.clone()
    };

    let result = download(&url);
    if let Err(why) = &result {
        log_msg(&format!(
            "[neko-overlays-plugin] style from URL {url}: {why}"
        ));
    }
    let css = match &result {
        Ok(css) => css.clone(),
        Err(why) => format!("/* style from URL failed: {why} */"),
    };
    if let Ok(mut all) = remote().lock() {
        if let Some(entry) = all.get_mut(key) {
            entry.fetched = Some((Instant::now(), result));
        }
    }
    Some(css)
}

/// The id of a picked file: its name without extension and source ending, else "custom".
fn picked_id(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let (stem, _) = split_stem(stem);
    if valid_id(stem) {
        stem.to_string()
    } else {
        String::from("custom")
    }
}

/// A file picked in a source's properties ("Style file"), outside the themes folders. Returns (id, css).
/// The id is the file name; use it in the selectors, e.g. #info-bar[data-theme='my-style'].
fn load_picked(path_text: &str) -> Option<(String, String)> {
    let path = PathBuf::from(path_text.trim());
    let is_scss = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("scss") => true,
        Some("css") => false,
        _ => {
            log_msg("[neko-overlays-plugin] style file: pick a .css or .scss file");
            return None;
        }
    };
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        log_msg("[neko-overlays-plugin] style file: not a file, or bigger than 512 KB");
        return None;
    }
    let id = picked_id(&path);
    let theme = load_file(&path, &id, None, is_scss)?;
    Some((id, theme.css))
}

// ───────────── what is imported into a source ─────────────
//
// An imported style (a URL or a file) is also entered in that source's Style list and selected there, so the list shows
// what is in use instead of "Classic". The entries are remembered per source (the settings pointer is the owner).

struct Imported {
    kind: Kind,
    id: String,
    label: String,
}

static IMPORTED: OnceLock<Mutex<HashMap<usize, Imported>>> = OnceLock::new();

fn imported() -> &'static Mutex<HashMap<usize, Imported>> {
    IMPORTED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The imported styles of one kind of source, as (id, label), for its Style list.
pub fn imported_for(kind: Kind) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    if let Ok(all) = imported().lock() {
        for entry in all.values() {
            if entry.kind == kind && !out.iter().any(|(id, _)| *id == entry.id) {
                out.push((entry.id.clone(), entry.label.clone()));
            }
        }
    }
    out.sort();
    out
}

fn remember(owner: usize, kind: Kind, id: &str, label: &str) {
    if let Ok(mut all) = imported().lock() {
        all.insert(
            owner,
            Imported {
                kind,
                id: id.to_string(),
                label: label.to_string(),
            },
        );
    }
}

/// True when this source had an imported style that is now gone.
fn forget(owner: usize) -> bool {
    imported()
        .lock()
        .map(|mut all| all.remove(&owner).is_some())
        .unwrap_or(false)
}

unsafe fn read_setting(settings: *mut obs_data_t, name: &CStr) -> String {
    CStr::from_ptr(obs_data_get_string(settings, name.as_ptr()))
        .to_string_lossy()
        .trim()
        .trim_matches(|c: char| c == '"' || c == '\'')
        .to_string()
}

unsafe fn set_setting(settings: *mut obs_data_t, name: &CStr, value: &str) {
    if let Ok(value) = CString::new(value) {
        obs_data_set_string(settings, name.as_ptr(), value.as_ptr());
    }
}

/// The URL box wins; a URL typed into the file box (where OBS lets you) works too.
unsafe fn wanted_from(settings: *mut obs_data_t) -> String {
    let url_field = read_setting(settings, c"theme_url");
    if url_field.is_empty() {
        read_setting(settings, c"theme_file")
    } else {
        url_field
    }
}

/// A web address that is complete enough to try (a host with a dot), so half-typed text is not tried.
fn plausible_url(text: &str) -> bool {
    if !is_url(text) {
        return false;
    }
    let rest = text.trim().split_once("://").map_or("", |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    host.contains('.') || host.starts_with("localhost")
}

/// (id, label) of what the boxes point at, without reading or downloading anything.
fn describe(wanted: &str) -> Option<(String, String)> {
    if plausible_url(wanted) {
        let id = url_id(&normalize_url(wanted));
        let label = format!("{} (from URL)", pretty(&id));
        return Some((id, label));
    }
    let lower = wanted.to_ascii_lowercase();
    if !wanted.is_empty()
        && !is_url(wanted)
        && (lower.ends_with(".css") || lower.ends_with(".scss"))
    {
        let id = picked_id(Path::new(wanted));
        let label = format!("{} (from file)", pretty(&id));
        return Some((id, label));
    }
    None
}

/// What a source's page should use: the imported style (URL or file) if there is one, else the chosen Style.
/// Returns (theme id, css to inject or null). An imported style is also selected in the Style list.
pub unsafe fn resolve(
    kind: Kind,
    settings: *mut obs_data_t,
    chosen: String,
) -> (String, serde_json::Value) {
    let wanted = wanted_from(settings);
    let owner = settings as usize;

    if !wanted.is_empty()
        && !is_url(&wanted)
        && !wanted.contains(['/', '\\'])
        && wanted.contains('.')
    {
        log_msg(&format!(
            "[neko-overlays-plugin] style \"{wanted}\" is not a web address (start it with https://) and not a file path"
        ));
    }

    if plausible_url(&wanted) {
        let url = normalize_url(&wanted);
        if let Some(key) = register_url(&url) {
            let id = url_id(&url);
            remember(owner, kind, &id, &format!("{} (from URL)", pretty(&id)));
            set_setting(settings, c"theme", &id);
            log_msg(&format!(
                "[neko-overlays-plugin] style from URL: {url} (selected as \"{id}\")"
            ));
            // The page loads it as a stylesheet from this plugin; t= makes the browser ask again after every change.
            let stamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let href = format!("/api/style?k={key}&t={stamp}");
            return (id, serde_json::json!({ "href": href }));
        }
        log_msg("[neko-overlays-plugin] style from URL: too many different URLs in use");
    } else if !wanted.is_empty() && !is_url(&wanted) {
        if let Some((id, css)) = load_picked(&wanted) {
            remember(owner, kind, &id, &format!("{} (from file)", pretty(&id)));
            set_setting(settings, c"theme", &id);
            log_msg(&format!(
                "[neko-overlays-plugin] style from file {wanted} (selected as \"{id}\")"
            ));
            return (id, serde_json::Value::String(css));
        }
    }

    // Nothing imported (or it failed): a Style that was only there because of the import goes back to Classic.
    if forget(owner) {
        set_setting(settings, c"theme", "classic");
        return (String::from("classic"), serde_json::Value::Null);
    }
    (chosen, serde_json::Value::Null)
}

/// Runs when the URL box or the file box changes: puts the imported style in the Style list and selects it, so the
/// list shows it right away. Returns true to make OBS redraw the properties.
unsafe fn on_import_modified(kind: Kind, settings: *mut obs_data_t) -> bool {
    let wanted = wanted_from(settings);
    let owner = settings as usize;
    match describe(&wanted) {
        Some((id, label)) => {
            remember(owner, kind, &id, &label);
            set_setting(settings, c"theme", &id);
            true
        }
        None if wanted.is_empty() && forget(owner) => {
            set_setting(settings, c"theme", "classic");
            true
        }
        None => false,
    }
}

unsafe extern "C" fn modified_bar(
    _: *mut obs_properties_t,
    _: *mut obs_property_t,
    settings: *mut obs_data_t,
) -> bool {
    on_import_modified(Kind::Bar, settings)
}

unsafe extern "C" fn modified_chat(
    _: *mut obs_properties_t,
    _: *mut obs_property_t,
    settings: *mut obs_data_t,
) -> bool {
    on_import_modified(Kind::Chat, settings)
}

unsafe extern "C" fn modified_alerts(
    _: *mut obs_properties_t,
    _: *mut obs_property_t,
    settings: *mut obs_data_t,
) -> bool {
    on_import_modified(Kind::Alerts, settings)
}

/// The tick box that empties both import boxes (OBS's Browse box cannot be typed in, so it could not be emptied).
unsafe extern "C" fn on_clear(
    _: *mut obs_properties_t,
    _: *mut obs_property_t,
    settings: *mut obs_data_t,
) -> bool {
    if !obs_data_get_bool(settings, c"theme_clear".as_ptr()) {
        return false;
    }
    set_setting(settings, c"theme_url", "");
    set_setting(settings, c"theme_file", "");
    obs_data_set_bool(settings, c"theme_clear".as_ptr(), false);
    forget(settings as usize);
    set_setting(settings, c"theme", "classic");
    true
}

/// The "Style from a URL" box, the "Style from a file" box with a Browse button, and the tick box that removes the import,
/// for the properties of every source.
pub unsafe fn add_file_property(props: *mut obs_properties_t, kind: Kind) {
    let modified: unsafe extern "C" fn(
        *mut obs_properties_t,
        *mut obs_property_t,
        *mut obs_data_t,
    ) -> bool = match kind {
        Kind::Bar => modified_bar,
        Kind::Chat => modified_chat,
        Kind::Alerts => modified_alerts,
    };

    // 0 = OBS_TEXT_DEFAULT
    let url = obs_properties_add_text(
        props,
        c"theme_url".as_ptr(),
        c"Import style from a URL (https://...css or .scss, then it is selected above)".as_ptr(),
        0,
    );
    obs_property_set_modified_callback(url, Some(modified));

    // 0 = OBS_PATH_FILE (pick one existing file)
    let file = obs_properties_add_path(
        props,
        c"theme_file".as_ptr(),
        c"Import style from a file (.css or .scss, then it is selected above)".as_ptr(),
        0,
        c"Style files (*.css *.scss);;All files (*.*)".as_ptr(),
        std::ptr::null(),
    );
    obs_property_set_modified_callback(file, Some(modified));

    let clear = obs_properties_add_bool(
        props,
        c"theme_clear".as_ptr(),
        c"Remove the imported style (empties both boxes above, back to Classic)".as_ptr(),
    );
    obs_property_set_modified_callback(clear, Some(on_clear));
}

/// The styles one source can use. A file made for that source wins over a file for all of them with the same id.
pub fn list_for(kind: Kind) -> Vec<UserTheme> {
    let all = list();
    let mut out: Vec<UserTheme> = Vec::new();
    for theme in all.iter().filter(|t| t.kind == Some(kind)) {
        out.push(theme.clone());
    }
    for theme in all.iter().filter(|t| t.kind.is_none()) {
        if !out.iter().any(|t| t.id == theme.id) {
            out.push(theme.clone());
        }
    }
    out
}

pub fn exists(kind: Kind, id: &str) -> bool {
    valid_id(id) && list_for(kind).iter().any(|t| t.id == id)
}

/// The styles of one source as one stylesheet, to put after that source's built-in stylesheet.
pub fn css(kind: Kind) -> String {
    let mut out = String::new();
    for theme in list_for(kind) {
        out.push_str(&format!("\n/* custom style: {} */\n", theme.id));
        out.push_str(&theme.css);
        out.push('\n');
    }
    out
}

#[allow(unused)]
type Opaque = *mut c_void;
