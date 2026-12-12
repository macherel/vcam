// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backgrounds downloaded from a link, optionally refreshed: "live" backgrounds such as webcam
//! snapshots published every few minutes.
//!
//! A link is an `http://` or `https://` URL, a `file://` URL, or the path of a local file
//! (absolute, or starting with `~` for the home folder): see [`Source`].
//!
//! The link may contain the current local date and time: `{YYYY}`, `{YY}`, `{MM}`, `{DD}`,
//! `{hh}`, `{mm}`. With a refresh interval of N minutes, time is divided into N-minute slots
//! (from midnight) and the link is filled in with the start of the current slot, e.g. `{hh}-{mm}`
//! is `17-20` at 17:24 with a 10-minute interval. Sites often publish a slot a few minutes late,
//! so a missing image (HTTP 403/404) falls back to the previous slots.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::background::{self, Background};
use crate::control::Shared;

/// Largest accepted download.
pub const MAX_DOWNLOAD: usize = 300 * 1024 * 1024;
/// Refresh interval range, in minutes.
pub const REFRESH_RANGE: std::ops::RangeInclusive<u32> = 1..=1440;
/// How many slots to go back when the newest images aren't published.
const FALLBACK_SLOTS: i64 = 6;
/// How often to retry a slot that isn't published yet, or a failed download.
const RETRY: Duration = Duration::from_secs(60);

/// A background re-downloaded from a link at regular intervals.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LiveBackground {
    /// The link, with optional `{YYYY}`, `{YY}`, `{MM}`, `{DD}`, `{hh}`, `{mm}` placeholders for
    /// the current local date and time.
    #[schema(example = "https://example.com/webcam/{YYYY}/{MM}/{DD}/{hh}-{mm}.jpg")]
    pub url: String,
    /// Minutes between updates, 1-1440. `{mm}` is rounded down to a multiple of it (from
    /// midnight).
    #[schema(minimum = 1, maximum = 1440, example = 10)]
    pub refresh_minutes: u32,
}

impl LiveBackground {
    /// Checks the link and the interval.
    pub fn validate(&self) -> Result<(), String> {
        check_url(&self.url)?;
        if !REFRESH_RANGE.contains(&self.refresh_minutes) {
            return Err(format!(
                "refresh_minutes must be between {} and {}",
                REFRESH_RANGE.start(),
                REFRESH_RANGE.end()
            ));
        }
        Ok(())
    }
}

/// A name for a link: its last meaningful path segment without placeholders, e.g.
/// `GrenobleBastille` for `https://host/GrenobleBastille/{YYYY}/{MM}/{DD}/hd/{hh}-{mm}.jpg`.
/// Longest default name, in characters.
const MAX_NAME: usize = 80;

pub fn default_name(url: &str) -> String {
    let decoded = url
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("file://"))
        .and_then(|_| file_url_path(&url[7..]).ok())
        .map(|p| p.to_string_lossy().into_owned());
    let url = decoded.as_deref().unwrap_or(url);
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let mut parts = rest.split(['/', '\\']);
    let host = parts.next().unwrap_or(rest);
    let segment = parts
        .filter(|p| !p.contains('{'))
        .map(|p| p.rsplit_once('.').map_or(p, |(stem, _)| stem))
        .rfind(|p| p.chars().filter(|c| c.is_alphabetic()).count() >= 3);
    segment.unwrap_or(host).chars().take(MAX_NAME).collect()
}

/// What a live background is showing (see `GET /api/status`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, ToSchema)]
pub struct LiveStatus {
    /// The link of the image shown (placeholders filled in), `null` before the first download.
    pub url: Option<String>,
    /// Start of the time slot of the image shown (unix seconds), `null` before the first
    /// download.
    pub slot: Option<i64>,
    /// Why the last update failed, `null` if it worked (or the next image just isn't
    /// published yet).
    pub error: Option<String>,
}

/// Where a link (placeholders filled in) points to.
#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    /// An `http://` or `https://` URL.
    Http(String),
    /// A local file: a `file://` URL, or a path that is absolute or starts with `~`.
    File(PathBuf),
}

const LINK_KINDS: &str = "the link must start with http://, https:// or file://, or be the full \
                          path of a file (or start with ~)";

