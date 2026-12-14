//! Reading a file's streams, tags and chapters with ffprobe.
//!
//! [`probe`] is the whole job: it asks ffprobe for JSON, turns that into
//! [`vc_core::media::MediaInfo`], and for MP4-family files reads the box headers of the file
//! itself for the two things ffprobe does not report: where the index is and whether a track is
//! encrypted.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use vc_core::media::{
    bit_depth_of_pixel_format, AudioProps, Chapter, LeftOut, MediaInfo, Mp4Layout, Rational,
    Stream, StreamKind, Tag, VideoProps,
};

use crate::error::FfmpegError;
use crate::input::input_arguments;
use crate::run::Runner;

/// How long ffprobe gets for one file. It answers in well under a second for a local file; a
/// file on a sleeping disk or a slow network share can take many seconds.
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// The most of ffprobe's complaint that is kept as the reason a file is unreadable.
const MAX_REASON_CHARS: usize = 2000;

/// The ffprobe arguments that describe `path` as JSON.
///
/// `path` must be absolute and valid UTF-8, or this is [`FfmpegError::InvalidPath`].
pub fn probe_args(path: &Path) -> Result<Vec<String>, FfmpegError> {
    let source = input_arguments(path)?;
    let mut args: Vec<String> = [
        "-v",
        "error",
        "-of",
        "json",
        "-show_format",
        "-show_streams",
        "-show_chapters",
    ]
    .map(str::to_owned)
    .into();
    args.extend(source);
    Ok(args)
}

/// Sample entry types that mark a track as encrypted. ffprobe prints them as the codec tag for
/// some files; [`scan_mp4`] reads them from the file for the rest.
const ENCRYPTED_SAMPLE_ENTRIES: [&str; 5] = ["encv", "enca", "drms", "drmi", "p608"];

/// An object's members in the order the document has them. `serde_json`'s own map sorts its
/// keys, and the order of tags is the file's.
#[derive(Debug, Default)]
struct Members(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Members {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct MembersVisitor;

        impl<'de> Visitor<'de> for MembersVisitor {
            type Value = Members;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Members, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry::<String, Value>()? {
                    members.push(member);
                }
                Ok(Members(members))
            }
        }

        deserializer.deserialize_map(MembersVisitor)
    }
}

impl Members {
    fn get(&self, key: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    fn into_tags(self) -> Vec<Tag> {
        self.0
            .into_iter()
            .filter_map(|(key, value)| tag_text(Some(&value)).map(|value| Tag { key, value }))
            .collect()
    }
}

/// A tag's value as text. Unlike [`text`], `N/A` is kept: ffprobe prints it for numbers it does
/// not know, never for a tag, so a tag that says `N/A` was written by the file's author.
fn tag_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        other => text(Some(other)),
    }
}

/// A part of ffprobe's output that should have the shape of `T`, whatever it really is.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Part<T> {
    AsExpected(T),
    Odd(IgnoredAny),
}

impl<T> Part<T> {
    fn expected(self) -> Option<T> {
        match self {
            Part::AsExpected(part) => Some(part),
            Part::Odd(_) => None,
        }
    }
}

/// Reads a part of ffprobe's output, and takes one of another shape for left out.
fn or_left_out<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(
    deserializer: D,
) -> Result<T, D::Error> {
    Ok(Part::deserialize(deserializer)?
        .expected()
        .unwrap_or_default())
}

/// ffprobe's output. Every value is optional and loosely typed: ffprobe writes most numbers as
/// strings, leaves out what it does not know and prints `N/A` for the rest.
#[derive(Debug, Deserialize)]
struct RawProbe {
    #[serde(default, deserialize_with = "or_left_out")]
    streams: Vec<Part<RawStream>>,
    #[serde(default, deserialize_with = "or_left_out")]
    format: RawFormat,
    #[serde(default, deserialize_with = "or_left_out")]
    chapters: Vec<Part<RawChapter>>,
}

#[derive(Debug, Default, Deserialize)]
struct RawFormat {
    format_name: Option<Value>,
    format_long_name: Option<Value>,
    start_time: Option<Value>,
    duration: Option<Value>,
    size: Option<Value>,
    bit_rate: Option<Value>,
    #[serde(default, deserialize_with = "or_left_out")]
    tags: Members,
}

#[derive(Debug, Deserialize)]
struct RawStream {
    index: Option<Value>,
    codec_type: Option<Value>,
    codec_name: Option<Value>,
    profile: Option<Value>,
    level: Option<Value>,
    field_order: Option<Value>,
    codec_tag_string: Option<Value>,
    start_time: Option<Value>,
    duration: Option<Value>,
    bit_rate: Option<Value>,
    width: Option<Value>,
    height: Option<Value>,
    pix_fmt: Option<Value>,
    avg_frame_rate: Option<Value>,
    r_frame_rate: Option<Value>,
    bits_per_raw_sample: Option<Value>,
    color_transfer: Option<Value>,
    color_primaries: Option<Value>,
    color_space: Option<Value>,
    channels: Option<Value>,
    channel_layout: Option<Value>,
    sample_rate: Option<Value>,
    #[serde(default, deserialize_with = "or_left_out")]
    disposition: Members,
    #[serde(default, deserialize_with = "or_left_out")]
    tags: Members,
}

#[derive(Debug, Deserialize)]
struct RawChapter {
    start_time: Option<Value>,
    end_time: Option<Value>,
    #[serde(default, deserialize_with = "or_left_out")]
    tags: Members,
}

/// A value as text: a string that says something, or a number. `N/A` and empty count as absent.
fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) if !text.is_empty() && text != "N/A" => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// A value as a whole number, whether ffprobe wrote `2` or `"2"`.
fn whole<T: FromStr>(value: Option<&Value>) -> Option<T> {
    text(value)?.parse().ok()
}

/// A value as a point in time, in seconds. It may lie before zero.
fn time(value: Option<&Value>) -> Option<f64> {
    text(value)?
        .parse()
        .ok()
        .filter(|number: &f64| number.is_finite())
}

/// A value as a length of time, in seconds. Unlike a point in [`time`], it is never below zero.
fn non_negative(value: Option<&Value>) -> Option<f64> {
    time(value).filter(|number| *number >= 0.0)
}

/// A frame rate such as `"30000/1001"`. `0/0` is how ffprobe says "unknown".
fn rational(value: Option<&Value>) -> Option<Rational> {
    let text = value?.as_str()?;
    let (num, den) = text.split_once('/')?;
    let rate = Rational {
        num: num.parse().ok()?,
        den: den.parse().ok()?,
    };
    (rate.num > 0 && rate.den > 0).then_some(rate)
}

/// How far the measured frame rate may be from the nominal one and still be taken as the same
/// rate, measured imprecisely.
///
/// 2 % is wider than the error seen in fragmented files (320000/12949 is 1.2 % under 25) and
/// narrower than the step between rates that really differ (24 and 25 are 4 % apart).
const FRAME_RATE_TOLERANCE: f64 = 0.02;

/// The frame rate of a stream, from the two ffprobe reports.
///
/// `average` (`avg_frame_rate`) is frames divided by duration. It is right for video with a
/// varying rate, but for a fragmented MP4 of 25 fps it comes out as something like
/// 320000/12949. `nominal` (`r_frame_rate`) is the rate the timestamps are built on: exact for
/// constant-rate video, too high for a varying one. So the nominal rate is used when the average
/// agrees with it, and the average otherwise.
fn frame_rate(average: Option<Rational>, nominal: Option<Rational>) -> Option<Rational> {
    match (average, nominal) {
        (Some(average), Some(nominal)) if !differs(average, nominal) => Some(nominal),
        (average, nominal) => average.or(nominal),
    }
}

/// Whether `average` is further from `nominal` than [`FRAME_RATE_TOLERANCE`] lets pass.
fn differs(average: Rational, nominal: Rational) -> bool {
    (average.as_f64() - nominal.as_f64()).abs() > nominal.as_f64() * FRAME_RATE_TOLERANCE
}

/// Whether the frames come at no steady rate: the average is further from the nominal rate than
/// [`frame_rate`] lets pass. Unknown when either is missing, which counts as steady.
fn varies(average: Option<Rational>, nominal: Option<Rational>) -> bool {
    matches!((average, nominal), (Some(average), Some(nominal)) if differs(average, nominal))
}

fn stream_kind(codec_type: Option<&Value>) -> StreamKind {
    match codec_type.and_then(Value::as_str) {
        Some("video") => StreamKind::Video,
        Some("audio") => StreamKind::Audio,
        Some("subtitle") => StreamKind::Subtitle,
        Some("attachment") => StreamKind::Attachment,
        // `data`, and whatever a later FFmpeg adds: something the app does not interpret.
        _ => StreamKind::Data,
    }
}

fn stream_from_raw(raw: RawStream, position: usize) -> Stream {
    let kind = stream_kind(raw.codec_type.as_ref());
    // ffprobe lists every disposition it knows with 0 or 1; only the ones set to 1 are kept.
    let dispositions: Vec<String> = raw
        .disposition
        .0
        .iter()
        .filter(|(_, set)| whole::<u8>(Some(set)) == Some(1))
        .map(|(name, _)| name.clone())
        .collect();
    let cover_art = dispositions.iter().any(|name| name == "attached_pic");
    // `[0][0][0][0]` is how ffprobe prints a codec tag of zero: the container stores none.
    let codec_tag = text(raw.codec_tag_string.as_ref()).filter(|tag| tag != "[0][0][0][0]");

    let video = (kind == StreamKind::Video).then(|| {
        let pixel_format = text(raw.pix_fmt.as_ref());
        VideoProps {
            width: whole(raw.width.as_ref()).unwrap_or(0),
            height: whole(raw.height.as_ref()).unwrap_or(0),
            // A picture has no frame rate; ffprobe prints its time base as one.
            frame_rate: (!cover_art)
                .then(|| {
                    frame_rate(
                        rational(raw.avg_frame_rate.as_ref()),
                        rational(raw.r_frame_rate.as_ref()),
                    )
                })
                .flatten(),
            bit_depth: whole::<u8>(raw.bits_per_raw_sample.as_ref())
                .filter(|depth| *depth > 0)
                .or_else(|| pixel_format.as_deref().and_then(bit_depth_of_pixel_format)),
            pixel_format,
            color_transfer: text(raw.color_transfer.as_ref()),
            color_primaries: text(raw.color_primaries.as_ref()),
            color_space: text(raw.color_space.as_ref()),
            cover_art,
            // ffprobe prints -99 (FFmpeg's `AV_LEVEL_UNKNOWN`) where the stream says no level.
            level: whole::<i32>(raw.level.as_ref()).filter(|level| *level > 0),
            // `unknown` becomes none, which `vc_core::smart_cut` lets pass as progressive.
            field_order: text(raw.field_order.as_ref()).filter(|order| order != "unknown"),
            // A coarse test: a varying stream whose average stays within the tolerance passes.
            variable_frame_rate: varies(
                rational(raw.avg_frame_rate.as_ref()),
                rational(raw.r_frame_rate.as_ref()),
            ),
        }
    });
    let audio = (kind == StreamKind::Audio).then(|| AudioProps {
        channels: whole(raw.channels.as_ref()),
        channel_layout: text(raw.channel_layout.as_ref()),
        sample_rate: whole(raw.sample_rate.as_ref()),
    });

    Stream {
        index: whole(raw.index.as_ref())
            .unwrap_or_else(|| u32::try_from(position).unwrap_or(u32::MAX)),
        kind,
        codec: text(raw.codec_name.as_ref()),
        profile: text(raw.profile.as_ref()),
        encrypted: codec_tag
            .as_deref()
            .is_some_and(|tag| ENCRYPTED_SAMPLE_ENTRIES.contains(&tag)),
        codec_tag,
        // `und` is how a file says that it does not know. `N/A` is no language either, so here
        // it is not kept as it is in a title.
        language: text(raw.tags.get("language")).filter(|language| language != "und"),
        title: tag_text(raw.tags.get("title")),
        start_time: time(raw.start_time.as_ref()),
        duration: non_negative(raw.duration.as_ref()),
        bit_rate: whole(raw.bit_rate.as_ref()),
        dispositions,
        tags: raw.tags.into_tags(),
        video,
        audio,
    }
}

/// The error for a file that is not media the app can read.
fn unreadable(path: &Path, reason: String) -> FfmpegError {
    FfmpegError::MediaUnreadable {
        path: path.to_owned(),
        reason,
    }
}

/// The most streams, chapters and tags of the container that are kept, and the most tags of one
/// stream. No real file comes near it.
const MAX_ITEMS: usize = 500;

/// The most tags that are kept of all streams together: each of them could have [`MAX_ITEMS`].
const MAX_STREAM_TAGS: usize = 2000;

/// The most of a text from the file that is kept, in characters.
const MAX_TEXT_CHARS: usize = 2000;

/// The most that is kept of all texts of a file together, in characters: each of its thousands
/// of tags and chapters could have [`MAX_TEXT_CHARS`].
const MAX_TOTAL_CHARS: usize = 200_000;

