//! Authentication of the callers of the endpoints (`Transient.TLS.Auth` of the Haskell version): API keys for programs and
//! sessions for browsers. Both end in the same `Principal`, which the endpoints that follow read from the state.
//!
//! ```ignore
//! let auth = Auth::open("auth.json");              // the keys survive a restart
//! let admin = auth.create_key("alice", &["*"], None);   // "cc_<id>_<secret>": it is shown once, only its hash is kept
//!
//! // a program:  curl -H "Authorization: Bearer cc_..."
//! // a browser:  first the key is exchanged for a session cookie, which has no JavaScript access
//! tdo! {
//!     login(&auth, &key);                           // sets the cookie `session`
//!     authenticate(&auth);                          // from now on `get_data::<Principal>()`
//!     require_scope("keys");
//!     ...
//! }
//! ```
//!
//! * The secret of a key and the token of a session are 32 random bytes. Only their SHA-256 is stored, and the hashes are
//!   compared without stopping at the first difference. A slow hash (as for passwords) is not needed for secrets with that entropy.
//! * A session carries the scopes of the key that opened it and ends at a fixed time (`SESSION_TTL`), or when it is closed.
//! * A key can have an expiration and can be revoked. The scope `"*"` allows everything.
//! * `Secure` is on in the cookie: the browser only sends it over https (`init_tls`); `localhost` is also accepted by the
//!   browsers.

use super::*;
use ring::{digest, pbkdf2};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use web_time::{SystemTime, UNIX_EPOCH};

/// How long a browser session lasts
pub const SESSION_TTL: Duration = Duration::from_secs(12 * 3600);

/// Who is calling and what it can do. It is in the state of the computation after `authenticate`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Principal {
    pub owner: String,
    pub scopes: Vec<String>,
}

impl Principal {
    pub fn can(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == "*" || s == scope)
    }
}

/// What can be seen of a key: never its secret
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyInfo {
    pub id: String,
    pub owner: String,
    pub scopes: Vec<String>,
    pub expires: Option<u64>,
    pub revoked: bool,
    /// The last time it was used (it is written at most once a minute)
    #[serde(default)]
    pub last_used: Option<u64>,
}

#[derive(Clone, Serialize, Deserialize)]
struct KeyRec {
    info: KeyInfo,
    hash: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct SessionRec {
    hash: String,
    owner: String,
    scopes: Vec<String>,
    expires: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct UserRec {
    email: String,
    hash: String,
    scopes: Vec<String>,
    /// The second factor
    #[serde(default)]
    totp: Option<TotpRec>,
}

/// The secret (hexadecimal), if it is confirmed, and the last time step that was used (a code is not valid twice)
#[derive(Clone, Serialize, Deserialize)]
struct TotpRec {
    secret: String,
    active: bool,
    last_step: u64,
}

/// The hash of a reset code, the email and when it ends
#[derive(Clone, Serialize, Deserialize)]
struct ResetRec {
    hash: String,
    email: String,
    expires: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Db {
    keys: Vec<KeyRec>,
    sessions: Vec<SessionRec>,
    #[serde(default)]
    users: Vec<UserRec>,
    #[serde(default)]
    resets: Vec<ResetRec>,
    /// A role and its scopes; a user or key has them with `role:name`
    #[serde(default)]
    roles: Vec<(String, Vec<String>)>,
    /// The last events: time, who and what
    #[serde(default)]
    audit: Vec<(u64, String, String)>,
    /// Sign-ups to confirm with the code of the email
    #[serde(default)]
    pending: Vec<PendingRec>,
}

/// The hash of the code, the email, the hash of the password and when it ends
#[derive(Clone, Serialize, Deserialize)]
struct PendingRec {
    hash: String,
    email: String,
    pass_hash: String,
    expires: u64,
}

/// How a message is sent: to, subject and text. See `Auth::set_mailer`
pub type Mailer = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

struct Inner {
    path: Option<PathBuf>,
    db: Mutex<Db>,
    /// The failed attempts of login, only in memory: email, how many in a row, and until when it is locked
    failures: Mutex<HashMap<String, (u32, u64)>>,
    mailer: Mutex<Option<Mailer>>,
    /// The scopes of the users that sign up, when the sign-up is open
    sign_up: Mutex<Option<Vec<String>>>,
}

/// The keys and the sessions. It is cloned to share it
#[derive(Clone)]
pub struct Auth(Arc<Inner>);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).expect("the random generator of the system");
    hex(&b)
}

fn sha256(s: &str) -> String {
    hex(digest::digest(&digest::SHA256, s.as_bytes()).as_ref())
}

/// The shortest password that is accepted
pub const MIN_PASSWORD_LENGTH: usize = 10;

const PBKDF2_ITERATIONS: u32 = 600_000;

/// A session of an owner, by an identifier that is not the token
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub ends: u64,
}

fn password_hash(iterations: u32, salt: &str, password: &str) -> String {
    let mut out = [0u8; 32];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, std::num::NonZeroU32::new(iterations).unwrap(), salt.as_bytes(), password.as_bytes(), &mut out);
    format!("pbkdf2-sha256${iterations}${salt}${}", hex(&out))
}

/// `pbkdf2-sha256$iterations$salt$hash`, in hexadecimal (the same format as the Haskell version). A slow hash with a salt,
/// since a password has little entropy
fn hash_password(password: &str) -> String {
    password_hash(PBKDF2_ITERATIONS, &random_hex(16), password)
}

/// Is the password the one of the stored hash?
fn verify_password(stored: &str, password: &str) -> bool {
    let parts: Vec<&str> = stored.split('$').collect();
    match parts[..] {
        ["pbkdf2-sha256", it, salt, _] => it.parse().is_ok_and(|it| same(stored, &password_hash(it, salt, password))),
        _ => false,
    }
}

/// One address, without spaces or line breaks (it goes into the headers of a mail)
pub fn valid_email(e: &str) -> bool {
    let Some((user, domain)) = e.split_once('@') else { return false };
    !user.is_empty() && !domain.is_empty() && !domain.contains('@') && domain.contains('.') && e.len() <= 254 && e.chars().all(|c| c > ' ' && c != '\u{7f}')
}

fn expand_scopes(db: &Db, scopes: &[String]) -> Vec<String> {
    scopes
        .iter()
        .flat_map(|s| match s.strip_prefix("role:") {
            Some(name) => db.roles.iter().find(|(n, _)| n == name).map(|(_, sc)| sc.clone()).unwrap_or_default(),
            None => vec![s.clone()],
        })
        .collect()
}

fn push_audit(db: &mut Db, who: &str, what: &str) {
    db.audit.insert(0, (now(), who.into(), what.into()));
    db.audit.truncate(500);
}

/// How long a reset code is valid
const RESET_TTL: u64 = 1800;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()).collect()
}

/// The code of a time step (RFC 6238): HMAC-SHA1 of the step with the secret (hexadecimal), 6 digits
pub fn totp_code(secret_hex: &str, step: u64) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &unhex(secret_hex));
    let mac = ring::hmac::sign(&key, &step.to_be_bytes());
    let mac = mac.as_ref();
    let off = (mac[mac.len() - 1] & 15) as usize;
    let bin = u32::from_be_bytes([mac[off], mac[off + 1], mac[off + 2], mac[off + 3]]) & 0x7fff_ffff;
    format!("{:06}", bin % 1_000_000)
}

