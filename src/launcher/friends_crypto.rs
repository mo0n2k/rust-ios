/*
 * This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/.
 */
//! Keeps the friends list's messages private (see `real_friends.rs` for what
//! is sent). Nothing here is home-made: X25519 agrees on a secret, HKDF-SHA256
//! turns it into one key per direction, ChaCha20-Poly1305 encrypts.
//!
//! Two secrets go in, the way Noise's XK handshake does it:
//! - between two keys made fresh for this one connection, so a recording
//!   stays closed even if a player's private key leaks later, and a recorded
//!   message never fits another connection;
//! - between the caller's fresh key and the lasting key of the friend being
//!   called, so only that friend can read who is calling. A friend code holds
//!   an Ed25519 key; its X25519 form comes from the library, as in libsodium,
//!   so old codes keep working.
//!
//! Who is who is still proven by the signatures inside.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use ed25519_dalek::{SigningKey, VerifyingKey};
use hkdf::HkdfExtract;
use sha2::Sha256;
use std::io;
use x25519_dalek::{PublicKey, SharedSecret, StaticSecret};

const LABEL: &[u8] = b"spice-launcher friends 2";
/// Every message is filled up to this, so its size doesn't tell whether
/// someone hosts or invites.
const FILLED: usize = 800;
/// The size of an encrypted message (16 bytes prove it wasn't changed).
pub const SEALED: usize = FILLED + 16;

