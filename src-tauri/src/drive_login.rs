//! Google desktop OAuth loopback flow (PKCE S256) for Drive appDataFolder. Tokens stay in memory only.
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::{rngs::OsRng, RngCore};
use serde::Deserialize;
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;
use url::Url;
use zeroize::{Zeroize, Zeroizing};

use crate::{
    cloud_sync::client,
    core::{AppError, Result},
};

pub(crate) const SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
const AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const CALLBACK_PATH: &str = "/oauth2/callback";
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(180);
const CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REQUEST_BYTES: usize = 8 * 1024;
const MAX_TOKEN_BYTES: usize = 16 * 1024;
const MAX_SECRET_BYTES: usize = 4096;
const MAX_CONNECTIONS: usize = 32;
const REFRESH_SKEW_SECS: u64 = 60;
const MIN_TOKEN_LIFETIME_SECS: i64 = 60;
const MAX_TOKEN_LIFETIME_SECS: i64 = 86_400;
const DONE_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Paste3000</title><p>Return to Paste3000 to check the Google Drive connection. You can close this window.</p>";
const DENIED_PAGE: &str = "<!doctype html><meta charset=utf-8><title>Paste3000</title><p>Authorization was not completed. You can close this window.</p>";

fn failure(message: &'static str) -> AppError {
    AppError::Other(anyhow::anyhow!(message))
}

fn token_charset_ok(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SECRET_BYTES
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b))
}

fn random_token<const N: usize>() -> Result<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0u8; N]);
    OsRng
        .try_fill_bytes(&mut bytes[..])
        .map_err(|_| failure("Could not generate Google authorization secrets"))?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(&bytes[..])))
}

fn pkce_challenge(verifier: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
    let bytes: &[u8] = digest.as_ref();
    URL_SAFE_NO_PAD.encode(bytes)
}

fn credentials_valid(client_id: &str, client_secret: &str) -> bool {
    let valid = |value: &str| {
        value.len() <= 256
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
    };
    !client_id.is_empty() && valid(client_id) && (client_secret.is_empty() || valid(client_secret))
}

fn authorize_url(client_id: &str, redirect_uri: &str, state: &str, challenge: &str) -> Result<Url> {
    let mut url =
        Url::parse(AUTH_ENDPOINT).map_err(|_| failure("Invalid Google authorization endpoint"))?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", SCOPE)
        .append_pair("state", state)
        .append_pair("code_challenge", challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent");
    Ok(url)
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

enum Callback {
    Code(Zeroizing<String>),
    Ignore,
    Denied(&'static str),
}

fn parse_callback_request(request: &[u8], expected_host: &str, expected_state: &str) -> Callback {
    if request.len() > MAX_REQUEST_BYTES || request.contains(&0) {
        return Callback::Denied("Google authorization callback was too large");
    }
    let Ok(text) = std::str::from_utf8(request) else {
        return Callback::Denied("Google authorization callback was malformed");
    };
    let mut lines = text.split("\r\n");
    let Some(line) = lines.next() else {
        return Callback::Denied("Google authorization callback was malformed");
    };
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Callback::Denied("Google authorization callback was malformed");
    };
    if !version.starts_with("HTTP/1.") {
        return Callback::Denied("Google authorization callback was malformed");
    }
    if method != "GET" {
        return Callback::Ignore;
    }
    if target != CALLBACK_PATH && !target.starts_with(&format!("{CALLBACK_PATH}?")) {
        return Callback::Ignore;
    }
    let mut host = None;
    for header in lines {
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else {
            return Callback::Denied("Google authorization callback was malformed");
        };
        if name.eq_ignore_ascii_case("host") {
            if host.is_some() {
                return Callback::Denied("Google authorization callback host was rejected");
            }
            host = Some(value.trim());
        }
    }
    if host != Some(expected_host) {
        return Callback::Denied("Google authorization callback host was rejected");
    }
    let Some((_, query)) = target.split_once('?') else {
        return Callback::Denied("Google authorization response was incomplete");
    };
    let (mut state, mut code, mut error) = (None, None, false);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "state" => {
                if state.is_some() {
                    return Callback::Denied("Google authorization state did not match");
                }
                state = Some(value);
            }
            "code" => {
                if code.is_some() {
                    return Callback::Denied("Google authorization response was incomplete");
                }
                code = Some(value);
            }
            "error" => error = true,
            _ => {}
        }
    }
    let Some(state) = state else {
        return Callback::Denied("Google authorization state did not match");
    };
    if !constant_time_eq(state.as_bytes(), expected_state.as_bytes()) {
        return Callback::Denied("Google authorization state did not match");
    }
    if error {
        return Callback::Denied("Google authorization was declined or failed");
    }
    let Some(code) = code else {
        return Callback::Denied("Google authorization response was incomplete");
    };
    if code.len() > 2048 || !token_charset_ok(&code) {
        return Callback::Denied("Google authorization response was incomplete");
    }
    Callback::Code(Zeroizing::new(code.into_owned()))
}