/// The time step of the code, if it is the one of the previous, the current or the next period of 30 seconds
fn totp_step(secret: &str, t: u64, code: &str) -> Option<u64> {
    (t / 30).checked_sub(1).into_iter().chain([t / 30, t / 30 + 1]).find(|s| same(&totp_code(secret, *s), code))
}

fn base32(bytes: &[u8]) -> String {
    let bits: String = bytes.iter().map(|b| format!("{b:08b}")).collect();
    bits.as_bytes()
        .chunks(5)
        .map(|c| {
            let v = c.iter().fold(0usize, |a, b| a * 2 + (*b - b'0') as usize) << (5 - c.len());
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"[v] as char
        })
        .collect()
}

/// Writes the message to the standard output, to try it without a mail server
pub fn console_mailer() -> Mailer {
    Arc::new(|to, subject, body| println!("MAIL to {to}: {subject}\n{body}"))
}

/// Sends through an SMTP server with the user and password (a Gmail account needs an "app password"; the port 587 is STARTTLS and
/// the 465 is TLS). The result of each message is written to the standard error: the mailer does not report failures to its
/// caller, and the sign-up must not tell which emails exist
#[cfg(feature = "smtp")]
pub fn smtp_mailer(host: &str, port: u16, user: &str, password: &str, from: &str) -> Mailer {
    use lettre::{transport::smtp::authentication::Credentials, Message, SmtpTransport, Transport};
    let relay = if port == 465 { SmtpTransport::relay(host) } else { SmtpTransport::starttls_relay(host) };
    let transport = relay.expect("the SMTP host").port(port).credentials(Credentials::new(user.into(), password.into())).build();
    let from = from.to_string();
    Arc::new(move |to, subject, body| {
        let message = from.parse().ok().zip(to.parse().ok()).and_then(|(from, to)| Message::builder().from(from).to(to).subject(subject).body(body.to_string()).ok());
        match message.map(|m| transport.send(&m)) {
            Some(Ok(_)) => eprintln!("MAIL sent to {to}"),
            Some(Err(e)) => eprintln!("MAIL to {to} failed: {e}"),
            None => eprintln!("MAIL to {to} not sent: a wrong address"),
        }
    })
}

/// A server without encryption or user, for a test with a local SMTP server
#[cfg(feature = "smtp")]
pub fn smtp_mailer_plain(host: &str, port: u16, from: &str) -> Mailer {
    use lettre::{Message, SmtpTransport, Transport};
    let transport = SmtpTransport::builder_dangerous(host).port(port).build();
    let from = from.to_string();
    Arc::new(move |to, subject, body| {
        let message = from.parse().ok().zip(to.parse().ok()).and_then(|(from, to)| Message::builder().from(from).to(to).subject(subject).body(body.to_string()).ok());
        match message.map(|m| transport.send(&m)) {
            Some(Ok(_)) => eprintln!("MAIL sent to {to}"),
            Some(Err(e)) => eprintln!("MAIL to {to} failed: {e}"),
            None => eprintln!("MAIL to {to} not sent: a wrong address"),
        }
    })
}