fn bad(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// A key for one connection. Its secret is wiped when dropped.
pub struct Fresh {
    secret: StaticSecret,
    pub public: [u8; 32],
}

impl Fresh {
    pub fn new() -> io::Result<Fresh> {
        let mut seed = [0u8; 32];
        getrandom::getrandom(&mut seed).map_err(|_| io::Error::other("no random numbers"))?;
        let secret = StaticSecret::from(seed);
        let public = PublicKey::from(&secret).to_bytes();
        Ok(Fresh { secret, public })
    }

    /// The caller's side: only the owner of `friend` gets the same keys.
    pub fn call(self, answer: &[u8; 32], friend: &VerifyingKey) -> io::Result<Channel> {
        let lasting = PublicKey::from(friend.to_montgomery().to_bytes());
        let secrets = [
            self.secret.diffie_hellman(&PublicKey::from(*answer)),
            self.secret.diffie_hellman(&lasting),
        ];
        let [out, back] = keys(&secrets, &self.public, answer, friend)?;
        Ok(Channel::new(out, back))
    }

    /// The listener's side.
    pub fn answer(self, caller: &[u8; 32], me: &SigningKey) -> io::Result<Channel> {
        let theirs = PublicKey::from(*caller);
        let secrets = [
            self.secret.diffie_hellman(&theirs),
            StaticSecret::from(me.to_scalar_bytes()).diffie_hellman(&theirs),
        ];
        let [back, out] = keys(&secrets, caller, &self.public, &me.verifying_key())?;
        Ok(Channel::new(out, back))
    }
}

/// The keys for caller to listener and for listener to caller.
fn keys(
    secrets: &[SharedSecret; 2],
    caller: &[u8; 32],
    listener: &[u8; 32],
    lasting: &VerifyingKey,
) -> io::Result<[ChaCha20Poly1305; 2]> {
    // Some public keys give everybody the same "secret".
    if secrets.iter().any(|s| !s.was_contributory()) {
        return Err(bad("weak key"));
    }
    let mut kdf = HkdfExtract::<Sha256>::new(Some(LABEL));
    for s in secrets {
        kdf.input_ikm(s.as_bytes());
    }
    let (_, kdf) = kdf.finalize();
    let one = |to: &[u8]| -> io::Result<ChaCha20Poly1305> {
        let mut key = chacha20poly1305::Key::default();
        kdf.expand_multi_info(&[caller, listener, lasting.as_bytes(), to], &mut key)
            .map_err(|_| bad("key"))?;
        Ok(ChaCha20Poly1305::new(&key))
    };
    Ok([one(b"to listener")?, one(b"to caller")?])
}

/// One direction's key and how many messages it has sealed. The count is the
/// nonce, so none is ever used twice, and replayed, dropped or reordered
/// messages don't open.
struct Way(ChaCha20Poly1305, u64);

impl Way {
    fn nonce(&mut self) -> Nonce {
        let mut n = Nonce::default();
        n[4..].copy_from_slice(&self.1.to_le_bytes());
        self.1 += 1;
        n
    }
}

pub struct Channel {
    out: Way,
    back: Way,
}

impl Channel {
    fn new(out: ChaCha20Poly1305, back: ChaCha20Poly1305) -> Channel {
        Channel {
            out: Way(out, 0),
            back: Way(back, 0),
        }
    }

    pub fn seal(&mut self, text: &[u8]) -> io::Result<Vec<u8>> {
        if text.len() > FILLED - 2 {
            return Err(bad("too long"));
        }
        let mut b = (text.len() as u16).to_be_bytes().to_vec();
        b.extend_from_slice(text);
        b.resize(FILLED, 0);
        let nonce = self.out.nonce();
        self.out
            .0
            .encrypt(&nonce, &*b)
            .map_err(|_| bad("not sealed"))
    }

    pub fn open(&mut self, sealed: &[u8]) -> io::Result<Vec<u8>> {
        let nonce = self.back.nonce();
        let b = self.back.0.decrypt(&nonce, sealed);
        let b = b.map_err(|_| bad("not for us, or changed"))?;
        let len = b.first_chunk().map_or(0, |l| u16::from_be_bytes(*l)) as usize;
        let text = b.get(2..2 + len).ok_or_else(|| bad("bad length"))?;
        Ok(text.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(called: u8, answers: u8) -> (Channel, Channel, [u8; 32], [u8; 32]) {
        let key = |n| SigningKey::from_bytes(&[n; 32]);
        let (c, l) = (Fresh::new().unwrap(), Fresh::new().unwrap());
        let (pc, pl) = (c.public, l.public);
        let a = c.call(&pl, &key(called).verifying_key()).unwrap();
        (a, l.answer(&pc, &key(answers)).unwrap(), pc, pl)
    }

    #[test]
    fn only_the_friend_who_is_called_can_read() {
        let (mut a, mut b, ..) = pair(1, 1);
        for text in [&b"hello"[..], b"", &[7; FILLED - 2]] {
            let s = a.seal(text).unwrap();
            assert_eq!(s.len(), SEALED, "the size tells nothing");
            assert!(text.is_empty() || !s.windows(text.len()).any(|w| w == text));
            assert_eq!(b.open(&s).unwrap(), text);
            let s = b.seal(text).unwrap();
            assert_eq!(a.open(&s).unwrap(), text);
        }
        assert!(a.seal(&[7; FILLED - 1]).is_err());
        // Someone else at the friend's address.
        let (mut a, mut b, ..) = pair(1, 2);
        assert!(b.open(&a.seal(b"hello").unwrap()).is_err());
    }

    #[test]
    fn replays_changes_and_echoes_fail() {
        let (mut a, mut b, ..) = pair(1, 1);
        let s = a.seal(b"one").unwrap();
        b.open(&s).unwrap();
        assert!(b.open(&s).is_err(), "twice");
        let (mut a, mut b, ..) = pair(1, 1);
        assert!(b.open(&s).is_err(), "on another connection");
        let mut s = a.seal(b"one").unwrap();
        assert!(a.open(&s).is_err(), "back to its sender");
        s[3] ^= 1;
        assert!(b.open(&s).is_err(), "changed");
        assert!(b.open(b"").is_err());
        // The same text never looks the same.
        let (mut a, ..) = pair(1, 1);
        assert_ne!(a.seal(b"x").unwrap(), a.seal(b"x").unwrap());
    }

    #[test]
    fn weak_keys_are_refused() {
        let me = SigningKey::from_bytes(&[1; 32]);
        for weak in [[0; 32], {
            let mut one = [0; 32];
            one[0] = 1;
            one
        }] {
            assert!(Fresh::new().unwrap().answer(&weak, &me).is_err());
            let f = Fresh::new().unwrap();
            assert!(f.call(&weak, &me.verifying_key()).is_err());
        }
    }
}
