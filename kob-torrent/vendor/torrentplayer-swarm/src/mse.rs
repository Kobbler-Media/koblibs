// SPDX-License-Identifier: MIT OR Apache-2.0

//! Message Stream Encryption, the obfuscation some peers insist on. It hides the protocol from
//! middleboxes and proves both sides know the info hash; it is not a secure channel.

use std::io;
use std::sync::LazyLock;

use bytes::BytesMut;
use num_bigint::BigUint;
use sha1::Digest as _;

use crate::stream::PeerStream;

const KEY_LEN: usize = 96;
const MAX_PAD: usize = 512;
/// Verification constant: eight zeros, which show the other side derived the same keys.
const VC: [u8; 8] = [0; 8];
const PLAIN: u32 = 1;
const RC4: u32 = 2;

static PRIME: LazyLock<BigUint> = LazyLock::new(|| {
    BigUint::from_bytes_be(&[
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xc9, 0x0f, 0xda, 0xa2, 0x21, 0x68, 0xc2,
        0x34, 0xc4, 0xc6, 0x62, 0x8b, 0x80, 0xdc, 0x1c, 0xd1, 0x29, 0x02, 0x4e, 0x08, 0x8a, 0x67,
        0xcc, 0x74, 0x02, 0x0b, 0xbe, 0xa6, 0x3b, 0x13, 0x9b, 0x22, 0x51, 0x4a, 0x08, 0x79, 0x8e,
        0x34, 0x04, 0xdd, 0xef, 0x95, 0x19, 0xb3, 0xcd, 0x3a, 0x43, 0x1b, 0x30, 0x2b, 0x0a, 0x6d,
        0xf2, 0x5f, 0x14, 0x37, 0x4f, 0xe1, 0x35, 0x6d, 0x6d, 0x51, 0xc2, 0x45, 0xe4, 0x85, 0xb5,
        0x76, 0x62, 0x5e, 0x7e, 0xc6, 0xf4, 0x4c, 0x42, 0xe9, 0xa6, 0x3a, 0x36, 0x21, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x09, 0x05, 0x63,
    ])
});

pub(crate) struct Rc4 {
    state: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    fn new(key: &[u8]) -> Self {
        let mut state: [u8; 256] = std::array::from_fn(|i| u8::try_from(i).unwrap_or_default());
        let mut j = 0_u8;
        for i in 0..256 {
            j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
            state.swap(i, usize::from(j));
        }
        Self { state, i: 0, j: 0 }
    }

    pub(crate) fn apply(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            self.i = self.i.wrapping_add(1);
            let a = self.state[usize::from(self.i)];
            self.j = self.j.wrapping_add(a);
            let b = self.state[usize::from(self.j)];
            self.state[usize::from(self.i)] = b;
            self.state[usize::from(self.j)] = a;
            *byte ^= self.state[usize::from(a.wrapping_add(b))];
        }
    }
}

fn hash(parts: &[&[u8]]) -> [u8; 20] {
    let mut sha = sha1::Sha1::new();
    for part in parts {
        sha.update(part);
    }
    sha.finalize().into()
}

fn xor(mut a: [u8; 20], b: [u8; 20]) -> [u8; 20] {
    a.iter_mut().zip(b).for_each(|(a, b)| *a ^= b);
    a
}

fn cipher(name: &[u8], secret: &[u8], info_hash: &[u8; 20]) -> Rc4 {
    let mut cipher = Rc4::new(&hash(&[name, secret, info_hash]));
    cipher.apply(&mut [0; 1024]);
    cipher
}

/// Our half of the key exchange.
struct Exchange {
    private: BigUint,
}

impl Exchange {
    fn new() -> io::Result<Self> {
        let mut private = [0; 20];
        getrandom::fill(&mut private).map_err(io::Error::other)?;
        Ok(Self {
            private: BigUint::from_bytes_be(&private),
        })
    }