/// Sends with the program `sendmail` of the system (postfix, msmtp and others provide it), from that address
pub fn sendmail_mailer(from: &str) -> Mailer {
    use std::io::Write;
    let from = from.to_string();
    Arc::new(move |to, subject, body| {
        if [&from, to, subject].iter().any(|x| x.contains(['\r', '\n'])) {
            panic!("a line break in an address or subject of a mail");
        }
        let mut child = std::process::Command::new("sendmail").arg("-t").stdin(std::process::Stdio::piped()).spawn().expect("the program sendmail");
        writeln!(child.stdin.take().unwrap(), "From: {from}\nTo: {to}\nSubject: {subject}\n\n{body}").unwrap();
        let _ = child.wait();
    })
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

impl Auth {
    /// A store that is lost when the process ends
    pub fn memory() -> Auth {
        Auth(Arc::new(Inner { path: None, db: Mutex::new(Db::default()), failures: Default::default(), mailer: Default::default(), sign_up: Default::default() }))
    }

    /// A store kept in a file, which is read if it exists and written after every change
    pub fn open(path: impl Into<PathBuf>) -> Auth {
        let path = path.into();
        let db = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).expect("the file of the authentication store is not valid"),
            Err(_) => Db::default(),
        };
        Auth(Arc::new(Inner { path: Some(path), db: Mutex::new(db), failures: Default::default(), mailer: Default::default(), sign_up: Default::default() }))
    }

    fn change<R>(&self, f: impl FnOnce(&mut Db) -> R) -> R {
        let mut db = self.0.db.lock().unwrap();
        let t = now();
        db.sessions.retain(|s| s.expires > t);
        db.resets.retain(|r| r.expires > t);
        db.pending.retain(|r| r.expires > t);
        let r = f(&mut db);
        if let Some(p) = &self.0.path {
            let tmp = p.with_extension("tmp");
            std::fs::write(&tmp, serde_json::to_vec(&*db).unwrap()).expect("writing the authentication store");
            std::fs::rename(&tmp, p).expect("writing the authentication store");
        }
        r
    }

    /// A new API key of `owner`; the result is the key to give to the owner, and it is not stored
    pub fn create_key(&self, owner: &str, scopes: &[&str], ttl: Option<Duration>) -> String {
        let (id, secret) = (random_hex(8), random_hex(32));
        let info = KeyInfo {
            id: id.clone(),
            owner: owner.into(),
            scopes: scopes.iter().map(|s| s.to_string()).collect(),
            expires: ttl.map(|t| now() + t.as_secs()),
            revoked: false,
            last_used: None,
        };
        self.change(|db| db.keys.push(KeyRec { info, hash: sha256(&secret) }));
        format!("cc_{id}_{secret}")
    }

    /// The key stops working. False if there is no such key
    pub fn revoke_key(&self, id: &str) -> bool {
        self.change(|db| db.keys.iter_mut().find(|k| k.info.id == id).map(|k| k.info.revoked = true).is_some())
    }

    /// The keys of an owner, also the revoked ones
    pub fn keys_of(&self, owner: &str) -> Vec<KeyInfo> {
        self.0.db.lock().unwrap().keys.iter().filter(|k| k.info.owner == owner).map(|k| k.info.clone()).collect()
    }

    /// A fresh store has no keys: the first one has to be made by the program at start (from the command line, for example)
    pub fn is_empty(&self) -> bool {
        let db = self.0.db.lock().unwrap();
        db.keys.is_empty() && db.users.is_empty()
    }

    // Passwords -----------------------------------------------------------------------------------------------------

    /// A user with a password. False if the email is already there or the password is too short
    pub fn create_user(&self, email: &str, password: &str, scopes: &[&str]) -> bool {
        if password.chars().count() < MIN_PASSWORD_LENGTH {
            return false;
        }
        let hash = hash_password(password);
        self.change(|db| {
            if db.users.iter().any(|u| u.email == email) {
                return false;
            }
            db.users.push(UserRec { email: email.into(), hash, scopes: scopes.iter().map(|s| s.to_string()).collect(), totp: None });
            true
        })
    }

    /// The failed attempts of login of an email: after 5 in a row it is locked 30 seconds, and the time doubles with each
    /// one more, up to 15 minutes. While it is locked, the password is not even looked at
    fn attempt<R>(&self, email: &str, action: impl FnOnce() -> Option<R>) -> Option<R> {
        let t = now();
        {
            let mut m = self.0.failures.lock().unwrap();
            m.retain(|_, (_, until)| *until + 3600 > t);
            if m.get(email).is_some_and(|(_, until)| *until > t) {
                return None;
            }
        }
        let r = action();
        if r.is_some() {
            self.0.failures.lock().unwrap().remove(email);
        } else {
            let mut m = self.0.failures.lock().unwrap();
            let n = m.get(email).map_or(1, |(n, _)| n + 1);
            let wait = if n < 5 { 0 } else { (30u64 << (n - 5).min(10)).min(900) };
            m.insert(email.into(), (n, t + wait));
            drop(m);
            self.audit_event(email, "login failed");
        }
        r
    }

    /// Checks the password of an email. The hash is always computed, also for an email that does not exist, so that the time
    /// does not tell which emails are users. If the user has a second factor and a code is given, the code is also checked
    fn check_password(&self, email: &str, password: &str, code: Option<&str>) -> Option<Principal> {
        self.attempt(email, || {
            let (user, scopes) = {
                let db = self.0.db.lock().unwrap();
                let user = db.users.iter().find(|u| u.email == email).cloned();
                let scopes = user.as_ref().map(|u| expand_scopes(&db, &u.scopes)).unwrap_or_default();
                (user, scopes)
            };
            let good = verify_password(user.as_ref().map_or("pbkdf2-sha256$600000$00$00", |u| &u.hash), password);
            let user = user.filter(|_| good)?;
            if let (Some(TotpRec { secret, active: true, last_step }), Some(code)) = (&user.totp, code) {
                let step = totp_step(secret, now(), code).filter(|s| s > last_step)?;
                self.change(|db| db.users.iter_mut().filter(|u| u.email == email).for_each(|u| u.totp.as_mut().unwrap().last_step = step));
            }
            Some(Principal { owner: user.email, scopes })
        })
    }

    /// Login with email and password (and the code of the second factor, if the user has one): the token of a new session
    pub fn open_session_password(&self, email: &str, password: &str, code: &str) -> Option<(String, Principal)> {
        let p = self.check_password(email, password, Some(code))?;
        self.audit_event(email, "login with password");
        Some((self.open_session_as(&p), p))
    }

    /// Changes the password if the current one is right, and closes the sessions of the user except the one of that token.
    /// False if the current password is wrong or the new one is too short
    pub fn change_password(&self, email: &str, old: &str, new: &str, keep: Option<&str>) -> bool {
        if new.chars().count() < MIN_PASSWORD_LENGTH || self.check_password(email, old, None).is_none() {
            return false;
        }
        let hash = hash_password(new);
        let keep = keep.map(sha256);
        self.change(|db| {
            db.users.iter_mut().filter(|u| u.email == email).for_each(|u| u.hash = hash.clone());
            db.sessions.retain(|s| s.owner != email || Some(&s.hash) == keep.as_ref());
            push_audit(db, email, "password changed");
        });
        true
    }

    // Reset of the password by mail ---------------------------------------------------------------------------------

    /// The way that the messages are sent. Without it, the reset of passwords does not work
    pub fn set_mailer(&self, mailer: Mailer) {
        *self.0.mailer.lock().unwrap() = Some(mailer);
    }

    /// Sends a reset code to the email, if it is a user. It never tells whether it is, and the same email gets one a minute at
    /// most
    pub fn request_reset(&self, email: &str) {
        let Some(mailer) = self.0.mailer.lock().unwrap().clone() else { return };
        let t = now();
        let code = random_hex(32);
        let sent = self.change(|db| {
            let recent = db.resets.iter().any(|r| r.email == email && r.expires + 60 > t + RESET_TTL);
            if recent || !db.users.iter().any(|u| u.email == email) {
                return false;
            }
            db.resets.push(ResetRec { hash: sha256(&code), email: email.into(), expires: t + RESET_TTL });
            push_audit(db, email, "password reset requested");
            true
        });
        if sent {
            mailer(email, "Password reset", &format!("Your code to set a new password (valid {} minutes):\n\n{code}\n\nIf you did not ask for it, ignore this message.", RESET_TTL / 60));
        }
    }

    /// Sets a new password with the code of `request_reset`. The code is used once, and all the sessions of the user end
    pub fn reset_password(&self, code: &str, new: &str) -> bool {
        if new.chars().count() < MIN_PASSWORD_LENGTH {
            return false;
        }
        let (hash, h) = (hash_password(new), sha256(code));
        self.change(|db| {
            let t = now();
            let Some(email) = db.resets.iter().find(|r| same(&r.hash, &h) && r.expires > t).map(|r| r.email.clone()) else { return false };
            db.users.iter_mut().filter(|u| u.email == email).for_each(|u| u.hash = hash.clone());
            db.resets.retain(|r| !same(&r.hash, &h));
            db.sessions.retain(|s| s.owner != email);
            push_audit(db, &email, "password reset");
            true
        })
    }

    // Sign-up -------------------------------------------------------------------------------------------------------

    /// Opens the sign-up: anybody can ask for an account with an email and a password, and gets it when he proves that the
    /// email is his with a code that is sent to it. The new users have these scopes. It is closed until the program calls this,
    /// and it also needs `set_mailer`
    pub fn set_sign_up(&self, scopes: &[&str]) {
        *self.0.sign_up.lock().unwrap() = Some(scopes.iter().map(|s| s.to_string()).collect());
    }

    pub fn sign_up_open(&self) -> bool {
        self.0.sign_up.lock().unwrap().is_some() && self.0.mailer.lock().unwrap().is_some()
    }

    /// Asks for an account. Nothing is made until `verify_email`: the email, the hash of the password and the hash of a code are
    /// kept for 30 minutes, and the code is sent to the email. It never tells whether the email is already a user. The same
    /// email gets a code a minute at most, and no more than 200 sign-ups wait at the same time (each one costs the hash of a
    /// password)
    pub fn sign_up(&self, email: &str, password: &str) {
        let (Some(mailer), true) = (self.0.mailer.lock().unwrap().clone(), self.0.sign_up.lock().unwrap().is_some()) else { return };
        if password.chars().count() < MIN_PASSWORD_LENGTH || !valid_email(email) {
            return;
        }
        let t = now();
        let code = random_hex(32);
        let pass_hash = hash_password(password);
        let sent = self.change(|db| {
            let recent = db.pending.iter().any(|p| p.email == email && p.expires + 60 > t + RESET_TTL);
            if recent || db.users.iter().any(|u| u.email == email) || db.pending.len() >= 200 {
                return false;
            }
            db.pending.retain(|p| p.email != email);
            db.pending.push(PendingRec { hash: sha256(&code), email: email.into(), pass_hash, expires: t + RESET_TTL });
            push_audit(db, email, "sign-up requested");
            true
        });
        if sent {
            mailer(email, "Confirm your email", &format!("Your code to confirm this email and finish the sign-up (valid {} minutes):\n\n{code}\n\nIf you did not ask for it, ignore this message.", RESET_TTL / 60));
        }
    }

    /// Makes the user of a sign-up with the code that was sent to its email. The code works once
    pub fn verify_email(&self, code: &str) -> bool {
        let Some(scopes) = self.0.sign_up.lock().unwrap().clone() else { return false };
        let h = sha256(code);
        self.change(|db| {
            let t = now();
            let Some(p) = db.pending.iter().find(|p| same(&p.hash, &h) && p.expires > t).cloned() else { return false };
            db.pending.retain(|q| !same(&q.hash, &h));
            if db.users.iter().any(|u| u.email == p.email) {
                return false;
            }
            db.users.push(UserRec { email: p.email.clone(), hash: p.pass_hash, scopes, totp: None });
            push_audit(db, &p.email, "account created by sign-up");
            true
        })
    }

    // Second factor: TOTP (RFC 6238) --------------------------------------------------------------------------------

    /// A new secret for the second factor of the user, not active until `confirm_totp`. The result is the secret in base32 for
    /// the application of the user (Google Authenticator and others)
    pub fn begin_totp(&self, email: &str) -> Option<String> {
        let secret = random_hex(20);
        let ok = self.change(|db| {
            let Some(u) = db.users.iter_mut().find(|u| u.email == email && u.totp.as_ref().map_or(true, |t| !t.active)) else { return false };
            u.totp = Some(TotpRec { secret: secret.clone(), active: false, last_step: 0 });
            true
        });
        ok.then(|| base32(&unhex(&secret)))
    }

    /// Activates the second factor if the code is right, so the user has shown that the application works
    pub fn confirm_totp(&self, email: &str, code: &str) -> bool {
        let t = now();
        self.change(|db| {
            let Some(rec) = db.users.iter_mut().filter(|u| u.email == email).filter_map(|u| u.totp.as_mut()).find(|r| !r.active) else { return false };
            let Some(step) = totp_step(&rec.secret, t, code) else { return false };
            (rec.active, rec.last_step) = (true, step);
            true
        })
    }

    /// Removes the second factor: it needs the password and a code
    pub fn disable_totp(&self, email: &str, password: &str, code: &str) -> bool {
        if self.check_password(email, password, Some(code)).is_none() {
            return false;
        }
        self.change(|db| {
            db.users.iter_mut().filter(|u| u.email == email).for_each(|u| u.totp = None);
            push_audit(db, email, "second factor removed");
        });
        true
    }

    // Sessions ------------------------------------------------------------------------------------------------------

    pub fn sessions_of(&self, owner: &str) -> Vec<SessionInfo> {
        let db = self.0.db.lock().unwrap();
        db.sessions.iter().filter(|s| s.owner == owner).map(|s| SessionInfo { id: s.hash[..16].into(), ends: s.expires }).collect()
    }

    /// Closes a session of the owner by its identifier. False if it is not one of his
    pub fn close_session_of(&self, owner: &str, id: &str) -> bool {
        self.change(|db| {
            let n = db.sessions.len();
            db.sessions.retain(|s| !(s.owner == owner && s.hash[..16] == *id));
            db.sessions.len() < n
        })
    }

    /// Closes the sessions of the owner except the one of that token
    pub fn close_other_sessions(&self, owner: &str, keep: Option<&str>) {
        let keep = keep.map(sha256);
        self.change(|db| db.sessions.retain(|s| s.owner != owner || Some(&s.hash) == keep.as_ref()));
    }

    fn check_key(&self, token: &str) -> Option<Principal> {
        let mut parts = token.splitn(3, '_');
        let (Some("cc"), Some(id), Some(secret)) = (parts.next(), parts.next(), parts.next()) else { return None };
        let t = now();
        let (p, stale) = {
            let db = self.0.db.lock().unwrap();
            let k = db.keys.iter().find(|k| k.info.id == id)?;
            let valid = same(&k.hash, &sha256(secret)) && !k.info.revoked && k.info.expires.map_or(true, |e| e > t);
            if !valid {
                return None;
            }
            (Principal { owner: k.info.owner.clone(), scopes: expand_scopes(&db, &k.info.scopes) }, k.info.last_used.map_or(true, |u| u + 60 < t))
        };
        // the last use is written at most once a minute: a key that is used all the time would write the file in every call
        if stale {
            self.change(|db| db.keys.iter_mut().filter(|k| k.info.id == id).for_each(|k| k.info.last_used = Some(t)));
        }
        Some(p)
    }

    /// A new key for the owner, with the same scopes and expiration. The old one stops working after the grace time, so that
    /// the programs that use it have time to change. None if there is no such key or it is revoked
    pub fn rotate_key(&self, id: &str, grace: Duration) -> Option<String> {
        let t = now();
        let old = self.0.db.lock().unwrap().keys.iter().find(|k| k.info.id == id && !k.info.revoked).map(|k| k.info.clone())?;
        let scopes: Vec<&str> = old.scopes.iter().map(|s| s.as_str()).collect();
        let new = self.create_key(&old.owner, &scopes, old.expires.map(|e| Duration::from_secs(e.saturating_sub(t))));
        let end = t + grace.as_secs();
        self.change(|db| db.keys.iter_mut().filter(|k| k.info.id == id).for_each(|k| k.info.expires = Some(k.info.expires.map_or(end, |e| e.min(end)))));
        Some(new)
    }

    // Roles and audit -----------------------------------------------------------------------------------------------

    /// A role is a name for a list of scopes. A user or a key that has the scope `role:name` has them. An empty list removes the
    /// role. A session keeps the scopes that it had when it was opened
    pub fn set_role(&self, name: &str, scopes: &[&str]) {
        self.change(|db| {
            db.roles.retain(|(n, _)| n != name);
            if !scopes.is_empty() {
                db.roles.push((name.into(), scopes.iter().map(|s| s.to_string()).collect()));
            }
        });
    }

    pub fn roles(&self) -> Vec<(String, Vec<String>)> {
        self.0.db.lock().unwrap().roles.clone()
    }

    /// The last 500 events are kept: login, change of password, keys, users, roles...
    pub fn audit_event(&self, who: &str, what: &str) {
        self.change(|db| push_audit(db, who, what));
    }

    /// The events, the last first
    pub fn audit_log(&self) -> Vec<(u64, String, String)> {
        self.0.db.lock().unwrap().audit.clone()
    }

    /// Exchanges an API key for the token of a session
    pub fn open_session(&self, key: &str) -> Option<(String, Principal)> {
        let p = self.check_key(key)?;
        self.audit_event(&p.owner, "login with key");
        Some((self.open_session_as(&p), p))
    }

    /// The token of a new session of a principal that has been proved by other means (a wallet, `cip30.rs`)
    pub fn open_session_as(&self, p: &Principal) -> String {
        let token = random_hex(32);
        let rec = SessionRec { hash: sha256(&token), owner: p.owner.clone(), scopes: p.scopes.clone(), expires: now() + SESSION_TTL.as_secs() };
        self.change(|db| db.sessions.push(rec));
        token
    }

    pub fn close_session(&self, token: &str) {
        let h = sha256(token);
        self.change(|db| db.sessions.retain(|s| !same(&s.hash, &h)));
    }

    fn check_session(&self, token: &str) -> Option<Principal> {
        let h = sha256(token);
        let t = now();
        let db = self.0.db.lock().unwrap();
        let s = db.sessions.iter().find(|s| same(&s.hash, &h))?;
        (s.expires > t).then(|| Principal { owner: s.owner.clone(), scopes: s.scopes.clone() })
    }
}

