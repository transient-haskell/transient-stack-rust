//! Login with a CIP-30 wallet (`Transient.TLS.CIP30` of the Haskell version). It proves that who connects holds the key of an
//! address, which the list of addresses that the browser sends does not.
//!
//! 1. `Challenges::issue(domain, address)` gives a text to sign: it names the domain and the address, and has a random nonce
//!    that can be used once, in two minutes.
//! 2. The browser signs it with `api.signData(address, hex(text))`. The wallet answers with a `COSE_Sign1` and a `COSE_Key`
//!    (CIP-8), in hexadecimal.
//! 3. `Challenges::verify(address, signature, key)` checks the signature of Ed25519, that the text signed is the one that was
//!    issued for that address (and consumes it), and that the key is the one of the address: the Blake2b-224 of the key is the
//!    credential of the address. The owner that results is `stake:<hex>` for a reward address, so that a wallet is known by
//!    its stake key (the `Creed` of cardano-cloud), or `pay:<hex>` for an address with a payment key.
//! 4. `wallet_login` does all that and opens a session like `login` does for an API key.
//!
//! The text is not hashed and must be legible: the wallet shows it to the user before it signs.
//! Not checked here with a wallet of the real world: the tests build the signatures as the specification says.

use super::*;
use auth::set_session_cookie;
use blake2::{digest::consts::U28, Blake2b, Digest};
use ring::signature::{UnparsedPublicKey, ED25519};
use std::collections::HashMap;
use std::time::Duration;
use web_time::{SystemTime, UNIX_EPOCH};

/// How long a challenge can be answered
pub const CHALLENGE_TTL: Duration = Duration::from_secs(120);

/// The challenges issued that are waiting for a signature: nonce -> (text, time when it ends)
#[derive(Clone, Default)]
pub struct Challenges(Arc<Mutex<HashMap<String, (String, u64)>>>);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (s.len() % 2 == 0).then_some(())?;
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

impl Challenges {
    pub fn new() -> Challenges {
        Challenges::default()
    }

    /// The text that the wallet has to sign to prove the address (in hexadecimal, as the wallet gives it)
    pub fn issue(&self, domain: &str, address: &str) -> String {
        let mut n = [0u8; 16];
        getrandom::getrandom(&mut n).expect("the random generator of the system");
        let (nonce, ends) = (hex(&n), now() + CHALLENGE_TTL.as_secs());
        let text = format!("Sign in to {domain}\naddress: {address}\nnonce: {nonce}\nvalid until: {ends}");
        let mut m = self.0.lock().unwrap();
        m.retain(|_, (_, e)| *e > now());
        m.insert(nonce, (text.clone(), ends));
        text
    }

    /// The owner of the address, if the signature proves that who answers holds its key. The challenge is used up either way
    pub fn verify(&self, address: &str, signature: &str, key: &str) -> Option<String> {
        let sign1 = decode_all(&unhex(signature)?)?;
        let [Cbor::Bytes(protected), _, Cbor::Bytes(payload), Cbor::Bytes(sig)] = &sign1.array()?[..] else { return None };
        let pubkey = decode_all(&unhex(key)?)?.map_get(&Cbor::Neg(-2))?.bytes()?.to_vec();

        let text = String::from_utf8(payload.clone()).ok()?;
        let nonce = text.lines().find_map(|l| l.strip_prefix("nonce: "))?;
        let (issued, ends) = self.0.lock().unwrap().remove(nonce)?;
        (issued == text && ends > now() && text.lines().nth(1) == Some(&format!("address: {address}"))).then_some(())?;

        // the structure that is signed: ["Signature1", protected, external_aad (empty), payload]
        let mut tbs = vec![0x84, 0x6a];
        tbs.extend(b"Signature1");
        tbs.extend(bstr(protected));
        tbs.extend(bstr(&[]));
        tbs.extend(bstr(payload));
        UnparsedPublicKey::new(&ED25519, &pubkey).verify(&tbs, sig).ok()?;

        let a = unhex(address)?;
        (a.len() >= 29).then_some(())?;
        let credential = &a[1..29];
        (Blake2b::<U28>::digest(&pubkey).as_slice() == credential).then_some(())?;
        match a[0] >> 4 {
            0xe => Some(format!("stake:{}", hex(credential))),
            0 | 2 | 4 | 6 => Some(format!("pay:{}", hex(credential))),
            _ => None,
        }
    }
}