struct TokenGrant {
    access_token: Zeroizing<String>,
    expires_in: u64,
    refresh_token: Option<Zeroizing<String>>,
}

#[derive(Deserialize)]
struct TokenJson {
    access_token: Option<String>,
    expires_in: Option<i64>,
    token_type: Option<String>,
    scope: Option<String>,
    refresh_token: Option<String>,
}

fn scope_ok(scope: &str) -> bool {
    let mut seen = false;
    for item in scope.split_ascii_whitespace() {
        if item != SCOPE {
            return false;
        }
        seen = true;
    }
    seen
}

fn parse_token_grant(bytes: &[u8], initial: bool) -> Result<TokenGrant> {
    if bytes.len() > MAX_TOKEN_BYTES {
        return Err(failure("Google sign-in returned an unexpected response"));
    }
    let raw: TokenJson = serde_json::from_slice(bytes)
        .map_err(|_| failure("Google sign-in returned an unexpected response"))?;
    let access_token = raw
        .access_token
        .filter(|token| token_charset_ok(token))
        .map(Zeroizing::new)
        .ok_or_else(|| failure("Google sign-in returned an invalid access token"))?;
    if !raw
        .token_type
        .as_deref()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("Bearer"))
    {
        return Err(failure("Google sign-in returned an unsupported token type"));
    }
    let expires_in = raw
        .expires_in
        .filter(|&secs| (MIN_TOKEN_LIFETIME_SECS..=MAX_TOKEN_LIFETIME_SECS).contains(&secs))
        .map(|secs| secs as u64)
        .ok_or_else(|| failure("Google sign-in returned an invalid token lifetime"))?;
    match raw.scope.as_deref() {
        Some(scope) if scope_ok(scope) => {}
        None if !initial => {}
        _ => {
            return Err(failure(
                "Google sign-in did not grant only the Drive app data scope",
            ))
        }
    }
    let refresh_token = match raw.refresh_token {
        Some(token) if token_charset_ok(&token) => Some(Zeroizing::new(token)),
        Some(_) => return Err(failure("Google sign-in returned an invalid refresh token")),
        None if initial => return Err(failure("Google sign-in did not grant offline access")),
        None => None,
    };
    Ok(TokenGrant {
        access_token,
        expires_in,
        refresh_token,
    })
}

fn token_error(bytes: &[u8]) -> &'static str {
    #[derive(Deserialize)]
    struct ProviderError {
        error: Option<String>,
    }
    let code = serde_json::from_slice::<ProviderError>(bytes)
        .ok()
        .and_then(|body| body.error);
    if code.as_deref() == Some("invalid_grant") {
        "Google Drive sign-in expired; disconnect and sign in again"
    } else {
        "Google sign-in request was not accepted"
    }
}