fn session_cookie(value: &str, max_age: u64) -> String {
    format!("{value}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={max_age}")
}

/// Who calls: the API key of the header `Authorization: Bearer`, or else the session of the cookie. The principal is set in
/// the state; if the caller is not known, the computation stops (a branch that ends, as `empty`)
pub fn authenticate(auth: &Auth) -> Trans<Principal> {
    let auth = auth.clone();
    Trans::new(move |ctx| {
        let h = ctx.get::<HttpHeaders>()?;
        let bearer = h.get("Authorization").and_then(|v| v.strip_prefix("Bearer "));
        let p = match bearer {
            Some(key) => auth.check_key(key),
            None => cookie_of(&h, "session").and_then(|t| auth.check_session(&t)),
        }?;
        ctx.set(p.clone());
        Some(p)
    })
}

/// The principal of `authenticate` has that scope; if not, the computation stops
pub fn require_scope(scope: &str) -> Trans<()> {
    let scope = scope.to_string();
    Trans::new(move |ctx| ctx.get::<Principal>().filter(|p| p.can(&scope)).map(|_| ()))
}

/// Exchanges an API key for a session cookie for the browser. If the key is not valid, the computation stops
pub fn login(auth: &Auth, key: &str) -> Trans<Principal> {
    let (auth, key) = (auth.clone(), key.to_string());
    Trans::new(move |ctx| {
        let (token, p) = auth.open_session(&key)?;
        set_session_cookie(ctx, &token);
        Some(p)
    })
}