/// Shortens `info` to what the app keeps of a file, and notes in it what that left out.
fn bound(info: &mut MediaInfo) {
    let mut left_out = LeftOut {
        streams: truncate(&mut info.streams, MAX_ITEMS),
        chapters: truncate(&mut info.chapters, MAX_ITEMS),
        tags: truncate(&mut info.tags, MAX_ITEMS),
        texts: 0,
    };
    let mut room = MAX_TOTAL_CHARS;
    let tags_per_stream = MAX_ITEMS.min(MAX_STREAM_TAGS / info.streams.len().max(1));
    for stream in &mut info.streams {
        left_out.tags += truncate(&mut stream.tags, tags_per_stream);
        // Not counted: both are also among the stream's tags.
        for text in [&mut stream.language, &mut stream.title]
            .into_iter()
            .flatten()
        {
            cut(text, &mut room);
        }
        left_out.texts += cut_tags(&mut stream.tags, &mut room);
    }
    left_out.texts += cut_tags(&mut info.tags, &mut room);
    for title in info.chapters.iter_mut().filter_map(|c| c.title.as_mut()) {
        left_out.texts += u32::from(cut(title, &mut room));
    }
    info.left_out = (left_out != LeftOut::default()).then_some(left_out);
}

/// Drops what is past the first `max` items, and says how many that were.
fn truncate<T>(items: &mut Vec<T>, max: usize) -> u32 {
    let dropped = items.len().saturating_sub(max);
    items.truncate(max);
    u32::try_from(dropped).unwrap_or(u32::MAX)
}

/// Cuts the texts of `tags`, and says how many were too long.
fn cut_tags(tags: &mut [Tag], room: &mut usize) -> u32 {
    tags.iter_mut()
        .map(|tag| u32::from(cut(&mut tag.key, room)) + u32::from(cut(&mut tag.value, room)))
        .sum()
}

/// Cuts `text` when it is longer than [`MAX_TEXT_CHARS`] or than the `room` left, and says
/// whether it was. What is kept of it is taken from `room`.
fn cut(text: &mut String, room: &mut usize) -> bool {
    let max = MAX_TEXT_CHARS.min(*room);
    let Some((end, _)) = text.char_indices().nth(max) else {
        *room -= text.chars().count();
        return false;
    };
    *room -= max;
    text.truncate(end);
    text.push('…');
    // What was cut off would otherwise stay in memory, unused.
    text.shrink_to_fit();
    true
}

/// Turns ffprobe's JSON for `path` into the media model. `mp4_layout` is left empty; [`probe`]
/// fills it from the file.
///
/// Output that does not describe at least one stream is [`FfmpegError::MediaUnreadable`]. A
/// single odd or missing value never is: it becomes an empty value. The same goes for a part that
/// is not of the shape ffprobe gives it, such as `"tags": null`. A chapter that starts before
/// zero starts at zero; one without a start or an end is left out. Nothing is left out for being
/// too much; [`probe`] does that too.
pub fn parse_probe(path: &Path, json: &str) -> Result<MediaInfo, FfmpegError> {
    let raw: RawProbe = serde_json::from_str(json).map_err(|error| {
        unreadable(path, format!("ffprobe's answer could not be read: {error}"))
    })?;
    let streams: Vec<Stream> = raw
        .streams
        .into_iter()
        .enumerate()
        .filter_map(|(position, raw)| Some(stream_from_raw(raw.expected()?, position)))
        .collect();
    if streams.is_empty() {
        return Err(unreadable(path, "ffprobe found no streams.".to_owned()));
    }
    let format = raw.format;
    Ok(MediaInfo {
        container: text(format.format_name.as_ref()).unwrap_or_default(),
        container_name: text(format.format_long_name.as_ref()),
        start_time: time(format.start_time.as_ref()),
        duration: non_negative(format.duration.as_ref()),
        size: whole(format.size.as_ref()),
        bit_rate: whole(format.bit_rate.as_ref()),
        streams,
        chapters: raw
            .chapters
            .into_iter()
            .filter_map(|chapter| {
                let chapter = chapter.expected()?;
                Some(Chapter {
                    // A file whose timeline starts before zero may have a chapter there.
                    start: time(chapter.start_time.as_ref())?.max(0.0),
                    end: non_negative(chapter.end_time.as_ref())?,
                    title: tag_text(chapter.tags.get("title")),
                })
            })
            .collect(),
        tags: format.tags.into_tags(),
        mp4_layout: None,
        left_out: None,
    })
}

/// The header of one ISO BMFF box: its type and where its contents are in the file.
#[derive(Debug, Clone, Copy)]
struct BoxHeader {
    kind: [u8; 4],
    /// Offset of the first byte after the header.
    contents: u64,
    /// Offset of the first byte after the box.
    end: u64,
}

/// The most boxes looked at on one level. A normal MP4 has a handful at the top; a fragmented
/// one has two per fragment, and its first fragment already answers every question asked here.
const MAX_BOXES_PER_LEVEL: usize = 1024;

/// The most box headers read from one file, over all levels together. The limit per level
/// alone would let a file built for it cost millions of reads, since the levels multiply. A
/// film with a dozen tracks needs a few hundred.
const MAX_BOX_HEADERS: usize = 16 * 1024;

/// A file being walked box by box, with what is left of its [`MAX_BOX_HEADERS`].
struct BoxReader<R> {
    source: R,
    headers_left: usize,
}

impl<R: Read + Seek> BoxReader<R> {
    fn new(source: R) -> Self {
        Self {
            source,
            headers_left: MAX_BOX_HEADERS,
        }
    }

    /// Reads the box header at `at`. `limit` is where the enclosing box (or the file) ends.
    ///
    /// `None` means there is no further box: the data ends, or the header makes no sense. A box
    /// that claims to run past `limit` is cut off there, because a file that was not written to
    /// its end still has a readable start.
    fn read_box(&mut self, at: u64, limit: u64) -> io::Result<Option<BoxHeader>> {
        let Some(mut contents) = at.checked_add(8).filter(|end| *end <= limit) else {
            return Ok(None);
        };
        // INVARIANT: this is the only place a header is read, so it is the only place the budget
        // is charged. Every nested walk goes through the same reader and so draws on the same
        // budget.
        if self.headers_left == 0 {
            return Ok(None);
        }
        self.headers_left -= 1;
        let mut header = [0u8; 8];
        self.source.seek(SeekFrom::Start(at))?;
        self.source.read_exact(&mut header)?;
        let kind = [header[4], header[5], header[6], header[7]];
        let size = match u32::from_be_bytes([header[0], header[1], header[2], header[3]]) {
            // The box runs to the end of what encloses it.
            0 => limit - at,
            // The real size follows the type as a 64-bit number.
            1 => {
                let Some(after) = contents.checked_add(8).filter(|end| *end <= limit) else {
                    return Ok(None);
                };
                let mut large = [0u8; 8];
                self.source.read_exact(&mut large)?;
                contents = after;
                u64::from_be_bytes(large)
            }
            size => u64::from(size),
        };
        // INVARIANT: a box is never shorter than its own header. Without this check a size of
        // 0..8 would make the walk stand still or go backwards.
        if size < contents - at {
            return Ok(None);
        }
        let end = at.checked_add(size).map_or(limit, |end| end.min(limit));
        Ok(Some(BoxHeader {
            kind,
            contents,
            end,
        }))
    }

    /// Calls `visit` for the boxes between `from` and `limit`, at most [`MAX_BOXES_PER_LEVEL`]
    /// of them, until it returns `false`.
    fn each_box(
        &mut self,
        from: u64,
        limit: u64,
        mut visit: impl FnMut(&mut Self, BoxHeader) -> io::Result<bool>,
    ) -> io::Result<()> {
        let mut at = from;
        for _ in 0..MAX_BOXES_PER_LEVEL {
            let Some(header) = self.read_box(at, limit)? else {
                break;
            };
            if !visit(self, header)? {
                break;
            }
            at = header.end;
        }
        Ok(())
    }

    /// The first box of type `kind` directly inside `parent`.
    fn child(&mut self, parent: BoxHeader, kind: &[u8; 4]) -> io::Result<Option<BoxHeader>> {
        let mut found = None;
        self.each_box(parent.contents, parent.end, |_, header| {
            if header.kind == *kind {
                found = Some(header);
            }
            Ok(found.is_none())
        })?;
        Ok(found)
    }
}

/// Box types a file of the MP4 family can start with.
const FIRST_BOXES: [&[u8; 4]; 8] = [
    b"ftyp", b"styp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot",
];

/// What the box headers of an MP4-family file say.
#[derive(Debug)]
struct Mp4Scan {
    layout: Mp4Layout,
    /// One entry per track (`trak`), in the file's order: whether its sample entry is one of
    /// [`ENCRYPTED_SAMPLE_ENTRIES`].
    encrypted_tracks: Vec<bool>,
}

/// Whether the track `trak` holds encrypted samples, by the type of its first sample entry
/// (`trak/mdia/minf/stbl/stsd`).
fn track_is_encrypted<R: Read + Seek>(
    reader: &mut BoxReader<R>,
    trak: BoxHeader,
) -> io::Result<bool> {
    let mut parent = trak;
    for kind in [b"mdia", b"minf", b"stbl", b"stsd"] {
        let Some(found) = reader.child(parent, kind)? else {
            return Ok(false);
        };
        parent = found;
    }
    // stsd: version and flags (4 bytes), entry count (4), then the first entry's header.
    let Some(at) = parent.contents.checked_add(8) else {
        return Ok(false);
    };
    // A sample entry starts as a box does (size, then type), so `read_box` reads it and its
    // `kind` is the sample entry type.
    let Some(entry) = reader.read_box(at, parent.end)? else {
        return Ok(false);
    };
    Ok(ENCRYPTED_SAMPLE_ENTRIES
        .iter()
        .any(|name| name.as_bytes() == entry.kind))
}

/// Adds what the index `moov` says to `scan`: whether the file is fragmented, and its tracks.
fn scan_moov<R: Read + Seek>(
    reader: &mut BoxReader<R>,
    moov: BoxHeader,
    scan: &mut Mp4Scan,
) -> io::Result<()> {
    // INVARIANT: every `trak` is listed before any is walked into. The walks spend the header
    // budget; listing first keeps one flag per track (which `apply_mp4_scan` counts on) and still
    // sees an `mvex` that follows the tracks.
    let mut tracks = Vec::new();
    reader.each_box(moov.contents, moov.end, |_, inner| {
        match &inner.kind {
            b"mvex" => scan.layout.fragmented = true,
            b"trak" => tracks.push(inner),
            _ => {}
        }
        Ok(true)
    })?;
    for trak in tracks {
        let encrypted = track_is_encrypted(reader, trak)?;
        scan.encrypted_tracks.push(encrypted);
    }
    Ok(())
}

/// Walks the top-level boxes, and the first `moov` down to each track's first sample entry
/// (`trak/mdia/minf/stbl/stsd`). `None` when the data does not start like an ISO BMFF file.
///
/// ffprobe reports none of this: not where the index is (faststart means a `moov` comes before
/// the first `mdat`), not whether the file is fragmented (a top-level `moof`, or an `mvex` in
/// `moov`), and it names the codec inside an encrypted track as if it were not encrypted.
///
/// Damaged or cut-off data ends the walk, and so does the budget of [`MAX_BOX_HEADERS`]. What was
/// seen until then is reported, and the caller is not told: no normal file comes near that.
fn scan_mp4<R: Read + Seek>(mut source: R) -> io::Result<Option<Mp4Scan>> {
    let length = source.seek(SeekFrom::End(0))?;
    let mut reader = BoxReader::new(source);
    match reader.read_box(0, length)? {
        Some(first) if FIRST_BOXES.contains(&&first.kind) => {}
        _ => return Ok(None),
    }

    let mut scan = Mp4Scan {
        layout: Mp4Layout {
            faststart: false,
            fragmented: false,
        },
        encrypted_tracks: Vec::new(),
    };
    let mut media_data_seen = false;
    let mut index_seen = false;
    reader.each_box(0, length, |reader, header| {
        match &header.kind {
            b"mdat" => media_data_seen = true,
            b"moof" => scan.layout.fragmented = true,
            // Only the first index counts, as for FFmpeg. A second one would otherwise add
            // tracks that no stream stands for.
            b"moov" if !index_seen => {
                index_seen = true;
                scan.layout.faststart = !media_data_seen;
                scan_moov(reader, header, &mut scan)?;
            }
            _ => {}
        }
        Ok(true)
    })?;
    Ok(Some(scan))
}

/// Whether ffprobe's format name is the demuxer for MP4, M4V, M4A, MOV and 3GP.
fn is_mp4_family(container: &str) -> bool {
    container.split(',').any(|name| name == "mp4")
}

/// Adds to `info` what only the file's own box headers say.
fn apply_mp4_scan(info: &mut MediaInfo, scan: Mp4Scan) {
    info.mp4_layout = Some(scan.layout);
    // Cover art is a stream for ffprobe but not a track in the file. Tracks and the other
    // streams are in the same order; if their numbers differ, the file is of a shape this does
    // not understand and nothing is marked.
    let mut streams: Vec<&mut Stream> = info
        .streams
        .iter_mut()
        .filter(|stream| !stream.is_cover_art())
        .collect();
    if streams.len() == scan.encrypted_tracks.len() {
        for (stream, encrypted) in streams.iter_mut().zip(scan.encrypted_tracks) {
            // Only ever sets the flag: what the codec tag already said in `stream` stands.
            stream.encrypted |= encrypted;
        }
    }
}

