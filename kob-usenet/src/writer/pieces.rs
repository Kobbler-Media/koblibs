use std::ops::Range;

use crate::vendor::core::{FileMeta, Segments};
use crate::vendor::nntp::Expect;

#[derive(Clone, Debug)]
pub struct Piece {
    pub id: String,
    pub volume_offset: u64,
    pub size: u32,
    pub total: Option<u32>,
    pub trusted: bool,
    pub src: Range<usize>,
    pub dest: u64,
}

impl Piece {
    pub fn expectation(&self) -> Option<Expect> {
        let expect = self
            .trusted
            .then(|| Expect::exact(self.volume_offset, self.size))?;
        Some(self.total.map_or(expect, |total| expect.of_parts(total)))
    }

    pub fn fits(&self, offset: u64, len: usize) -> bool {
        offset == self.volume_offset && len == self.size as usize
    }

    pub const fn len(&self) -> u64 {
        (self.src.end - self.src.start) as u64
    }
}

pub fn of(meta: &FileMeta, numbered: bool) -> Vec<Piece> {
    match meta {
        FileMeta::Nzb(file) => {
            let size = file.segments.size();
            span(&file.segments, 0, 0..size, 0, numbered)
        }
        // Encrypted files are downloaded raw, so a sliced one is never laid out here.
        FileMeta::Multipart(_) | FileMeta::Sliced(_) => {
            let mut at = 0;
            let mut pieces = Vec::new();
            for part in meta.file_parts() {
                let data = part.data.start..part.data.end;
                pieces.extend(span(&part.segments, part.offset, data, at, false));
                at += part.data.len();
            }
            pieces
        }
    }
}

fn span(segments: &Segments, start: u64, data: Range<u64>, dest: u64, whole: bool) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut at = start;
    let total = u32::try_from(segments.items.len()).ok().filter(|_| whole);
    for segment in &segments.items {
        let end = at + u64::from(segment.size);
        let (from, to) = (at.max(data.start), end.min(data.end));
        if from < to {
            pieces.push(Piece {
                id: segment.id.clone(),
                volume_offset: at,
                size: segment.size,
                total,
                trusted: segments.sizes_trusted,
                src: usize::try_from(from - at).unwrap_or(usize::MAX)
                    ..usize::try_from(to - at).unwrap_or(usize::MAX),
                dest: dest + (from - data.start),
            });
        }
        at = end;
    }
    pieces
}