impl Source {
    pub fn of(link: &str) -> Result<Self, String> {
        let lower = link.get(..8).unwrap_or(link).to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            return Ok(Self::Http(link.to_string()));
        }
        if lower.starts_with("file://") {
            return file_url_path(&link[7..]).map(Self::File);
        }
        if let Some(rest) = link.strip_prefix('~') {
            let rest = rest.trim_start_matches(['/', '\\']);
            if rest.len() < link.len() - 1 || link == "~" {
                let home = std::env::home_dir().ok_or("no home folder to look for ~ in")?;
                return Ok(Self::File(home.join(rest)));
            }
        }
        let path = Path::new(link);
        if path.is_absolute() {
            return Ok(Self::File(path.to_path_buf()));
        }
        Err(LINK_KINDS.into())
    }
}

/// The path of a `file://` URL (what follows `file://`): `/path`, `localhost/path`, on Windows
/// `/C:/path`; `%XX` escapes decoded.
fn file_url_path(rest: &str) -> Result<PathBuf, String> {
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return Err("a file:// link must be file:///full/path (no other host)".into());
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (
            bytes[i],
            bytes.get(i + 1).copied().and_then(hex),
            bytes.get(i + 2).copied().and_then(hex),
        ) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    let path = String::from_utf8(out).map_err(|_| "the file:// link is not valid UTF-8")?;
    // file:///C:/x on Windows.
    #[cfg(windows)]
    let path = match path.as_bytes() {
        [b'/', d, b':', ..] if d.is_ascii_alphabetic() => path[1..].to_string(),
        _ => path,
    };
    Ok(PathBuf::from(path))
}

/// Checks that `url` is a supported link (see [`Source`]) with only known placeholders.
pub fn check_url(url: &str) -> Result<(), String> {
    Source::of(&expand(url, &LocalTime::default())?).map(|_| ())
}

/// Whether the link contains placeholders.
pub fn is_template(url: &str) -> bool {
    url.contains('{')
}

/// A broken-down local time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1-12.
    pub month: u32,
    /// 1-31.
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl LocalTime {
    /// `t` (unix seconds) in the local time zone.
    pub fn at(t: i64) -> Self {
        unsafe extern "C" {
            /// Re-reads the time zone (e.g. after a change of `/etc/localtime`).
            #[cfg_attr(windows, link_name = "_tzset")]
            fn tzset();
        }
        // SAFETY: localtime_r/localtime_s get valid pointers; tm is plain data.
        unsafe {
            tzset();
            let mut tm: libc::tm = std::mem::zeroed();
            let tt = t as libc::time_t;
            #[cfg(unix)]
            let ok = !libc::localtime_r(&tt, &mut tm).is_null();
            #[cfg(windows)]
            let ok = libc::localtime_s(&mut tm, &tt) == 0;
            if !ok {
                return Self::default();
            }
            Self {
                year: tm.tm_year + 1900,
                month: (tm.tm_mon + 1) as u32,
                day: tm.tm_mday as u32,
                hour: tm.tm_hour as u32,
                minute: tm.tm_min as u32,
                second: tm.tm_sec as u32,
            }
        }
    }
}

/// Fills the placeholders of `url` in with `t`.
pub fn expand(url: &str, t: &LocalTime) -> Result<String, String> {
    let mut out = String::with_capacity(url.len());
    let mut rest = url;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let close = after
            .find('}')
            .ok_or_else(|| format!("unclosed \"{{\" in the link: {}", &rest[open..]))?;
        let value = match &after[..close] {
            "YYYY" => format!("{:04}", t.year),
            "YY" => format!("{:02}", t.year.rem_euclid(100)),
            "MM" => format!("{:02}", t.month),
            "DD" => format!("{:02}", t.day),
            "hh" => format!("{:02}", t.hour),
            "mm" => format!("{:02}", t.minute),
            other => {
                return Err(format!(
                    "unknown placeholder {{{other}}} in the link (use {{YYYY}}, {{YY}}, {{MM}}, \
                     {{DD}}, {{hh}}, {{mm}})"
                ));
            }
        };
        out.push_str(&value);
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Start of the `minutes`-long slot (counted from local midnight) that contains `t`.
pub fn slot_start(t: i64, minutes: u32, local: impl Fn(i64) -> LocalTime) -> i64 {
    let lt = local(t);
    let minute_of_day = lt.hour * 60 + lt.minute;
    t - i64::from((minute_of_day % minutes.max(1)) * 60 + lt.second)
}

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// Why a download failed.
#[derive(Debug)]
pub enum DownloadError {
    /// The server answered with this HTTP status.
    Status(u16),
    /// There is no such local file.
    NoFile(PathBuf),
    TooLarge,
    Other(String),
}

impl DownloadError {
    /// The image isn't there (yet): worth trying an older slot.
    pub fn is_missing(&self) -> bool {
        matches!(self, Self::Status(403 | 404 | 410) | Self::NoFile(_))
    }
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status(code) => write!(f, "the server answered HTTP {code}"),
            Self::NoFile(path) => write!(f, "there is no file {}", path.display()),
            Self::TooLarge => write!(f, "the file is larger than 300 MB"),
            Self::Other(e) => write!(f, "{e}"),
        }
    }
}

