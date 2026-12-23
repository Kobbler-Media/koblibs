// SPDX-License-Identifier: MIT OR Apache-2.0

//! Piece storage that survives restarts.
//!
//! Verified pieces are written in place into the torrent's own files (see
//! [`crate::files`]), so a finished download needs no copy. This relies on sparse files, which
//! the file systems of Linux and macOS have; NTFS zero-fills up to a far offset first.
//!
//! `pieces.idx` next to them gets one fixed-size record per stored piece after a header naming
//! the format and the torrent, so a later session can use the pieces again. Pieces are not
//! flushed as they are stored: after a crash or power loss a file may end early or hold
//! garbage, so the index read back only says which pieces may be there. Records that are torn
//! or fail their checksum are skipped, and every piece found is [`Check::Unverified`]: it
//! cannot be read until [`PieceStore::verify`] has checked it against the torrent's SHA-1.
//!
//! A session that ends cleanly flushes everything and appends a clean marker naming the files'
//! total length and latest modification time ([`CacheFile::seal`]). If the marker is still the
//! last record and the files still match it, the next session takes the pieces as
//! [`Check::Trusted`]: stored at once, and each checked when it is first read. Any later write
//! puts records after the marker, so a session that then crashes leaves no valid marker.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, Weak};

use sha1::Digest as _;

use crate::files::{Stamp, TorrentFiles, write_all_at};
use crate::metainfo::Metainfo;

/// The folder the torrent's files are in.
const FILES_DIR: &str = "files";
/// Which pieces are stored.
const INDEX_FILE: &str = "pieces.idx";
/// Starts `pieces.idx`.
const INDEX_MAGIC: &[u8; 8] = b"TPPIECES";
/// The format of `pieces.idx`. An index in another format is not read: the cache starts empty.
const INDEX_VERSION: u32 = 2;
/// Magic, version, piece count, info hash.
const HEADER_LEN: usize = 8 + 4 + 4 + 20;
/// Piece, length, value (used by the marker), checksum.
const RECORD_LEN: usize = 4 + 4 + 8 + 8;
/// An index holding more records than this per piece is not read (the cache starts empty).
/// A piece is only stored again after its copy went bad, so an honest index has about one.
const MAX_RECORDS_PER_PIECE: u64 = 4;
/// The piece number of the two records of the clean marker: the files' total length
/// (record length 0), then their latest modification time in nanoseconds since 1970 (record length 1). A record
/// of length 2 voids a marker before it (see [`CacheFile::unseal`]).
const MARKER: u32 = u32::MAX;

/// Stores verified pieces for one torrent.
#[derive(Debug)]
pub(crate) struct PieceStore {
    file: Arc<CacheFile>,
}

/// The files and their index, which instances of the same torrent share (see
/// [`PieceStore::share`]).
#[derive(Debug)]
pub(crate) struct CacheFile {
    files: TorrentFiles,
    /// Where each piece starts, and its length.
    places: Vec<(u64, u32)>,
    /// `pieces.idx`.
    index_file: File,
    /// Where the next index record is written.
    next_record: AtomicU64,
    info_hash: [u8; 20],
    /// Each piece's SHA-1.
    hashes: Vec<[u8; 20]>,
    /// The stored pieces.
    index: RwLock<Vec<Option<Check>>>,
    /// The clean marker on disk still holds: nothing was stored since it was written.
    sealed: AtomicBool,
}

/// How far a stored piece is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Check {
    /// Found through the index of a session that did not end cleanly: not read until
    /// [`PieceStore::verify`] has checked it.
    Unverified,
    /// Kept by a session that ended cleanly: counted as stored, and checked before it is first
    /// read (see [`PieceStore::read`]).
    Trusted,
    /// Checked in this session.
    Verified,
    /// Failed its check: not stored. Kept so the session does not leave a clean marker over its record.
    Bad,
}

