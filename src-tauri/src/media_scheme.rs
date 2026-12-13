//! The `media` URI scheme, through which the webview loads thumbnails, covers and previews (#119).
//!
//! It takes the place of Tauri's asset protocol. That one resolves a path on disk before it
//! compares it with its scope: on Windows an address naming `\\server\share\x` makes the app
//! connect to that server, which hands it the user's credential hash. Here a path is compared
//! as text first, and only one that passes is opened:
//! - the pictures and proxies of the cache: `thumbs/<key>/<name>.jpg` and `proxies/<name>.mp4`;
//! - the files the shell let in one by one ([`Served`]): a file the preview plays as it is, and
//!   a cover beside a file.
//!
//! The answer follows a `Range` request, which the player sends to seek.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use percent_encoding::percent_decode_str;
use tauri::http::{header, Response, StatusCode};

use crate::chosen::is_device_path;

/// The scheme's name, as `convertFileSrc(path, "media")` in `ui/src/backend.ts` uses it.
pub const SCHEME: &str = "media";

/// The most bytes one answer carries. The player asks for the rest in further requests.
pub const MAX_CHUNK: u64 = 4 * 1024 * 1024;

/// The largest file sent whole to a request without `Range`. Pictures are far smaller; the
/// player always asks with `Range`. A larger file is refused instead of read into memory.
pub const MAX_WHOLE: u64 = 32 * 1024 * 1024;

/// The files outside the cache that the webview may load, each let in by the shell. A file
/// counts until the app ends, as with the asset protocol before.
#[derive(Debug, Default)]
pub struct Served(Mutex<HashSet<PathBuf>>);

impl Served {
    /// Lets the webview load `path`.
    pub fn let_in(&self, path: PathBuf) {
        self.lock().insert(path);
    }

    fn contains(&self, path: &Path) -> bool {
        self.lock().contains(path)
    }

    fn lock(&self) -> MutexGuard<'_, HashSet<PathBuf>> {
        // A panic while adding leaves at worst a file out.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The path an address names: the part after the host, percent-decoded, as `convertFileSrc`
/// encodes it. Nothing when it is no text.
pub fn path_of(uri_path: &str) -> Option<PathBuf> {
    let encoded = uri_path.strip_prefix('/').unwrap_or(uri_path);
    let text = percent_decode_str(encoded).decode_utf8().ok()?;
    Some(PathBuf::from(text.into_owned()))
}

/// Whether the webview may load `path`, decided on its text alone: nothing on disk is asked.
pub fn may_serve(path: &Path, cache: &Path, served: &Served) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    // On the text, since `components` passes over a `.` inside a path. Both separators, as
    // Windows takes either.
    let plain = text
        .split(['/', '\\'])
        .all(|part| part != "." && part != "..");
    if !path.is_absolute() || !plain || is_device_path(text) {
        return false;
    }
    served.contains(path) || is_cached_media(path, cache)
}

/// `thumbs/<key>/<name>.jpg` or `proxies/<key>.mp4` right below `cache`, with the names the cache
/// gives only: a hex key, and `poster`, `cover` or `strip-NN`. So no Windows device name
/// (`COM1.jpg`), stream (`a.jpg:b.jpg`) or trailing dot or space reaches `open`.
fn is_cached_media(path: &Path, cache: &Path) -> bool {
    let Ok(inside) = path.strip_prefix(cache) else {
        return false;
    };
    let parts: Option<Vec<&str>> = inside
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let is_key = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_hexdigit());
    let is_picture = |stem: &str| {
        matches!(stem, "poster" | "cover")
            || stem
                .strip_prefix("strip-")
                .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
    };
    match parts.as_deref() {
        Some(["thumbs", key, name]) => {
            is_key(key) && name.strip_suffix(".jpg").is_some_and(is_picture)
        }
        Some(["proxies", name]) => name.strip_suffix(".mp4").is_some_and(is_key),
        _ => false,
    }
}