/// Downloads a link (see [`Source`]), up to [`MAX_DOWNLOAD`] bytes.
pub fn download(url: &str) -> Result<Vec<u8>, DownloadError> {
    let body = match Source::of(url).map_err(DownloadError::Other)? {
        Source::Http(url) => download_http(&url)?,
        Source::File(path) => read_file(&path)?,
    };
    if body.is_empty() {
        return Err(DownloadError::Other(
            "the link leads to an empty file".into(),
        ));
    }
    Ok(body)
}

/// Reads a local file, up to [`MAX_DOWNLOAD`] bytes.
fn read_file(path: &Path) -> Result<Vec<u8>, DownloadError> {
    use std::io::Read;
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => DownloadError::NoFile(path.to_path_buf()),
        _ => DownloadError::Other(format!("reading {} failed: {e}", path.display())),
    };
    let file = std::fs::File::open(path).map_err(failed)?;
    if !file.metadata().map_err(failed)?.is_file() {
        return Err(DownloadError::Other(format!(
            "{} is not a file",
            path.display()
        )));
    }
    let mut body = Vec::new();
    file.take(MAX_DOWNLOAD as u64 + 1)
        .read_to_end(&mut body)
        .map_err(failed)?;
    if body.len() > MAX_DOWNLOAD {
        return Err(DownloadError::TooLarge);
    }
    Ok(body)
}

