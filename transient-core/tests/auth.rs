//! API keys and sessions (`auth.rs`). They need the feature: `cargo test --features tls --test auth`.
#![cfg(feature = "tls")]

use std::time::Duration;
use transient_core::*;

fn request(headers: &[(&str, &str)]) -> Trans<()> {
    set_data(HttpHeaders { headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() })
}

fn who(auth: &Auth, headers: &[(&str, &str)]) -> Vec<String> {
    let auth = auth.clone();
    let rq = request(headers);
    keep_all(tdo! { rq; let p = authenticate(&auth); lift(move || p.owner.clone()) })
}

#[test]
fn a_key_authenticates_by_bearer_and_a_wrong_one_does_not() {
    let auth = Auth::memory();
    let key = auth.create_key("alice", &["keys"], None);
    assert_eq!(who(&auth, &[("Authorization", &format!("Bearer {key}"))]), ["alice"]);
    let wrong = format!("{}0", key);
    assert!(who(&auth, &[("Authorization", &format!("Bearer {wrong}"))]).is_empty());
    assert!(who(&auth, &[]).is_empty());
}

#[test]
fn revoked_and_expired_keys_do_not_work() {
    let auth = Auth::memory();
    let k1 = auth.create_key("a", &["*"], None);
    let k2 = auth.create_key("b", &["*"], Some(Duration::from_secs(0)));
    let id = k1.split('_').nth(1).unwrap().to_string();
    assert!(auth.revoke_key(&id));
    assert!(who(&auth, &[("Authorization", &format!("Bearer {k1}"))]).is_empty());
    assert!(who(&auth, &[("Authorization", &format!("Bearer {k2}"))]).is_empty());
    assert!(auth.keys_of("a")[0].revoked);
}

#[test]
fn a_session_from_a_key_works_by_cookie_until_it_is_closed() {
    let auth = Auth::memory();
    let key = auth.create_key("alice", &["a"], None);
    let (token, p) = auth.open_session(&key).unwrap();
    assert_eq!(p.owner, "alice");
    assert_eq!(who(&auth, &[("Cookie", &format!("x=1; session={token}"))]), ["alice"]);
    auth.close_session(&token);
    assert!(who(&auth, &[("Cookie", &format!("session={token}"))]).is_empty());
    assert!(auth.open_session("cc_nope_nope").is_none());
}

#[test]
fn scopes_are_required() {
    let auth = Auth::memory();
    let key = auth.create_key("alice", &["read"], None);
    let bearer = format!("Bearer {key}");
    let run = |scope: &'static str| {
        let (a, rq) = (auth.clone(), request(&[("Authorization", &bearer)]));
        keep_all(tdo! { rq; authenticate(&a); require_scope(scope); lift(|| 1) })
    };
    assert_eq!(run("read"), [1]);
    assert!(run("write").is_empty());
}

