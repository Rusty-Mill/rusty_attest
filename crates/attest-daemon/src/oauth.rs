//! OAuth sign-in for the HTTP front end (D90 to D94), on `rusty_oauth_server`.
//!
//! The consent page asks for an existing token-file secret; the grant's
//! subject is that line's writer, so an OAuth caller writes as exactly the
//! writer a static bearer would (D91). The library has no throttle or
//! registration cap, so both live here.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use attest::adapter::wire;
use rusty_http::StatusCode;
use rusty_oauth_server::{
    now_unix, serve, validate_issuer, Branding, Endpoints, Provider, StateStore, Subject, Verify,
};
use rusty_serve::{Request, Response};

/// The grants file inside the data directory (D92).
pub const STATE_FILE: &str = "oauth.json";
/// Registered clients kept at once (D93).
pub const MAX_CLIENTS: usize = 50;
/// Wrong consent secrets allowed per [`WINDOW`], across all callers (D91).
pub const MAX_FAILURES: usize = 10;
/// The consent throttle's window.
pub const WINDOW: Duration = Duration::from_secs(60);

const BRANDING: Branding = Branding {
    resource_name: "attest",
    resource_description: "your Attest store",
    token_label: "Your Attest API token",
};

/// How OAuth is switched on: the public origin and where grants are kept.
#[derive(Debug, Clone)]
pub struct OAuthOptions {
    /// Public origin, e.g. `https://attest.baileyfam.us` (D93).
    pub issuer: String,
    /// The grants file.
    pub state: PathBuf,
}

/// Recent wrong consent secrets, newest last.
struct Throttle(Mutex<VecDeque<Instant>>);

impl Throttle {
    fn new() -> Throttle {
        Throttle(Mutex::new(VecDeque::new()))
    }

    fn recent(&self, now: Instant) -> std::sync::MutexGuard<'_, VecDeque<Instant>> {
        let mut failures = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while failures
            .front()
            .is_some_and(|t| now.duration_since(*t) >= WINDOW)
        {
            failures.pop_front();
        }
        failures
    }

    fn blocked(&self) -> bool {
        self.recent(Instant::now()).len() >= MAX_FAILURES
    }

    fn fail(&self) {
        let now = Instant::now();
        self.recent(now).push_back(now);
    }
}

/// The OAuth endpoints, their throttle, and the token file they check.
pub struct OAuth {
    endpoints: Endpoints,
    throttle: Arc<Throttle>,
    /// Held across a limit check and the request it admits, so concurrent
    /// requests cannot all pass the check before any of them counts.
    admit: Mutex<()>,
    tokens: PathBuf,
}

impl OAuth {
    /// Opens the grants file for `options.issuer` and builds the endpoints.
    ///
    /// # Errors
    /// If the issuer is not an https origin, or the file belongs to another
    /// issuer, does not parse, or cannot be created.
    pub fn open(options: &OAuthOptions, tokens: &Path) -> io::Result<OAuth> {
        let issuer = validate_issuer(&options.issuer)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?;
        let store = StateStore::bound(&options.state, issuer.as_str())?;
        let throttle = Arc::new(Throttle::new());
        let provider = Provider::new(verifier(tokens.to_path_buf(), throttle.clone()), store);
        Ok(OAuth {
            endpoints: Endpoints::new(Arc::new(provider), issuer, BRANDING),
            throttle,
            admit: Mutex::new(()),
            tokens: tokens.to_path_buf(),
        })
    }

    /// Whether `path` is an OAuth path.
    pub fn is_oauth_path(path: &str) -> bool {
        Endpoints::is_oauth_path(path)
    }

    /// The answer to an OAuth request, after the throttle and the
    /// registration cap, each checked and applied under one lock. `None` when the path is not an OAuth path.
    pub fn handle(&self, request: &Request<'_>) -> Option<Response> {
        let path = request.target.split('?').next().unwrap_or_default();
        let post = *request.method == rusty_http::Method::Post;
        let limited = post && (path == rusty_oauth_server::CONSENT_PATH || path == "/register");
        // Only these two POSTs are serialized; the rest of OAuth runs freely.
        let _admitted = limited.then(|| self.admit.lock().unwrap_or_else(PoisonError::into_inner));
        if post && path == rusty_oauth_server::CONSENT_PATH && self.throttle.blocked() {
            return Some(refusal("too_many_attempts", "try again in a minute"));
        }
        if post && path == "/register" && self.clients() >= MAX_CLIENTS {
            return Some(refusal("too_many_clients", "registration is full"));
        }
        serve::handle(&self.endpoints, request)
    }

    /// The `401` for `/mcp`, pointing a client at the OAuth metadata (D93).
    pub fn unauthorized(&self) -> Response {
        serve::unauthorized(&self.endpoints)
    }

    /// The writer behind a live OAuth access token, if that writer still has
    /// a line in the token file (D92). The file is read now, so deleting the
    /// writer's last line cuts every grant of theirs at the next request.
    pub fn writer_of(&self, secret: &str) -> Option<String> {
        let subject = self.endpoints.provider().subject_of(secret, now_unix())?;
        let text = std::fs::read_to_string(&self.tokens).ok()?;
        let tokens = wire::parse_tokens(&text).ok()?;
        let writer = subject.as_str();
        tokens
            .iter()
            .any(|t| t.writer == writer)
            .then(|| writer.to_owned())
    }

    fn clients(&self) -> usize {
        self.endpoints.provider().store().list_clients().len()
    }
}

/// Accepts a pasted secret that is on a token-file line, as that line's
/// writer; a wrong one counts against the throttle (D91). The file is read
/// fresh, and the comparison is constant-time over every line (D87).
fn verifier(tokens: PathBuf, throttle: Arc<Throttle>) -> Verify {
    Box::new(move |pasted: &str| {
        let found = std::fs::read_to_string(&tokens)
            .ok()
            .and_then(|text| wire::parse_tokens(&text).ok())
            .and_then(|list| wire::find_by_secret(&list, pasted.trim()).cloned());
        if found.is_none() {
            throttle.fail();
        }
        found.map(|t| Subject::new(t.writer))
    })
}

fn refusal(error: &str, description: &str) -> Response {
    let body = format!(r#"{{"error":"{error}","error_description":"{description}"}}"#);
    let reply = Response::json(StatusCode::TOO_MANY_REQUESTS, body.into_bytes());
    reply
        .with_header("Retry-After", "60")
        .unwrap_or_else(|_| Response::internal_error())
}