fn download_http(url: &str) -> Result<Vec<u8>, DownloadError> {
    let failed = |e: ureq::Error| match e {
        ureq::Error::StatusCode(code) => DownloadError::Status(code),
        ureq::Error::BodyExceedsLimit(_) => DownloadError::TooLarge,
        e => DownloadError::Other(format!("downloading failed: {e}")),
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(120)))
        .user_agent(concat!("vcam/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    agent
        .get(url)
        .call()
        .map_err(failed)?
        .into_body()
        .with_config()
        .limit(MAX_DOWNLOAD as u64)
        .read_to_vec()
        .map_err(failed)
}

/// A downloaded image of a live background.
#[derive(Debug)]
pub struct Fetched {
    pub url: String,
    pub slot: i64,
    pub bytes: Vec<u8>,
}

/// Downloads the newest image of `live` at time `now`: the current slot's, or if it isn't
/// published, the newest of the previous slots that is newer than `after` (at most
/// [`FALLBACK_SLOTS`] back).
pub fn fetch_newest(
    live: &LiveBackground,
    now: i64,
    after: Option<i64>,
    local: impl Fn(i64) -> LocalTime,
    get: impl Fn(&str) -> Result<Vec<u8>, DownloadError>,
) -> Result<Fetched, DownloadError> {
    let step = i64::from(live.refresh_minutes) * 60;
    let mut slot = slot_start(now, live.refresh_minutes, &local);
    let mut tried: Vec<String> = Vec::new();
    let mut last_err = None;
    for _ in 0..=FALLBACK_SLOTS {
        if after.is_some_and(|a| slot <= a) {
            break;
        }
        let url = expand(&live.url, &local(slot)).map_err(DownloadError::Other)?;
        if !tried.contains(&url) {
            match get(&url) {
                Ok(bytes) => return Ok(Fetched { url, slot, bytes }),
                Err(e) if e.is_missing() => last_err = Some(e),
                Err(e) => return Err(e),
            }
            tried.push(url);
        }
        // The previous slot (re-aligned, in case of a daylight saving change).
        slot = slot_start(slot - step, live.refresh_minutes, &local);
    }
    Err(last_err.unwrap_or(DownloadError::Status(404)))
}

/// Keeps the live background up to date, on its own thread.
pub fn spawn(shared: Arc<Shared>) {
    let run = move || {
        let mut last_try: Option<(LiveBackground, Instant)> = None;
        loop {
            std::thread::sleep(Duration::from_secs(5));
            let Some(live) = shared.settings().effective().live_background else {
                last_try = None;
                continue;
            };
            let now = now();
            let shown = shared.status().live_background.and_then(|s| s.slot);
            let wanted = slot_start(now, live.refresh_minutes, LocalTime::at);
            if shown.is_some_and(|s| s >= wanted) {
                continue;
            }
            if let Some((l, at)) = &last_try
                && *l == live
                && at.elapsed() < RETRY
            {
                continue;
            }
            last_try = Some((live.clone(), Instant::now()));
            refresh(&shared, &live, now, shown);
        }
    };
    if let Err(e) = std::thread::Builder::new()
        .name("live-background".into())
        .spawn(run)
    {
        log::error!("could not start the live background thread: {e}");
    }
}

fn refresh(shared: &Shared, live: &LiveBackground, now: i64, shown: Option<i64>) {
    let result = fetch_newest(live, now, shown, LocalTime::at, download)
        .map_err(|e| (e.is_missing(), e.to_string()))
        .and_then(|f| {
            let (w, h) = shared.frame_size();
            if !background::looks_like_image(&f.bytes) {
                return Err((
                    false,
                    "the link is not a JPEG, PNG, GIF or WebP image".into(),
                ));
            }
            let bytes = Arc::new(f.bytes);
            let bg = Background::from_image_bytes(bytes.clone(), w, h).map_err(|e| (false, e))?;
            Ok((f.url, f.slot, bg, bytes))
        });
    match result {
        Ok((url, slot, bg, bytes)) => {
            log::info!("live background: {url}");
            let status = LiveStatus {
                url: Some(url),
                slot: Some(slot),
                error: None,
            };
            shared.set_live_background_image(live, bg, &bytes, status);
        }
        // Nothing newer published yet: keep the image shown, try again later.
        Err((true, _)) if shown.is_some() => {}
        Err((_, e)) => {
            log::warn!("live background {}: {e}", live.url);
            shared.update_status(|st| {
                if let Some(l) = &mut st.live_background {
                    l.error = Some(e);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake "local time": UTC.
    fn utc(t: i64) -> LocalTime {
        let days = t.div_euclid(86400);
        let secs = t.rem_euclid(86400) as u32;
        // Civil-from-days (Howard Hinnant's algorithm).
        let z = days + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        LocalTime {
            year,
            month,
            day,
            hour: secs / 3600,
            minute: secs / 60 % 60,
            second: secs % 60,
        }
    }

    /// 2026-12-02 17:24:31 UTC.
    const T: i64 = 1_796_232_271;

    #[test]
    fn links_to_local_files() {
        let home = std::env::home_dir().unwrap();
        assert_eq!(
            Source::of("https://x/a.jpg"),
            Ok(Source::Http("https://x/a.jpg".into()))
        );
        assert_eq!(
            Source::of("HTTP://x/a.jpg"),
            Ok(Source::Http("HTTP://x/a.jpg".into()))
        );
        #[cfg(unix)]
        {
            assert_eq!(
                Source::of("/tmp/a b.jpg"),
                Ok(Source::File("/tmp/a b.jpg".into()))
            );
            assert_eq!(
                Source::of("file:///tmp/a%20b.jpg"),
                Ok(Source::File("/tmp/a b.jpg".into()))
            );
            assert_eq!(
                Source::of("file://localhost/tmp/a.jpg"),
                Ok(Source::File("/tmp/a.jpg".into()))
            );
        }
        #[cfg(windows)]
        {
            assert_eq!(
                Source::of(r"C:\x\a.jpg"),
                Ok(Source::File(r"C:\x\a.jpg".into()))
            );
            assert_eq!(
                Source::of("file:///C:/x/a%20b.jpg"),
                Ok(Source::File("C:/x/a b.jpg".into()))
            );
        }
        assert_eq!(
            Source::of("~/Pictures/a.jpg"),
            Ok(Source::File(home.join("Pictures/a.jpg")))
        );
        assert!(Source::of("file://server/a.jpg").is_err());
        assert!(Source::of("ftp://x/a.jpg").is_err());
        assert!(Source::of("Pictures/a.jpg").is_err());
        assert!(Source::of("~bob/a.jpg").is_err());
        assert!(check_url("~/cams/{hh}-{mm}.jpg").is_ok());
        assert!(check_url("~/cams/{HH}.jpg").is_err());
        assert_eq!(default_name("~/Pictures/beach.jpg"), "beach");
        assert_eq!(
            default_name("file:///home/me/Pictures/Ski%20trip.png"),
            "Ski trip"
        );
    }

    #[test]
    fn reads_local_files() {
        let dir = std::env::temp_dir().join(format!("vcam-live-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.jpg");
        std::fs::write(&file, b"bytes").unwrap();
        assert_eq!(download(file.to_str().unwrap()).unwrap(), b"bytes");
        let missing = download(dir.join("b.jpg").to_str().unwrap()).unwrap_err();
        assert!(missing.is_missing(), "{missing}");
        assert!(missing.to_string().contains("b.jpg"));
        assert!(!download(dir.to_str().unwrap()).unwrap_err().is_missing());
        std::fs::write(&file, b"").unwrap();
        assert!(download(file.to_str().unwrap()).is_err());
        // A refreshed local file falls back to older slots like a web link.
        let live = LiveBackground {
            url: format!("{}/{{hh}}-{{mm}}.jpg", dir.display()),
            refresh_minutes: 10,
        };
        std::fs::write(dir.join("17-10.jpg"), b"older").unwrap();
        let got = fetch_newest(&live, T, None, utc, download).unwrap();
        assert_eq!(got.bytes, b"older");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn placeholders() {
        assert_eq!(
            utc(T),
            LocalTime {
                year: 2026,
                month: 12,
                day: 2,
                hour: 17,
                minute: 24,
                second: 31
            }
        );
        let url = "https://x/{YYYY}/{MM}/{DD}/hd/{hh}-{mm}.jpg?y={YY}";
        assert_eq!(
            expand(url, &utc(slot_start(T, 10, utc))).unwrap(),
            "https://x/2026/12/02/hd/17-20.jpg?y=26"
        );
        assert_eq!(
            expand("https://x/a.jpg", &utc(T)).unwrap(),
            "https://x/a.jpg"
        );
        assert!(expand("https://x/{hh", &utc(T)).is_err());
        assert!(expand("https://x/{HH}", &utc(T)).is_err());
        assert!(check_url("ftp://x/{hh}").is_err());
        assert!(check_url("https://x/{hh}").is_ok());
    }

    #[test]
    fn slots_start_from_midnight() {
        assert_eq!(utc(slot_start(T, 10, utc)).minute, 20);
        assert_eq!(utc(slot_start(T, 1, utc)).second, 0);
        let hourly = utc(slot_start(T, 60, utc));
        assert_eq!((hourly.hour, hourly.minute), (17, 0));
        let daily = utc(slot_start(T, 1440, utc));
        assert_eq!((daily.day, daily.hour, daily.minute), (2, 0, 0));
        // 7-minute slots restart at midnight: 17:24 is minute 1044 = 149*7 + 1.
        assert_eq!(utc(slot_start(T, 7, utc)).minute, 23);
    }

    #[test]
    fn default_names() {
        assert_eq!(
            default_name("https://s.example/GrenobleBastille/{YYYY}/{MM}/{DD}/hd/{hh}-{mm}.jpg"),
            "GrenobleBastille"
        );
        assert_eq!(
            default_name("https://example.com/img/beach.jpg?x=1"),
            "beach"
        );
        assert_eq!(default_name("https://example.com/{hh}.jpg"), "example.com");
    }

    #[test]
    fn falls_back_to_the_newest_published_slot() {
        let live = LiveBackground {
            url: "https://x/{hh}-{mm}.jpg".into(),
            refresh_minutes: 10,
        };
        let published = ["https://x/16-50.jpg", "https://x/17-00.jpg"];
        let tried = std::cell::RefCell::new(Vec::new());
        let get = |u: &str| {
            tried.borrow_mut().push(u.to_string());
            if published.contains(&u) {
                Ok(u.as_bytes().to_vec())
            } else {
                Err(DownloadError::Status(403))
            }
        };
        let f = fetch_newest(&live, T, None, utc, get).unwrap();
        assert_eq!(f.url, "https://x/17-00.jpg");
        assert_eq!(
            *tried.borrow(),
            [
                "https://x/17-20.jpg",
                "https://x/17-10.jpg",
                "https://x/17-00.jpg"
            ]
        );

        // Nothing newer than what is shown: gives up without going further back.
        tried.borrow_mut().clear();
        let err = fetch_newest(&live, T, Some(f.slot), utc, get).unwrap_err();
        assert!(err.is_missing());
        assert_eq!(tried.borrow().len(), 2);

        // Other errors stop right away.
        let err = fetch_newest(&live, T, None, utc, |_| Err(DownloadError::Status(500)));
        assert!(matches!(err, Err(DownloadError::Status(500))));

        // A link without placeholders is downloaded once per attempt.
        let plain = LiveBackground {
            url: "https://x/latest.jpg".into(),
            refresh_minutes: 5,
        };
        let count = std::cell::Cell::new(0);
        let _ = fetch_newest(&plain, T, None, utc, |_| {
            count.set(count.get() + 1);
            Err(DownloadError::Status(404))
        });
        assert_eq!(count.get(), 1);
    }
}