/// The principal that the wallet proves, with a session and its cookie, like `login` does. If the signature is not valid, the
/// computation stops
pub fn wallet_login(auth: &Auth, challenges: &Challenges, scopes: &[&str], address: &str, signature: &str, key: &str) -> Trans<Principal> {
    let (auth, challenges) = (auth.clone(), challenges.clone());
    let (scopes, address, signature, key) = (scopes.iter().map(|s| s.to_string()).collect::<Vec<_>>(), address.to_string(), signature.to_string(), key.to_string());
    Trans::new(move |ctx| {
        let owner = challenges.verify(&address, &signature, &key)?;
        let p = Principal { owner, scopes: scopes.clone() };
        set_session_cookie(ctx, &auth.open_session_as(&p));
        Some(p)
    })
}

// ---------------------------------------------------------------------------------------------------------------
// the part of CBOR that COSE needs

#[derive(Clone, Debug, PartialEq)]
enum Cbor {
    Uint(u64),
    Neg(i64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    Other,
}

impl Cbor {
    fn array(&self) -> Option<&Vec<Cbor>> {
        if let Cbor::Array(a) = self { Some(a) } else { None }
    }
    fn bytes(&self) -> Option<&[u8]> {
        if let Cbor::Bytes(b) = self { Some(b) } else { None }
    }
    fn map_get(&self, k: &Cbor) -> Option<&Cbor> {
        if let Cbor::Map(m) = self { m.iter().find(|(x, _)| x == k).map(|(_, v)| v) } else { None }
    }
}

/// The header of a byte string
fn bstr(b: &[u8]) -> Vec<u8> {
    let n = b.len();
    let mut v = match n {
        0..=23 => vec![0x40 | n as u8],
        24..=255 => vec![0x58, n as u8],
        _ => vec![0x59, (n >> 8) as u8, n as u8],
    };
    v.extend(b);
    v
}

fn decode_all(b: &[u8]) -> Option<Cbor> {
    let mut i = 0;
    let c = decode(b, &mut i, 0)?;
    (i == b.len()).then_some(c)
}

fn decode(b: &[u8], i: &mut usize, depth: usize) -> Option<Cbor> {
    (depth < 8).then_some(())?;
    let first = *b.get(*i)?;
    *i += 1;
    let (major, info) = (first >> 5, first & 31);
    let n: u64 = match info {
        0..=23 => info as u64,
        24..=27 => {
            let len = 1usize << (info - 24);
            let bytes = b.get(*i..*i + len)?;
            *i += len;
            bytes.iter().fold(0u64, |a, x| (a << 8) | *x as u64)
        }
        _ => return if major == 7 { Some(Cbor::Other) } else { None }, // indefinite lengths are not used by the wallets
    };
    let take = |i: &mut usize| -> Option<&[u8]> {
        let s = b.get(*i..i.checked_add(n as usize)?)?;
        *i += n as usize;
        Some(s)
    };
    Some(match major {
        0 => Cbor::Uint(n),
        1 => Cbor::Neg(-1 - n as i64),
        2 => Cbor::Bytes(take(i)?.to_vec()),
        3 => Cbor::Text(String::from_utf8(take(i)?.to_vec()).ok()?),
        4 => Cbor::Array((0..n).map(|_| decode(b, i, depth + 1)).collect::<Option<_>>()?),
        5 => Cbor::Map((0..n).map(|_| Some((decode(b, i, depth + 1)?, decode(b, i, depth + 1)?))).collect::<Option<_>>()?),
        _ => Cbor::Other,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    struct Wallet {
        pair: Ed25519KeyPair,
        pubkey: Vec<u8>,
    }

    fn wallet(seed: u8) -> Wallet {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap();
        let pubkey = pair.public_key().as_ref().to_vec();
        Wallet { pair, pubkey }
    }

    impl Wallet {
        fn credential(&self) -> Vec<u8> {
            Blake2b::<U28>::digest(&self.pubkey).to_vec()
        }
        /// an address of a kind: the header byte and the credential (a reward address has no more)
        fn address(&self, header: u8) -> String {
            let mut a = vec![header];
            a.extend(self.credential());
            hex(&a)
        }
        /// what `signData` answers: (COSE_Sign1, COSE_Key)
        fn sign_data(&self, address: &str, text: &str) -> (String, String) {
            let protected = {
                // {1: -8, "address": bytes}
                let mut m = vec![0xa2, 0x01, 0x27, 0x67];
                m.extend(b"address");
                m.extend(bstr(&unhex(address).unwrap()));
                m
            };
            let mut tbs = vec![0x84, 0x6a];
            tbs.extend(b"Signature1");
            tbs.extend(bstr(&protected));
            tbs.extend(bstr(&[]));
            tbs.extend(bstr(text.as_bytes()));
            let sig = self.pair.sign(&tbs);
            let mut sign1 = vec![0x84];
            sign1.extend(bstr(&protected));
            sign1.push(0xa1); // {"hashed": false}
            sign1.push(0x66);
            sign1.extend(b"hashed");
            sign1.push(0xf4);
            sign1.extend(bstr(text.as_bytes()));
            sign1.extend(bstr(sig.as_ref()));
            // {1: 1, 3: -8, -1: 6, -2: pubkey}
            let mut key = vec![0xa4, 0x01, 0x01, 0x03, 0x27, 0x20, 0x06, 0x21];
            key.extend(bstr(&self.pubkey));
            (hex(&sign1), hex(&key))
        }
    }

    #[test]
    fn the_holder_of_the_key_proves_its_stake_address() {
        let (ch, w) = (Challenges::new(), wallet(1));
        let addr = w.address(0xe0);
        let text = ch.issue("example.org", &addr);
        assert!(text.contains("example.org") && text.contains(&addr));
        let (s, k) = w.sign_data(&addr, &text);
        assert_eq!(ch.verify(&addr, &s, &k), Some(format!("stake:{}", hex(&w.credential()))));
    }

    #[test]
    fn a_payment_address_gives_a_payment_owner() {
        let (ch, w) = (Challenges::new(), wallet(2));
        let addr = w.address(0x00);
        let text = ch.issue("d", &addr);
        let (s, k) = w.sign_data(&addr, &text);
        assert_eq!(ch.verify(&addr, &s, &k), Some(format!("pay:{}", hex(&w.credential()))));
    }

    #[test]
    fn a_challenge_is_used_once() {
        let (ch, w) = (Challenges::new(), wallet(1));
        let addr = w.address(0xe0);
        let (s, k) = w.sign_data(&addr, &ch.issue("d", &addr));
        // the text of the first one is needed for the second try: the same signature again
        assert!(ch.verify(&addr, &s, &k).is_some());
        assert!(ch.verify(&addr, &s, &k).is_none());
    }

    #[test]
    fn the_address_of_another_wallet_is_not_proved() {
        let (ch, w, other) = (Challenges::new(), wallet(1), wallet(2));
        let victim = other.address(0xe0);
        let text = ch.issue("d", &victim);
        let (s, k) = w.sign_data(&victim, &text); // signed with the key of someone else
        assert!(ch.verify(&victim, &s, &k).is_none());
    }

    #[test]
    fn a_signature_for_another_address_or_another_text_is_refused() {
        let (ch, w) = (Challenges::new(), wallet(1));
        let addr = w.address(0xe0);
        let text = ch.issue("d", &addr);
        // the text is changed after the challenge was issued
        let (s, k) = w.sign_data(&addr, &text.replace("Sign in to d", "Sign in to evil"));
        assert!(ch.verify(&addr, &s, &k).is_none());
        // the challenge for an address is presented for another
        let other = w.address(0xe1);
        let text = ch.issue("d", &addr);
        let (s, k) = w.sign_data(&other, &text);
        assert!(ch.verify(&other, &s, &k).is_none());
    }

    #[test]
    fn garbage_is_refused() {
        let ch = Challenges::new();
        assert!(ch.verify("e0", "zz", "00").is_none());
        assert!(ch.verify("e0", "84", "a0").is_none());
    }

    #[test]
    fn a_wallet_login_makes_a_session() {
        let (auth, ch, w) = (Auth::memory(), Challenges::new(), wallet(3));
        let addr = w.address(0xe1);
        let (s, k) = w.sign_data(&addr, &ch.issue("d", &addr));
        let t = wallet_login(&auth, &ch, &["wallet"], &addr, &s, &k);
        let r = keep_all(tdo! { t; lift(|| 1) });
        assert_eq!(r, [1]);
    }
}