/// Login with email and password for the browser: the session cookie. If they are not right, or the email is locked by too many
/// failed attempts, the computation stops
pub fn login_password(auth: &Auth, email: &str, password: &str, code: &str) -> Trans<Principal> {
    let (auth, email, password, code) = (auth.clone(), email.to_string(), password.to_string(), code.to_string());
    Trans::new(move |ctx| {
        let (token, p) = auth.open_session_password(&email, &password, &code)?;
        set_session_cookie(ctx, &token);
        Some(p)
    })
}

/// The cookie of a session, to send to the browser with the next message
pub(crate) fn set_session_cookie(ctx: &mut Ctx, token: &str) {
    let mut cs = ctx.get::<Cookies>().map(|c| c.0.clone()).unwrap_or_default();
    cs.insert(0, ("session".into(), session_cookie(token, SESSION_TTL.as_secs())));
    ctx.set(Cookies(cs));
}

/// Closes the session of the cookie and removes the cookie from the browser
pub fn logout(auth: &Auth) -> Trans<()> {
    let auth = auth.clone();
    Trans::new(move |ctx| {
        if let Some(t) = ctx.get::<HttpHeaders>().and_then(|h| cookie_of(&h, "session")) {
            auth.close_session(&t);
        }
        let mut cs = ctx.get::<Cookies>().map(|c| c.0.clone()).unwrap_or_default();
        cs.insert(0, ("session".into(), session_cookie("", 0)));
        ctx.set(Cookies(cs));
        ctx.del::<Principal>();
        Some(())
    })
}

/// The body of the endpoint `createKey`: scopes are separated by commas, 0 hours is no expiration
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewKey {
    pub for_owner: String,
    pub with_scopes: String,
    pub hours: u64,
}

/// The body of the endpoint `loginPassword`
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Credentials {
    pub email: String,
    pub password: String,
    /// The code of the authenticator application, if the user has a second factor
    pub code: Option<String>,
}

/// The body of the endpoint `resetPassword`: the code that came by mail and the new password
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResetRequest {
    #[serde(rename = "resetCode")]
    pub reset_code: String,
    #[serde(rename = "resetNewPassword")]
    pub new_password: String,
}

/// The body of the endpoint `signUp`
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Registration {
    pub register_email: String,
    pub register_password: String,
}

/// The body of the endpoint `disableTotp`
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondFactor {
    pub current_password: String,
    pub auth_code: String,
}

/// An event of the audit log, as the console shows it
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEvent {
    pub event_time: u64,
    pub event_who: String,
    pub event_what: String,
}

/// What the endpoints say about themselves to the HTML console: a title, an explanation, an explanation of each field of the
/// body and of each parameter of the URL. The console shows them next to the fields
pub fn help(title: &str, description: &str, fields: &[(&str, &str)], params: &[&str]) -> serde_json::Value {
    serde_json::json!({
        "title": title,
        "description": description,
        "fields": fields.iter().map(|(k, v)| (k.to_string(), serde_json::Value::from(*v))).collect::<serde_json::Map<_, _>>(),
        "params": params,
    })
}

/// `help` for an endpoint that needs a token: the console shows it, and puts the header `Authorization: Bearer` in its curl. The
/// scope that it needs, if any (the endpoint itself calls `authenticate` and `require_scope`)
pub fn help_auth(scope: Option<&str>, title: &str, description: &str, fields: &[(&str, &str)], params: &[&str]) -> serde_json::Value {
    let mut h = help(title, description, fields, params);
    h["auth"] = serde_json::json!({ "scope": scope });
    h
}

/// The fields of the console that hold a secret (a password is recognised by its name): the console hides what is typed there
fn secretly(names: &[&str], mut help: serde_json::Value) -> serde_json::Value {
    help["secrets"] = serde_json::json!(names);
    help
}

/// The body of the endpoint `setRole`: the scopes separated by commas; empty removes the role
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleDef {
    pub role_name: String,
    pub role_scopes: String,
}

/// The body of the endpoint `changePassword`
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordChange {
    pub old_password: String,
    pub new_password: String,
}

/// The body of the endpoint `createUser`: scopes are separated by commas
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewUser {
    pub user_email: String,
    pub user_password: String,
    pub user_scopes: String,
}

fn split_scopes(list: &str) -> Vec<String> {
    list.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).map(String::from).collect()
}