impl PieceStore {
    /// Opens the store in `dir`, keeping the pieces an earlier session stored there for `meta`
    /// (trusted if it ended cleanly, unverified otherwise: see [`Check`]). Starts empty without
    /// a usable index: none, or one in another format or for another torrent. Blocking; reads
    /// only the index.
    pub(crate) fn open(dir: &Path, meta: &Metainfo) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let files = TorrentFiles::open(&dir.join(FILES_DIR), meta)?;
        let header = header(meta);
        let index_path = dir.join(INDEX_FILE);
        let parsed = std::fs::read(&index_path)
            .ok()
            .and_then(|bytes| parse_index(&bytes, &header, meta));
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        let (stored, next_record, index_file, sealed) = if let Some(index) = parsed {
            let sealed = match index.clean {
                Some(clean) => files.stamp().is_ok_and(|now| now == clean),
                None => false,
            };
            let check = if sealed {
                Check::Trusted
            } else {
                Check::Unverified
            };
            let stored = index.stored.iter().map(|s| s.then_some(check)).collect();
            // After the last whole record: a torn one is overwritten.
            let next_record = (HEADER_LEN + index.count * RECORD_LEN) as u64;
            (stored, next_record, options.open(&index_path)?, sealed)
        } else {
            let index_file = options.create(true).truncate(true).open(&index_path)?;
            write_all_at(&index_file, &header, 0)?;
            let stored = vec![None; meta.piece_count() as usize];
            (stored, HEADER_LEN as u64, index_file, false)
        };
        Ok(Self {
            file: Arc::new(CacheFile {
                files,
                places: (0..meta.piece_count())
                    .map(|p| (meta.piece_offset(p), meta.piece_size(p)))
                    .collect(),
                index_file,
                next_record: AtomicU64::new(next_record),
                info_hash: meta.info_hash,
                hashes: (0..meta.piece_count())
                    .map(|p| meta.piece_hash(p).copied().unwrap_or_default())
                    .collect(),
                index: RwLock::new(stored),
                sealed: AtomicBool::new(sealed),
            }),
        })
    }

    /// Where file `index` of the torrent is on disk (see [`TorrentFiles::path`]).
    pub(crate) fn file_path(&self, index: usize) -> Option<&Path> {
        self.file.files.path(index)
    }

    /// The cache file, without keeping it open: [`PieceStore::share`] can use it for as long
    /// as any store does.
    pub(crate) fn cache_file(&self) -> Weak<CacheFile> {
        Arc::downgrade(&self.file)
    }

    /// Holds the real index lock while a shutdown regression test simulates busy storage.
    #[cfg(test)]
    pub(crate) fn while_index_locked(&self, work: impl FnOnce()) {
        let _index = self.file.index_mut();
        work();
    }

    /// A store on `file` (see [`PieceStore::cache_file`]), if a store still uses it. For a
    /// torrent added again while an earlier instance is still in use (a reader finishing a
    /// request). The stores share the index, so pieces either verifies are the other's as well.
    pub(crate) fn share(file: &Weak<CacheFile>) -> Option<Self> {
        Some(Self {
            file: file.upgrade()?,
        })
    }

    /// The stored pieces, and how far each is trusted (never [`Check::Bad`]).
    pub(crate) fn stored(&self) -> Vec<(u32, Check)> {
        (0..)
            .zip(self.file.index().iter())
            .filter_map(|(piece, check)| Some((piece, check.filter(|c| *c != Check::Bad)?)))
            .collect()
    }

    /// Checks a stored piece against the torrent's SHA-1, so that it can be read. Returns
    /// whether it is stored and verified; a piece that does not match (or cannot be read) is
    /// forgotten. Blocking: call from a blocking thread.
    pub(crate) fn verify(&self, piece: u32) -> bool {
        let Some((check, at, len)) = self.file.slot(piece) else {
            return false;
        };
        match check {
            Check::Verified => return true,
            Check::Bad => return false,
            Check::Unverified | Check::Trusted => {}
        }
        let mut data = vec![0; len as usize];
        let ok = match self.file.files.read_exact_at(&mut data, at) {
            Ok(()) => self
                .file
                .hashes
                .get(piece as usize)
                .is_some_and(|expected| sha1::Sha1::digest(&data).as_slice() == expected),
            Err(error) => {
                tracing::debug!(%error, piece, "could not read a stored piece");
                false
            }
        };
        if !ok {
            tracing::warn!(piece, "a stored piece failed its check");
            self.file.unseal();
        }
        let mut index = self.file.index_mut();
        // Unless the piece was stored again meanwhile.
        if let Some(current) = index.get_mut(piece as usize)
            && *current == Some(check)
        {
            *current = Some(if ok { Check::Verified } else { Check::Bad });
        }
        ok
    }

    /// Stores a verified piece. Blocking: call from a blocking thread.
    pub(crate) fn write_piece(&self, piece: u32, data: &[u8]) -> io::Result<()> {
        let Some(&(at, len)) = self
            .file
            .places
            .get(piece as usize)
            .filter(|(_, len)| *len as usize == data.len())
        else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a whole piece",
            ));
        };
        self.file.sealed.store(false, Ordering::Relaxed);
        self.file.files.write_all_at(data, at)?;
        if let Some(check) = self.file.index_mut().get_mut(piece as usize) {
            *check = Some(Check::Verified);
        }
        let record = record(&self.file.info_hash, piece, len, 0);
        let record_at = self
            .file
            .next_record
            .fetch_add(RECORD_LEN as u64, Ordering::Relaxed);
        if let Err(error) = write_all_at(&self.file.index_file, &record, record_at) {
            // Stored for this session all the same; the next one downloads it again.
            tracing::warn!(%error, piece, "could not index a stored piece");
        }
        Ok(())
    }

    /// Reads `buf.len()` bytes starting `offset` bytes into a stored piece. Blocking. Fails
    /// rather than read past the end of the piece, into one that may not be stored, and for a piece kept from an earlier session that is not verified yet. A trusted piece
    /// is verified first; if it fails, so does the read, with [`io::ErrorKind::InvalidData`].
    pub(crate) fn read(&self, piece: u32, offset: u32, buf: &mut [u8]) -> io::Result<()> {
        let Some((check, at, len)) = self.file.slot(piece) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "piece is not stored",
            ));
        };
        if u64::from(offset) + buf.len() as u64 > u64::from(len) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "read past the end of the piece",
            ));
        }
        match check {
            Check::Verified => {}
            Check::Trusted => {
                if !self.verify(piece) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "stored piece failed its check",
                    ));
                }
            }
            Check::Unverified | Check::Bad => {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    "piece is not stored",
                ));
            }
        }
        self.file.files.read_exact_at(buf, at + u64::from(offset))
    }
}

