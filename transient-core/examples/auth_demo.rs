//! The management of API keys, users and passwords from the HTML console, and two endpoints that need a key (the Haskell example `keyadmin`).
//!
//! ```text
//! cargo run --features tls --example auth_demo -- -p start/127.0.0.1/8110
//! ```
//!
//! Run it in a directory with `static/` (the console). The first time, an administrator key is printed. In the console
//! (`http://127.0.0.1:8110`): `login` with it, then the users, passwords, keys... `whoami` answers to any valid key or session, `reports` only to the scope `read`.
use transient_core::*;

fn endpoint(auth: &Auth, ident: &'static str, scope: Option<&'static str>) -> Cloud<()> {
    let a = auth.clone();
    let caller = or(
        tdo! { let p = authenticate(&a); lift(move || Some(p.clone())) },
        lift(|| None),
    );
    cdo! {
        minput::<PostData<String>, _>(ident, if scope.is_some() { help_auth(Some("read"), "Reports (example)", "Example endpoint that only works with the scope 'read': try it with a key with and without that scope. It needs no data: just press Send.", &[], &[]) } else { help_auth(None, "Who am I", "Example endpoint. Answers with the owner and the scopes of the key or session that calls it. It needs no data: just press Send.", &[], &[]) });
        let who = on_all(caller.clone());
        match who {
            Some(p) if scope.map_or(true, |s| p.can(s)) => moutput(&format!("{ident}: owner {}, scopes {:?}", p.owner, p.scopes)),
            Some(_) => local(tdo! { set_status(403); output(&"forbidden") }),
            None => local(tdo! { set_status(401); output(&"unauthorized") }),
        }
    }
}

/// The mail: through the SMTP server of the environment if there is one (build with `--features smtp`), or else written to the
/// console of the server
///
/// ```text
/// SMTP_HOST=smtp.gmail.com SMTP_PORT=587 SMTP_USER=you@gmail.com SMTP_PASSWORD=<app password> SMTP_FROM=you@gmail.com \
///     cargo run --features smtp --example auth_demo -- -p start/127.0.0.1/8110
/// ```
fn mailer() -> Mailer {
    #[cfg(feature = "smtp")]
    {
        let var = |name: &str| std::env::var(name).ok();
        if let (Some(host), Some(from)) = (var("SMTP_HOST"), var("SMTP_FROM")) {
            let port = var("SMTP_PORT").and_then(|p| p.parse().ok()).unwrap_or(587);
            println!("mail through the SMTP server {host}:{port}");
            return match (var("SMTP_USER"), var("SMTP_PASSWORD")) {
                (Some(user), Some(password)) => smtp_mailer(&host, port, &user, &password, &from),
                _ => smtp_mailer_plain(&host, port, &from), // a local server for tests, without user or encryption
            };
        }
    }
    println!("mail written to this console (no SMTP_HOST)");
    console_mailer()
}

/// Prints `READY` when all the endpoints are registered and waiting
fn ready(program: Cloud<()>) -> Cloud<()> {
    cdo! {
        [program]
        on_all(abduce());
        on_all(on_wait_threads(|_| lift(|| println!("READY"))));
        program
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let auth = Auth::open("auth_demo.json");
    if auth.is_empty() {
        println!("ADMIN API KEY (shown only now, keep it): {}", auth.create_key("admin", &["*"], None));
    }
    auth.set_mailer(mailer());
    auth.set_sign_up(&["read"]); // anybody can sign up, proving his email; the new users can read
    // the reset and sign-up codes are written to this console, to try it without a mail server
    let app = auth_start(&["Examples"]) | auth_management(&auth) | publish(true, "Examples", endpoint(&auth, "reports", Some("read"))) | publish(true, "Examples", endpoint(&auth, "whoami", None));
    let _: Result<(), String> = keep_args(&args[1..], init_node(ready(app)));
}