/// The management of API keys as endpoints, published in `General` so that the HTML console shows them: `login` (an API
/// key, to get the session cookie), `logout`, `createKey` (`NewKey`; the key is in the response, once), `listKeys` and
/// `revokeKey`.
///
/// And the users with password, identified by the email: `createUser` (`NewUser`, needs the scope `users`), `loginPassword`
/// (`Credentials`), `changePassword` (`PasswordChange`: needs the current password, and closes the other sessions of the
/// user), `listSessions` and `closeSession` (an identifier of `listSessions`, or `others`). After 5 failed logins in a row the
/// email is locked for a time that grows.
///
/// The keys need the scope `keys`. A key can only give scopes that the caller has, and only the scope `*` can make keys for
/// other owners or revoke the keys of others.
pub fn auth_management(auth: &Auth) -> Cloud<()> {
    let a = auth.clone();
    let login_e = cdo! {
        [a]
        let PostData(key) = minput::<PostData<String>, _>("login", secretly(&["body"], help("Log in with an API key", "Exchanges an API key (the long text that starts with cc_) for a browser session. After this call the server recognises this browser for 12 hours and you do not need to send the key again. The answer is 'logged in' or 'invalid key'.", &[("body", "The complete API key, exactly as it was shown when it was created.")], &[])));
        let ok = on_all(or(tdo! { login(&a, &key); lift(|| true) }, lift(|| false)));
        answer(ok, "logged in", "invalid key", 401)
    };
    let a = auth.clone();
    let logout_e = cdo! {
        [a]
        minput::<PostData<String>, _>("logout", help("Log out", "Closes the session of this browser and removes its cookie. It needs no data: just press Send.", &[], &[]));
        on_all(logout(&a));
        moutput(&"logged out")
    };
    let a = auth.clone();
    let create_e = cdo! {
        [a]
        let PostData(n) = minput::<PostData<NewKey>, _>("createKey", help_auth(Some("keys"), "Make an API key", "Makes a key that a program can use in the header 'Authorization: Bearer <key>'. The key appears only in the answer, once: copy it now, because the server keeps just a hash. Needs the scope 'keys'.", &[("forOwner", "Who the key belongs to: a name or an email. Only an administrator (scope *) can make keys for somebody else."), ("withScopes", "What the key may do, separated by commas, for example: read,keys. You can only give scopes that you have yourself. * means everything and role:<name> adds the scopes of a role."), ("hours", "How long the key lasts, in hours. 0 means that it never expires.")], &[]));
        with_caller(&a, Some("keys"), {
            let a = a.clone();
            move |p| create_key_for(&a, n.clone(), p)
        })
    };
    let a = auth.clone();
    let list_e = cdo! {
        [a]
        minput::<PostData<String>, _>("listKeys", help_auth(Some("keys"), "List my API keys", "Shows the keys that belong to you: id, scopes, expiration, whether it was revoked and when it was last used. The secrets are never shown. Needs the scope 'keys'. It needs no data: just press Send.", &[], &[]));
        with_caller(&a, Some("keys"), {
            let a = a.clone();
            move |p| {
                let a = a.clone();
                cbind(on_all(lift(move || a.keys_of(&p.owner))), |ks| moutput(&ks))
            }
        })
    };
    let a = auth.clone();
    let revoke_e = cdo! {
        [a]
        let id = minput::<String, _>("revokeKey", help_auth(Some("keys"), "Revoke an API key", "The key stops working at once. You can revoke your own keys; only an administrator (scope *) can revoke the keys of others. Needs the scope 'keys'.", &[], &["The id of the key (the 'id' that 'List my API keys' shows), not the key itself."]));
        with_caller(&a, Some("keys"), {
            let a = a.clone();
            move |p| {
                let (a, id) = (a.clone(), id.clone());
                let reply = on_all(lift(move || {
                    if a.keys_of(&p.owner).iter().any(|k| k.id == id) || p.can("*") {
                        a.audit_event(&p.owner, &format!("key revoked {id}"));
                        if a.revoke_key(&id) { "revoked" } else { "no such key" }
                    } else {
                        "denied"
                    }
                }));
                cbind(reply, |r| moutput(&r))
            }
        })
    };
    let a = auth.clone();
    let login_pw_e = cdo! {
        [a]
        let PostData(c) = minput::<PostData<Credentials>, _>("loginPassword", help("Log in with email and password", "Opens a session for a user. After 5 failed attempts in a row the email is blocked for a while (30 seconds, doubling each time up to 15 minutes), even with the right password. The answer is 'logged in' or 'invalid credentials': it is the same if the email does not exist, the password or the code is wrong, or the email is blocked.", &[("email", "The email of the user."), ("password", "The password of the user."), ("code", "The 6 digits that your authenticator application shows now. Leave it empty if you have not activated the second factor.")], &[]));
        let ok = on_all(or(tdo! { login_password(&a, &c.email, &c.password, c.code.as_deref().unwrap_or("")); lift(|| true) }, lift(|| false)));
        answer(ok, "logged in", "invalid credentials", 401)
    };
    let a = auth.clone();
    let change_pw_e = cdo! {
        [a]
        let PostData(c) = minput::<PostData<PasswordChange>, _>("changePassword", help_auth(None, "Change my password", "Changes the password of the user you are logged in as. Your other sessions (other browsers) are closed; this one stays open.", &[("oldPassword", "Your current password."), ("newPassword", "The new password: at least 10 characters.")], &[]));
        with_caller(&a, None, {
            let a = a.clone();
            move |p| {
                let (a, c) = (a.clone(), c.clone());
                let done = on_all(get_cookie("session").and_then(move |token| {
                    let (a, c, p) = (a.clone(), c.clone(), p.clone());
                    lift(move || a.change_password(&p.owner, &c.old_password, &c.new_password, token.as_deref()))
                }));
                cbind(done, |ok| answer(ok, "password changed", "wrong password, or the new one has fewer than 10 characters", 400))
            }
        })
    };
    let a = auth.clone();
    let create_user_e = cdo! {
        [a]
        let PostData(n) = minput::<PostData<NewUser>, _>("createUser", help_auth(Some("users"), "Make a user", "Makes a user who can log in with email and password. Needs the scope 'users'. You can only give scopes that you have yourself.", &[("userEmail", "The email of the user. It is the identity of the user and where the codes to recover the password are sent."), ("userPassword", "The first password, at least 10 characters. The user should change it with 'Change my password'."), ("userScopes", "What the user may do, separated by commas, for example: read,keys. role:<name> adds the scopes of a role.")], &[]));
        with_caller(&a, Some("users"), {
            let a = a.clone();
            move |p| {
                let (a, n) = (a.clone(), n.clone());
                let scopes = split_scopes(&n.user_scopes);
                if scopes.iter().all(|s| p.can(s)) {
                    let done = on_all(lift(move || {
                        let sc: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
                        a.audit_event(&p.owner, &format!("user created {}", n.user_email));
                        a.create_user(&n.user_email, &n.user_password, &sc)
                    }));
                    cbind(done, |ok| answer(ok, "user created", "the user exists, or the password has fewer than 10 characters", 400))
                } else {
                    reply(403, "denied")
                }
            }
        })
    };
    let a = auth.clone();
    let list_sessions_e = cdo! {
        [a]
        minput::<PostData<String>, _>("listSessions", help_auth(None, "List my sessions", "Shows the browsers where you are logged in: an id and when each session ends. Use the id with 'Close one of my sessions'. It needs no data: just press Send.", &[], &[]));
        with_caller(&a, None, {
            let a = a.clone();
            move |p| {
                let a = a.clone();
                cbind(on_all(lift(move || a.sessions_of(&p.owner))), |ss| moutput(&ss))
            }
        })
    };
    let a = auth.clone();
    let close_session_e = cdo! {
        [a]
        let id = minput::<String, _>("closeSession", help_auth(None, "Close one of my sessions", "Logs out another browser of yours. Closing a session of somebody else is not possible.", &[], &["The id of the session (the 'id' that 'List my sessions' shows), or the word 'others' to close all of them except this one."]));
        with_caller(&a, None, {
            let a = a.clone();
            move |p| {
                let (a, id) = (a.clone(), id.clone());
                let done = on_all(get_cookie("session").and_then(move |token| {
                    let (a, id, p) = (a.clone(), id.clone(), p.clone());
                    lift(move || {
                        if id == "others" {
                            a.close_other_sessions(&p.owner, token.as_deref());
                            "closed"
                        } else if a.close_session_of(&p.owner, &id) {
                            "closed"
                        } else {
                            "no such session"
                        }
                    })
                }));
                cbind(done, |r| moutput(&r))
            }
        })
    };
    let a = auth.clone();
    let rotate_e = cdo! {
        [a]
        let id = minput::<String, _>("rotateKey", help_auth(Some("keys"), "Replace an API key by a new one", "Makes a new key with the same owner, scopes and expiration, and shows it once. The old key keeps working for 24 hours, so you have time to change the programs that use it, and then it stops. Needs the scope 'keys'.", &[], &["The id of the key to replace (the 'id' that 'List my API keys' shows)."]));
        with_caller(&a, Some("keys"), {
            let a = a.clone();
            move |p| {
                let (a, id) = (a.clone(), id.clone());
                if a.keys_of(&p.owner).iter().any(|k| k.id == id) || p.can("*") {
                    let done = on_all(lift(move || {
                        let r = a.rotate_key(&id, Duration::from_secs(24 * 3600));
                        a.audit_event(&p.owner, &format!("key rotated {id}"));
                        r.unwrap_or_else(|| "no such key".into())
                    }));
                    cbind(done, |r| moutput(&r))
                } else {
                    reply(403, "denied")
                }
            }
        })
    };
    let a = auth.clone();
    let request_reset_e = cdo! {
        [a]
        let who = minput::<String, _>("requestReset", help("I forgot my password", "Starts the recovery of a password. If the email belongs to a user, a message with a code is sent to it (the code lasts 30 minutes, and only one message a minute is sent). The answer is always the same, so nobody can find out which emails are users. Then use 'Set a new password with the code of the message' with the code.", &[], &["The email of the user who forgot the password."]));
        on_all(lift({ let a = a.clone(); move || a.request_reset(&who) }));
        moutput(&"if the email belongs to a user, a message has been sent")
    };
    let a = auth.clone();
    let reset_pw_e = cdo! {
        [a]
        let PostData(r) = minput::<PostData<ResetRequest>, _>("resetPassword", help("Set a new password with the code of the message", "Sets the password of the user to whom the code was sent. A code works once. All the sessions of that user are closed.", &[("resetCode", "The code of the message that 'I forgot my password' sent."), ("resetNewPassword", "The new password: at least 10 characters.")], &[]));
        let ok = on_all(lift({ let a = a.clone(); move || a.reset_password(&r.reset_code, &r.new_password) }));
        answer(ok, "password changed", "invalid or expired code, or the new password has fewer than 10 characters", 400)
    };
    let a = auth.clone();
    let enable_totp_e = cdo! {
        [a]
        minput::<PostData<String>, _>("enableTotp", help_auth(None, "Activate the second factor (step 1)", "Starts the second factor with an authenticator application (Google Authenticator, Aegis, Authy...). The answer is a secret: type it in the application, or open the otpauth link. The second factor is not active until you confirm it with 'Activate the second factor (step 2)'. It needs no data: just press Send.", &[], &[]));
        with_caller(&a, None, {
            let a = a.clone();
            move |p| {
                let a = a.clone();
                cbind(on_all(lift(move || a.begin_totp(&p.owner).map(|s| format!("secret (base32): {s}\notpauth://totp/{}?secret={s}", p.owner)))), |r| {
                    moutput(&r.unwrap_or_else(|| "not possible: you are not a user, or you have it already".into()))
                })
            }
        })
    };
    let a = auth.clone();
    let confirm_totp_e = cdo! {
        [a]
        let code = minput::<String, _>("confirmTotp", help_auth(None, "Activate the second factor (step 2)", "Proves that the application works and activates the second factor. From now on loginPassword asks for a code.", &[], &["The 6 digits that your authenticator application shows now."]));
        with_caller(&a, None, {
            let a = a.clone();
            move |p| {
                let (a, code) = (a.clone(), code.clone());
                let done = on_all(lift(move || {
                    let ok = a.confirm_totp(&p.owner, &code);
                    if ok {
                        a.audit_event(&p.owner, "second factor confirmed");
                    }
                    ok
                }));
                cbind(done, |ok| answer(ok, "second factor active", "wrong code", 400))
            }
        })
    };
    let a = auth.clone();
    let disable_totp_e = cdo! {
        [a]
        let PostData(c) = minput::<PostData<SecondFactor>, _>("disableTotp", help_auth(None, "Remove the second factor", "Removes the second factor of the user you are logged in as. It needs the password and a current code, so a stolen session cannot remove it.", &[("currentPassword", "Your password."), ("authCode", "The 6 digits that your authenticator application shows now.")], &[]));
        with_caller(&a, None, {
            let a = a.clone();
            move |p| {
                let (a, c) = (a.clone(), c.clone());
                let done = on_all(lift(move || a.disable_totp(&p.owner, &c.current_password, &c.auth_code)));
                cbind(done, |ok| answer(ok, "second factor removed", "wrong password or code", 401))
            }
        })
    };
    let a = auth.clone();
    let set_role_e = cdo! {
        [a]
        let PostData(r) = minput::<PostData<RoleDef>, _>("setRole", help_auth(Some("users"), "Define a role", "A role is a name for a list of scopes. A user or a key that has the scope role:<name> has all of them. Sessions that are already open keep the scopes they had. Needs the scope 'users'. You can only put scopes that you have yourself.", &[("roleName", "The name of the role, for example: editor. If it exists, it is replaced."), ("roleScopes", "The scopes of the role, separated by commas. Leave it empty to remove the role.")], &[]));
        with_caller(&a, Some("users"), {
            let a = a.clone();
            move |p| {
                let (a, r) = (a.clone(), r.clone());
                let scopes = split_scopes(&r.role_scopes);
                if scopes.iter().all(|s| p.can(s)) {
                    let done = on_all(lift(move || {
                        let sc: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
                        a.set_role(&r.role_name, &sc);
                        a.audit_event(&p.owner, &format!("role {}: {}", r.role_name, sc.join(" ")));
                        "ok"
                    }));
                    cbind(done, |r| moutput(&r))
                } else {
                    reply(403, "denied")
                }
            }
        })
    };
    let a = auth.clone();
    let list_roles_e = cdo! {
        [a]
        minput::<PostData<String>, _>("listRoles", help_auth(Some("users"), "List the roles", "Shows each role with its scopes. Needs the scope 'users'. It needs no data: just press Send.", &[], &[]));
        with_caller(&a, Some("users"), {
            let a = a.clone();
            move |_| {
                let a = a.clone();
                cbind(on_all(lift(move || a.roles().into_iter().collect::<std::collections::BTreeMap<_, _>>())), |rs| moutput(&rs))
            }
        })
    };
    let a = auth.clone();
    let audit_e = cdo! {
        [a]
        minput::<PostData<String>, _>("auditLog", help_auth(Some("audit"), "Last events", "Shows the last 100 events, the newest first: logins and failed logins, changes and resets of passwords, keys, users and roles that were made or changed, and who did it. Needs the scope 'audit'. It needs no data: just press Send.", &[], &[]));
        with_caller(&a, Some("audit"), {
            let a = a.clone();
            move |_| {
                let a = a.clone();
                cbind(on_all(lift(move || a.audit_log().into_iter().take(100).map(|(t, w, e)| AuditEvent { event_time: t, event_who: w, event_what: e }).collect::<Vec<_>>())), |ev| moutput(&ev))
            }
        })
    };
    // in the order of use; the console lists the published endpoints in the opposite order, hence the `rev`
    let a = auth.clone();
    let sign_up_e = cdo! {
        [a]
        let PostData(r) = minput::<PostData<Registration>, _>("signUp", help("Sign up: make an account", "Asks for an account. A message with a code is sent to the email; the account is made when you send that code to verifyEmail, so nobody can sign up with an email that is not his. The answer is always the same, so it does not reveal which emails already have an account. A code can be asked once a minute for the same email.", &[("registerEmail", "Your email. The code is sent to it and it will be your user name."), ("registerPassword", "The password you choose: at least 10 characters.")], &[]));
        let open = on_all(lift({ let a = a.clone(); move || a.sign_up_open() }));
        // what is wrong with the data is said; what depends on the accounts that exist is not
        if !open {
            reply(403, "sign-up is closed: ask an administrator for an account")
        } else if !valid_email(&r.register_email) {
            reply(400, "that does not look like an email address")
        } else if r.register_password.chars().count() < MIN_PASSWORD_LENGTH {
            local(tdo! { set_status(400); output(&format!("the password needs at least {MIN_PASSWORD_LENGTH} characters")) })
        } else {
            on_all(lift({ let (a, r) = (a.clone(), r.clone()); move || a.sign_up(&r.register_email, &r.register_password) }))
                .and_then(|_| moutput(&"if the email can be used, a message with a code has been sent to it: use the code in 'Sign up: confirm the email'"))
        }
    };
    let a = auth.clone();
    let verify_email_e = cdo! {
        [a]
        let code = minput::<String, _>("verifyEmail", help("Sign up: confirm the email", "Finishes the sign-up: the account is made and you can log in with the email and the password you chose. A code works once, for 30 minutes.", &[], &["The code of the message that 'Sign up: make an account' sent to your email."]));
        let ok = on_all(lift({ let a = a.clone(); move || a.verify_email(&code) }));
        answer(ok, "account created: now you can log in with 'Log in with email and password'", "invalid or expired code", 400)
    };
    let endpoints = [
        ("Sign in", login_pw_e), ("Sign in", sign_up_e), ("Sign in", verify_email_e), ("Sign in", request_reset_e), ("Sign in", reset_pw_e),
        ("Sign in", login_e), ("Sign in", logout_e),
        ("My account", change_pw_e), ("My account", list_sessions_e), ("My account", close_session_e),
        ("My account", enable_totp_e), ("My account", confirm_totp_e), ("My account", disable_totp_e),
        ("API keys", create_e), ("API keys", list_e), ("API keys", rotate_e), ("API keys", revoke_e),
        ("Administration", create_user_e), ("Administration", set_role_e), ("Administration", list_roles_e), ("Administration", audit_e),
    ];
    endpoints.into_iter().rev().map(|(group, e)| publishn(true, &["General", group], e)).reduce(|x, y| x | y).unwrap()
}