/// Reads what `path` holds, with the ffprobe at `ffprobe`.
///
/// `runner` should allow [`PROBE_TIMEOUT`]. A file that is not there is an I/O error; a file
/// ffprobe cannot make sense of is [`FfmpegError::MediaUnreadable`], and one it did not answer
/// for in time [`FfmpegError::ProbeTimedOut`]. Of a file made to hold very much only a part is
/// kept, and [`MediaInfo::left_out`] says so.
pub fn probe(ffprobe: &Path, runner: &dyn Runner, path: &Path) -> Result<MediaInfo, FfmpegError> {
    let args = probe_args(path)?;
    let not_readable = |source: io::Error| FfmpegError::Io {
        context: format!("Could not read {}.", path.display()),
        source,
    };
    // Asked first so that a missing file is reported as that, not as whatever ffprobe prints.
    let metadata = fs::metadata(path).map_err(not_readable)?;
    if !metadata.is_file() {
        return Err(not_readable(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a file",
        )));
    }

    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = runner.run(ffprobe, &args).map_err(|error| {
        // INVARIANT: `TimedOut` is the kind a `Runner` reports for a process it killed for
        // running too long (see `run.rs`). Any other error means ffprobe itself did not run.
        if error.kind() == io::ErrorKind::TimedOut {
            FfmpegError::ProbeTimedOut {
                path: path.to_owned(),
            }
        } else {
            FfmpegError::Unusable {
                path: ffprobe.to_owned(),
                reason: error.to_string(),
            }
        }
    })?;
    if !output.success {
        // The start of what ffprobe printed says why; a damaged file can make it print the
        // same complaint thousands of times, and this text goes to the UI and the log.
        let reason = output.stderr.trim().chars().take(MAX_REASON_CHARS);
        return Err(unreadable(path, reason.collect()));
    }
    let mut info = parse_probe(path, &output.stdout)?;

    if is_mp4_family(&info.container) {
        // The layout is extra knowledge. A file that cannot be opened for it (moved away,
        // locked) is still described by what ffprobe said.
        let scan = File::open(path).and_then(scan_mp4);
        if let Ok(Some(scan)) = scan {
            apply_mp4_scan(&mut info, scan);
        }
    }
    // INVARIANT: last, since the scan matches the file's tracks with all of the streams.
    bound(&mut info);
    Ok(info)
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no real ffprobe; `FakeRunner` answers instead,
    //! and the ffprobe output comes from `tests/fixtures/ffprobe/`):
    //! 1. ffprobe is asked for JSON with format, streams and chapters, reading the path through
    //!    `file:` and nothing but files: the whole `probe_args()` list.
    //! 2. No absolute path can be read as an option or a protocol, and a relative or empty path
    //!    is refused: the last two arguments, error variant and `path`.
    //! 3. A path that is not UTF-8 is refused (Unix only): error variant, `path`.
    //! 4. The ffprobe timeout is 30 seconds: `PROBE_TIMEOUT`.
    //! 5. An MP4 sample parses to the full model, tags in document order, `und` as no
    //!    language, numbers from strings, no layout: the whole `MediaInfo`.
    //! 6. A Matroska sample with HEVC, 5.1 AC-3, titles and chapters parses fully, the bit depth
    //!    coming from the pixel format and missing values staying empty: container fields, both
    //!    whole `Stream`s, `tags`, `chapters`.
    //! 7. An MP4 sample with cover art, two audio tracks, a subtitle and chapters: `kind`,
    //!    `codec`, `language` and `dispositions` of every stream, the cover's `video` and `tags`,
    //!    `main_video()`, `main_audio()`, container `tags`, `chapters`.
    //! 8. Encrypted sample entries are flagged and keep their codec: `encrypted`, `codec`,
    //!    `codec_tag` of both streams.
    //! 9. Exactly the encrypted codec tags count, as ffprobe spells them: `encrypted` per tag.
    //! 10. Odd and missing fields become empty values, never an error: every optional field of
    //!     the odd sample, dispositions in document order, `kind` attachment, `main_video()`.
    //! 11. `bits_per_raw_sample` wins over the pixel format when it is a positive number:
    //!     `bit_depth`.
    //! 12. Cover art has no frame rate, though ffprobe prints its time base as one: the cover's
    //!     `frame_rate`, with and without `attached_pic`.
    //! 13. The nominal frame rate is taken when the average is within 2 % of it, the average when
    //!     they differ more, and either alone when the other is `0/0` or missing: `frame_rate`.
    //! 14. Tags keep a literal `N/A` and drop empty values, while numbers read `N/A` as absent:
    //!     container `tags`, stream `title` and `tags`, chapter `title`, `duration`, `bit_rate`.
    //! 15. Output without a `format`, with `"format": null` or without a format name has an
    //!     empty container name and no container values: `container`, `container_name`,
    //!     `duration`, `size`, `bit_rate`, `tags`, number of streams.
    //! 16. Durations, sizes, bit rates and chapter times written as JSON numbers read like
    //!     strings: container `duration`, `size`, `bit_rate`, stream `duration`, `bit_rate`,
    //!     `chapters`.
    //! 17. A chapter without a usable start or end (missing, `N/A`, infinite, a negative end) is
    //!     dropped, and one that starts before zero starts at zero: `chapters`.
    //! 18. An unknown, missing or non-text `codec_type` is data: `kind`, `video`, `audio`.
    //! 19. A missing or unreadable `index` falls back to the stream's position: `index` of every
    //!     stream.
    //! 20. Output that is empty, not JSON, not an object or without streams is unreadable media
    //!     naming the file: error variant, `path`, `kind()`.
    //! 21. `moov` before `mdat` is faststart, after it is not: `mp4_layout()`.
    //! 22. A top-level `moof`, or an `mvex` directly in `moov`, means fragmented; an `mvex`
    //!     deeper down does not: `fragmented`.
    //! 23. A 64-bit box size is followed: `mp4_layout()`.
    //! 24. A box of size 0 runs to the end of the file: `faststart`.
    //! 25. Data that does not start with a plausible box has no layout; every plausible first
    //!     box is accepted: `mp4_layout()` is `None` / `Some`.
    //! 26. A box smaller than its header, truncated data and a huge size stop the walk and report
    //!     what was seen so far: `mp4_layout()`.
    //! 27. The walk stops after 1024 top-level boxes: `fragmented`.
    //! 28. A track is encrypted exactly when its first sample entry is `encv`, `enca`, `drms`,
    //!     `drmi` or `p608`, as spelled: `mp4_encrypted_tracks()`, one flag per `trak` in order.
    //! 29. The sample entry is found behind unrelated boxes on every level:
    //!     `mp4_encrypted_tracks()`.
    //! 30. A track without `mdia`, `minf`, `stbl` or `stsd`, with an `stsd` too short for an
    //!     entry, with a cut-off or undersized entry, or whose encrypted entry is not the first,
    //!     is not encrypted: `mp4_encrypted_tracks()`.
    //! 31. Data that is not ISO BMFF, and an index without tracks, have no tracks:
    //!     `mp4_encrypted_tracks()` is empty.
    //! 32. Only the first `moov` counts: a second one after the `mdat` changes neither the
    //!     layout nor the tracks: `mp4_layout()`, `mp4_encrypted_tracks()`.
    //! 33. All levels share one budget of `MAX_BOX_HEADERS` headers: a file built to need more
    //!     ends the walk with what was seen: number of headers read, number of tracks, their
    //!     flags.
    //! 34. `probe` runs ffprobe once with `probe_args` and returns the parsed media with the
    //!     layout read from the file: programs and arguments run, the whole `MediaInfo`.
    //! 35. The layout is read for the MP4 family only, from the file itself, and is empty when
    //!     the file is no ISO BMFF or vanished before it was read: `mp4_layout`.
    //! 36. Encrypted tracks in an MP4-family file flag their streams in order, on top of the
    //!     codec-tag rule; a Matroska description is not touched: `encrypted` of every stream.
    //! 37. Cover art is no track and is skipped when tracks are matched to streams: `encrypted`
    //!     of every stream.
    //! 38. When the numbers of tracks and of other streams differ, no track flags a stream:
    //!     `encrypted` of every stream.
    //! 39. A relative or non-UTF-8 path is refused, a missing file or a folder is an I/O error,
    //!     and ffprobe is not run for any of them: error variant or `kind()`, programs run.
    //! 40. ffprobe failing is unreadable media with its trimmed stderr as the reason: error
    //!     variant, `path`, `reason`.
    //! 41. ffprobe's stderr is cut to 2000 characters, at a character boundary: `reason`, its
    //!     number of characters.
    //! 42. ffprobe running out of time is an error of its own, not unreadable media: error
    //!     variant, `path`, `kind()`.
    //! 43. ffprobe that cannot be started is unusable, naming ffprobe: error variant, `path`.
    //! 44. ffprobe succeeding with output that is not media is unreadable media: error variant,
    //!     `path`.
    //! 45. The start times of the file and of a stream are read, also before zero, and are absent
    //!     when ffprobe says none: `start_time`.
    //! 47. A part that is not of the shape ffprobe gives it (`null`, a text, a number, a list)
    //!     counts as left out, and the rest of the file is read: `tags`, `dispositions`,
    //!     `chapters`, container values, `index` of the streams.
    //! 48. A language that says `N/A` is no language, and its tag stays: `language`, `tags`.
    //! 49. 500 streams, chapters and tags of the file are kept whole, and of more the first 500:
    //!     what is kept, `left_out`.
    //! 50. A stream keeps at most 500 tags, and all together keep 2,000, shared out evenly:
    //!     `tags` of the streams, `left_out`.
    //! 51. A tag, a language, a stream's and a chapter's title of 2,000 characters is kept whole,
    //!     and of a longer one the first 2,000 and `…`: the texts, `left_out`.
    //! 52. All texts of a file together keep at most 200,000 characters; past that each is cut to
    //!     nothing but `…`: characters of all texts, `left_out`.
    //! 53. The encrypted tracks of a file with more streams than are kept still flag theirs:
    //!     number of streams, `encrypted` of the first two.
    //! 46. Transfer, primaries and matrix of a video are read by ffprobe's names, and a matrix
    //!     ffprobe does not name is none: `color_transfer`, `color_primaries`, `color_space`.
    //! 54. A video's codec level is read as ffprobe's number, and ffprobe's `-99` (unknown) or a
    //!     missing level is none: `level`. The samples' levels are read too (scenarios 5, 6).
    //! 55. A video's field order is read by ffprobe's word, and `unknown` or a missing one is
    //!     none: `field_order`.
    //! 56. A video whose average frame rate is more than 2 % off its nominal rate has a varying
    //!     frame rate; within 2 %, or with either rate unknown, it does not:
    //!     `variable_frame_rate`.
    //! 57. Exactly 2 % off either way is steady and just over is varying, and a video varies
    //!     exactly when its average rate, not the nominal one, is its frame rate:
    //!     `variable_frame_rate`, `frame_rate`.

    use super::*;
    use crate::error::FfmpegError;
    use crate::run::{Output, Runner};
    use std::fs;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::Duration;
    use tempfile::TempDir;
    use vc_core::error::ErrorKind;
    use vc_core::media::{
        AudioProps, Chapter, LeftOut, MediaInfo, Mp4Layout, Rational, Stream, StreamKind, Tag,
        VideoProps,
    };

    const MP4_H264_AAC: &str = include_str!("../../../tests/fixtures/ffprobe/mp4-h264-aac.json");
    const MKV_HEVC_AC3: &str =
        include_str!("../../../tests/fixtures/ffprobe/mkv-hevc-ac3-chapters.json");
    const MP4_RICH: &str =
        include_str!("../../../tests/fixtures/ffprobe/mp4-cover-two-audio-subtitle.json");
    const MP4_ENCRYPTED: &str = include_str!("../../../tests/fixtures/ffprobe/mp4-encrypted.json");
    const ODD_FIELDS: &str = include_str!("../../../tests/fixtures/ffprobe/odd-fields.json");

    /// `path` as an absolute path on this platform: as is, or on drive `C:` on Windows.
    fn absolute(path: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{}", path.replace('/', "\\")))
        } else {
            PathBuf::from(path)
        }
    }

    fn some(text: &str) -> Option<String> {
        Some(text.to_owned())
    }

    /// The layout [`scan_mp4`] finds.
    fn mp4_layout<R: Read + Seek>(source: &mut R) -> io::Result<Option<Mp4Layout>> {
        Ok(scan_mp4(source)?.map(|scan| scan.layout))
    }

    /// The flags [`scan_mp4`] finds, one per track; none when it finds no MP4.
    fn mp4_encrypted_tracks<R: Read + Seek>(source: &mut R) -> io::Result<Vec<bool>> {
        Ok(scan_mp4(source)?
            .map(|scan| scan.encrypted_tracks)
            .unwrap_or_default())
    }

    fn strings(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).to_owned()).collect()
    }

    fn tags(pairs: &[(&str, &str)]) -> Vec<Tag> {
        pairs
            .iter()
            .map(|(key, value)| Tag {
                key: (*key).to_owned(),
                value: (*value).to_owned(),
            })
            .collect()
    }

    /// The source file the parse tests pretend ffprobe read.
    fn source() -> PathBuf {
        absolute("/Users/me/Movies/film.mp4")
    }

    fn parsed(json: &str) -> MediaInfo {
        parse_probe(&source(), json).unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()))
    }

    /// [`parsed`], and shortened as [`probe`] does.
    fn bounded(json: &str) -> MediaInfo {
        let mut info = parsed(json);
        bound(&mut info);
        info
    }

    fn stream(info: &MediaInfo, index: usize) -> &Stream {
        info.streams
            .get(index)
            .unwrap_or_else(|| panic!("no stream {index} in {:#?}", info.streams))
    }

    /// ffprobe output with a single video stream that has `fields` besides its index, type and
    /// size.
    fn single_video(fields: &str) -> String {
        format!(
            r#"{{"streams": [{{"index": 0, "codec_type": "video", "width": 320, "height": 180{fields}}}],
                "format": {{"format_name": "mov,mp4,m4a,3gp,3g2,mj2"}}}}"#
        )
    }

    /// What `mp4-h264-aac.json` holds, in full.
    fn mp4_h264_aac() -> MediaInfo {
        MediaInfo {
            container: "mov,mp4,m4a,3gp,3g2,mj2".to_owned(),
            container_name: some("QuickTime / MOV"),
            duration: Some(2.0),
            size: Some(169_753),
            start_time: Some(0.0),
            bit_rate: Some(679_012),
            streams: vec![
                Stream {
                    index: 0,
                    kind: StreamKind::Video,
                    codec: some("h264"),
                    profile: some("Constrained Baseline"),
                    codec_tag: some("avc1"),
                    language: None,
                    title: None,
                    duration: Some(2.0),
                    start_time: Some(0.0),
                    bit_rate: Some(599_040),
                    dispositions: strings(&["default"]),
                    tags: tags(&[
                        ("language", "und"),
                        ("handler_name", "VideoHandler"),
                        ("encoder", "Lavc63.24.100 libx264"),
                    ]),
                    encrypted: false,
                    video: Some(VideoProps {
                        width: 320,
                        height: 180,
                        pixel_format: some("yuv420p"),
                        frame_rate: Some(Rational { num: 25, den: 1 }),
                        bit_depth: Some(8),
                        color_transfer: None,
                        color_primaries: None,
                        color_space: None,
                        cover_art: false,
                        level: Some(12),
                        field_order: some("progressive"),
                        variable_frame_rate: false,
                    }),
                    audio: None,
                },
                Stream {
                    index: 1,
                    kind: StreamKind::Audio,
                    codec: some("aac"),
                    profile: some("LC"),
                    codec_tag: some("mp4a"),
                    language: None,
                    title: None,
                    duration: Some(2.0),
                    start_time: Some(0.0),
                    bit_rate: Some(67_766),
                    dispositions: strings(&["default"]),
                    tags: tags(&[("language", "und"), ("handler_name", "SoundHandler")]),
                    encrypted: false,
                    video: None,
                    audio: Some(AudioProps {
                        channels: Some(1),
                        channel_layout: some("mono"),
                        sample_rate: Some(44_100),
                    }),
                },
            ],
            tags: tags(&[
                ("major_brand", "isom"),
                ("minor_version", "512"),
                ("compatible_brands", "isomiso2avc1mp41"),
                ("encoder", "Lavf63.16.100"),
            ]),
            chapters: Vec::new(),
            mp4_layout: None,
            left_out: None,
        }
    }

    // ----- probe_args -----

    #[test]
    fn ffprobe_is_asked_for_json_with_format_streams_and_chapters_of_the_file() {
        let path = absolute("/Users/me/Movies/My Film (2020).mp4");

        let args = probe_args(&path).unwrap();

        let file = format!("file:{}", path.to_str().unwrap());
        let expected = [
            "-v",
            "error",
            "-of",
            "json",
            "-show_format",
            "-show_streams",
            "-show_chapters",
            "-protocol_whitelist",
            "file",
            "-i",
            &file,
        ];
        assert_eq!(args, expected);
    }

    #[test]
    fn no_path_can_be_read_as_an_option_or_a_protocol() {
        for path in [
            absolute("/videos/-version"),
            absolute("/videos/concat:a|b.mp4"),
            absolute("/videos/http:/example.com/x.mp4"),
        ] {
            let args = probe_args(&path).unwrap();

            let file = format!("file:{}", path.to_str().unwrap());
            assert_eq!(args[args.len() - 2..], ["-i", file.as_str()], "{path:?}");
        }
        for name in [
            "-version",
            "concat:a|b",
            "http://example.com/x.mp4",
            "film.mp4",
            "",
        ] {
            let error = probe_args(Path::new(name)).expect_err("a relative path is refused");

            assert!(
                matches!(&error, FfmpegError::InvalidPath { path } if path == Path::new(name)),
                "{name:?}: {error:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_is_refused() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(OsStr::from_bytes(b"/videos/\xFFfilm.mp4"));

        let error = probe_args(path).expect_err("a non-UTF-8 path is refused");

        assert!(
            matches!(&error, FfmpegError::InvalidPath { path: at } if at == path),
            "{error:?}"
        );
    }

    #[test]
    fn the_ffprobe_timeout_is_30_seconds() {
        assert_eq!(PROBE_TIMEOUT, Duration::from_secs(30));
    }

    // ----- parse_probe -----

    #[test]
    fn an_mp4_sample_parses_to_the_full_model() {
        assert_eq!(parsed(MP4_H264_AAC), mp4_h264_aac());
    }

    #[test]
    fn a_matroska_sample_with_hevc_surround_titles_and_chapters_parses_fully() {
        let info = parsed(MKV_HEVC_AC3);

        assert_eq!(info.container, "matroska,webm");
        assert_eq!(info.container_name, some("Matroska / WebM"));
        assert_eq!(
            (info.duration, info.size, info.bit_rate),
            (Some(2.006), Some(166_567), Some(664_275))
        );
        assert_eq!(info.streams.len(), 2, "{:#?}", info.streams);
        // No bits_per_raw_sample and no stream duration or bit rate in Matroska: the bit depth
        // comes from the pixel format, the others stay empty.
        assert_eq!(
            *stream(&info, 0),
            Stream {
                index: 0,
                kind: StreamKind::Video,
                codec: some("hevc"),
                profile: some("Main 10"),
                codec_tag: None,
                language: None,
                title: some("Main video"),
                duration: None,
                start_time: Some(0.0),
                bit_rate: None,
                dispositions: Vec::new(),
                tags: tags(&[
                    ("title", "Main video"),
                    ("ENCODER", "Lavc63.24.100 libx265"),
                    ("DURATION", "00:00:02.000000000"),
                ]),
                encrypted: false,
                video: Some(VideoProps {
                    width: 320,
                    height: 180,
                    pixel_format: some("yuv420p10le"),
                    frame_rate: Some(Rational { num: 25, den: 1 }),
                    bit_depth: Some(10),
                    color_transfer: None,
                    color_primaries: None,
                    color_space: None,
                    cover_art: false,
                    level: Some(60),
                    field_order: some("progressive"),
                    variable_frame_rate: false,
                }),
                audio: None,
            }
        );
        assert_eq!(
            *stream(&info, 1),
            Stream {
                index: 1,
                kind: StreamKind::Audio,
                codec: some("ac3"),
                profile: None,
                codec_tag: None,
                language: some("deu"),
                title: some("Surround"),
                duration: None,
                start_time: Some(0.0),
                bit_rate: Some(448_000),
                dispositions: Vec::new(),
                tags: tags(&[
                    ("language", "deu"),
                    ("title", "Surround"),
                    ("ENCODER", "Lavc63.24.100 ac3"),
                    ("DURATION", "00:00:02.006000000"),
                ]),
                encrypted: false,
                video: None,
                audio: Some(AudioProps {
                    channels: Some(6),
                    channel_layout: some("5.1(side)"),
                    sample_rate: Some(44_100),
                }),
            }
        );
        assert_eq!(
            info.tags,
            tags(&[
                ("title", "Matroska sample"),
                ("COMMENT", "Two chapters, 5.1 sound"),
                ("ENCODER", "Lavf63.16.100"),
            ])
        );
        assert_eq!(
            info.chapters,
            [
                Chapter {
                    start: 0.0,
                    end: 1.0,
                    title: some("Intro"),
                },
                Chapter {
                    start: 1.0,
                    end: 2.0,
                    title: some("Main part"),
                },
            ]
        );
        assert_eq!(info.mp4_layout, None);
    }

    #[test]
    fn an_mp4_sample_with_cover_art_two_audio_tracks_a_subtitle_and_chapters() {
        let info = parsed(MP4_RICH);

        type Summary<'a> = (
            &'a StreamKind,
            Option<&'a str>,
            Option<&'a str>,
            &'a [String],
        );
        let summary: Vec<Summary<'_>> = info
            .streams
            .iter()
            .map(|stream| {
                (
                    &stream.kind,
                    stream.codec.as_deref(),
                    stream.language.as_deref(),
                    stream.dispositions.as_slice(),
                )
            })
            .collect();
        let default = strings(&["default"]);
        let attached_pic = strings(&["attached_pic"]);
        let none: &[String] = &[];
        let expected: [Summary<'_>; 6] = [
            (&StreamKind::Video, Some("h264"), None, &default),
            (&StreamKind::Audio, Some("aac"), Some("eng"), &default),
            (&StreamKind::Audio, Some("aac"), Some("deu"), none),
            (
                &StreamKind::Subtitle,
                Some("mov_text"),
                Some("eng"),
                &default,
            ),
            (&StreamKind::Data, Some("bin_data"), Some("eng"), none),
            (&StreamKind::Video, Some("mjpeg"), None, &attached_pic),
        ];
        assert_eq!(summary, expected);
        let cover = stream(&info, 5);
        assert_eq!(
            cover.video.as_ref().map(|video| (
                video.width,
                video.height,
                video.pixel_format.as_deref(),
                video.bit_depth,
                video.cover_art
            )),
            Some((64, 64, Some("yuvj420p"), Some(8), true)),
            "{cover:?}"
        );
        assert_eq!(
            cover.tags,
            Vec::<Tag>::new(),
            "the cover has no tags object: {cover:?}"
        );
        let subtitle = stream(&info, 3);
        assert_eq!(
            (
                subtitle.codec_tag.as_deref(),
                &subtitle.video,
                &subtitle.audio
            ),
            (Some("tx3g"), &None, &None),
            "{subtitle:?}"
        );
        assert_eq!(info.main_video().map(|stream| stream.index), Some(0));
        assert_eq!(info.main_audio().map(|stream| stream.index), Some(1));
        for (key, value) in [("title", "Rich clip"), ("artist", "vc-testkit")] {
            assert!(
                info.tags.contains(&tags(&[(key, value)])[0]),
                "{key}={value} missing in {:?}",
                info.tags
            );
        }
        assert_eq!(
            info.chapters,
            [
                Chapter {
                    start: 0.0,
                    end: 1.0,
                    title: some("Opening"),
                },
                Chapter {
                    start: 1.0,
                    end: 2.0,
                    title: some("Ending"),
                },
            ]
        );
    }

    #[test]
    fn encrypted_sample_entries_are_flagged_and_keep_their_codec() {
        let info = parsed(MP4_ENCRYPTED);

        let flags: Vec<(Option<&str>, Option<&str>, bool)> = info
            .streams
            .iter()
            .map(|stream| {
                (
                    stream.codec.as_deref(),
                    stream.codec_tag.as_deref(),
                    stream.encrypted,
                )
            })
            .collect();
        assert_eq!(
            flags,
            [
                (Some("h264"), Some("encv"), true),
                (Some("aac"), Some("enca"), true),
            ]
        );
    }

    #[test]
    fn exactly_the_encrypted_codec_tags_count() {
        for (tag, encrypted) in [
            ("encv", true),
            ("enca", true),
            ("drms", true),
            ("drmi", true),
            ("p608", true),
            ("avc1", false),
            ("mp4a", false),
            ("ENCV", false),
            ("Encv", false),
        ] {
            let json = single_video(&format!(r#", "codec_tag_string": "{tag}""#));

            let info = parsed(&json);

            assert_eq!(stream(&info, 0).encrypted, encrypted, "{tag:?}");
        }
    }

    #[test]
    fn odd_and_missing_fields_become_empty_values_never_an_error() {
        let info = parsed(ODD_FIELDS);

        // The container: N/A and missing values, no tags, no chapters key.
        assert_eq!(info.container, "matroska,webm");
        assert_eq!(
            (
                &info.container_name,
                info.duration,
                info.size,
                info.bit_rate
            ),
            (&None, None, None, None)
        );
        assert_eq!(info.tags, Vec::<Tag>::new());
        assert_eq!(info.chapters, Vec::<Chapter>::new());
        assert_eq!(info.streams.len(), 4, "{:#?}", info.streams);

        // Stream 0: empty codec tag, N/A numbers, 0/0 frame rates, no tags, two dispositions
        // in document order (not alphabetical).
        assert_eq!(
            *stream(&info, 0),
            Stream {
                index: 0,
                kind: StreamKind::Video,
                codec: some("h264"),
                profile: None,
                codec_tag: None,
                language: None,
                title: None,
                duration: None,
                start_time: None,
                bit_rate: None,
                dispositions: strings(&["original", "comment"]),
                tags: Vec::new(),
                encrypted: false,
                video: Some(VideoProps {
                    width: 640,
                    height: 360,
                    pixel_format: some("yuv420p10le"),
                    frame_rate: None,
                    bit_depth: Some(10),
                    color_transfer: None,
                    color_primaries: None,
                    color_space: None,
                    cover_art: false,
                    level: None,
                    field_order: None,
                    variable_frame_rate: false,
                }),
                audio: None,
            }
        );
        // Stream 1: no codec name, `und` language, N/A sample rate, no channels, no
        // disposition object.
        assert_eq!(
            *stream(&info, 1),
            Stream {
                index: 1,
                kind: StreamKind::Audio,
                codec: None,
                profile: None,
                codec_tag: None,
                language: None,
                title: some("Commentary"),
                duration: None,
                start_time: None,
                bit_rate: None,
                dispositions: Vec::new(),
                tags: tags(&[("language", "und"), ("title", "Commentary")]),
                encrypted: false,
                video: None,
                audio: Some(AudioProps {
                    channels: None,
                    channel_layout: None,
                    sample_rate: None,
                }),
            }
        );
        // Stream 2: avg_frame_rate 0/0 falls back to r_frame_rate; bits_per_raw_sample 0 falls
        // back to the pixel format.
        let fallback = stream(&info, 2).video.clone();
        assert_eq!(
            fallback.map(|video| (video.frame_rate, video.bit_depth)),
            Some((
                Some(Rational {
                    num: 24_000,
                    den: 1001
                }),
                Some(8)
            ))
        );
        // Stream 3: an attachment is neither video nor audio.
        let attachment = stream(&info, 3);
        assert_eq!(
            (
                &attachment.kind,
                attachment.codec.as_deref(),
                &attachment.video,
                &attachment.audio
            ),
            (&StreamKind::Attachment, Some("ttf"), &None, &None),
            "{attachment:?}"
        );
        // The default video stream wins over the earlier one without.
        assert_eq!(info.main_video().map(|stream| stream.index), Some(2));
    }

    #[test]
    fn bits_per_raw_sample_wins_over_the_pixel_format() {
        let json = single_video(r#", "pix_fmt": "yuv420p", "bits_per_raw_sample": "10""#);

        let info = parsed(&json);

        let depth = stream(&info, 0).video.as_ref().and_then(|v| v.bit_depth);
        assert_eq!(depth, Some(10), "{info:?}");
    }

    #[test]
    fn start_times_are_read_also_before_zero_and_stay_empty_when_they_say_nothing() {
        for (said, expected) in [
            (r#""12.400000""#, Some(12.4)),
            (r#""-0.007000""#, Some(-0.007)),
            ("3", Some(3.0)),
            (r#""N/A""#, None),
            (r#""inf""#, None),
        ] {
            let field = format!(r#""start_time": {said}"#);
            let json = single_video(&format!(", {field}"))
                .replace(r#""format": {"#, &format!(r#""format": {{{field}, "#));

            let info = parsed(&json);

            assert_eq!(stream(&info, 0).start_time, expected, "{said}");
            assert_eq!(info.start_time, expected, "{said}");
        }
        let without = parsed(&single_video(""));
        assert_eq!(stream(&without, 0).start_time, None);
        assert_eq!(without.start_time, None);
    }

    #[test]
    fn colors_are_read_by_ffprobes_names() {
        let json = single_video(
            r#", "color_transfer": "smpte2084", "color_primaries": "bt2020", "color_space": "bt2020c""#,
        );

        let info = parsed(&json);

        let video = stream(&info, 0).video.as_ref().unwrap();
        assert_eq!(video.color_transfer, some("smpte2084"));
        assert_eq!(video.color_primaries, some("bt2020"));
        assert_eq!(video.color_space, some("bt2020c"));
        let without = parsed(&single_video(""));
        let video = stream(&without, 0).video.as_ref().unwrap();
        assert_eq!(video.color_space, None);
    }

    fn frame_rate_of(info: &MediaInfo) -> Option<Rational> {
        stream(info, 0)
            .video
            .as_ref()
            .and_then(|video| video.frame_rate)
    }

    #[test]
    fn cover_art_has_no_frame_rate() {
        let rich = parsed(MP4_RICH);
        let cover_fields = r#", "r_frame_rate": "90000/1", "avg_frame_rate": "0/0""#;
        let cover = single_video(&format!(
            r#"{cover_fields}, "disposition": {{"attached_pic": 1}}"#
        ));
        let not_cover = single_video(cover_fields);

        // The sample's cover says r_frame_rate 90000/1, its time base.
        let rich_cover = stream(&rich, 5);
        assert_eq!(
            rich_cover.video.as_ref().map(|video| video.frame_rate),
            Some(None),
            "{rich_cover:?}"
        );
        assert_eq!(frame_rate_of(&parsed(&cover)), None, "attached_pic");
        assert_eq!(
            frame_rate_of(&parsed(&not_cover)),
            Some(Rational {
                num: 90_000,
                den: 1
            }),
            "the same stream without attached_pic"
        );
    }

    #[test]
    fn the_nominal_frame_rate_wins_when_the_average_is_within_2_percent_of_it() {
        let rate = |num, den| Some(Rational { num, den });
        // (avg_frame_rate, r_frame_rate, expected); None leaves the field out.
        let cases: [(Option<&str>, Option<&str>, Option<Rational>); 12] = [
            // A fragmented 25 fps MP4: the average is 24.71.
            (Some("320000/12949"), Some("25/1"), rate(25, 1)),
            // Exactly 2 % below and above.
            (Some("49/2"), Some("25/1"), rate(25, 1)),
            (Some("51/2"), Some("25/1"), rate(25, 1)),
            // Just over 2 %.
            (Some("2449/100"), Some("25/1"), rate(2449, 100)),
            // Variable rate: the nominal one is far too high.
            (Some("24/1"), Some("60/1"), rate(24, 1)),
            (Some("0/0"), Some("30000/1001"), rate(30_000, 1001)),
            (Some("25/1"), Some("0/0"), rate(25, 1)),
            (None, Some("25/1"), rate(25, 1)),
            (Some("24/1"), None, rate(24, 1)),
            (Some("0/0"), Some("0/0"), None),
            (Some("N/A"), Some("N/A"), None),
            (None, None, None),
        ];
        for (average, nominal, expected) in cases {
            let field = |name: &str, value: Option<&str>| {
                value.map_or(String::new(), |value| format!(r#", "{name}": "{value}""#))
            };
            let json = single_video(&format!(
                "{}{}",
                field("avg_frame_rate", average),
                field("r_frame_rate", nominal)
            ));

            let info = parsed(&json);

            assert_eq!(
                frame_rate_of(&info),
                expected,
                "avg {average:?}, r {nominal:?}"
            );
        }
    }

    fn video_of(info: &MediaInfo) -> &VideoProps {
        stream(info, 0)
            .video
            .as_ref()
            .unwrap_or_else(|| panic!("no video in {info:?}"))
    }

    #[test]
    fn the_codec_level_is_read_and_ffprobes_unknown_is_none() {
        for (fields, expected) in [
            (r#", "level": 41"#, Some(41)),
            (r#", "level": 120"#, Some(120)),
            (r#", "level": -99"#, None),
            ("", None),
        ] {
            let info = parsed(&single_video(fields));

            assert_eq!(video_of(&info).level, expected, "{fields:?}");
        }
    }

    #[test]
    fn the_field_order_is_read_and_unknown_is_none() {
        for (fields, expected) in [
            (r#", "field_order": "progressive""#, some("progressive")),
            (r#", "field_order": "tt""#, some("tt")),
            (r#", "field_order": "bb""#, some("bb")),
            (r#", "field_order": "unknown""#, None),
            ("", None),
        ] {
            let info = parsed(&single_video(fields));

            assert_eq!(video_of(&info).field_order, expected, "{fields:?}");
        }
    }

    #[test]
    fn a_frame_rate_more_than_2_percent_off_the_nominal_one_is_variable() {
        // (avg_frame_rate, r_frame_rate, variable); None leaves the field out.
        let cases: [(Option<&str>, Option<&str>, bool); 9] = [
            (Some("25/1"), Some("25/1"), false),
            // A fragmented 25 fps MP4, 1.2 % under: the same rate, measured imprecisely.
            (Some("320000/12949"), Some("25/1"), false),
            // 23.976 against 29.97: 20 % apart.
            (Some("24000/1001"), Some("30000/1001"), true),
            (Some("24/1"), Some("60/1"), true),
            // Just over 2 %.
            (Some("2449/100"), Some("25/1"), true),
            (None, Some("25/1"), false),
            (Some("25/1"), None, false),
            (Some("0/0"), Some("30000/1001"), false),
            (None, None, false),
        ];
        for (average, nominal, expected) in cases {
            let field = |name: &str, value: Option<&str>| {
                value.map_or(String::new(), |value| format!(r#", "{name}": "{value}""#))
            };
            let json = single_video(&format!(
                "{}{}",
                field("avg_frame_rate", average),
                field("r_frame_rate", nominal)
            ));

            let info = parsed(&json);

            assert_eq!(
                video_of(&info).variable_frame_rate,
                expected,
                "avg {average:?}, r {nominal:?}"
            );
        }
    }

    #[test]
    fn a_video_varies_exactly_when_its_average_rate_is_used() {
        let rate = |num, den| Some(Rational { num, den });
        // (avg_frame_rate, expected frame_rate, variable) against an r_frame_rate of 25/1.
        let cases = [
            ("49/2", rate(25, 1), false),
            ("51/2", rate(25, 1), false),
            ("2449/100", rate(2449, 100), true),
            ("2551/100", rate(2551, 100), true),
        ];
        for (average, expected_rate, expected_variable) in cases {
            let json = single_video(&format!(
                r#", "avg_frame_rate": "{average}", "r_frame_rate": "25/1""#
            ));

            let info = parsed(&json);

            let video = video_of(&info);
            assert_eq!(video.frame_rate, expected_rate, "avg {average}");
            assert_eq!(
                video.variable_frame_rate, expected_variable,
                "avg {average}"
            );
        }
    }

    #[test]
    fn tags_keep_a_literal_n_a_and_drop_empty_values_while_numbers_do_not() {
        let json = r#"{
            "streams": [{"index": 0, "codec_type": "audio", "duration": "N/A", "bit_rate": "N/A",
                         "tags": {"title": "N/A", "comment": "", "handler_name": "N/A"}}],
            "chapters": [
                {"start_time": "0.000000", "end_time": "1.000000", "tags": {"title": "N/A"}},
                {"start_time": "1.000000", "end_time": "2.000000", "tags": {"title": ""}}
            ],
            "format": {"format_name": "matroska,webm", "duration": "N/A", "bit_rate": "N/A",
                       "tags": {"title": "N/A", "comment": "", "artist": "N/A"}}
        }"#;

        let info = parsed(json);

        assert_eq!(info.tags, tags(&[("title", "N/A"), ("artist", "N/A")]));
        assert_eq!((info.duration, info.bit_rate), (None, None), "container");
        let audio = stream(&info, 0);
        assert_eq!(audio.title, some("N/A"), "{audio:?}");
        assert_eq!(
            audio.tags,
            tags(&[("title", "N/A"), ("handler_name", "N/A")])
        );
        assert_eq!(
            (audio.duration, audio.bit_rate),
            (None, None),
            "stream: {audio:?}"
        );
        let titles: Vec<Option<&str>> = info
            .chapters
            .iter()
            .map(|chapter| chapter.title.as_deref())
            .collect();
        assert_eq!(titles, [Some("N/A"), None]);
    }

    #[test]
    fn output_without_a_format_has_an_empty_container_name_and_no_container_values() {
        let audio = r#""streams": [{"index": 0, "codec_type": "audio"}]"#;
        for json in [
            format!("{{{audio}}}"),
            format!(r#"{{{audio}, "format": null}}"#),
            format!(r#"{{{audio}, "format": {{}}}}"#),
        ] {
            let info = parsed(&json);

            assert_eq!(info.container, "", "{json}");
            assert_eq!(
                (
                    &info.container_name,
                    info.duration,
                    info.size,
                    info.bit_rate
                ),
                (&None, None, None, None),
                "{json}: (container_name, duration, size, bit_rate)"
            );
            assert_eq!(info.tags, Vec::<Tag>::new(), "{json}");
            assert_eq!(info.streams.len(), 1, "{json}: {:?}", info.streams);
        }
    }

    #[test]
    fn times_sizes_and_bit_rates_written_as_json_numbers_read_like_strings() {
        let json = r#"{
            "streams": [{"index": 0, "codec_type": "video", "width": 320, "height": 180,
                         "duration": 2.5, "bit_rate": 599040}],
            "chapters": [{"start_time": 0, "end_time": 1.25, "tags": {"title": "One"}}],
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2", "duration": 2.5,
                       "size": 169753, "bit_rate": 679012}
        }"#;

        let info = parsed(json);

        assert_eq!(
            (info.duration, info.size, info.bit_rate),
            (Some(2.5), Some(169_753), Some(679_012)),
            "container (duration, size, bit_rate)"
        );
        let video = stream(&info, 0);
        assert_eq!(
            (video.duration, video.bit_rate),
            (Some(2.5), Some(599_040)),
            "stream (duration, bit_rate)"
        );
        assert_eq!(
            info.chapters,
            [Chapter {
                start: 0.0,
                end: 1.25,
                title: some("One"),
            }]
        );
    }

    #[test]
    fn a_chapter_without_a_usable_start_or_end_is_dropped() {
        let json = r#"{
            "streams": [{"index": 0, "codec_type": "audio"}],
            "chapters": [
                {"end_time": "1.000000", "tags": {"title": "no start"}},
                {"start_time": "N/A", "end_time": "1.000000", "tags": {"title": "N/A start"}},
                {"start_time": "0.000000", "tags": {"title": "no end"}},
                {"start_time": "0.000000", "end_time": "N/A", "tags": {"title": "N/A end"}},
                {"start_time": "-1.000000", "end_time": "1.000000", "tags": {"title": "early"}},
                {"start_time": "-2.000000", "end_time": "-1.000000", "tags": {"title": "before"}},
                {"start_time": "0.000000", "end_time": "inf", "tags": {"title": "infinite"}},
                {"start_time": "1.000000", "end_time": "2.000000", "tags": {"title": "kept"}}
            ],
            "format": {"format_name": "matroska,webm"}
        }"#;

        let info = parsed(json);

        assert_eq!(
            info.chapters,
            [
                Chapter {
                    start: 0.0,
                    end: 1.0,
                    title: some("early"),
                },
                Chapter {
                    start: 1.0,
                    end: 2.0,
                    title: some("kept"),
                }
            ]
        );
    }

    #[test]
    fn a_part_of_an_unexpected_shape_counts_as_left_out() {
        for odd in ["null", "\"x\"", "7", "[1]", "true"] {
            let info = parsed(&format!(
                r#"{{
                    "streams": [
                        {odd},
                        {{"codec_type": "video", "codec_name": "h264", "tags": {odd},
                          "disposition": {odd}}},
                        {{"index": 2, "codec_type": "audio", "tags": {{"title": "Sound"}}}}
                    ],
                    "chapters": [
                        {odd},
                        {{"start_time": "0", "end_time": "1", "tags": {odd}}}
                    ],
                    "format": {{"format_name": "matroska,webm", "duration": "2.0", "tags": {odd}}}
                }}"#
            ));

            let indexes: Vec<u32> = info.streams.iter().map(|stream| stream.index).collect();
            assert_eq!(indexes, [1, 2], "{odd}");
            assert_eq!(stream(&info, 0).codec, some("h264"), "{odd}");
            assert_eq!(stream(&info, 0).tags, [], "{odd}");
            assert_eq!(stream(&info, 0).dispositions, strings(&[]), "{odd}");
            assert_eq!(stream(&info, 1).title, some("Sound"), "{odd}");
            assert_eq!(
                info.chapters,
                [Chapter {
                    start: 0.0,
                    end: 1.0,
                    title: None
                }],
                "{odd}"
            );
            assert_eq!((info.duration, &info.tags[..]), (Some(2.0), &[][..]));
        }
    }

    #[test]
    fn a_whole_section_of_an_unexpected_shape_counts_as_left_out() {
        for odd in ["null", "\"x\"", "7", "{\"a\": 1}"] {
            let info = parsed(&format!(
                r#"{{"streams": [{{"index": 0, "codec_type": "audio"}}],
                    "chapters": {odd}, "format": {odd}}}"#
            ));

            assert_eq!(info.streams.len(), 1, "{odd}");
            assert_eq!(info.chapters, [], "{odd}");
            assert_eq!((&info.container[..], info.duration), ("", None), "{odd}");

            // Without streams there is nothing left to read.
            let error = parse_probe(&source(), &format!(r#"{{"streams": {odd}}}"#))
                .expect_err("no streams");
            assert_eq!(error.kind(), ErrorKind::MediaUnreadable, "{odd}");
        }
    }

    /// `count` members of a JSON object: `"t0": "0", "t1": "1"` and so on.
    fn many_tags(count: usize) -> String {
        let members: Vec<String> = (0..count).map(|n| format!(r#""t{n}": "{n}""#)).collect();
        format!("{{{}}}", members.join(","))
    }

    /// ffprobe's JSON for a file with so many streams, each with so many tags, so many chapters
    /// and so many tags of its own.
    fn large(streams: usize, stream_tags: usize, chapters: usize, tags: usize) -> String {
        let stream = format!(
            r#"{{"codec_type": "audio", "tags": {}}}"#,
            many_tags(stream_tags)
        );
        let chapter = r#"{"start_time": "0", "end_time": "1"}"#;
        format!(
            r#"{{"streams": [{}], "chapters": [{}], "format": {{"tags": {}}}}}"#,
            vec![stream; streams].join(","),
            vec![chapter; chapters].join(","),
            many_tags(tags)
        )
    }

    #[test]
    fn the_first_500_streams_chapters_and_tags_are_kept() {
        let whole = bounded(&large(500, 0, 500, 500));
        let counts = |info: &MediaInfo| (info.streams.len(), info.chapters.len(), info.tags.len());
        assert_eq!(counts(&whole), (500, 500, 500));
        assert_eq!(whole.left_out, None);

        let part = bounded(&large(501, 0, 502, 503));

        assert_eq!(counts(&part), (500, 500, 500));
        assert_eq!(part.streams, whole.streams);
        assert_eq!(part.tags, whole.tags);
        assert_eq!(
            part.left_out,
            Some(LeftOut {
                streams: 1,
                chapters: 2,
                tags: 3,
                texts: 0,
            })
        );
    }

    #[test]
    fn the_tags_of_the_streams_share_2000_places() {
        for (streams, tags, kept) in [(1, 501, 500), (4, 500, 500), (5, 500, 400), (500, 12, 4)] {
            let info = bounded(&large(streams, tags, 0, 0));

            for stream in &info.streams {
                assert_eq!(stream.tags.len(), kept, "{streams} streams");
                assert_eq!(stream.tags[kept - 1].key, format!("t{}", kept - 1));
            }
            let left_out = u32::try_from(streams * (tags - kept)).unwrap();
            assert_eq!(
                info.left_out.map_or(0, |left_out| left_out.tags),
                left_out,
                "{streams} streams"
            );
        }
    }

    #[test]
    fn of_a_very_long_text_the_start_is_kept() {
        // Two bytes each, so that the cut is counted in characters.
        let long = "ü".repeat(2001);
        let whole = "ü".repeat(2000);
        let cut = format!("{whole}…");
        let info = bounded(&format!(
            r#"{{
                "streams": [{{"codec_type": "audio",
                             "tags": {{"language": "{long}", "title": "{long}", "{long}": "a"}}}}],
                "chapters": [{{"start_time": "0", "end_time": "1", "tags": {{"title": "{long}"}}}}],
                "format": {{"tags": {{"a": "{long}", "b": "{whole}"}}}}
            }}"#
        ));

        let audio = stream(&info, 0);
        assert_eq!(audio.language.as_deref(), Some(&cut[..]));
        assert_eq!(audio.title.as_deref(), Some(&cut[..]));
        assert_eq!(
            audio.tags,
            tags(&[("language", &cut), ("title", &cut), (&cut, "a")])
        );
        assert_eq!(info.chapters[0].title.as_deref(), Some(&cut[..]));
        assert_eq!(info.tags, tags(&[("a", &cut), ("b", &whole)]));
        // Language and title count once, as the tags they come from.
        assert_eq!(info.left_out.map(|left_out| left_out.texts), Some(5));
    }

    #[test]
    fn all_texts_of_a_file_together_keep_200000_characters() {
        let long = "x".repeat(2000);
        let members: Vec<String> = (0..500).map(|_| format!(r#""{long}": "{long}""#)).collect();
        let tags = format!("{{{}}}", members.join(","));
        let chapter =
            format!(r#"{{"start_time": "0", "end_time": "1", "tags": {{"title": "{long}"}}}}"#);
        let info = bounded(&format!(
            r#"{{
                "streams": [{{"codec_type": "audio",
                             "tags": {{"language": "{long}", "title": "{long}"}}}}],
                "chapters": [{}],
                "format": {{"tags": {tags}}}
            }}"#,
            vec![chapter; 500].join(",")
        ));

        let stream = stream(&info, 0);
        let all_tags = || info.tags.iter().chain(&stream.tags);
        let texts: Vec<&str> = all_tags()
            .flat_map(|tag| [&tag.key[..], &tag.value[..]])
            .chain(info.chapters.iter().filter_map(|c| c.title.as_deref()))
            .chain([&stream.language, &stream.title].map(|text| text.as_deref().unwrap()))
            .collect();
        let kept: usize = texts
            .iter()
            .map(|text| text.trim_end_matches('…').chars().count())
            .sum();

        assert_eq!(kept, 200_000);
        // The streams come first, the chapters last.
        assert_eq!(stream.title.as_deref(), Some(&long[..]));
        assert_eq!(info.chapters[499].title.as_deref(), Some("…"));
        let cut = texts.iter().filter(|text| text.ends_with('…')).count();
        assert_eq!(
            info.left_out.map(|left_out| left_out.texts),
            Some(u32::try_from(cut).unwrap())
        );
    }

    #[test]
    fn a_language_that_says_n_a_is_no_language() {
        let info = parsed(
            r#"{"streams": [{"index": 0, "codec_type": "audio", "tags": {"language": "N/A"}}]}"#,
        );

        assert_eq!(stream(&info, 0).language, None);
        assert_eq!(stream(&info, 0).tags, tags(&[("language", "N/A")]));
    }

    #[test]
    fn an_unknown_or_missing_codec_type_is_data() {
        let json = r#"{
            "streams": [
                {"index": 0, "codec_type": "hologram", "width": 320, "height": 180},
                {"index": 1, "channels": 2},
                {"index": 2, "codec_type": 1},
                {"index": 3, "codec_type": "data"}
            ],
            "format": {"format_name": "mpegts"}
        }"#;

        let info = parsed(json);

        for data in &info.streams {
            assert_eq!(
                (&data.kind, &data.video, &data.audio),
                (&StreamKind::Data, &None, &None),
                "{data:?}"
            );
        }
        assert_eq!(info.streams.len(), 4, "{:?}", info.streams);
    }

    #[test]
    fn a_missing_or_unreadable_index_falls_back_to_the_position() {
        let json = r#"{
            "streams": [
                {"codec_type": "video"},
                {"index": 7, "codec_type": "audio"},
                {"codec_type": "audio"},
                {"index": "N/A", "codec_type": "audio"},
                {"index": -1, "codec_type": "audio"},
                {"index": "9", "codec_type": "audio"}
            ],
            "format": {"format_name": "matroska,webm"}
        }"#;

        let info = parsed(json);

        let indexes: Vec<u32> = info.streams.iter().map(|stream| stream.index).collect();
        assert_eq!(indexes, [0, 7, 2, 3, 4, 9]);
    }

    #[test]
    fn output_that_is_not_a_media_description_is_unreadable_media() {
        for output in [
            "",
            "  \n",
            "Invalid data found when processing input",
            "{\n\n}",
            "{}",
            "[]",
            "null",
            "\"streams\"",
            r#"{"streams": []}"#,
            r#"{"streams": [], "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2"}}"#,
        ] {
            let error = parse_probe(&source(), output).expect_err("this is not media");

            assert!(
                matches!(&error, FfmpegError::MediaUnreadable { path, .. } if *path == source()),
                "{output:?}: {error:?}"
            );
            assert_eq!(error.kind(), ErrorKind::MediaUnreadable, "{output:?}");
        }
    }

    // ----- mp4_layout -----

    /// An ISO BMFF box with a 32-bit size.
    fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = u32::try_from(8 + payload.len()).unwrap();
        [&size.to_be_bytes()[..], kind, payload].concat()
    }

    /// An ISO BMFF box with size 1 and the real size as a 64-bit number after the type.
    fn atom64(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let size = u64::try_from(16 + payload.len()).unwrap();
        [&1u32.to_be_bytes()[..], kind, &size.to_be_bytes(), payload].concat()
    }

    /// A box header with a size of our choosing, followed by `payload`.
    fn header(size: u32, kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        [&size.to_be_bytes()[..], kind, payload].concat()
    }

    fn ftyp() -> Vec<u8> {
        atom(b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41")
    }

    fn moov() -> Vec<u8> {
        atom(b"moov", &atom(b"mvhd", &[0; 100]))
    }

    fn mdat() -> Vec<u8> {
        atom(b"mdat", &[0xAB; 64])
    }

    fn moof() -> Vec<u8> {
        atom(b"moof", &atom(b"mfhd", &[0; 8]))
    }

    fn layout(bytes: &[u8]) -> Option<Mp4Layout> {
        mp4_layout(&mut Cursor::new(bytes)).expect("reading from memory cannot fail")
    }

    fn layout_of(faststart: bool, fragmented: bool) -> Option<Mp4Layout> {
        Some(Mp4Layout {
            faststart,
            fragmented,
        })
    }

    #[test]
    fn moov_before_mdat_is_faststart_and_after_it_is_not() {
        let faststart = [ftyp(), moov(), mdat()].concat();
        let index_at_end = [ftyp(), mdat(), moov()].concat();

        assert_eq!(layout(&faststart), layout_of(true, false));
        assert_eq!(layout(&index_at_end), layout_of(false, false));
    }

    #[test]
    fn a_top_level_moof_or_an_mvex_in_moov_means_fragmented() {
        let with_moof = [ftyp(), moov(), moof(), mdat()].concat();
        let mvex = atom(b"mvex", &atom(b"trex", &[0; 24]));
        let moov_with_mvex = atom(b"moov", &[atom(b"mvhd", &[0; 100]), mvex.clone()].concat());
        let with_mvex = [ftyp(), moov_with_mvex, mdat()].concat();
        let moov_with_deep_mvex = atom(b"moov", &atom(b"trak", &mvex));
        let with_deep_mvex = [ftyp(), moov_with_deep_mvex, mdat()].concat();

        assert_eq!(layout(&with_moof), layout_of(true, true));
        assert_eq!(layout(&with_mvex), layout_of(true, true));
        assert_eq!(layout(&with_deep_mvex), layout_of(true, false));
    }

    #[test]
    fn a_64_bit_box_size_is_followed() {
        // The payload looks like an mdat box; a walk that did not skip by the 64-bit size would
        // see it before the moov.
        let free64 = atom64(b"free", &atom(b"mdat", &[0; 16]));
        let skipped_free = [ftyp(), free64, moov(), mdat()].concat();
        let mdat64 = atom64(b"mdat", &[0xAB; 40]);
        let fragment_after_big_mdat = [ftyp(), moov(), mdat64, moof()].concat();

        assert_eq!(layout(&skipped_free), layout_of(true, false));
        assert_eq!(layout(&fragment_after_big_mdat), layout_of(true, true));
    }

    #[test]
    fn a_box_of_size_0_runs_to_the_end_of_the_file() {
        // The moov bytes after the open-ended mdat belong to it.
        let open_mdat = [ftyp(), header(0, b"mdat", &[0xAB; 32]), moov()].concat();
        let open_mdat_last = [ftyp(), moov(), header(0, b"mdat", &[0xAB; 32])].concat();

        assert_eq!(layout(&open_mdat), layout_of(false, false));
        assert_eq!(layout(&open_mdat_last), layout_of(true, false));
    }

    #[test]
    fn data_that_does_not_start_with_a_plausible_box_has_no_layout() {
        let matroska: [u8; 11] = [
            0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81, 0x01, 0x42, 0xF7,
        ];
        let avi = *b"RIFF\x24\x00\x00\x00AVI LIST\x04\x00\x00\x00hdrl";
        let unknown_first_box = [atom(b"abcd", &[0; 8]), moov(), mdat()].concat();
        let ftyp = ftyp();
        let cases: [(&str, &[u8]); 6] = [
            ("Matroska", &matroska),
            ("AVI", &avi),
            ("text", b"This is not a video.\n"),
            ("unknown first box", &unknown_first_box),
            ("empty", b""),
            ("7 bytes", &ftyp[..7]),
        ];
        for (name, bytes) in cases {
            assert_eq!(layout(bytes), None, "{name}");
        }
    }

    #[test]
    fn every_plausible_first_box_is_accepted() {
        for first in [
            b"ftyp", b"styp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot",
        ] {
            let bytes = [atom(first, &[0; 8]), moov(), mdat()].concat();

            assert!(
                layout(&bytes).is_some(),
                "{}",
                String::from_utf8_lossy(first)
            );
        }
    }

    #[test]
    fn a_box_smaller_than_its_header_stops_the_walk_with_what_was_seen() {
        let mut broken: Vec<(String, Vec<u8>)> = (2..8)
            .map(|size| (format!("size {size}"), header(size, b"junk", &[0; 32])))
            .collect();
        for size in [0u64, 8, 15] {
            let header64 = [
                &1u32.to_be_bytes()[..],
                b"junk",
                &size.to_be_bytes(),
                &[0; 32],
            ];
            broken.push((format!("64-bit size {size}"), header64.concat()));
        }
        for (name, bad) in broken {
            // What follows the bad box must not be reached.
            let bytes = [ftyp(), moof(), bad, moov(), mdat()].concat();

            assert_eq!(layout(&bytes), layout_of(false, true), "{name}");
        }
    }

    #[test]
    fn truncated_data_reports_what_was_seen_so_far() {
        let cases: [(&str, Vec<u8>); 4] = [
            (
                "mdat claims more than there is",
                [ftyp(), moof(), header(10_000, b"mdat", &[0; 10])].concat(),
            ),
            ("a stray tail", [ftyp(), moof(), vec![0, 0, 0]].concat()),
            (
                "64-bit size cut short",
                [ftyp(), moof(), [0, 0, 0, 1].to_vec(), b"mdat\0\0".to_vec()].concat(),
            ),
            (
                "huge 64-bit size",
                [
                    ftyp(),
                    moof(),
                    [&1u32.to_be_bytes()[..], b"mdat", &u64::MAX.to_be_bytes()].concat(),
                ]
                .concat(),
            ),
        ];
        for (name, bytes) in cases {
            assert_eq!(layout(&bytes), layout_of(false, true), "{name}");
        }
        let moov_cut_short = [ftyp(), header(500, b"moov", &atom(b"mvhd", &[0; 20]))].concat();
        assert!(
            matches!(
                layout(&moov_cut_short),
                Some(Mp4Layout {
                    fragmented: false,
                    ..
                })
            ),
            "{:?}",
            layout(&moov_cut_short)
        );
    }

    #[test]
    fn the_walk_stops_after_1024_top_level_boxes() {
        let free = atom(b"free", &[]);
        // ftyp is box 1, so the moof is box 1024 in the first file and box 1025 in the second.
        let moof_at_1024 = [vec![ftyp()], vec![free.clone(); 1022], vec![moof()]].concat();
        let moof_at_1025 = [vec![ftyp()], vec![free; 1023], vec![moof()]].concat();

        assert_eq!(layout(&moof_at_1024.concat()), layout_of(false, true));
        assert_eq!(layout(&moof_at_1025.concat()), layout_of(false, false));
    }

    // ----- mp4_encrypted_tracks -----

    /// An `stsd` box whose payload after version and flags is `entries`, `count` of them.
    fn stsd_of(count: u32, entries: &[u8]) -> Vec<u8> {
        atom(
            b"stsd",
            &[&[0; 4][..], &count.to_be_bytes(), entries].concat(),
        )
    }

    /// An `stsd` box with one sample entry of type `entry`.
    fn stsd(entry: &[u8; 4]) -> Vec<u8> {
        stsd_of(1, &atom(entry, &[0; 16]))
    }

    /// A box of type `kind` holding `junk` boxes no walk looks for, then `wanted`.
    fn nest(kind: &[u8; 4], junk: usize, wanted: Vec<u8>) -> Vec<u8> {
        let mut children = vec![atom(b"junk", &[0; 4]); junk];
        children.push(wanted);
        atom(kind, &children.concat())
    }

    /// A track `trak/mdia/minf/stbl/` around `stsd`, with `junk` unrelated boxes before the
    /// wanted child on each of the five levels.
    fn trak_around(stsd: Vec<u8>, junk: usize) -> Vec<u8> {
        let stbl = nest(b"stbl", junk, stsd);
        let minf = nest(b"minf", junk, stbl);
        let mdia = nest(b"mdia", junk, minf);
        nest(b"trak", junk, mdia)
    }

    /// A track whose only sample entry is of type `entry`.
    fn trak(entry: &[u8; 4]) -> Vec<u8> {
        trak_around(stsd(entry), 0)
    }

    /// A `moov` box holding a movie header and `traks`.
    fn moov_with(traks: &[Vec<u8>]) -> Vec<u8> {
        atom(
            b"moov",
            &[&[atom(b"mvhd", &[0; 100])][..], traks].concat().concat(),
        )
    }

    /// An MP4 with its index first, holding `traks`.
    fn movie(traks: &[Vec<u8>]) -> Vec<u8> {
        [ftyp(), moov_with(traks), mdat()].concat()
    }

    fn encrypted_tracks(bytes: &[u8]) -> Vec<bool> {
        mp4_encrypted_tracks(&mut Cursor::new(bytes)).expect("reading from memory cannot fail")
    }

    #[test]
    fn a_track_is_encrypted_exactly_when_its_sample_entry_is_an_encrypted_type() {
        let mixed = movie(&[trak(b"encv"), trak(b"avc1"), trak(b"enca"), trak(b"mp4a")]);
        assert_eq!(encrypted_tracks(&mixed), [true, false, true, false]);

        for (entry, encrypted) in [
            (b"encv", true),
            (b"enca", true),
            (b"drms", true),
            (b"drmi", true),
            (b"p608", true),
            (b"avc1", false),
            (b"hvc1", false),
            (b"mp4a", false),
            (b"tx3g", false),
            (b"ENCV", false),
            (b"Enca", false),
        ] {
            let bytes = movie(&[trak(entry)]);

            assert_eq!(
                encrypted_tracks(&bytes),
                [encrypted],
                "{}",
                String::from_utf8_lossy(entry)
            );
        }
    }

    #[test]
    fn the_sample_entry_is_found_behind_unrelated_boxes_on_every_level() {
        let bytes = movie(&[
            trak_around(stsd(b"encv"), 3),
            trak_around(stsd(b"mp4a"), 3),
            trak_around(stsd(b"enca"), 1),
        ]);

        assert_eq!(encrypted_tracks(&bytes), [true, false, true]);
    }

    #[test]
    fn a_track_without_a_readable_first_sample_entry_is_not_encrypted() {
        let encv = atom(b"encv", &[0; 16]);
        let stbl_without_stsd = atom(b"stbl", &atom(b"stts", &[0; 8]));
        let stbl_with_stray_encv = atom(b"stbl", &[encv.clone(), stsd(b"avc1")].concat());
        let cases: [(&str, Vec<u8>); 10] = [
            ("no mdia", atom(b"trak", &atom(b"tkhd", &[0; 84]))),
            (
                "no minf",
                atom(b"trak", &atom(b"mdia", &atom(b"mdhd", &[0; 24]))),
            ),
            (
                "no stbl",
                atom(
                    b"trak",
                    &atom(b"mdia", &atom(b"minf", &atom(b"vmhd", &[0; 12]))),
                ),
            ),
            (
                "no stsd",
                atom(b"trak", &atom(b"mdia", &atom(b"minf", &stbl_without_stsd))),
            ),
            (
                "stsd without entry count",
                trak_around(atom(b"stsd", &[0; 4]), 0),
            ),
            ("stsd without entries", trak_around(stsd_of(0, &[]), 0)),
            (
                "entry header cut off",
                trak_around(stsd_of(1, &encv[..6]), 0),
            ),
            (
                "entry smaller than its header",
                trak_around(stsd_of(1, &header(4, b"encv", &[0; 16])), 0),
            ),
            (
                "encrypted entry second",
                trak_around(
                    stsd_of(2, &[atom(b"avc1", &[0; 16]), encv.clone()].concat()),
                    0,
                ),
            ),
            (
                "encv in stbl, not in stsd",
                atom(
                    b"trak",
                    &atom(b"mdia", &atom(b"minf", &stbl_with_stray_encv)),
                ),
            ),
        ];
        for (name, track) in cases {
            // A plain encrypted track after it shows the walk went on.
            let bytes = movie(&[track, trak(b"encv")]);

            assert_eq!(encrypted_tracks(&bytes), [false, true], "{name}");
        }
    }

    #[test]
    fn data_that_is_not_iso_bmff_or_an_index_without_tracks_has_no_tracks() {
        let cases: [(&str, Vec<u8>); 4] = [
            ("text", b"This is not a video.\n".to_vec()),
            ("empty", Vec::new()),
            ("no tracks", movie(&[])),
            ("no moov", [ftyp(), mdat()].concat()),
        ];
        for (name, bytes) in cases {
            assert_eq!(encrypted_tracks(&bytes), Vec::<bool>::new(), "{name}");
        }
    }

    #[test]
    fn only_the_first_moov_counts() {
        let mvex = atom(b"mvex", &atom(b"trex", &[0; 24]));
        let second = atom(
            b"moov",
            &[atom(b"mvhd", &[0; 100]), mvex, trak(b"avc1"), trak(b"enca")].concat(),
        );
        let bytes = [ftyp(), moov_with(&[trak(b"encv")]), mdat(), second].concat();

        assert_eq!(layout(&bytes), layout_of(true, false));
        assert_eq!(encrypted_tracks(&bytes), [true]);
    }

    /// Counts the box headers read: reading one always starts with a seek to its offset.
    struct HeaderCounter {
        inner: Cursor<Vec<u8>>,
        headers: usize,
    }

    impl Read for HeaderCounter {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buf)
        }
    }

    impl Seek for HeaderCounter {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            if matches!(position, SeekFrom::Start(_)) {
                self.headers += 1;
            }
            self.inner.seek(position)
        }
    }

    #[test]
    fn all_levels_share_one_budget_of_box_headers() {
        // Each track costs 25 headers (5 junk boxes and the wanted one on four levels, and the
        // entry), so 1000 tracks need about 25 000: more than the budget, though no level holds
        // more than 1024 boxes.
        let traks = vec![trak_around(stsd(b"encv"), 5); 1000];
        let mut reader = HeaderCounter {
            inner: Cursor::new(movie(&traks)),
            headers: 0,
        };

        let tracks = mp4_encrypted_tracks(&mut reader).expect("reading from memory cannot fail");

        assert!(
            reader.headers <= MAX_BOX_HEADERS,
            "{} headers read, the budget is {MAX_BOX_HEADERS}",
            reader.headers
        );
        assert_eq!(tracks.len(), 1000, "every trak is seen in the moov");
        // The tracks walked before the budget ran out are encrypted, the rest are not known to
        // be.
        let walked = tracks.iter().take_while(|encrypted| **encrypted).count();
        assert!(
            walked > 0 && walked < 1000,
            "{walked} tracks walked to their entry"
        );
        assert!(
            tracks[walked..].iter().all(|encrypted| !encrypted),
            "a track after the budget ran out is flagged: {tracks:?}"
        );
    }

    // ----- probe -----

    /// What the fake ffprobe does.
    #[derive(Debug, Clone, Copy)]
    enum Reply {
        /// Exits 0 and prints this on stdout.
        Prints(&'static str),
        /// Exits non-zero and prints this on stderr.
        Fails(&'static str),
        /// Cannot be run; the runner reports this error kind.
        Error(io::ErrorKind),
    }

    /// Answers every run with `reply` and records the program and arguments. With `vanish`
    /// set it deletes that file first, as if the user moved it away while ffprobe ran.
    struct FakeRunner {
        reply: Reply,
        vanish: Option<PathBuf>,
        calls: Mutex<Vec<(PathBuf, Vec<String>)>>,
    }

    impl FakeRunner {
        fn new(reply: Reply) -> Self {
            Self {
                reply,
                vanish: None,
                calls: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<(PathBuf, Vec<String>)> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Runner for FakeRunner {
        fn run(&self, program: &Path, args: &[&str]) -> io::Result<Output> {
            let args = args.iter().map(|arg| (*arg).to_owned()).collect();
            self.calls.lock().unwrap().push((program.to_owned(), args));
            if let Some(file) = &self.vanish {
                fs::remove_file(file).unwrap();
            }
            match self.reply {
                Reply::Prints(stdout) => Ok(Output {
                    success: true,
                    stdout: stdout.to_owned(),
                    stderr: String::new(),
                }),
                Reply::Fails(stderr) => Ok(Output {
                    success: false,
                    stdout: "{\n\n}\n".to_owned(),
                    stderr: stderr.to_owned(),
                }),
                Reply::Error(kind) => Err(io::Error::new(kind, format!("fake {kind:?}"))),
            }
        }
    }

    fn ffprobe() -> PathBuf {
        absolute("/opt/ffmpeg/bin/ffprobe")
    }

    /// A folder holding `film.mp4` with `contents`, and the file's path.
    fn source_file(contents: &[u8]) -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("film.mp4");
        fs::write(&path, contents).unwrap();
        (dir, path)
    }

    fn probed(runner: &FakeRunner, path: &Path) -> MediaInfo {
        probe(&ffprobe(), runner, path)
            .unwrap_or_else(|error| panic!("{error}: {:?}", error.detail()))
    }

    #[test]
    fn probe_runs_ffprobe_once_and_returns_the_media_with_its_layout() {
        let (_dir, path) = source_file(&[ftyp(), moov(), mdat()].concat());
        let runner = FakeRunner::new(Reply::Prints(MP4_H264_AAC));

        let info = probed(&runner, &path);

        assert_eq!(
            runner.calls(),
            [(ffprobe(), probe_args(&path).unwrap())],
            "programs run"
        );
        let expected = MediaInfo {
            mp4_layout: layout_of(true, false),
            left_out: None,
            ..mp4_h264_aac()
        };
        assert_eq!(info, expected);
    }

    #[test]
    fn the_layout_is_read_from_the_file_for_the_mp4_family_only() {
        // The file has its index at the end, whatever the canned ffprobe output says.
        let index_at_end: Vec<u8> = [ftyp(), mdat(), moov()].concat();
        let text: Vec<u8> = b"This is not a video.\n".to_vec();
        // (ffprobe output, file contents, expected faststart; None for no layout)
        let cases: [(&str, &[u8], Option<bool>); 3] = [
            (MP4_H264_AAC, &index_at_end, Some(false)),
            (MKV_HEVC_AC3, &index_at_end, None),
            (MP4_H264_AAC, &text, None),
        ];
        for (output, contents, faststart) in cases {
            let (_dir, path) = source_file(contents);
            let runner = FakeRunner::new(Reply::Prints(output));

            let info = probed(&runner, &path);

            let expected = faststart.and_then(|faststart| layout_of(faststart, false));
            assert_eq!(
                info.mp4_layout, expected,
                "{} with {contents:?}",
                info.container
            );
        }
    }

    #[test]
    fn a_file_gone_before_its_layout_is_read_leaves_the_layout_empty() {
        let (_dir, path) = source_file(&[ftyp(), moov(), mdat()].concat());
        let runner = FakeRunner {
            vanish: Some(path.clone()),
            ..FakeRunner::new(Reply::Prints(MP4_H264_AAC))
        };

        let info = probed(&runner, &path);

        assert_eq!(info.mp4_layout, None);
        assert_eq!(info.streams.len(), 2, "{info:?}");
    }

    /// (ffprobe output, sample entries of the file's tracks in order, expected `encrypted` of
    /// every stream)
    type TrackCase = (&'static str, Vec<&'static [u8; 4]>, Vec<bool>);

    /// Probes a file whose tracks have the sample entries of `case`, with ffprobe printing its
    /// output, and checks `encrypted` of every stream.
    fn assert_encrypted_flags((output, entries, expected): TrackCase) {
        let traks: Vec<Vec<u8>> = entries.iter().map(|entry| trak(entry)).collect();
        let (_dir, path) = source_file(&movie(&traks));
        let runner = FakeRunner::new(Reply::Prints(output));

        let info = probed(&runner, &path);

        let flags: Vec<bool> = info.streams.iter().map(|stream| stream.encrypted).collect();
        let names: Vec<_> = entries
            .iter()
            .map(|entry| String::from_utf8_lossy(*entry))
            .collect();
        assert_eq!(
            flags,
            expected,
            "{} streams of {} in a file with tracks {names:?}",
            info.streams.len(),
            info.container
        );
    }

    #[test]
    fn encrypted_tracks_in_the_file_flag_their_streams() {
        let cases: [TrackCase; 5] = [
            (MP4_H264_AAC, vec![b"encv", b"mp4a"], vec![true, false]),
            (MP4_H264_AAC, vec![b"avc1", b"enca"], vec![false, true]),
            (MP4_H264_AAC, vec![b"avc1", b"mp4a"], vec![false, false]),
            // The codec tags (encv, enca) count whatever the file says.
            (MP4_ENCRYPTED, vec![b"avc1", b"mp4a"], vec![true, true]),
            // Not the MP4 family: the file is not read.
            (MKV_HEVC_AC3, vec![b"encv", b"enca"], vec![false, false]),
        ];
        for case in cases {
            assert_encrypted_flags(case);
        }
    }

    #[test]
    fn encrypted_tracks_flag_their_streams_also_when_there_are_more_than_are_kept() {
        let stream = r#"{"codec_type": "audio", "codec_name": "aac"}"#;
        let output = format!(
            r#"{{"streams": [{}], "format": {{"format_name": "mov,mp4,m4a,3gp,3g2,mj2"}}}}"#,
            vec![stream; 501].join(",")
        );
        let mut traks = vec![trak(b"mp4a"); 501];
        traks[1] = trak(b"enca");
        let (_dir, path) = source_file(&movie(&traks));
        let runner = FakeRunner::new(Reply::Prints(output.leak()));

        let info = probed(&runner, &path);

        assert_eq!(info.streams.len(), 500);
        let flags = info.streams[..2].iter().map(|stream| stream.encrypted);
        assert_eq!(flags.collect::<Vec<_>>(), [false, true]);
    }

    /// ffprobe output with the cover art between a video and an audio stream.
    const COVER_BETWEEN: &str = r#"{
        "streams": [
            {"index": 0, "codec_type": "video", "codec_name": "h264", "codec_tag_string": "avc1"},
            {"index": 1, "codec_type": "video", "codec_name": "mjpeg",
             "disposition": {"attached_pic": 1}},
            {"index": 2, "codec_type": "audio", "codec_name": "aac", "codec_tag_string": "mp4a"}
        ],
        "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2"}
    }"#;

    #[test]
    fn cover_art_is_skipped_when_tracks_are_matched_to_streams() {
        let cases: [TrackCase; 2] = [
            (
                COVER_BETWEEN,
                vec![b"avc1", b"enca"],
                vec![false, false, true],
            ),
            // Video, two audio tracks, subtitle, chapter text track; the cover is stream 5.
            (
                MP4_RICH,
                vec![b"avc1", b"mp4a", b"enca", b"tx3g", b"text"],
                vec![false, false, true, false, false, false],
            ),
        ];
        for case in cases {
            assert_encrypted_flags(case);
        }
    }

    #[test]
    fn no_track_flags_a_stream_when_the_numbers_differ() {
        let cases: [TrackCase; 5] = [
            (MP4_H264_AAC, vec![b"encv"], vec![false, false]),
            (
                MP4_H264_AAC,
                vec![b"encv", b"enca", b"encv"],
                vec![false, false],
            ),
            (MP4_H264_AAC, Vec::new(), vec![false, false]),
            // The cover counted as a track: six tracks for five streams that are not cover art.
            (MP4_RICH, vec![b"encv"; 6], vec![false; 6]),
            // The codec-tag rule still holds.
            (MP4_ENCRYPTED, vec![b"avc1"], vec![true, true]),
        ];
        for case in cases {
            assert_encrypted_flags(case);
        }
    }

    #[test]
    fn a_bad_path_or_a_missing_file_is_refused_without_running_ffprobe() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone.mp4");
        let relative = PathBuf::from("Movies/film.mp4");
        for (path, kind) in [
            (relative, ErrorKind::InvalidArgument),
            (missing, ErrorKind::Io),
            (dir.path().to_owned(), ErrorKind::Io),
        ] {
            let runner = FakeRunner::new(Reply::Prints(MP4_H264_AAC));

            let error = probe(&ffprobe(), &runner, &path).expect_err("nothing to probe");

            assert_eq!(error.kind(), kind, "{path:?}: {error:?}");
            assert_eq!(runner.calls(), Vec::new(), "{path:?}: programs run");
        }
    }

    #[test]
    fn a_relative_path_is_an_invalid_path_naming_it() {
        let runner = FakeRunner::new(Reply::Prints(MP4_H264_AAC));
        let relative = Path::new("film.mp4");

        let error = probe(&ffprobe(), &runner, relative).expect_err("relative");

        assert!(
            matches!(&error, FfmpegError::InvalidPath { path } if path == relative),
            "{error:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_non_utf8_path_is_refused_without_running_ffprobe() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(OsStr::from_bytes(b"\xFFfilm.mp4"));
        // Where the file system allows such a name (Linux) the file exists, so only the name can
        // be what is refused. macOS refuses to create it, and the name is still refused first.
        let _ = fs::write(&path, [ftyp(), moov(), mdat()].concat());
        let runner = FakeRunner::new(Reply::Prints(MP4_H264_AAC));

        let error = probe(&ffprobe(), &runner, &path).expect_err("not UTF-8");

        assert!(
            matches!(&error, FfmpegError::InvalidPath { path: at } if *at == path),
            "{error:?}"
        );
        assert_eq!(runner.calls(), Vec::new(), "programs run");
    }

    #[test]
    fn ffprobe_failing_is_unreadable_media_with_its_trimmed_stderr() {
        let (_dir, path) = source_file(b"This is not a video.\n");
        let stderr = "  [mov,mp4,m4a,3gp,3g2,mj2 @ 0x74cc44000] moov atom not found\n\
                      film.mp4: Invalid data found when processing input\n\n";
        let runner = FakeRunner::new(Reply::Fails(stderr));

        let error = probe(&ffprobe(), &runner, &path).expect_err("ffprobe failed");

        assert!(
            matches!(
                &error,
                FfmpegError::MediaUnreadable { path: at, reason }
                    if *at == path && reason == stderr.trim()
            ),
            "{error:?}"
        );
    }

    #[test]
    fn ffprobe_stderr_is_cut_to_2000_characters_at_a_character_boundary() {
        // (stderr, expected reason); two- and four-byte characters, so that a cut by bytes
        // would fall inside one.
        let cases = [
            (format!("  {}\n", "é".repeat(2500)), "é".repeat(2000)),
            ("a😀".repeat(1500), "a😀".repeat(1000)),
            (format!("{}\n\n", "é".repeat(2000)), "é".repeat(2000)),
            ("é".repeat(1999), "é".repeat(1999)),
        ];
        for (stderr, expected) in cases {
            let (_dir, path) = source_file(b"This is not a video.\n");
            // The fake replies with a 'static text; a few kilobytes per case.
            let stderr: &'static str = Box::leak(stderr.into_boxed_str());
            let runner = FakeRunner::new(Reply::Fails(stderr));

            let error = probe(&ffprobe(), &runner, &path).expect_err("ffprobe failed");

            let FfmpegError::MediaUnreadable { reason, .. } = &error else {
                panic!("{error:?}");
            };
            assert_eq!(
                reason.chars().count(),
                expected.chars().count(),
                "characters kept of {}",
                stderr.chars().count()
            );
            assert!(*reason == expected, "the reason is not the start of stderr");
        }
    }

    #[test]
    fn ffprobe_running_out_of_time_says_so_and_not_that_the_file_is_unreadable() {
        let (_dir, path) = source_file(b"slow");
        let runner = FakeRunner::new(Reply::Error(io::ErrorKind::TimedOut));

        let error = probe(&ffprobe(), &runner, &path).expect_err("ffprobe timed out");

        assert!(
            matches!(&error, FfmpegError::ProbeTimedOut { path: at } if *at == path),
            "{error:?}"
        );
        assert_eq!(error.kind(), ErrorKind::MediaTimedOut);
    }

    #[test]
    fn ffprobe_that_cannot_be_started_is_unusable() {
        for kind in [io::ErrorKind::NotFound, io::ErrorKind::PermissionDenied] {
            let (_dir, path) = source_file(b"anything");
            let runner = FakeRunner::new(Reply::Error(kind));

            let error = probe(&ffprobe(), &runner, &path).expect_err("ffprobe did not start");

            assert!(
                matches!(&error, FfmpegError::Unusable { path: at, .. } if *at == ffprobe()),
                "{kind:?}: {error:?}"
            );
        }
    }

    #[test]
    fn ffprobe_succeeding_without_media_is_unreadable_media() {
        let (_dir, path) = source_file(b"anything");
        let runner = FakeRunner::new(Reply::Prints("{\n\n}\n"));

        let error = probe(&ffprobe(), &runner, &path).expect_err("no streams");

        assert!(
            matches!(&error, FfmpegError::MediaUnreadable { path: at, .. } if *at == path),
            "{error:?}"
        );
    }
}
