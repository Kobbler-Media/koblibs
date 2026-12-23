// SPDX-License-Identifier: MIT OR Apache-2.0

//! The torrent's bytes as its real files on disk.
//!
//! Files are opened per operation: a season pack has more files than a process may have open.
//! Paths come from the `.torrent`, so every component is checked before any is used.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::metainfo::Metainfo;

/// Longest file name common file systems accept, in bytes.
const MAX_NAME_LEN: usize = 255;

#[derive(Debug)]
pub(crate) struct TorrentFiles {
    /// In torrent order, without gaps.
    spans: Vec<Span>,
}

#[derive(Debug)]
struct Span {
    /// `None` for padding, which is never written and reads as zeros.
    path: Option<PathBuf>,
    offset: u64,
    len: u64,
}

/// What the files looked like when a session ended (see [`TorrentFiles::stamp`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    /// Total length on disk.
    pub(crate) len: u64,
    /// Latest modification time, in nanoseconds since 1970.
    pub(crate) modified: u64,
}

impl TorrentFiles {
    /// Lays `meta`'s files out under `root`. Creates the empty ones, which no piece would.
    ///
    /// Fails if a path would leave `root` or two files would share one.
    pub(crate) fn open(root: &Path, meta: &Metainfo) -> io::Result<Self> {
        let mut seen = HashSet::new();
        let mut spans = Vec::with_capacity(meta.files.len());
        for file in &meta.files {
            let path = if file.padding {
                None
            } else {
                let folder = meta.multi_file.then_some(&meta.name);
                let relative = relative_path(folder.into_iter().chain(&file.path))?;
                if !seen.insert(relative.clone()) {
                    return Err(unusable("two files have the same path"));
                }
                Some(relative)
            };
            spans.push(Span {
                path,
                offset: file.offset,
                len: file.len,
            });
        }
        if seen
            .iter()
            .any(|p| p.ancestors().skip(1).any(|a| seen.contains(a)))
        {
            return Err(unusable("a file's path is also a folder"));
        }
        for span in &mut spans {
            if let Some(path) = &mut span.path {
                *path = root.join(&*path);
                if span.len == 0 {
                    create(path)?;
                }
            }
        }
        Ok(Self { spans })
    }

    /// Where file `index` is (or will be) on disk; `None` for padding.
    pub(crate) fn path(&self, index: usize) -> Option<&Path> {
        self.spans.get(index)?.path.as_deref()
    }

    pub(crate) fn write_all_at(&self, mut buf: &[u8], offset: u64) -> io::Result<()> {
        for (span, at, len) in self.parts(offset, buf.len())? {
            let (part, rest) = buf.split_at(len);
            if let Some(path) = &span.path {
                write_all_at(&create(path)?, part, at)?;
            }
            buf = rest;
        }
        Ok(())
    }

    pub(crate) fn read_exact_at(&self, mut buf: &mut [u8], offset: u64) -> io::Result<()> {
        for (span, at, len) in self.parts(offset, buf.len())? {
            let (part, rest) = buf.split_at_mut(len);
            match &span.path {
                Some(path) => read_exact_at(&File::open(path)?, part, at)?,
                None => part.fill(0),
            }
            buf = rest;
        }
        Ok(())
    }

    /// The files `len` bytes at `offset` cover: each with the offset in it and the length.
    fn parts(&self, offset: u64, len: usize) -> io::Result<Vec<(&Span, u64, usize)>> {
        let first = self.spans.partition_point(|s| s.offset + s.len <= offset);
        let (mut at, mut left) = (offset, len);
        let mut parts = Vec::new();
        for span in self.spans.get(first..).unwrap_or_default() {
            if left == 0 {
                break;
            }
            let within = at - span.offset;
            let here = usize::try_from(span.len - within).map_or(left, |n| n.min(left));
            if here > 0 {
                parts.push((span, within, here));
            }
            at += here as u64;
            left -= here;
        }
        if left > 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(parts)
    }