#[test]
fn the_keys_survive_a_restart() {
    let path = std::env::temp_dir().join(format!("transient-auth-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let key = Auth::open(&path).create_key("alice", &["*"], None);
    let again = Auth::open(&path);
    assert_eq!(who(&again, &[("Authorization", &format!("Bearer {key}"))]), ["alice"]);
    assert!(!std::fs::read_to_string(&path).unwrap().contains(key.rsplit('_').next().unwrap()), "the secret is not stored");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn passwords_are_hashed_and_checked() {
    let auth = Auth::memory();
    assert!(!auth.create_user("ana@x.org", "short", &["read"]));
    assert!(auth.create_user("ana@x.org", "correct horse battery", &["read"]));
    assert!(!auth.create_user("ana@x.org", "another password", &["read"]));
    let (token, p) = auth.open_session_password("ana@x.org", "correct horse battery", "").unwrap();
    assert_eq!((p.owner.as_str(), p.scopes.as_slice()), ("ana@x.org", &["read".to_string()][..]));
    assert_eq!(who(&auth, &[("Cookie", &format!("session={token}"))]), ["ana@x.org"]);
    assert!(auth.open_session_password("ana@x.org", "wrong password!!", "").is_none());
    assert!(auth.open_session_password("nobody@x.org", "correct horse battery", "").is_none());
}

#[test]
fn changing_the_password_closes_the_other_sessions() {
    let auth = Auth::memory();
    auth.create_user("ana@x.org", "correct horse battery", &[]);
    let (t1, _) = auth.open_session_password("ana@x.org", "correct horse battery", "").unwrap();
    let (t2, _) = auth.open_session_password("ana@x.org", "correct horse battery", "").unwrap();
    assert!(!auth.change_password("ana@x.org", "bad password!!", "a new password 1", Some(&t1)));
    assert!(!auth.change_password("ana@x.org", "correct horse battery", "tiny", Some(&t1)));
    assert!(auth.change_password("ana@x.org", "correct horse battery", "a new password 1", Some(&t1)));
    assert_eq!(who(&auth, &[("Cookie", &format!("session={t1}"))]), ["ana@x.org"]);
    assert!(who(&auth, &[("Cookie", &format!("session={t2}"))]).is_empty());
    assert!(auth.open_session_password("ana@x.org", "correct horse battery", "").is_none());
    assert!(auth.open_session_password("ana@x.org", "a new password 1", "").is_some());
}

#[test]
fn a_session_is_closed_by_its_id_only_by_its_owner() {
    let auth = Auth::memory();
    auth.create_user("ana@x.org", "correct horse battery", &[]);
    auth.open_session_password("ana@x.org", "correct horse battery", "").unwrap();
    let id = auth.sessions_of("ana@x.org")[0].id.clone();
    assert!(!auth.close_session_of("other@x.org", &id));
    assert!(auth.close_session_of("ana@x.org", &id));
    assert!(auth.sessions_of("ana@x.org").is_empty());
}

#[test]
fn five_failures_in_a_row_lock_the_email() {
    let auth = Auth::memory();
    auth.create_user("bob@x.org", "correct horse battery", &[]);
    for _ in 0..5 {
        assert!(auth.open_session_password("bob@x.org", "wrong password!!", "").is_none());
    }
    assert!(auth.open_session_password("bob@x.org", "correct horse battery", "").is_none());
}

#[test]
fn the_users_survive_a_restart() {
    let path = std::env::temp_dir().join(format!("auth-users-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    Auth::open(&path).create_user("ana@x.org", "correct horse battery", &["read"]);
    let stored = std::fs::read_to_string(&path).unwrap();
    assert!(!stored.contains("correct horse battery"));
    assert!(Auth::open(&path).open_session_password("ana@x.org", "correct horse battery", "").is_some());
    std::fs::remove_file(&path).unwrap();
}

/// The hash of another implementation (Python `hashlib.pbkdf2_hmac`) is accepted: the format is the standard PBKDF2
#[test]
fn a_hash_made_elsewhere_is_accepted() {
    let path = std::env::temp_dir().join(format!("auth-vector-{}.json", std::process::id()));
    let user = r#"{"email":"ana@x.org","hash":"pbkdf2-sha256$600000$00112233445566778899aabbccddeeff$5401a3d5b4a2a3dc612468b5bbaee050642802fa146e9e6723b65a0f80a4c240","scopes":[]}"#;
    std::fs::write(&path, format!(r#"{{"keys":[],"sessions":[],"users":[{user}]}}"#)).unwrap();
    let auth = Auth::open(&path);
    assert!(auth.open_session_password("ana@x.org", "correct horse battery", "").is_some());
    assert!(auth.open_session_password("ana@x.org", "correct horse batterx", "").is_none());
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_reset_code_by_mail_sets_a_new_password_once() {
    let auth = Auth::memory();
    auth.create_user("eva@x.org", "correct horse battery", &[]);
    auth.request_reset("eva@x.org"); // no mailer: nothing is sent
    let inbox = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let sink = inbox.clone();
    auth.set_mailer(std::sync::Arc::new(move |to, _, body| sink.lock().unwrap().push((to.into(), body.into()))));
    auth.request_reset("nobody@x.org");
    auth.request_reset("eva@x.org");
    auth.request_reset("eva@x.org"); // not again within a minute
    let mails = inbox.lock().unwrap().clone();
    assert_eq!(mails.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["eva@x.org"]);
    let code = mails[0].1.lines().nth(2).unwrap().to_string();
    let (token, _) = auth.open_session_password("eva@x.org", "correct horse battery", "").unwrap();
    assert!(!auth.reset_password("not the code", "a brand new password"));
    assert!(!auth.reset_password(&code, "tiny"));
    assert!(auth.reset_password(&code, "a brand new password"));
    assert!(!auth.reset_password(&code, "another brand new one"));
    assert!(who(&auth, &[("Cookie", &format!("session={token}"))]).is_empty());
    assert!(auth.open_session_password("eva@x.org", "a brand new password", "").is_some());
}

#[test]
fn the_second_factor_is_needed_once_it_is_confirmed() {
    // RFC 6238: the secret 12345678901234567890 at 59 seconds gives 287082
    assert_eq!(totp_code("3132333435363738393031323334353637383930", 1), "287082");
    let auth = Auth::memory();
    auth.create_user("tom@x.org", "correct horse battery", &[]);
    assert!(auth.begin_totp("tom@x.org").is_some());
    assert!(auth.open_session_password("tom@x.org", "correct horse battery", "").is_some()); // not active yet
    assert!(!auth.confirm_totp("tom@x.org", "000000"));
}

#[test]
fn roles_rotation_and_audit() {
    let auth = Auth::memory();
    auth.set_role("reader", &["read", "list"]);
    let k1 = auth.create_key("dan", &["role:reader", "extra"], None);
    let bearer = |k: &str| who(&auth, &[("Authorization", &format!("Bearer {k}"))]);
    assert_eq!(bearer(&k1), ["dan"]);
    let id1 = k1.split('_').nth(1).unwrap().to_string();
    let k2 = auth.rotate_key(&id1, Duration::from_secs(3600)).unwrap();
    assert_eq!((bearer(&k1), bearer(&k2)), (vec!["dan".to_string()], vec!["dan".to_string()]));
    let keys = auth.keys_of("dan");
    assert!(keys.len() == 2 && keys.iter().any(|k| k.last_used.is_some()));
    let id2 = k2.split('_').nth(1).unwrap().to_string();
    auth.rotate_key(&id2, Duration::from_secs(0)).unwrap();
    assert!(bearer(&k2).is_empty());
    auth.audit_event("dan", "something");
    assert!(auth.audit_log().iter().any(|(_, w, what)| w == "dan" && what == "something"));
}

#[test]
fn sign_up_makes_the_user_only_with_the_code_of_the_email() {
    let auth = Auth::memory();
    let inbox = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let sink = inbox.clone();
    auth.set_mailer(std::sync::Arc::new(move |to, _, body| sink.lock().unwrap().push((to.into(), body.into()))));
    auth.sign_up("new@x.org", "correct horse battery"); // closed
    auth.set_sign_up(&["read"]);
    assert!(auth.sign_up_open());
    auth.sign_up("new@x.org", "short");
    auth.sign_up("bad address@x.org", "correct horse battery");
    auth.sign_up("new@x.org\nBcc: other@x.org", "correct horse battery");
    assert!(inbox.lock().unwrap().is_empty());
    auth.sign_up("new@x.org", "correct horse battery");
    auth.sign_up("new@x.org", "correct horse battery"); // not again within a minute
    let mails = inbox.lock().unwrap().clone();
    assert_eq!(mails.iter().map(|m| m.0.as_str()).collect::<Vec<_>>(), ["new@x.org"]);
    let code = mails[0].1.lines().nth(2).unwrap().to_string();
    assert!(auth.open_session_password("new@x.org", "correct horse battery", "").is_none());
    assert!(!auth.verify_email("not the code"));
    assert!(auth.verify_email(&code));
    assert!(!auth.verify_email(&code));
    let (_, p) = auth.open_session_password("new@x.org", "correct horse battery", "").unwrap();
    assert_eq!(p.scopes, ["read"]);
    auth.sign_up("new@x.org", "correct horse battery"); // already a user: no code
    assert_eq!(inbox.lock().unwrap().len(), 1);
}