impl CacheFile {
    fn index(&self) -> RwLockReadGuard<'_, Vec<Option<Check>>> {
        self.index.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn index_mut(&self) -> RwLockWriteGuard<'_, Vec<Option<Check>>> {
        self.index.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// How far a stored piece is trusted, where it starts, and its length.
    fn slot(&self, piece: u32) -> Option<(Check, u64, u32)> {
        let check = self.index().get(piece as usize).copied().flatten()?;
        let &(at, len) = self.places.get(piece as usize)?;
        Some((check, at, len))
    }

    /// Lets the next session trust the stored pieces (see [`Check::Trusted`]): flushes
    /// everything to disk and appends the clean marker. Does nothing if the marker on disk still
    /// holds, and leaves none while a piece of the index is unchecked or failed its check
    /// (those are checked again next time). Returns whether a marker holds now. Blocking.
    pub(crate) fn seal(&self) -> io::Result<bool> {
        if self.sealed.load(Ordering::Relaxed) {
            return Ok(true);
        }
        let doubtful = self
            .index()
            .iter()
            .flatten()
            .any(|c| matches!(c, Check::Unverified | Check::Bad));
        if doubtful {
            return Ok(false);
        }
        self.files.sync()?;
        let Stamp { len, modified } = self.files.stamp()?;
        // The records before the marker reach the disk first.
        self.index_file.sync_data()?;
        let mut marker = [0; 2 * RECORD_LEN];
        marker[..RECORD_LEN].copy_from_slice(&record(&self.info_hash, MARKER, 0, len));
        marker[RECORD_LEN..].copy_from_slice(&record(&self.info_hash, MARKER, 1, modified));
        let at = self
            .next_record
            .fetch_add(2 * RECORD_LEN as u64, Ordering::Relaxed);
        write_all_at(&self.index_file, &marker, at)?;
        self.index_file.sync_data()?;
        self.sealed.store(true, Ordering::Relaxed);
        Ok(true)
    }

    /// Voids the clean marker on disk, so the next session checks every piece again: one of
    /// them failed its check. A record after the marker is enough.
    fn unseal(&self) {
        if !self.sealed.swap(false, Ordering::Relaxed) {
            return;
        }
        let record = record(&self.info_hash, MARKER, 2, 0);
        let at = self
            .next_record
            .fetch_add(RECORD_LEN as u64, Ordering::Relaxed);
        if let Err(error) = write_all_at(&self.index_file, &record, at) {
            tracing::warn!(%error, "could not void the piece cache's clean marker");
        }
    }
}