/// The groups of endpoints of `auth_management`, in the order of use: what the HTML console shows first is what a person needs
/// first. Key of the group, title and explanation
const AUTH_GROUPS: [(&str, &str, &str); 4] = [
    ("Sign in", "1. Sign in and recover your password", "Start here. A user logs in with email and password; a program logs in with an API key. If you forgot your password, ask for a code by email and use it to set a new one. If you have no account, sign up: a code is sent to your email to prove that it is yours (when the sign-up is closed, an administrator makes the users: 4. Administration)."),
    ("My account", "2. My account", "For a user who is logged in: change the password, see and close your open sessions (other browsers) and protect the account with a second factor (an authenticator application)."),
    ("API keys", "3. API keys", "Keys for programs. Make one, see them, replace one by a new one without stopping the programs that use it, or revoke it. They need the scope 'keys'."),
    ("Administration", "4. Administration", "Users, roles and the log of events. They need the scopes 'users' and 'audit'."),
];

/// The first endpoint of the HTML console (`/start/S0/u`): the endpoints of `auth_management` by group in order of use, and then
/// the groups of the program that are named (their key is their title)
pub fn auth_start(extra: &[&str]) -> Cloud<()> {
    // `published` ends its branch, so each group goes in an alternative
    let groups = AUTH_GROUPS
        .iter()
        .map(|(k, t, d)| (k.to_string(), t.to_string(), d.to_string()))
        .chain(extra.iter().map(|k| (k.to_string(), k.to_string(), String::new())));
    let groups = groups.map(|(k, t, d)| moutput(&help(&t, &d, &[], &[])).and_then(move |_| published(&k))).reduce(|x, y| x | y).unwrap();
    cdo! {
        [groups]
        minput::<(), _>("start", help("Authentication management", "Users, passwords, API keys and sessions. Each card says what it does and what each field is for.", &[], &[]));
        groups
    }
}