    /// The public key, and padding of a random length to hide its size.
    fn hello(&self) -> io::Result<Vec<u8>> {
        let mut out = key_bytes(&BigUint::from(2_u8).modpow(&self.private, &PRIME)).to_vec();
        let mut len = [0; 2];
        getrandom::fill(&mut len).map_err(io::Error::other)?;
        let pad = usize::from(u16::from_be_bytes(len)) % (MAX_PAD + 1);
        out.resize(KEY_LEN + pad, 0);
        getrandom::fill(&mut out[KEY_LEN..]).map_err(io::Error::other)?;
        Ok(out)
    }

    fn secret(&self, theirs: &[u8]) -> [u8; KEY_LEN] {
        key_bytes(&BigUint::from_bytes_be(theirs).modpow(&self.private, &PRIME))
    }
}

fn key_bytes(key: &BigUint) -> [u8; KEY_LEN] {
    let digits = key.to_bytes_be();
    let mut out = [0; KEY_LEN];
    out[KEY_LEN - digits.len()..].copy_from_slice(&digits);
    out
}

fn refused(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// Skips the padding before `mark`, and the mark.
async fn skip_past(stream: &mut PeerStream, mark: &[u8]) -> io::Result<()> {
    let mut from = 0;
    loop {
        let ahead = stream.read.peek(from + mark.len()).await?;
        if let Some(at) = ahead[from..].windows(mark.len()).position(|w| w == mark) {
            let _ = ahead.split_to(from + at + mark.len());
            return Ok(());
        }
        from = ahead.len() + 1 - mark.len();
        if from > MAX_PAD {
            return Err(refused("no encrypted answer"));
        }
    }
}

async fn take(stream: &mut PeerStream, cipher: &mut Rc4, len: usize) -> io::Result<BytesMut> {
    let mut taken = stream.read.peek(len).await?.split_to(len);
    cipher.apply(&mut taken);
    Ok(taken)
}

fn be16(bytes: &[u8]) -> usize {
    usize::from(bytes[0]) << 8 | usize::from(bytes[1])
}

async fn skip_pad(stream: &mut PeerStream, cipher: &mut Rc4, len: usize) -> io::Result<()> {
    if len > MAX_PAD {
        return Err(refused("too much padding"));
    }
    take(stream, cipher, len).await.map(drop)
}

/// Opens an encrypted connection for `info_hash` on a fresh `stream`, sending `first` with it.
pub(crate) async fn initiate(
    mut stream: PeerStream,
    info_hash: &[u8; 20],
    first: &[u8],
) -> io::Result<PeerStream> {
    let exchange = Exchange::new()?;
    stream.write.send(&mut exchange.hello()?).await?;
    let theirs = stream.read.peek(KEY_LEN).await?.split_to(KEY_LEN);
    let secret = exchange.secret(&theirs);
    let mut ours = cipher(b"keyA", &secret, info_hash);
    let mut theirs = cipher(b"keyB", &secret, info_hash);

    let mut out = hash(&[b"req1", &secret]).to_vec();
    out.extend(xor(hash(&[b"req2", info_hash]), hash(&[b"req3", &secret])));
    let sealed = out.len();
    out.extend(VC);
    out.extend((PLAIN | RC4).to_be_bytes());
    out.extend([0; 2]);
    let len = u16::try_from(first.len()).map_err(io::Error::other)?;
    out.extend(len.to_be_bytes());
    out.extend(first);
    ours.apply(&mut out[sealed..]);
    stream.write.send(&mut out).await?;

    let mut mark = VC;
    theirs.apply(&mut mark);
    skip_past(&mut stream, &mark).await?;
    let answer = take(&mut stream, &mut theirs, 6).await?;
    skip_pad(&mut stream, &mut theirs, be16(&answer[4..])).await?;
    match answer[..4] {
        [0, 0, 0, 1] => {}
        [0, 0, 0, 2] => {
            stream.read.decrypt(theirs);
            stream.write.encrypt(ours);
        }
        _ => return Err(refused("unknown encryption")),
    }
    Ok(stream)
}

/// Answers a peer that opened an encrypted connection for one of `torrents`. What it sent
/// with that is read first from the returned stream.
pub(crate) async fn respond(
    mut stream: PeerStream,
    torrents: &[[u8; 20]],
) -> io::Result<PeerStream> {
    let theirs = stream.read.peek(KEY_LEN).await?.split_to(KEY_LEN);
    let exchange = Exchange::new()?;
    stream.write.send(&mut exchange.hello()?).await?;
    let secret = exchange.secret(&theirs);
    skip_past(&mut stream, &hash(&[b"req1", &secret])).await?;
    let named = stream.read.peek(20).await?.split_to(20);
    let mask = hash(&[b"req3", &secret]);
    let info_hash = torrents
        .iter()
        .find(|t| xor(hash(&[b"req2", *t]), mask) == named[..])
        .ok_or_else(|| refused("unknown torrent"))?;
    let mut theirs = cipher(b"keyA", &secret, info_hash);
    let mut ours = cipher(b"keyB", &secret, info_hash);

    let offer = take(&mut stream, &mut theirs, 14).await?;
    if offer[..8] != VC {
        return Err(refused("bad encryption"));
    }
    skip_pad(&mut stream, &mut theirs, be16(&offer[12..])).await?;
    let len = take(&mut stream, &mut theirs, 2).await?;
    let first = take(&mut stream, &mut theirs, be16(&len)).await?;

    let offered = u32::from_be_bytes([offer[8], offer[9], offer[10], offer[11]]);
    let chosen = [RC4, PLAIN]
        .into_iter()
        .find(|c| offered & c != 0)
        .ok_or_else(|| refused("unknown encryption"))?;
    let mut out = VC.to_vec();
    out.extend(chosen.to_be_bytes());
    out.extend([0; 2]);
    ours.apply(&mut out);
    stream.write.send(&mut out).await?;
    if chosen == RC4 {
        stream.read.decrypt(theirs);
        stream.write.encrypt(ours);
    }
    stream.read.unread(first);
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt as _;

    fn pipe() -> (PeerStream, PeerStream) {
        let (a, b) = tokio::io::duplex(1024);
        let stream = |end| {
            let (read, write) = tokio::io::split(end);
            PeerStream::new("pipe", Box::new(read), Box::new(write))
        };
        (stream(a), stream(b))
    }

    #[test]
    fn rc4_matches_the_published_vectors() {
        for (key, plain, sealed) in [
            ("Key", "Plaintext", "bbf316e8d940af0ad3"),
            ("Wiki", "pedia", "1021bf0420"),
        ] {
            let mut bytes = plain.as_bytes().to_vec();
            Rc4::new(key.as_bytes()).apply(&mut bytes);
            assert_eq!(BigUint::from_bytes_be(&bytes).to_str_radix(16), sealed);
        }
    }

    #[tokio::test]
    async fn both_ends_talk_through_it() {
        for _ in 0..20 {
            let (a, b) = pipe();
            let (ours, theirs) = tokio::join!(
                initiate(a, &[7; 20], b"hello"),
                respond(b, &[[1; 20], [7; 20]])
            );
            let (mut a, mut b) = (ours.unwrap(), theirs.unwrap());
            let mut got = [0; 9];
            let send = async {
                a.write.send(&mut b" you".to_vec()).await.unwrap();
                b.write.send(&mut b"and you".to_vec()).await.unwrap();
            };
            send.await;
            b.read.read_exact(&mut got).await.unwrap();
            assert_eq!(&got, b"hello you");
            a.read.read_exact(&mut got[..7]).await.unwrap();
            assert_eq!(&got[..7], b"and you");
        }
    }

    #[tokio::test]
    async fn a_torrent_we_do_not_have_is_refused() {
        let (a, b) = pipe();
        let (ours, theirs) = tokio::join!(initiate(a, &[7; 20], b""), respond(b, &[[1; 20]]));
        assert!(ours.is_err());
        assert!(theirs.is_err());
    }
}