/// The header `pieces.idx` starts with for `meta`.
fn header(meta: &Metainfo) -> [u8; HEADER_LEN] {
    let mut header = [0; HEADER_LEN];
    header[..8].copy_from_slice(INDEX_MAGIC);
    header[8..12].copy_from_slice(&INDEX_VERSION.to_le_bytes());
    header[12..16].copy_from_slice(&meta.piece_count().to_le_bytes());
    header[16..].copy_from_slice(&meta.info_hash);
    header
}

/// An index record: piece, length, and value (little-endian), then the first 8 bytes of the
/// SHA-1 of the info hash and those fields, which catches torn and stray records.
fn record(info_hash: &[u8; 20], piece: u32, len: u32, value: u64) -> [u8; RECORD_LEN] {
    let mut record = [0; RECORD_LEN];
    record[..4].copy_from_slice(&piece.to_le_bytes());
    record[4..8].copy_from_slice(&len.to_le_bytes());
    record[8..16].copy_from_slice(&value.to_le_bytes());
    let check = record_check(info_hash, &record);
    record[16..].copy_from_slice(&check);
    record
}

fn record_check(info_hash: &[u8; 20], record: &[u8; RECORD_LEN]) -> [u8; 8] {
    let digest = sha1::Sha1::new()
        .chain_update(info_hash)
        .chain_update(&record[..16])
        .finalize();
    let mut check = [0; 8];
    check.copy_from_slice(&digest[..8]);
    check
}

/// What `pieces.idx` says.
struct Index {
    /// Which pieces were stored, unchecked.
    stored: Vec<bool>,
    /// Whole records.
    count: usize,
    /// What the files looked like, if the index ends with a clean marker.
    clean: Option<Stamp>,
}