async fn request_tokens(pairs: &[(&str, &str)], initial: bool) -> Result<TokenGrant> {
    let body = {
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        form.extend_pairs(pairs);
        Zeroizing::new(form.finish())
    };
    let mut response = client()?
        .post(TOKEN_ENDPOINT)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .body(body.as_str().to_owned())
        .send()
        .await
        .map_err(|_| failure("Could not contact Google sign-in"))?;
    if response
        .content_length()
        .is_some_and(|len| len > MAX_TOKEN_BYTES as u64)
    {
        return Err(failure("Google sign-in returned an unexpected response"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| failure("Could not read Google sign-in response"))?
    {
        if bytes.len() + chunk.len() > MAX_TOKEN_BYTES {
            return Err(failure("Google sign-in returned an unexpected response"));
        }
        bytes.extend_from_slice(&chunk);
    }
    let bytes = Zeroizing::new(bytes);
    if response.status() != reqwest::StatusCode::OK {
        return Err(failure(token_error(&bytes)));
    }
    parse_token_grant(&bytes, initial)
}

fn read_request(stream: &mut TcpStream, deadline: Instant) -> Option<Vec<u8>> {
    let mut request = Vec::with_capacity(1024);
    let mut chunk = [0u8; 512];
    loop {
        if Instant::now() >= deadline {
            return None;
        }
        match stream.read(&mut chunk) {
            Ok(0) => return None,
            Ok(read) => {
                if request.len() + read > MAX_REQUEST_BYTES {
                    return None;
                }
                request.extend_from_slice(&chunk[..read]);
                if request.windows(4).any(|window| window == b"\r\n\r\n") {
                    return Some(request);
                }
            }
            Err(_) => return None,
        }
    }
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn serve_callback(
    cancelled: std::sync::mpsc::Receiver<()>,
    listener: TcpListener,
    expected_host: &str,
    expected_state: &str,
    deadline: Instant,
) -> Result<Zeroizing<String>> {
    listener
        .set_nonblocking(true)
        .map_err(|_| failure("Could not initialize the Google callback"))?;
    let mut handled = 0;
    while handled < MAX_CONNECTIONS && Instant::now() < deadline {
        if !matches!(
            cancelled.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ) {
            return Err(failure("Google sign-in cancelled"));
        }
        let (mut stream, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            Err(_) => return Err(failure("Could not receive Google authorization callback")),
        };
        handled += 1;
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(CONNECTION_TIMEOUT));
        let _ = stream.set_write_timeout(Some(CONNECTION_TIMEOUT));
        let Some(request) = read_request(&mut stream, deadline) else {
            respond(&mut stream, "400 Bad Request", DENIED_PAGE);
            continue;
        };
        match parse_callback_request(&request, expected_host, expected_state) {
            Callback::Code(code) => {
                respond(&mut stream, "200 OK", DONE_PAGE);
                return Ok(code);
            }
            Callback::Ignore => respond(&mut stream, "404 Not Found", DENIED_PAGE),
            Callback::Denied(message) => {
                respond(&mut stream, "400 Bad Request", DENIED_PAGE);
                return Err(failure(message));
            }
        }
    }
    Err(failure(if handled >= MAX_CONNECTIONS {
        "Too many requests reached the Google authorization listener"
    } else {
        "Google authorization timed out"
    }))
}

pub(crate) struct DriveSession {
    client_id: String,
    client_secret: Zeroizing<String>,
    refresh_token: Zeroizing<String>,
    access_token: Zeroizing<String>,
    expires_at: Instant,
}

impl Drop for DriveSession {
    fn drop(&mut self) {
        self.client_secret.zeroize();
        self.refresh_token.zeroize();
        self.access_token.zeroize();
    }
}

impl DriveSession {
    pub(crate) async fn authorize(
        app: &AppHandle,
        client_id: String,
        client_secret: String,
    ) -> Result<Self> {
        if !credentials_valid(&client_id, &client_secret) {
            return Err(failure("Google Drive client credentials are invalid"));
        }
        let client_secret = Zeroizing::new(client_secret);
        let state = random_token::<32>()?;
        let verifier = random_token::<64>()?;
        let listener = tokio::task::spawn_blocking(|| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .await
            .map_err(|_| failure("Could not start Google authorization listener"))?
            .map_err(|_| failure("Could not start Google authorization listener"))?;
        let port = listener
            .local_addr()
            .map_err(|_| failure("Could not start Google authorization listener"))?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
        let host = format!("127.0.0.1:{port}");
        let url = authorize_url(
            &client_id,
            &redirect_uri,
            &state,
            &pkce_challenge(&verifier),
        )?;
        app.opener()
            .open_url(url.as_str(), None::<&str>)
            .map_err(|_| failure("Could not open the system browser for Google authorization"))?;
        let deadline = Instant::now() + CALLBACK_TIMEOUT;
        // Dropping the authorization future closes the sender even during browser consent.
        let (_lifetime, cancelled) = std::sync::mpsc::channel();
        let code = tokio::task::spawn_blocking(move || {
            serve_callback(cancelled, listener, &host, state.as_str(), deadline)
        })
        .await
        .map_err(|_| failure("Could not receive Google authorization callback"))??;
        let grant = {
            let mut pairs = vec![
                ("grant_type", "authorization_code"),
                ("code", code.as_str()),
                ("client_id", client_id.as_str()),
                ("redirect_uri", redirect_uri.as_str()),
                ("code_verifier", verifier.as_str()),
            ];
            if !client_secret.is_empty() {
                pairs.push(("client_secret", client_secret.as_str()));
            }
            request_tokens(&pairs, true).await?
        };
        let refresh_token = grant
            .refresh_token
            .ok_or_else(|| failure("Google sign-in did not grant offline access"))?;
        Ok(Self {
            client_id,
            client_secret,
            refresh_token,
            access_token: grant.access_token,
            expires_at: Self::expiry(Instant::now(), grant.expires_in),
        })
    }

    pub(crate) async fn access_token(&mut self) -> Result<Zeroizing<String>> {
        let now = Instant::now();
        if self.needs_refresh(now) {
            self.refresh(now).await?;
        }
        Ok(self.access_token.clone())
    }

    async fn refresh(&mut self, now: Instant) -> Result<()> {
        let grant = {
            let mut pairs = vec![
                ("grant_type", "refresh_token"),
                ("refresh_token", self.refresh_token.as_str()),
                ("client_id", self.client_id.as_str()),
            ];
            if !self.client_secret.is_empty() {
                pairs.push(("client_secret", self.client_secret.as_str()));
            }
            request_tokens(&pairs, false).await?
        };
        self.apply_refresh(grant, now);
        Ok(())
    }

    fn expiry(now: Instant, expires_in: u64) -> Instant {
        now + Duration::from_secs(expires_in.saturating_sub(REFRESH_SKEW_SECS))
    }

    fn needs_refresh(&self, now: Instant) -> bool {
        now >= self.expires_at || self.access_token.is_empty()
    }

    fn apply_refresh(&mut self, grant: TokenGrant, now: Instant) {
        let refresh_token = match grant.refresh_token {
            Some(token) => token,
            None => self.refresh_token.clone(),
        };
        self.refresh_token.zeroize();
        self.refresh_token = refresh_token;
        self.access_token.zeroize();
        self.access_token = grant.access_token;
        self.expires_at = Self::expiry(now, grant.expires_in);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &str = "127.0.0.1:54321";
    const STATE: &str = "synthetic-state-value";
    const REDIRECT: &str = "http://127.0.0.1:54321/oauth2/callback";

    fn request(line: &str, host: Option<&str>, extra: &str) -> Vec<u8> {
        let mut text = format!("{line}\r\n");
        if let Some(host) = host {
            text.push_str(&format!("Host: {host}\r\n"));
        }
        text.push_str("User-Agent: synthetic\r\n");
        text.push_str(extra);
        text.push_str("\r\n");
        text.into_bytes()
    }

    fn token_json(extra: &str) -> Vec<u8> {
        format!(
            "{{\"access_token\":\"ya29.synthetic-token\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"1//synthetic-refresh\"{extra}}}"
        )
        .into_bytes()
    }

    #[test]
    fn pkce_matches_rfc7636_vector() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_tokens_are_url_safe_and_unique() {
        let first = random_token::<32>().unwrap();
        let second = random_token::<32>().unwrap();
        assert_eq!(first.len(), 43);
        assert_eq!(random_token::<64>().unwrap().len(), 86);
        assert_ne!(first.as_str(), second.as_str());
        assert!(first
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
    }

    #[test]
    fn authorize_url_binds_loopback_pkce_and_appdata_scope() {
        let challenge = pkce_challenge("synthetic-verifier");
        let url = authorize_url(
            "synthetic-client.apps.googleusercontent.com",
            REDIRECT,
            STATE,
            &challenge,
        )
        .unwrap();
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some("accounts.google.com"));
        assert_eq!(url.path(), "/o/oauth2/v2/auth");
        let pairs: Vec<(String, String)> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let mut keys: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
        keys.sort_unstable();
        let mut expected = vec![
            "access_type",
            "client_id",
            "code_challenge",
            "code_challenge_method",
            "prompt",
            "redirect_uri",
            "response_type",
            "scope",
            "state",
        ];
        expected.sort_unstable();
        assert_eq!(keys, expected);
        let value = |key: &str| {
            pairs
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
                .unwrap()
        };
        assert_eq!(value("response_type"), "code");
        assert_eq!(
            value("client_id"),
            "synthetic-client.apps.googleusercontent.com"
        );
        assert_eq!(value("redirect_uri"), REDIRECT);
        assert_eq!(
            value("scope"),
            "https://www.googleapis.com/auth/drive.appdata"
        );
        assert_eq!(value("state"), STATE);
        assert_eq!(value("code_challenge"), challenge);
        assert_eq!(value("code_challenge_method"), "S256");
        assert_eq!(value("access_type"), "offline");
        assert_eq!(value("prompt"), "consent");
        assert!(!url.as_str().contains("client_secret"));
    }

    #[test]
    fn credentials_reject_malformed_values() {
        assert!(credentials_valid(
            "synthetic-client.apps.googleusercontent.com",
            "GOCSPX-synthetic_secret-1"
        ));
        assert!(credentials_valid(
            "synthetic-client.apps.googleusercontent.com",
            ""
        ));
        assert!(!credentials_valid("", "secret"));
        assert!(!credentials_valid("client id", "secret"));
        assert!(!credentials_valid("client\r\nid", "secret"));
        assert!(!credentials_valid("client", "secret\nvalue"));
        assert!(!credentials_valid("client", &"s".repeat(257)));
        assert!(!credentials_valid(&"c".repeat(257), "secret"));
    }

    #[test]
    fn callback_accepts_only_exact_loopback_get_with_matching_state() {
        let valid = request(
            &format!("GET /oauth2/callback?state={STATE}&code=4%2F0AbC_d-1 HTTP/1.1"),
            Some(HOST),
            "",
        );
        match parse_callback_request(&valid, HOST, STATE) {
            Callback::Code(code) => assert_eq!(code.as_str(), "4/0AbC_d-1"),
            _ => panic!("valid callback rejected"),
        }

        let wrong_path = request("GET /favicon.ico HTTP/1.1", Some(HOST), "");
        assert!(matches!(
            parse_callback_request(&wrong_path, HOST, STATE),
            Callback::Ignore
        ));
        let wrong_path = request(
            &format!("GET /other?state={STATE}&code=abc HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&wrong_path, HOST, STATE),
            Callback::Ignore
        ));
        let post = request(
            &format!("POST /oauth2/callback?state={STATE}&code=abc HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&post, HOST, STATE),
            Callback::Ignore
        ));
        let absolute = request(
            &format!("GET http://{HOST}/oauth2/callback?state={STATE}&code=abc HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&absolute, HOST, STATE),
            Callback::Ignore
        ));

        let wrong_host = request(
            &format!("GET /oauth2/callback?state={STATE}&code=abc HTTP/1.1"),
            Some("evil.test:54321"),
            "",
        );
        assert!(matches!(
            parse_callback_request(&wrong_host, HOST, STATE),
            Callback::Denied(_)
        ));
        let other_port = request(
            &format!("GET /oauth2/callback?state={STATE}&code=abc HTTP/1.1"),
            Some("127.0.0.1:54322"),
            "",
        );
        assert!(matches!(
            parse_callback_request(&other_port, HOST, STATE),
            Callback::Denied(_)
        ));
        let no_host = request(
            &format!("GET /oauth2/callback?state={STATE}&code=abc HTTP/1.1"),
            None,
            "",
        );
        assert!(matches!(
            parse_callback_request(&no_host, HOST, STATE),
            Callback::Denied(_)
        ));
        let case_host = request(
            &format!("GET /oauth2/callback?state={STATE}&code=abc HTTP/1.1"),
            None,
            &format!("hOsT: {HOST}\r\n"),
        );
        match parse_callback_request(&case_host, HOST, STATE) {
            Callback::Code(code) => assert_eq!(code.as_str(), "abc"),
            _ => panic!("case-insensitive Host header rejected"),
        }
        let duplicate_host = request(
            &format!("GET /oauth2/callback?state={STATE}&code=abc HTTP/1.1"),
            Some(HOST),
            "Host: evil.test\r\n",
        );
        assert!(matches!(
            parse_callback_request(&duplicate_host, HOST, STATE),
            Callback::Denied(_)
        ));

        let oversized = request(
            &format!("GET /oauth2/callback?state={STATE}&code=abc HTTP/1.1"),
            Some(HOST),
            &"X-Pad: y\r\n".repeat(MAX_REQUEST_BYTES / 9 + 1),
        );
        assert!(matches!(
            parse_callback_request(&oversized, HOST, STATE),
            Callback::Denied(_)
        ));
    }

    #[test]
    fn callback_rejects_state_errors_and_incomplete_responses() {
        let mismatch = request(
            "GET /oauth2/callback?state=other&code=abc HTTP/1.1",
            Some(HOST),
            "",
        );
        match parse_callback_request(&mismatch, HOST, STATE) {
            Callback::Denied(message) => assert!(message.contains("state")),
            _ => panic!("mismatched state accepted"),
        }
        let missing_state = request("GET /oauth2/callback?code=abc HTTP/1.1", Some(HOST), "");
        assert!(matches!(
            parse_callback_request(&missing_state, HOST, STATE),
            Callback::Denied(_)
        ));
        let duplicate_state = request(
            &format!("GET /oauth2/callback?state={STATE}&state={STATE}&code=abc HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&duplicate_state, HOST, STATE),
            Callback::Denied(_)
        ));
        let declined = request(&format!("GET /oauth2/callback?state={STATE}&error=access_denied&error_description=synthetic-detail HTTP/1.1"), Some(HOST), "");
        match parse_callback_request(&declined, HOST, STATE) {
            Callback::Denied(message) => {
                assert!(!message.contains("synthetic-detail") && !message.contains("access_denied"))
            }
            _ => panic!("declined callback accepted"),
        }
        let error_with_code = request(
            &format!("GET /oauth2/callback?state={STATE}&code=abc&error=server_error HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&error_with_code, HOST, STATE),
            Callback::Denied(_)
        ));
        let missing_code = request(
            &format!("GET /oauth2/callback?state={STATE} HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&missing_code, HOST, STATE),
            Callback::Denied(_)
        ));
        let duplicate_code = request(
            &format!("GET /oauth2/callback?state={STATE}&code=a&code=b HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&duplicate_code, HOST, STATE),
            Callback::Denied(_)
        ));
        let bad_code = request(
            &format!("GET /oauth2/callback?state={STATE}&code=a%20b HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&bad_code, HOST, STATE),
            Callback::Denied(_)
        ));
        let empty_code = request(
            &format!("GET /oauth2/callback?state={STATE}&code= HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&empty_code, HOST, STATE),
            Callback::Denied(_)
        ));
        let fragment = request(
            &format!("GET /oauth2/callback?state={STATE}&code=abc#frag HTTP/1.1"),
            Some(HOST),
            "",
        );
        assert!(matches!(
            parse_callback_request(&fragment, HOST, STATE),
            Callback::Denied(_)
        ));
        let malformed = b"not a request\r\n\r\n".to_vec();
        assert!(matches!(
            parse_callback_request(&malformed, HOST, STATE),
            Callback::Denied(_)
        ));
    }

    #[test]
    fn constant_time_equality_matches_bytes() {
        assert!(constant_time_eq(b"synthetic", b"synthetic"));
        assert!(!constant_time_eq(b"synthetic", b"synthetiC"));
        assert!(!constant_time_eq(b"synthetic", b"syntheti"));
        assert!(constant_time_eq(b"", b""));
    }

    #[test]
    fn token_grant_requires_bearer_appdata_scope_and_offline_refresh() {
        let grant = parse_token_grant(&token_json(""), true).unwrap();
        assert_eq!(grant.access_token.as_str(), "ya29.synthetic-token");
        assert_eq!(grant.expires_in, 3599);
        assert_eq!(
            grant.refresh_token.unwrap().as_str(),
            "1//synthetic-refresh"
        );

        let cases: Vec<Vec<u8>> = vec![
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"token_type\":\"MAC\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE} https://www.googleapis.com/auth/drive\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"https://www.googleapis.com/auth/drive\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":0,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":-1,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":59,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":86401,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":\"3599\",\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"ya29.a b\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}").into_bytes(),
            format!("{{\"access_token\":\"{}\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}", "a".repeat(MAX_SECRET_BYTES + 1)).into_bytes(),
            format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3599,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\",\"extra\":\"{}\"}}", "x".repeat(MAX_TOKEN_BYTES)).into_bytes(),
            b"not json".to_vec(),
            b"[]".to_vec(),
        ];
        for case in cases {
            let error = parse_token_grant(&case, true)
                .err()
                .expect("invalid token grant accepted");
            let message = error.to_string();
            assert!(
                !message.contains("ya29")
                    && !message.contains("synthetic")
                    && !message.contains("3599"),
                "error leaked response data: {message}"
            );
        }

        let minimal = format!("{{\"access_token\":\"ya29.a\",\"expires_in\":60,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}");
        assert_eq!(
            parse_token_grant(minimal.as_bytes(), true)
                .unwrap()
                .expires_in,
            60
        );
        let max = format!("{{\"access_token\":\"ya29.a\",\"expires_in\":86400,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}");
        assert_eq!(
            parse_token_grant(max.as_bytes(), true).unwrap().expires_in,
            86400
        );
        let lowercase = format!("{{\"access_token\":\"ya29.a\",\"expires_in\":3600,\"token_type\":\"bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"r\"}}");
        assert!(parse_token_grant(lowercase.as_bytes(), true).is_ok());
    }

    #[test]
    fn refresh_grant_allows_omitted_scope_and_rotation() {
        let rotated = format!("{{\"access_token\":\"ya29.next\",\"expires_in\":3600,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"1//rotated\"}}");
        let grant = parse_token_grant(rotated.as_bytes(), false).unwrap();
        assert_eq!(grant.refresh_token.unwrap().as_str(), "1//rotated");
        let omitted =
            b"{\"access_token\":\"ya29.next\",\"expires_in\":3600,\"token_type\":\"Bearer\"}";
        let grant = parse_token_grant(omitted, false).unwrap();
        assert!(grant.refresh_token.is_none());
        let widened = format!("{{\"access_token\":\"ya29.next\",\"expires_in\":3600,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE} https://www.googleapis.com/auth/drive\"}}");
        assert!(parse_token_grant(widened.as_bytes(), false).is_err());
        let no_scope_initial = b"{\"access_token\":\"ya29.next\",\"expires_in\":3600,\"token_type\":\"Bearer\",\"refresh_token\":\"r\"}";
        assert!(parse_token_grant(no_scope_initial, true).is_err());
        let missing_refresh_initial = format!("{{\"access_token\":\"ya29.next\",\"expires_in\":3600,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\"}}");
        assert!(parse_token_grant(missing_refresh_initial.as_bytes(), true).is_err());
    }

    #[test]
    fn token_error_never_echoes_provider_details() {
        let expired = token_error(
            b"{\"error\":\"invalid_grant\",\"error_description\":\"synthetic-secret detail\"}",
        );
        assert!(expired.contains("expired") && expired.contains("sign in again"));
        assert!(!expired.contains("synthetic-secret") && !expired.contains("invalid_grant"));
        let other =
            token_error(b"{\"error\":\"server_error\",\"error_description\":\"synthetic-secret\"}");
        assert!(!other.contains("synthetic-secret") && !other.contains("server_error"));
        let raw = token_error(b"synthetic-secret-not-json");
        assert!(!raw.contains("synthetic-secret"));
    }

    #[test]
    fn session_refreshes_early_and_keeps_or_rotates_refresh_token() {
        let now = Instant::now();
        assert_eq!(
            DriveSession::expiry(now, 3600),
            now + Duration::from_secs(3540)
        );
        assert_eq!(DriveSession::expiry(now, 60), now);

        let mut session = DriveSession {
            client_id: "synthetic-client".into(),
            client_secret: Zeroizing::new("synthetic-secret".into()),
            refresh_token: Zeroizing::new("1//original".into()),
            access_token: Zeroizing::new("ya29.original".into()),
            expires_at: now + Duration::from_secs(100),
        };
        assert!(!session.needs_refresh(now));
        assert!(!session.needs_refresh(now + Duration::from_secs(99)));
        assert!(session.needs_refresh(now + Duration::from_secs(100)));

        let kept = parse_token_grant(
            b"{\"access_token\":\"ya29.refreshed\",\"expires_in\":3600,\"token_type\":\"Bearer\"}",
            false,
        )
        .unwrap();
        session.apply_refresh(kept, now);
        assert_eq!(session.access_token.as_str(), "ya29.refreshed");
        assert_eq!(session.refresh_token.as_str(), "1//original");
        assert_eq!(session.expires_at, now + Duration::from_secs(3540));

        let rotated = parse_token_grant(
            format!("{{\"access_token\":\"ya29.rotated\",\"expires_in\":3600,\"token_type\":\"Bearer\",\"scope\":\"{SCOPE}\",\"refresh_token\":\"1//rotated\"}}").as_bytes(),
            false,
        )
        .unwrap();
        session.apply_refresh(rotated, now);
        assert_eq!(session.access_token.as_str(), "ya29.rotated");
        assert_eq!(session.refresh_token.as_str(), "1//rotated");
    }

    #[tokio::test]
    async fn fresh_session_returns_token_without_refresh() {
        let mut session = DriveSession {
            client_id: "synthetic-client".into(),
            client_secret: Zeroizing::new("synthetic-secret".into()),
            refresh_token: Zeroizing::new("1//original".into()),
            access_token: Zeroizing::new("ya29.original".into()),
            expires_at: Instant::now() + Duration::from_secs(600),
        };
        let token = session.access_token().await.unwrap();
        assert_eq!(token.as_str(), "ya29.original");
        drop(token);
        drop(session);
    }
}