/// Which bytes a request asks for: all, or those from `start` to `end`, both included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Whole,
    Part { start: u64, end: u64 },
}

/// A `Range` header that asks for no byte of the file, or that is not understood: a 416.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsatisfiable;

/// Reads a `Range` header for a file of `len` bytes. `bytes=a-b`, `bytes=a-` and `bytes=-n` are
/// understood; an end past the file is the file's end. [`Unsatisfiable`] when no byte of it is in
/// the file or the header is not understood, including a list of ranges, which no player sends.
pub fn wanted(range: Option<&str>, len: u64) -> Result<Wanted, Unsatisfiable> {
    let Some(range) = range else {
        return Ok(Wanted::Whole);
    };
    let spec = range.trim().strip_prefix("bytes=").ok_or(Unsatisfiable)?;
    let (first, last) = spec.split_once('-').ok_or(Unsatisfiable)?;
    let number = |text: &str| text.trim().parse::<u64>().map_err(|_| Unsatisfiable);
    let (start, end) = match (first.trim(), last.trim()) {
        ("", "") => return Err(Unsatisfiable),
        // The last `n` bytes.
        ("", count) => {
            let count = number(count)?;
            if count == 0 || len == 0 {
                return Err(Unsatisfiable);
            }
            (len.saturating_sub(count), len - 1)
        }
        (start, "") => (number(start)?, len.saturating_sub(1)),
        (start, end) => (number(start)?, number(end)?.min(len.saturating_sub(1))),
    };
    if start >= len || start > end {
        return Err(Unsatisfiable);
    }
    Ok(Wanted::Part { start, end })
}

/// What the scheme answers for the address path `uri_path` with the `Range` header `range`.
/// `open` opens a file and says how long it is; it is only called for a path that may be served.
pub fn answer<F, R>(
    uri_path: &str,
    range: Option<&str>,
    cache: &Path,
    served: &Served,
    open: F,
) -> Response<Vec<u8>>
where
    F: FnOnce(&Path) -> io::Result<(R, u64)>,
    R: Read + Seek,
{
    let Some(path) = path_of(uri_path).filter(|path| may_serve(path, cache, served)) else {
        // Before anything on disk is touched: a network path is never opened.
        return status(StatusCode::FORBIDDEN);
    };
    let Ok((mut file, len)) = open(&path) else {
        return status(StatusCode::NOT_FOUND);
    };
    let read = |file: &mut R, start: u64, count: u64| -> io::Result<Vec<u8>> {
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
        file.take(count).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    // What to send: the status, the bytes and, for a part, its `Content-Range`.
    let (code, start, end) = match wanted(range, len) {
        Ok(Wanted::Whole) if len > MAX_WHOLE => return status(StatusCode::PAYLOAD_TOO_LARGE),
        Ok(Wanted::Whole) if len == 0 => (StatusCode::OK, 0, None),
        Ok(Wanted::Whole) => (StatusCode::OK, 0, Some(len - 1)),
        Ok(Wanted::Part { start, end }) => (
            StatusCode::PARTIAL_CONTENT,
            start,
            Some(end.min(start.saturating_add(MAX_CHUNK - 1))),
        ),
        Err(Unsatisfiable) => {
            return Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::CONTENT_RANGE, format!("bytes */{len}"))
                .body(Vec::new())
                .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR));
        }
    };
    let count = end.map_or(0, |end| end - start + 1);
    let Ok(bytes) = read(&mut file, start, count) else {
        return status(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let mut response = Response::builder()
        .status(code)
        .header(header::CONTENT_TYPE, content_type(&path))
        .header(header::ACCEPT_RANGES, "bytes");
    if let (StatusCode::PARTIAL_CONTENT, Some(end)) = (code, end) {
        response = response.header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
    }
    response
        .body(bytes)
        .unwrap_or_else(|_| status(StatusCode::INTERNAL_SERVER_ERROR))
}

/// Opens the file at `path` for [`answer`].
pub fn open_file(path: &Path) -> io::Result<(File, u64)> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    Ok((file, len))
}