/// Reads `pieces.idx`. `None` if it does not start with `header` or is too large. Records that
/// fail their checksum, name a piece the torrent does not have, or give a length other than
/// the piece's are skipped; a torn last record is ignored.
fn parse_index(bytes: &[u8], header: &[u8; HEADER_LEN], meta: &Metainfo) -> Option<Index> {
    let records = bytes.strip_prefix(header.as_slice())?;
    let max = u64::from(meta.piece_count()) * MAX_RECORDS_PER_PIECE + 64;
    if (records.len() / RECORD_LEN) as u64 > max {
        return None;
    }
    let mut stored = vec![false; meta.piece_count() as usize];
    let chunks = records.chunks_exact(RECORD_LEN);
    let torn = !chunks.remainder().is_empty();
    let count = chunks.len();
    // The marker's records, and how many records came after its start.
    let (mut marker_len, mut marker_time, mut since) = (None, None, 0_usize);
    for chunk in chunks {
        since += 1;
        let Ok(r) = <[u8; RECORD_LEN]>::try_from(chunk) else {
            continue;
        };
        let piece = u32::from_le_bytes([r[0], r[1], r[2], r[3]]);
        let len = u32::from_le_bytes([r[4], r[5], r[6], r[7]]);
        let value = u64::from_le_bytes([r[8], r[9], r[10], r[11], r[12], r[13], r[14], r[15]]);
        if r[16..] != record_check(&meta.info_hash, &r) {
            continue;
        }
        match (piece, len) {
            (MARKER, 0) => {
                (marker_len, marker_time, since) = (Some(value), None, 1);
                continue;
            }
            (MARKER, 1) => {
                marker_time = Some(value);
                continue;
            }
            _ => {}
        }
        if len == 0 || len != meta.piece_size(piece) {
            continue;
        }
        if let Some(stored) = stored.get_mut(piece as usize) {
            *stored = true;
        }
    }
    // Only as the very last two records, with nothing torn after them.
    let clean = marker_len
        .zip(marker_time)
        .filter(|_| since == 2 && !torn)
        .map(|(len, modified)| Stamp { len, modified });
    Some(Index {
        stored,
        count,
        clean,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::Check::{Trusted as T, Unverified as U, Verified as V};
    use super::*;

    /// A single-file torrent of `pieces`, each `piece_len` long but the last.
    pub(crate) fn meta(pieces: &[&[u8]], piece_len: u32) -> Metainfo {
        let total: usize = pieces.iter().map(|p| p.len()).sum();
        let mut bytes = format!(
            "d4:infod6:lengthi{total}e4:name5:a.mp412:piece lengthi{piece_len}e6:pieces{}:",
            pieces.len() * 20
        )
        .into_bytes();
        for piece in pieces {
            bytes.extend_from_slice(&sha1::Sha1::digest(piece));
        }
        bytes.extend_from_slice(b"ee");
        Metainfo::from_bytes(&bytes).unwrap()
    }

    /// The file of [`meta`]'s torrent, stored in `dir`.
    pub(crate) fn data_file(dir: &Path) -> std::path::PathBuf {
        dir.join(FILES_DIR).join("a.mp4")
    }

    const PIECES: [&[u8]; 4] = [b"zeroth..", b"first...", b"second..", b"thd"];

    fn verify_all(store: &PieceStore, meta: &Metainfo) -> Vec<u32> {
        (0..meta.piece_count())
            .filter(|&p| store.verify(p))
            .collect()
    }

    fn seal(store: &PieceStore) -> bool {
        store.file.seal().unwrap()
    }

    #[test]
    fn stores_out_of_order_pieces() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        store.write_piece(3, b"thd").unwrap();
        store.write_piece(0, b"zeroth..").unwrap();

        let mut buf = [0u8; 2];
        store.read(3, 1, &mut buf).unwrap();
        assert_eq!(&buf, b"hd");
        let mut buf = [0u8; 5];
        store.read(0, 0, &mut buf).unwrap();
        assert_eq!(&buf, b"zerot");
        assert_eq!(
            store.read(1, 0, &mut buf).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(
            store.read(0, 4, &mut buf).is_err(),
            "reading past the piece fails"
        );
        assert!(store.read(99, 0, &mut buf).is_err());
        assert_eq!(store.stored(), vec![(0, V), (3, V)]);
    }

    #[test]
    fn reads_never_cross_into_the_next_stored_piece() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        store.write_piece(1, PIECES[1]).unwrap();
        store.write_piece(2, PIECES[2]).unwrap();
        assert!(store.write_piece(0, b"short").is_err());

        let mut buf = [0u8; 4];
        assert_eq!(
            store.read(1, 5, &mut buf).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            store.read(1, 7, &mut buf).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(store.read(1, u32::MAX, &mut buf).is_err());
        store.read(1, 1, &mut buf).unwrap();
        assert_eq!(&buf, b"irst");
        store.read(1, 8, &mut []).unwrap();
    }

    #[test]
    fn a_shared_store_shares_the_pieces_of_every_instance() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let old = PieceStore::open(dir.path(), &meta).unwrap();
        old.write_piece(0, PIECES[0]).unwrap();
        let file = old.cache_file();
        let new = PieceStore::share(&file).unwrap();
        assert_eq!(new.stored(), vec![(0, V)], "verified in this session");
        new.write_piece(1, PIECES[1]).unwrap();

        let mut buf = [0u8; 8];
        old.read(1, 0, &mut buf).unwrap();
        assert_eq!(&buf, PIECES[1]);
        new.read(0, 0, &mut buf).unwrap();
        assert_eq!(&buf, PIECES[0]);

        // The file is shared for as long as any store uses it, not only the first.
        drop(old);
        let third = PieceStore::share(&new.cache_file()).unwrap();
        drop(new);
        assert!(PieceStore::share(&file).is_some());
        drop(third);
        assert!(
            PieceStore::share(&file).is_none(),
            "closed with the last store"
        );
    }

    #[test]
    fn pieces_are_kept_across_sessions_but_read_only_once_verified() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        store.write_piece(2, PIECES[2]).unwrap();
        store.write_piece(3, PIECES[3]).unwrap();
        store.write_piece(0, PIECES[0]).unwrap();
        drop(store);

        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, U), (2, U), (3, U)]);
        let mut buf = [0u8; 3];
        assert_eq!(
            store.read(2, 0, &mut buf).unwrap_err().kind(),
            io::ErrorKind::NotFound,
            "not served before it is verified"
        );
        assert_eq!(verify_all(&store, &meta), vec![0, 2, 3]);
        store.read(3, 0, &mut buf).unwrap();
        assert_eq!(&buf, b"thd");

        // New pieces are kept too.
        store.write_piece(1, PIECES[1]).unwrap();
        drop(store);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(verify_all(&store, &meta), vec![0, 1, 2, 3]);
        let mut buf = [0u8; 8];
        store.read(1, 0, &mut buf).unwrap();
        assert_eq!(&buf, PIECES[1]);
        store.read(2, 0, &mut buf).unwrap();
        assert_eq!(&buf, PIECES[2]);
    }

    #[test]
    fn a_torn_or_corrupt_index_tail_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let index = dir.path().join(INDEX_FILE);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        store.write_piece(0, PIECES[0]).unwrap();
        store.write_piece(1, PIECES[1]).unwrap();
        drop(store);

        // A torn third record.
        let mut bytes = std::fs::read(&index).unwrap();
        bytes.extend_from_slice(&record(&meta.info_hash, 2, 8, 0)[..10]);
        std::fs::write(&index, &bytes).unwrap();
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, U), (1, U)]);
        // The next record replaces it.
        store.write_piece(2, PIECES[2]).unwrap();
        drop(store);
        assert_eq!(
            std::fs::metadata(&index).unwrap().len(),
            (HEADER_LEN + 3 * RECORD_LEN) as u64
        );
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(verify_all(&store, &meta), vec![0, 1, 2]);
        drop(store);

        // A record whose bytes changed fails its checksum; one whose piece
        // never reached the disk does not verify.
        let mut bytes = std::fs::read(&index).unwrap();
        bytes[HEADER_LEN + RECORD_LEN + 8] ^= 1;
        bytes.extend_from_slice(&record(&meta.info_hash, 3, 3, 0));
        std::fs::write(&index, &bytes).unwrap();
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, U), (2, U), (3, U)]);
        assert_eq!(verify_all(&store, &meta), vec![0, 2]);
        drop(store);

        // A record for another torrent, a piece out of range, or the wrong length is skipped.
        let mut bytes = std::fs::read(&index).unwrap();
        bytes.extend_from_slice(&record(&[7; 20], 1, 8, 0));
        bytes.extend_from_slice(&record(&meta.info_hash, 9, 8, 0));
        bytes.extend_from_slice(&record(&meta.info_hash, 1, 7, 0));
        std::fs::write(&index, &bytes).unwrap();
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, U), (2, U), (3, U)]);
    }

    #[test]
    fn a_corrupted_piece_is_not_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        store.write_piece(0, PIECES[0]).unwrap();
        store.write_piece(1, PIECES[1]).unwrap();
        drop(store);
        let data = data_file(dir.path());
        let mut bytes = std::fs::read(&data).unwrap();
        bytes[9] ^= 0xff;
        std::fs::write(&data, &bytes).unwrap();

        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(verify_all(&store, &meta), vec![0]);
        assert_eq!(store.stored(), vec![(0, V)], "the bad copy is forgotten");
        let mut buf = [0u8; 8];
        assert!(store.read(1, 0, &mut buf).is_err());
        store.write_piece(1, PIECES[1]).unwrap();
        store.read(1, 0, &mut buf).unwrap();
        assert_eq!(&buf, PIECES[1]);
    }

    #[test]
    fn a_cache_without_a_usable_index_starts_empty() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let index = dir.path().join(INDEX_FILE);

        // Files without an index.
        std::fs::create_dir_all(dir.path().join(FILES_DIR)).unwrap();
        std::fs::write(data_file(dir.path()), b"zeroth..first...").unwrap();
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert!(store.stored().is_empty());
        store.write_piece(0, PIECES[0]).unwrap();
        drop(store);

        // Another format version, or another torrent's index.
        for (at, flip) in [(8, 3), (20, 0xff)] {
            let mut bytes = std::fs::read(&index).unwrap();
            bytes[at] ^= flip;
            std::fs::write(&index, &bytes).unwrap();
            let store = PieceStore::open(dir.path(), &meta).unwrap();
            assert!(store.stored().is_empty());
            store.write_piece(0, PIECES[0]).unwrap();
        }

        // A torn header.
        std::fs::write(&index, &header(&meta)[..10]).unwrap();
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert!(store.stored().is_empty());
    }

    #[test]
    fn removing_the_folder_removes_the_cache_and_its_index() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("hash");
        let meta = meta(&PIECES, 8);
        let store = PieceStore::open(&cache, &meta).unwrap();
        store.write_piece(0, PIECES[0]).unwrap();
        drop(store);
        let mut names: Vec<_> = std::fs::read_dir(&cache)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, [FILES_DIR, INDEX_FILE]);
        std::fs::remove_dir_all(&cache).unwrap();
        let store = PieceStore::open(&cache, &meta).unwrap();
        assert!(store.stored().is_empty());
    }

    #[test]
    fn pieces_of_a_cleanly_ended_session_are_trusted_and_checked_when_read() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        store.write_piece(1, PIECES[1]).unwrap();
        store.write_piece(0, PIECES[0]).unwrap();
        assert!(seal(&store));
        drop(store);

        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, T), (1, T)]);
        let mut buf = [0u8; 8];
        store.read(1, 0, &mut buf).unwrap();
        assert_eq!(&buf, PIECES[1]);
        assert_eq!(
            store.stored(),
            vec![(0, T), (1, V)],
            "checked on first read"
        );
        // Nothing stored since: the marker still holds, for the session after this one too.
        assert!(seal(&store));
        drop(store);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, T), (1, T)]);

        // Storing a piece puts records after the marker: a crash now leaves none.
        store.write_piece(2, PIECES[2]).unwrap();
        drop(store);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, U), (1, U), (2, U)]);
        // Unchecked pieces leave no marker either.
        assert!(!seal(&store));
        assert_eq!(verify_all(&store, &meta), vec![0, 1, 2]);
        assert!(seal(&store));
        drop(store);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, T), (1, T), (2, T)]);
    }

    #[test]
    fn a_trusted_piece_that_changed_on_disk_is_never_read() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        store.write_piece(0, PIECES[0]).unwrap();
        store.write_piece(1, PIECES[1]).unwrap();
        assert!(seal(&store));
        drop(store);
        // Damaged in place, with the length and modification time it had (bit rot).
        let data = data_file(dir.path());
        let file = OpenOptions::new().write(true).open(&data).unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        write_all_at(&file, b"X", 9).unwrap();
        file.set_modified(modified).unwrap();
        drop(file);

        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(store.stored(), vec![(0, T), (1, T)]);
        let mut buf = [0u8; 8];
        assert_eq!(
            store.read(1, 0, &mut buf).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(store.stored(), vec![(0, T)], "forgotten");
        assert!(!seal(&store));
        store.read(0, 0, &mut buf).unwrap();
        assert_eq!(&buf, PIECES[0]);
        drop(store);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(
            store.stored(),
            vec![(0, U), (1, U)],
            "every piece is checked again next time"
        );
    }

    #[test]
    fn a_cache_file_changed_after_a_clean_end_is_checked_in_full() {
        let dir = tempfile::tempdir().unwrap();
        let meta = meta(&PIECES, 8);
        let data = data_file(dir.path());
        let index = dir.path().join(INDEX_FILE);
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        store.write_piece(0, PIECES[0]).unwrap();
        assert!(seal(&store));
        drop(store);

        // Changed in place: a later modification time.
        let file = OpenOptions::new().write(true).open(&data).unwrap();
        let later =
            file.metadata().unwrap().modified().unwrap() + std::time::Duration::from_secs(5);
        file.set_modified(later).unwrap();
        drop(file);
        assert_eq!(
            PieceStore::open(dir.path(), &meta).unwrap().stored(),
            vec![(0, U)]
        );

        // Seal again, then a torn record after the marker, or a cache file of another length.
        let store = PieceStore::open(dir.path(), &meta).unwrap();
        assert_eq!(verify_all(&store, &meta), vec![0]);
        assert!(seal(&store));
        drop(store);
        let sealed = std::fs::read(&index).unwrap();
        let mut torn = sealed.clone();
        torn.extend_from_slice(&[1, 2, 3]);
        std::fs::write(&index, &torn).unwrap();
        assert_eq!(
            PieceStore::open(dir.path(), &meta).unwrap().stored(),
            vec![(0, U)]
        );
        std::fs::write(&index, &sealed).unwrap();
        let file = OpenOptions::new().write(true).open(&data).unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        file.set_len(9).unwrap();
        file.set_modified(modified).unwrap();
        drop(file);
        assert_eq!(
            PieceStore::open(dir.path(), &meta).unwrap().stored(),
            vec![(0, U)]
        );
    }
}
