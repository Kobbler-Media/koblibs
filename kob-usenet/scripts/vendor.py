import os, re, shutil, sys
from pathlib import Path

UP = Path(sys.argv[1])
DST = Path(sys.argv[2])
src_root = UP / "crates"

MODS = {
    "core": ("core", None),
    "nntp": ("nntp", None),
    "stream": ("stream", None),
    "archive": ("archive", None),
    "par2": ("par2", None),
    "testkit": ("testkit", None),
}
CRATE_MAP = {
    "infinidysk_core": "crate::vendor::core",
    "infinidysk_nntp": "crate::vendor::nntp",
    "infinidysk_stream": "crate::vendor::stream",
    "infinidysk_archive": "crate::vendor::archive",
    "infinidysk_par2": "crate::vendor::par2",
    "infinidysk_testkit": "crate::vendor::testkit",
    "infinidysk_queue": "crate::vendor::queue",
    "infinidysk_vfs": "crate::vendor::vfs",
    "infinidysk_db": "crate::vendor::stubs",
}
TEST_MAP = {k: v.replace("crate::", "kob_usenet::") for k, v in CRATE_MAP.items()}


def replaced(text, old, new, count=-1):
    if old not in text:
        sys.exit(f"vendor.py: upstream text changed, expected to find {old!r}")
    return text.replace(old, new, count)


def rewrite(text, mod, crate_map):
    text = re.sub(r"(?<![\w$])crate::", f"crate::vendor::{mod}::", text) if mod else text
    text = re.sub(r"\$crate::", f"$crate::vendor::{mod}::", text) if mod else text
    for k, v in crate_map.items():
        text = re.sub(rf"\b{k}\b", v, text)
    return text


def copy_tree(src, dst, mod):
    for p in sorted(src.rglob("*.rs")):
        rel = p.relative_to(src)
        if mod == "nntp" and rel.name == "catalog.rs":
            continue
        out = dst / rel
        if rel == Path("lib.rs"):
            out = dst / "mod.rs"
        out.parent.mkdir(parents=True, exist_ok=True)
        t = p.read_text()
        if mod == "nntp" and rel == Path("patch/tests.rs"):
            t = replaced(t, '"patch::tests::crash_child"', '"vendor::nntp::patch::tests::crash_child"')
        if mod == "nntp" and rel == Path("lib.rs"):
            t = replaced(t, "pub mod catalog;\n", "")
        out.write_text(rewrite(t, mod, CRATE_MAP))


vendor = DST / "src" / "vendor"
if vendor.exists():
    shutil.rmtree(vendor)
vendor.mkdir(parents=True)
for m in MODS:
    copy_tree(src_root / m / "src", vendor / m, m)

q = vendor / "queue"
q.mkdir()
import_dir = src_root / "queue/src/import"
for f in ["nzb.rs", "names.rs", "import.rs", *sorted(f"import/{p.name}" for p in import_dir.glob("*.rs"))]:
    out = q / f
    out.parent.mkdir(parents=True, exist_ok=True)
    t = (src_root / "queue/src" / f).read_text()
    if f == "import/tests.rs":
        t = replaced(t, '"{}/../archive/tests/fixtures/{name}"', '"{}/tests/vendor/fixtures/archive/{name}"')
        t = replaced(t, '"../../../par2/tests/fixtures/', '"../../../../tests/vendor/fixtures/par2/')
    out.write_text(rewrite(t, "queue", CRATE_MAP))
(q / "mod.rs").write_text("pub mod import;\npub mod names;\npub mod nzb;\n")
(vendor / "stubs.rs").write_text("""#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstCheck;

pub mod repair {
    use std::collections::HashMap;

    use crate::vendor::core::repair::{Omitted, Source};

    #[derive(Clone, Debug, Default)]
    pub struct Committed {
        pub omitted: Vec<Omitted>,
        pub listed: HashMap<String, Source>,
    }
}
""")