fn status(code: StatusCode) -> Response<Vec<u8>> {
    let mut response = Response::new(Vec::new());
    *response.status_mut() = code;
    response
}

/// The media type, by the file's extension.
fn content_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (pure: no file is read, `open` is a fake):
    //! 1. `path_of` decodes what `convertFileSrc` encodes, with or without the leading `/`;
    //!    bytes that are no UTF-8 give nothing: the path.
    //! 2. The pictures of the thumbnail cache and the proxies may be served: `may_serve`.
    //! 3. Nothing else in the cache may (`complete`, `.part` and `.source` files, hidden names,
    //!    pictures and proxies further down or up, names the cache never writes, Windows device
    //!    names, streams and trailing dots, the settings): `may_serve`.
    //! 4. A file the shell let in may be served, its neighbour and folder not: `may_serve`.
    //! 5. Relative paths, `..` and `.` in a path, and Windows device paths are refused, also
    //!    when they lead into the cache: `may_serve`.
    //! 6. `wanted`: no header is the whole file; `a-b`, `a-` and `-n` are understood, an end past
    //!    the file is cut to it; a start past the file, a reversed range, `-0`, a list, another
    //!    unit and nonsense are refused: the value.
    //! 7. A path that may not be served is refused with 403 and never opened: status, calls of
    //!    `open`.
    //! 8. A file that cannot be opened is a 404: status.
    //! 9. Without `Range` the whole file comes with 200, its type and `Accept-Ranges`: status,
    //!    headers, body.
    //! 10. A range comes with 206 and `Content-Range`, cut to `MAX_CHUNK` bytes: status, headers,
    //!     body length and first byte.
    //! 11. A range outside the file is a 416 naming the length: status, `Content-Range`.
    //! 12. A file larger than `MAX_WHOLE` asked for without `Range` is refused (413), not read:
    //!     status.

    use super::*;
    use std::cell::Cell;
    use std::io::Cursor;

    fn cache() -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(r"C:\Users\me\AppData\Local\vc")
        } else {
            PathBuf::from("/Users/me/Library/Caches/vc")
        }
    }

    fn in_cache(relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(cache(), |path, part| path.join(part))
    }

    fn allowed(path: &Path, served: &Served) -> bool {
        may_serve(path, &cache(), served)
    }

    #[test]
    fn path_of_decodes_what_convert_file_src_encodes() {
        let path = "/Users/me/Ein Film (2).mp4";
        let encoded: String =
            percent_encoding::utf8_percent_encode(path, percent_encoding::NON_ALPHANUMERIC)
                .to_string();

        assert_eq!(path_of(&format!("/{encoded}")), Some(PathBuf::from(path)));
        assert_eq!(path_of(&encoded), Some(PathBuf::from(path)));
        assert_eq!(path_of("/%FF%FE"), None);
    }

    #[test]
    fn the_pictures_and_the_proxies_may_be_served() {
        for relative in [
            "thumbs/0123456789abcdef/poster.jpg",
            "thumbs/0123456789abcdef/strip-00.jpg",
            "thumbs/0123456789abcdef/cover.jpg",
            "proxies/0123456789abcdef.mp4",
        ] {
            assert!(
                allowed(&in_cache(relative), &Served::default()),
                "{relative}"
            );
        }
    }

    #[test]
    fn nothing_else_in_the_cache_may_be_served() {
        for relative in [
            "thumbs/0123456789abcdef/complete",
            "thumbs/0123456789abcdef/cover.jpg.source",
            "thumbs/0123456789abcdef/poster.jpg.part",
            "thumbs/0123456789abcdef/.poster.jpg",
            "thumbs/.hidden/poster.jpg",
            "thumbs/0123456789abcdef/below/poster.jpg",
            "thumbs/poster.jpg",
            "proxies/0123456789abcdef.mp4.part",
            "proxies/0123456789abcdef.mp4.source",
            "proxies/below/0123456789abcdef.mp4",
            "proxies/.0123456789abcdef.mp4",
            // Names Windows takes for devices, streams, and trailing dots it trims; and names
            // the cache never writes.
            "thumbs/0123456789abcdef/COM1.jpg",
            "thumbs/con/poster.jpg",
            "thumbs/0123456789abcdef/poster.jpg:x.jpg",
            "thumbs/0123456789abcdef./poster.jpg",
            "thumbs/0123456789abcdef/other.jpg",
            "thumbs/0123456789abcdef/strip-.jpg",
            "proxies/COM1.mp4",
            "proxies/film.mp4",
            "settings.json",
        ] {
            assert!(
                !allowed(&in_cache(relative), &Served::default()),
                "{relative}"
            );
        }
        assert!(!allowed(&cache(), &Served::default()));
    }

    #[test]
    fn a_file_let_in_may_be_served_and_not_its_neighbour() {
        let folder = cache().parent().unwrap().join("Films");
        let film = folder.join("film.mp4");
        let served = Served::default();
        served.let_in(film.clone());

        assert!(allowed(&film, &served));
        assert!(!allowed(&folder.join("other.mp4"), &served));
        assert!(!allowed(&folder, &served));
    }

    #[test]
    fn relative_climbing_and_device_paths_are_refused() {
        let served = Served::default();
        let poster = "thumbs/0123456789abcdef/poster.jpg";
        let climbing = cache().join("thumbs").join("..").join(poster);
        let dotted = cache().join(".").join(poster);
        served.let_in(climbing.clone());

        assert!(!allowed(Path::new(poster), &served));
        assert!(!allowed(Path::new(""), &served));
        assert!(!allowed(&climbing, &served));
        assert!(!allowed(&dotted, &served));
        for device in [r"\\.\PhysicalDrive0", r"\\?\GLOBALROOT\x.jpg"] {
            served.let_in(PathBuf::from(device));
            assert!(!allowed(Path::new(device), &served), "{device}");
        }
    }

    #[test]
    fn wanted_understands_the_ranges_a_player_sends() {
        assert_eq!(wanted(None, 100), Ok(Wanted::Whole));
        let part = |start, end| Ok(Wanted::Part { start, end });
        assert_eq!(wanted(Some("bytes=0-9"), 100), part(0, 9));
        assert_eq!(wanted(Some("bytes=10-"), 100), part(10, 99));
        assert_eq!(wanted(Some("bytes=0-"), 100), part(0, 99));
        assert_eq!(wanted(Some("bytes=-10"), 100), part(90, 99));
        assert_eq!(wanted(Some("bytes=-500"), 100), part(0, 99));
        assert_eq!(wanted(Some("bytes=90-500"), 100), part(90, 99));
        assert_eq!(wanted(Some(" bytes=5-5 "), 100), part(5, 5));
        for refused in [
            "bytes=100-",
            "bytes=100-200",
            "bytes=9-5",
            "bytes=-0",
            "bytes=-",
            "bytes=0-1,5-6",
            "items=0-9",
            "bytes=a-b",
            "nonsense",
        ] {
            assert_eq!(wanted(Some(refused), 100), Err(Unsatisfiable), "{refused}");
        }
        assert_eq!(wanted(Some("bytes=0-"), 0), Err(Unsatisfiable));
    }

    /// An `open` that fails the test when it is called.
    fn never_opened(path: &Path) -> io::Result<(Cursor<Vec<u8>>, u64)> {
        panic!("{path:?} was opened");
    }

    fn bytes(len: usize) -> Vec<u8> {
        (0..len).map(|index| (index % 251) as u8).collect()
    }

    fn opened(content: Vec<u8>) -> impl FnOnce(&Path) -> io::Result<(Cursor<Vec<u8>>, u64)> {
        move |_| {
            let len = content.len() as u64;
            Ok((Cursor::new(content), len))
        }
    }

    fn uri(path: &Path) -> String {
        let text = path.to_str().unwrap();
        let encoded =
            percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC);
        format!("/{encoded}")
    }

    fn header_of(response: &Response<Vec<u8>>, name: header::HeaderName) -> Option<&str> {
        response
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
    }

    #[test]
    fn a_path_that_may_not_be_served_is_refused_without_being_opened() {
        let served = Served::default();
        for path in [
            PathBuf::from(r"\\server\share\x.jpg"),
            in_cache("settings.json"),
            PathBuf::from("/etc/passwd"),
        ] {
            let response = answer(&uri(&path), None, &cache(), &served, never_opened);

            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{path:?}");
        }
    }

    #[test]
    fn a_file_that_cannot_be_opened_is_not_found() {
        let poster = in_cache("thumbs/0123456789abcdef/poster.jpg");
        let opened = Cell::new(false);

        let response = answer(&uri(&poster), None, &cache(), &Served::default(), |_| {
            opened.set(true);
            Err::<(Cursor<Vec<u8>>, u64), _>(io::Error::from(io::ErrorKind::NotFound))
        });

        assert!(opened.get());
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn without_range_the_whole_file_comes_with_its_type() {
        let poster = in_cache("thumbs/0123456789abcdef/poster.jpg");
        let content = bytes(1000);

        let response = answer(
            &uri(&poster),
            None,
            &cache(),
            &Served::default(),
            opened(content.clone()),
        );

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            header_of(&response, header::CONTENT_TYPE),
            Some("image/jpeg")
        );
        assert_eq!(header_of(&response, header::ACCEPT_RANGES), Some("bytes"));
        assert_eq!(response.body(), &content);
    }

    #[test]
    fn a_range_comes_with_206_cut_to_max_chunk() {
        let proxy = in_cache("proxies/0123456789abcdef.mp4");
        let len = (MAX_CHUNK + 1000) as usize;
        let content = bytes(len);

        let small = answer(
            &uri(&proxy),
            Some("bytes=10-19"),
            &cache(),
            &Served::default(),
            opened(content.clone()),
        );
        let open_ended = answer(
            &uri(&proxy),
            Some("bytes=5-"),
            &cache(),
            &Served::default(),
            opened(content.clone()),
        );

        assert_eq!(small.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(header_of(&small, header::CONTENT_TYPE), Some("video/mp4"));
        assert_eq!(
            header_of(&small, header::CONTENT_RANGE).map(str::to_owned),
            Some(format!("bytes 10-19/{len}"))
        );
        assert_eq!(small.body(), &content[10..20].to_vec());
        assert_eq!(open_ended.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(open_ended.body().len() as u64, MAX_CHUNK);
        assert_eq!(open_ended.body()[0], content[5]);
        assert_eq!(
            header_of(&open_ended, header::CONTENT_RANGE).map(str::to_owned),
            Some(format!("bytes 5-{}/{len}", 5 + MAX_CHUNK - 1))
        );
    }

    #[test]
    fn a_range_outside_the_file_is_not_satisfiable() {
        let proxy = in_cache("proxies/0123456789abcdef.mp4");

        let response = answer(
            &uri(&proxy),
            Some("bytes=500-"),
            &cache(),
            &Served::default(),
            opened(bytes(100)),
        );

        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(
            header_of(&response, header::CONTENT_RANGE),
            Some("bytes */100")
        );
    }

    #[test]
    fn a_large_file_without_range_is_refused_unread() {
        let proxy = in_cache("proxies/0123456789abcdef.mp4");

        let response = answer(&uri(&proxy), None, &cache(), &Served::default(), |_| {
            // The length alone: reading would fail the test.
            Ok((Cursor::new(Vec::new()), MAX_WHOLE + 1))
        });

        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