    /// Flushes every file that exists to disk.
    pub(crate) fn sync(&self) -> io::Result<()> {
        for path in self.spans.iter().filter_map(|s| s.path.as_ref()) {
            match OpenOptions::new().write(true).open(path) {
                Ok(file) => file.sync_all()?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Changes whenever a file is written, truncated or removed.
    pub(crate) fn stamp(&self) -> io::Result<Stamp> {
        let mut stamp = Stamp {
            len: 0,
            modified: 0,
        };
        for path in self.spans.iter().filter_map(|s| s.path.as_ref()) {
            let meta = match std::fs::metadata(path) {
                Ok(meta) => meta,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let since = meta
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?;
            let modified = u64::try_from(since.as_nanos()).map_err(io::Error::other)?;
            stamp.len += meta.len();
            stamp.modified = stamp.modified.max(modified);
        }
        Ok(stamp)
    }
}

fn unusable(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn relative_path<'a>(names: impl Iterator<Item = &'a String>) -> io::Result<PathBuf> {
    let mut path = PathBuf::new();
    for name in names {
        let mut components = Path::new(name).components();
        let plain = matches!(
            (components.next(), components.next()),
            (Some(Component::Normal(only)), None) if only == name.as_str()
        );
        if !plain || name.contains('\0') || name.len() > MAX_NAME_LEN {
            return Err(unusable("a file has an unusable name"));
        }
        path.push(name);
    }
    if path.as_os_str().is_empty() {
        return Err(unusable("a file has no name"));
    }
    Ok(path)
}

fn create(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    match options.open(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Some(folder) = path.parent() {
                std::fs::create_dir_all(folder)?;
            }
            options.open(path)
        }
        opened => opened,
    }
}

#[cfg(unix)]
pub(crate) fn write_all_at(file: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt as _;
    file.write_all_at(buf, offset)
}

#[cfg(unix)]
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt as _;
    file.read_exact_at(buf, offset)
}

#[cfg(windows)]
pub(crate) fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt as _;
    while !buf.is_empty() {
        let n = file.seek_write(buf, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(windows)]
fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt as _;
    while !buf.is_empty() {
        let n = file.seek_read(buf, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        buf = &mut buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Files as (path, contents, padding), in 8-byte pieces.
    fn torrent(name: &str, files: &[(&[&str], &[u8], bool)]) -> (Metainfo, Vec<u8>) {
        use sha1::Digest as _;
        use std::fmt::Write as _;
        let text = |s: &str| format!("{}:{s}", s.len());
        let mut list = String::new();
        for (path, data, padding) in files {
            let attr = if *padding { "4:attr1:p" } else { "" };
            let path: String = path.iter().map(|p| text(p)).collect();
            write!(list, "d{attr}6:lengthi{}e4:pathl{path}ee", data.len()).unwrap();
        }
        let all: Vec<u8> = files.iter().flat_map(|f| f.1).copied().collect();
        let hashes: Vec<u8> = all.chunks(8).flat_map(sha1::Sha1::digest).collect();
        let mut bytes = format!(
            "d4:infod5:filesl{list}e4:name{}12:piece lengthi8e6:pieces{}:",
            text(name),
            hashes.len()
        )
        .into_bytes();
        bytes.extend_from_slice(&hashes);
        bytes.extend_from_slice(b"ee");
        (Metainfo::from_bytes(&bytes).unwrap(), all)
    }

    #[test]
    fn pieces_land_in_the_files_they_span() {
        let dir = tempfile::tempdir().unwrap();
        let (meta, all) = torrent(
            "Show",
            &[
                (&["S01", "e1.mkv"], b"0123456789a", false),
                (&["empty.nfo"], b"", false),
                (&[".pad", "5"], &[0; 5], true),
                (&["S01", "e2.mkv"], b"second", false),
            ],
        );
        let files = TorrentFiles::open(dir.path(), &meta).unwrap();
        for (i, piece) in all.chunks(8).enumerate().rev() {
            files.write_all_at(piece, i as u64 * 8).unwrap();
        }
        let show = dir.path().join("Show");
        assert_eq!(
            std::fs::read(show.join("S01/e1.mkv")).unwrap(),
            b"0123456789a"
        );
        assert_eq!(std::fs::read(show.join("S01/e2.mkv")).unwrap(), b"second");
        assert_eq!(std::fs::read(show.join("empty.nfo")).unwrap(), b"");
        assert!(!show.join(".pad").exists());
        assert_eq!(files.path(3), Some(show.join("S01/e2.mkv").as_path()));
        assert_eq!(files.path(2), None);

        let mut read = vec![1; all.len()];
        files.read_exact_at(&mut read, 0).unwrap();
        assert_eq!(read, all);
        let mut middle = [1; 7];
        files.read_exact_at(&mut middle, 10).unwrap();
        assert_eq!(middle, all[10..17]);
        assert!(files.read_exact_at(&mut middle, 20).is_err());
    }

    #[test]
    fn hostile_paths_are_refused() {
        let long = "x".repeat(256);
        let long = [long.as_str()];
        let cases: [(&str, Vec<&[&str]>); 8] = [
            ("Show", vec![&["..", "x"]]),
            ("..", vec![&["x"]]),
            ("/etc", vec![&["x"]]),
            ("Show", vec![&["a/../../x"]]),
            ("Show", vec![&["."]]),
            ("Show", vec![&long]),
            ("Show", vec![&["same"], &["same"]]),
            ("Show", vec![&["a"], &["a", "b"]]),
        ];
        for (name, paths) in cases {
            let dir = tempfile::tempdir().unwrap();
            // The parser refuses some of these itself; this must not depend on it.
            let plain: [&[&str]; 2] = [&["0"], &["1"]];
            let files: Vec<(&[&str], &[u8], bool)> = plain[..paths.len()]
                .iter()
                .map(|p| (*p, &b"data"[..], false))
                .collect();
            let (mut meta, _) = torrent("Show", &files);
            meta.name = name.to_owned();
            for (file, path) in meta.files.iter_mut().zip(&paths) {
                file.path = path.iter().map(|p| (*p).to_owned()).collect();
            }
            assert!(
                TorrentFiles::open(dir.path(), &meta).is_err(),
                "{name} {paths:?}"
            );
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }
}