v = vendor / "vfs"
v.mkdir()
v_reader = (src_root / "vfs/src/reader.rs").read_text()
v_reader = replaced(v_reader, '"reader::tests::win_floor', '"vendor::vfs::reader::tests::win_floor')
# Disk pins of upstream's library, which is not vendored.
pins = v_reader.index("/// Articles and revision captured together under the playback read lease.")
v_reader = v_reader[:pins] + v_reader[v_reader.index("#[cfg(test)]\nmod tests {", pins):]
(v / "reader.rs").write_text(replaced(rewrite(v_reader, "vfs", CRATE_MAP), "    pub(crate) fn new(", "    pub fn new(", 1))
(v / "mod.rs").write_text("""pub mod reader;

pub use reader::Reader;

/// Upstream's database-backed reader of files still importing; never built here.
pub mod live {
    use std::io::{self, SeekFrom};
    use std::pin::Pin;
    use std::task::{Context, Poll};

    use bytes::Bytes;
    use tokio::io::{AsyncRead, AsyncSeek, ReadBuf};

    pub enum LiveReader {}

    impl LiveReader {
        pub fn set_end(&mut self, _: u64) {
            match *self {}
        }

        pub fn poll_chunk(&mut self, _: &mut Context<'_>, _: usize) -> Poll<io::Result<Option<Bytes>>> {
            match *self {}
        }
    }

    impl AsyncRead for LiveReader {
        fn poll_read(self: Pin<&mut Self>, _: &mut Context<'_>, _: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
            match *self {}
        }
    }

    impl AsyncSeek for LiveReader {
        fn start_seek(self: Pin<&mut Self>, _: SeekFrom) -> io::Result<()> {
            match *self {}
        }

        fn poll_complete(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<u64>> {
            match *self {}
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("stored blob is unreadable")]
    Blob(#[from] crate::vendor::core::blob::Error),
    #[error("stored data is invalid: {0}")]
    Corrupt(&'static str),
}
""")

tests = DST / "tests" / "vendor"
if tests.exists():
    shutil.rmtree(tests)
tests.mkdir(parents=True)
for m in ["nntp", "stream", "archive", "par2", "queue"]:
    tdir = src_root / m / "tests"
    for p in sorted(tdir.glob("*.rs")):
        if m == "queue" and p.name in ("import.rs", "import_logs.rs", "repair.rs"):
            continue
        out = tests / f"{m}_{p.name}"
        t = rewrite(p.read_text(), None, TEST_MAP)
        t = t.replace('include_bytes!("fixtures/', f'include_bytes!("fixtures/{m}/')
        t = t.replace('"{}/tests/fixtures/{name}"', '"{}/tests/vendor/fixtures/%s/{name}"' % m)
        t = t.replace('"{}/../{path}"', '"{}/tests/vendor/{path}"')
        for c in ["archive", "par2", "queue"]:
            t = t.replace(f'"{c}/tests/fixtures/', f'"fixtures/{c}/')
        out.write_text(t)
    fx = tdir / "fixtures"
    if fx.exists():
        shutil.copytree(fx, tests / "fixtures" / m)

shutil.copy(UP / "LICENSE", DST / "src/vendor/LICENSE-infinidysk")
(vendor / "mod.rs").write_text("""pub mod archive;
pub mod core;
pub mod nntp;
pub mod par2;
pub mod queue;
pub mod stream;
pub mod stubs;
#[cfg(feature = "testkit")]
pub mod testkit;
pub mod vfs;
""")
print("ok")
mods = sorted(p.stem for p in tests.glob("*.rs"))
(tests / "main.rs").write_text("".join(f"mod {m};\n" for m in mods if m != "main"))
import subprocess
generated = sorted(str(p) for d in (vendor, tests) for p in d.rglob("*.rs"))
subprocess.run(["rustfmt", "--edition", "2024", *generated], check=True)