/// The caller is known and has the scope; if not, the response says so (a stopped branch would leave the browser waiting)
/// The answer of an operation that can fail: the message of success, or the message of the failure with its HTTP status
fn answer(ok: bool, good: &'static str, bad: &'static str, status: u16) -> Cloud<()> {
    if ok { moutput(&good) } else { reply(status, bad) }
}

/// Answers a message with an HTTP status (`set_status` before the first byte of the response)
fn reply(status: u16, msg: &'static str) -> Cloud<()> {
    local(tdo! { set_status(status); output(&msg) })
}

fn with_caller(auth: &Auth, scope: Option<&str>, k: impl Fn(Principal) -> Cloud<()> + Send + Sync + 'static) -> Cloud<()> {
    let (a, scope) = (auth.clone(), scope.map(String::from));
    let caller = or(
        authenticate(&a).and_then(move |p| {
            if scope.as_deref().map_or(true, |s| p.can(s)) {
                lift(move || Some(p.clone()))
            } else {
                empty()
            }
        }),
        lift(|| None),
    );
    cbind(on_all(caller), move |mp: Option<Principal>| match mp {
        Some(p) => k(p),
        None => reply(401, "unauthorized"),
    })
}

fn create_key_for(auth: &Auth, n: NewKey, p: Principal) -> Cloud<()> {
    let scopes: Vec<String> = n.with_scopes.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).map(String::from).collect();
    if (n.for_owner == p.owner || p.can("*")) && scopes.iter().all(|s| p.can(s)) {
        let a = auth.clone();
        let key = on_all(lift(move || {
            let sc: Vec<&str> = scopes.iter().map(|s| s.as_str()).collect();
            let key = a.create_key(&n.for_owner, &sc, if n.hours == 0 { None } else { Some(Duration::from_secs(n.hours * 3600)) });
            a.audit_event(&p.owner, &format!("key created for {}", n.for_owner));
            key
        }));
        cbind(key, |k| moutput(&k))
    } else {
        reply(403, "denied")
    }
}
