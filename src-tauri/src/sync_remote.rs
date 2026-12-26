//! Append-only transport for encrypted Paste3000 incremental deltas.
//!
//! Callers must obtain native approval of `reviewed_target()` before `get()` or
//! `create()`. Only bounded ciphertext carrying the delta magic may be uploaded;
//! encryption, decryption and AEAD verification belong to the sync core. WebDAV
//! requires `201 Created` and S3 SigV4 requires `200 OK` for a conditional create;
//! neither path ever retries, follows redirects or falls back to an unconditional
//! PUT. Credentials are zeroized on drop and never included in errors or logs.

use crate::{
    cloud_sync::client,
    core::{AppError, Result},
};
use anyhow::Error as AnyhowError;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chrono::Utc;
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION, CONTENT_TYPE, IF_NONE_MATCH},
    Method, RequestBuilder, Response, StatusCode,
};
use ring::{digest, hmac as ring_hmac};
use serde::Deserialize;
use std::collections::BTreeMap;
use url::{Host, Url};
use zeroize::{Zeroize, Zeroizing};

const MAGIC: &[u8] = b"PASTE3000DELTA1";
const MAX_BYTES: usize = 64 * 1024;
const MAX_URL: usize = 2048;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub(crate) enum Remote {
    WebDav {
        endpoint: String,
        username: String,
        password: String,
    },
    S3 {
        endpoint: String,
        bucket: String,
        region: String,
        key_id: String,
        secret: String,
        session_token: Option<String>,
    },
}
struct WebDavTarget<'a> {
    url: Url,
    base_path: String,
    username: &'a str,
    password: &'a str,
}

struct S3Target<'a> {
    url: Url,
    base_path: String,
    bucket: &'a str,
    region: &'a str,
    key_id: &'a str,
    secret: &'a str,
    session_token: Option<&'a str>,
}

impl Remote {
    /// Reviewable destination label containing the service and directory or bucket,
    /// never credentials, query strings, or object names.
    pub(crate) fn reviewed_target(&self) -> Result<String> {
        match self {
            Self::WebDav { .. } => {
                let target = self.webdav()?;
                let mut directory = target.url;
                let path = if target.base_path.is_empty() {
                    "/".to_owned()
                } else {
                    format!("{}/", target.base_path)
                };
                directory.set_path(&path);
                Ok(format!("WebDAV directory {directory}"))
            }
            Self::S3 { .. } => {
                let target = self.s3()?;
                Ok(format!("S3 bucket {} at {}", target.bucket, target.url))
            }
        }
    }

    /// GET a single delta object. Only HTTP 404 maps to `None`; bodies are bounded to 64 KiB.
    pub(crate) async fn get(&self, name: &str) -> Result<Option<Vec<u8>>> {
        if !object_name_valid(name) {
            return Err(invalid_name());
        }
        let request = match self {
            Self::WebDav { .. } => webdav_request(&self.webdav()?, name, None)?,
            Self::S3 { .. } => s3_request(&self.s3()?, name, None, &timestamp())?,
        };
        let mut response = request.send().await.map_err(|_| network_error())?;
        if !get_status(response.status())? {
            return Ok(None);
        }
        read_bounded(&mut response).await.map(Some)
    }

    /// PUT with `If-None-Match: *` and SigV4/Basic auth. Never downgrades to an unconditional PUT.
    pub(crate) async fn create(&self, name: &str, bytes: &[u8]) -> Result<bool> {
        if !object_name_valid(name) {
            return Err(invalid_name());
        }
        if !payload_valid(bytes) {
            return Err(invalid_payload());
        }
        let is_webdav = matches!(self, Self::WebDav { .. });
        let request = match self {
            Self::WebDav { .. } => webdav_request(&self.webdav()?, name, Some(bytes))?,
            Self::S3 { .. } => s3_request(&self.s3()?, name, Some(bytes), &timestamp())?,
        };
        let response = request.send().await.map_err(|_| network_error())?;
        if is_webdav {
            webdav_create_status(response.status())
        } else {
            s3_create_status(response.status())
        }
    }

    fn webdav(&self) -> Result<WebDavTarget<'_>> {
        let Self::WebDav {
            endpoint,
            username,
            password,
        } = self
        else {
            return Err(invalid_target());
        };
        if username.is_empty()
            || username.len() > 256
            || username.trim().is_empty()
            || username.contains(':')
            || username.chars().any(char::is_control)
            || password.is_empty()
            || password.len() > 1024
            || password.chars().any(char::is_control)
        {
            return Err(invalid_target());
        }
        let (url, base_path) = endpoint_url(endpoint)?;
        Ok(WebDavTarget {
            url,
            base_path,
            username,
            password,
        })
    }

    fn s3(&self) -> Result<S3Target<'_>> {
        let Self::S3 {
            endpoint,
            bucket,
            region,
            key_id,
            secret,
            session_token,
        } = self
        else {
            return Err(invalid_target());
        };
        if !bucket_valid(bucket)
            || !region_valid(region)
            || !key_id_valid(key_id)
            || secret.is_empty()
            || secret.len() > 1024
            || secret.chars().any(char::is_control)
            || !session_token_valid(session_token.as_deref())
        {
            return Err(invalid_target());
        }
        let (url, base_path) = endpoint_url(endpoint)?;
        Ok(S3Target {
            url,
            base_path,
            bucket,
            region,
            key_id,
            secret,
            session_token: session_token.as_deref(),
        })
    }

    fn clear_credentials(&mut self) {
        match self {
            Self::WebDav {
                endpoint,
                username,
                password,
            } => {
                endpoint.zeroize();
                username.zeroize();
                password.zeroize();
            }
            Self::S3 {
                endpoint,
                bucket,
                region,
                key_id,
                secret,
                session_token,
            } => {
                endpoint.zeroize();
                bucket.zeroize();
                region.zeroize();
                key_id.zeroize();
                secret.zeroize();
                if let Some(token) = session_token {
                    token.zeroize();
                }
            }
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.clear_credentials();
    }
}

fn failure(message: &'static str) -> AppError {
    AppError::Other(AnyhowError::msg(message))
}

fn invalid_target() -> AppError {
    failure("Invalid HTTPS sync endpoint, bucket, region, or credentials.")
}

fn invalid_name() -> AppError {
    failure("Invalid encrypted delta object name.")
}

fn invalid_payload() -> AppError {
    failure("Delta upload requires the encrypted Paste3000 delta header within 64 KiB.")
}

fn size_error() -> AppError {
    failure("Remote delta response exceeds the 64 KiB limit.")
}

fn read_error() -> AppError {
    failure("Remote delta download returned an unexpected status.")
}

fn create_error() -> AppError {
    failure("Remote did not confirm conditional creation of a new delta.")
}

fn network_error() -> AppError {
    failure("Remote delta request could not complete; it was not retried.")
}

fn timestamp() -> String {
    Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
}

fn unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_segment(segment: &str) -> Result<Vec<u8>> {
    let bytes = segment.as_bytes();
    if bytes.is_empty() {
        return Err(invalid_target());
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(invalid_target());
            }
            let hi = hex_digit(bytes[index + 1]).ok_or_else(invalid_target)?;
            let lo = hex_digit(bytes[index + 2]).ok_or_else(invalid_target)?;
            out.push((hi << 4) | lo);
            index += 3;
        } else if unreserved(bytes[index]) {
            out.push(bytes[index]);
            index += 1;
        } else {
            return Err(invalid_target());
        }
    }
    Ok(out)
}

fn encode_segment(bytes: &[u8]) -> Result<String> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if bytes.is_empty()
        || bytes == b"."
        || bytes == b".."
        || !bytes.iter().all(|b| {
            *b >= 0x20 && *b != 0x7f && !matches!(*b, b'/' | b'\\' | b'%')
        })
    {
        return Err(invalid_target());
    }
    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        if unreserved(*byte) {
            out.push(char::from(*byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    Ok(out)
}

/// Canonical base prefix without trailing slash; root becomes the empty string.
fn canonical_base_path(path: &str) -> Result<String> {
    if !path.starts_with('/') || !path.is_ascii() || path.len() > 1024 {
        return Err(invalid_target());
    }
    if path == "/" {
        return Ok(String::new());
    }
    let trimmed = path.strip_suffix('/').unwrap_or(path);
    let mut base = String::new();
    for segment in trimmed[1..].split('/') {
        let encoded = encode_segment(&decode_segment(segment)?)?;
        base.push('/');
        base.push_str(&encoded);
    }
    Ok(base)
}

fn authority(url: &Url) -> Result<String> {
    let host = match url.host().ok_or_else(invalid_target)? {
        Host::Domain(domain) if !domain.is_empty() => domain.to_owned(),
        Host::Ipv4(ip) => ip.to_string(),
        Host::Ipv6(ip) => format!("[{ip}]"),
        _ => return Err(invalid_target()),
    };
    match url.port() {
        Some(0) => Err(invalid_target()),
        Some(port) => Ok(format!("{host}:{port}")),
        None => Ok(host),
    }
}

/// Strict canonical HTTPS base URL with no userinfo, query, fragment or dot tricks.
fn endpoint_url(raw: &str) -> Result<(Url, String)> {
    if raw.is_empty()
        || raw.len() > MAX_URL
        || !raw.is_ascii()
        || !raw.starts_with("https://")
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.contains('\\')
        || raw.contains('?')
        || raw.contains('#')
    {
        return Err(invalid_target());
    }
    let url = Url::parse(raw).map_err(|_| invalid_target())?;
    if url.scheme() != "https"
        || url.cannot_be_a_base()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(invalid_target());
    }
    let rest = &raw["https://".len()..];
    let (raw_authority, raw_path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    let expected_authority = authority(&url)?;
    if raw_authority != expected_authority
        && !(url.port().is_none()
            && raw_authority.strip_suffix(":443") == Some(expected_authority.as_str()))
    {
        return Err(invalid_target());
    }
    if url.path() != raw_path {
        return Err(invalid_target());
    }
    let base_path = canonical_base_path(url.path())?;
    let mut clean = url;
    let clean_path = if base_path.is_empty() {
        "/"
    } else {
        base_path.as_str()
    };
    clean.set_path(clean_path);
    clean.set_query(None);
    clean.set_fragment(None);
    if clean.path() != clean_path {
        return Err(invalid_target());
    }
    Ok((clean, base_path))
}

fn object_url(
    base: &Url,
    base_path: &str,
    bucket: Option<&str>,
    name: &str,
) -> Result<Url> {
    if !object_name_valid(name) {
        return Err(invalid_name());
    }
    let path = match bucket {
        Some(bucket) => format!("{base_path}/{bucket}/{name}"),
        None => format!("{base_path}/{name}"),
    };
    let mut url = base.clone();
    url.set_path(&path);
    url.set_query(None);
    url.set_fragment(None);
    if url.path() != path {
        return Err(invalid_target());
    }
    Ok(url)
}

pub(crate) fn object_name_valid(name: &str) -> bool {
    if !(49..=68).contains(&name.len()) {
        return false;
    }
    let Some(rest) = name
        .strip_prefix("p3-")
        .and_then(|value| value.strip_suffix(".p3delta"))
    else {
        return false;
    };
    let Some((id, seq)) = rest.rsplit_once('-') else {
        return false;
    };
    if id.len() != 36 {
        return false;
    }
    let id_bytes = id.as_bytes();
    if id_bytes[14] != b'4' || !matches!(id_bytes[19], b'8' | b'9' | b'a' | b'b') {
        return false;
    }
    if !uuid::Uuid::parse_str(id).is_ok_and(|value| value.hyphenated().to_string() == id) {
        return false;
    }
    let seq_bytes = seq.as_bytes();
    matches!(seq_bytes.first(), Some(b'1'..=b'9'))
        && seq_bytes.len() <= 20
        && seq_bytes.iter().all(|b| b.is_ascii_digit())
        && seq.parse::<u64>().is_ok()
}

pub(crate) fn payload_valid(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC) && bytes.len() > MAGIC.len() && bytes.len() <= MAX_BYTES
}

fn bucket_valid(bucket: &str) -> bool {
    if !(3..=63).contains(&bucket.len())
        || !bucket.split('.').all(|label| {
            !label.is_empty()
                && label.as_bytes().first().is_some_and(|b| b.is_ascii_alphanumeric())
                && label.as_bytes().last().is_some_and(|b| b.is_ascii_alphanumeric())
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return false;
    }
    let labels: Vec<&str> = bucket.split('.').collect();
    !(labels.len() == 4
        && labels.iter().all(|label| {
            label.parse::<u8>().is_ok() && (label.len() == 1 || !label.starts_with('0'))
        }))
}

fn region_valid(region: &str) -> bool {
    let bytes = region.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && (bytes[bytes.len() - 1].is_ascii_lowercase() || bytes[bytes.len() - 1].is_ascii_digit())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn key_id_valid(key_id: &str) -> bool {
    !key_id.is_empty()
        && key_id.len() <= 128
        && key_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn session_token_valid(token: Option<&str>) -> bool {
    match token {
        None => true,
        Some(value) => {
            !value.is_empty()
                && value.len() <= 4096
                && value.bytes().all(|b| (0x21..=0x7e).contains(&b))
        }
    }
}

fn get_status(status: StatusCode) -> Result<bool> {
    if status == StatusCode::OK {
        Ok(true)
    } else if status == StatusCode::NOT_FOUND {
        Ok(false)
    } else {
        Err(read_error())
    }
}

fn webdav_create_status(status: StatusCode) -> Result<bool> {
    if status == StatusCode::CREATED {
        Ok(true)
    } else if status == StatusCode::PRECONDITION_FAILED || status == StatusCode::CONFLICT {
        Ok(false)
    } else {
        Err(create_error())
    }
}

fn s3_create_status(status: StatusCode) -> Result<bool> {
    if status == StatusCode::OK {
        Ok(true)
    } else if status == StatusCode::PRECONDITION_FAILED || status == StatusCode::CONFLICT {
        Ok(false)
    } else {
        Err(create_error())
    }
}

fn content_length_exceeds(length: Option<u64>) -> bool {
    length.is_some_and(|value| value > MAX_BYTES as u64)
}

fn extend_bounded(buffer: &mut Vec<u8>, chunk: &[u8]) -> Result<()> {
    if buffer.len().saturating_add(chunk.len()) > MAX_BYTES {
        return Err(size_error());
    }
    buffer.extend_from_slice(chunk);
    Ok(())
}

async fn read_bounded(response: &mut Response) -> Result<Vec<u8>> {
    if content_length_exceeds(response.content_length()) {
        return Err(size_error());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| network_error())? {
        extend_bounded(&mut bytes, &chunk)?;
    }
    Ok(bytes)
}

fn basic_auth(username: &str, password: &str) -> Result<HeaderValue> {
    let raw = Zeroizing::new(format!("{username}:{password}"));
    let encoded = Zeroizing::new(BASE64.encode(raw.as_bytes()));
    let header_text = Zeroizing::new(format!("Basic {}", encoded.as_str()));
    let mut value = HeaderValue::from_str(header_text.as_str()).map_err(|_| invalid_target())?;
    value.set_sensitive(true);
    Ok(value)
}

fn webdav_request(
    target: &WebDavTarget<'_>,
    name: &str,
    body: Option<&[u8]>,
) -> Result<RequestBuilder> {
    if let Some(bytes) = body {
        if !payload_valid(bytes) {
            return Err(invalid_payload());
        }
    }
    let url = object_url(&target.url, &target.base_path, None, name)?;
    let mut headers = HeaderMap::new();
    headers.insert(AUTHORIZATION, basic_auth(target.username, target.password)?);
    let http = client()?;
    Ok(match body {
        Some(bytes) => {
            headers.insert(IF_NONE_MATCH, HeaderValue::from_static("*"));
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_static("application/octet-stream"),
            );
            http.request(Method::PUT, url)
                .headers(headers)
                .body(bytes.to_vec())
        }
        None => http.request(Method::GET, url).headers(headers),
    })
}

fn to_header_map(pairs: BTreeMap<String, String>) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        let value = Zeroizing::new(value);
        let mut header_value =
            HeaderValue::from_str(value.as_str()).map_err(|_| invalid_target())?;
        header_value.set_sensitive(matches!(
            name.as_str(),
            "authorization" | "x-amz-security-token"
        ));
        headers.insert(
            HeaderName::from_bytes(name.as_bytes()).map_err(|_| invalid_target())?,
            header_value,
        );
    }
    Ok(headers)
}

fn s3_request(
    target: &S3Target<'_>,
    name: &str,
    body: Option<&[u8]>,
    amz_date: &str,
) -> Result<RequestBuilder> {
    if let Some(bytes) = body {
        if !payload_valid(bytes) {
            return Err(invalid_payload());
        }
    }
    let url = object_url(&target.url, &target.base_path, Some(target.bucket), name)?;
    let canonical_uri = url.path().to_owned();
    let headers = to_header_map(s3_headers(target, &canonical_uri, body, amz_date)?)?;
    let http = client()?;
    Ok(match body {
        Some(bytes) => http
            .request(Method::PUT, url)
            .headers(headers)
            .body(bytes.to_vec()),
        None => http.request(Method::GET, url).headers(headers),
    })
}

fn s3_headers(
    target: &S3Target<'_>,
    canonical_uri: &str,
    body: Option<&[u8]>,
    amz_date: &str,
) -> Result<BTreeMap<String, String>> {
    if amz_date.len() != 16 || !amz_date.is_ascii() || !canonical_uri.starts_with('/') {
        return Err(invalid_target());
    }
    let method = if body.is_some() { "PUT" } else { "GET" };
    let payload = body.unwrap_or(&[]);
    let payload_hash = sha256_hex(payload);
    let mut headers = BTreeMap::new();
    if body.is_some() {
        headers.insert("content-type".into(), "application/octet-stream".into());
        headers.insert("if-none-match".into(), "*".into());
    }
    headers.insert("host".into(), authority(&target.url)?);
    headers.insert("x-amz-content-sha256".into(), payload_hash.clone());
    headers.insert("x-amz-date".into(), amz_date.to_owned());
    if let Some(token) = target.session_token {
        headers.insert("x-amz-security-token".into(), token.to_owned());
    }

    let signed_headers = headers
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(";");
    let mut canonical_headers = String::new();
    for (name, value) in &headers {
        canonical_headers.push_str(name);
        canonical_headers.push(':');
        canonical_headers.push_str(value);
        canonical_headers.push('\n');
    }
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let date = &amz_date[..8];
    let scope = format!("{date}/{}/s3/aws4_request", target.region);
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );
    let master = Zeroizing::new(format!("AWS4{}", target.secret));
    let k_date = hmac(master.as_bytes(), date.as_bytes());
    let k_region = hmac(&k_date, target.region.as_bytes());
    let k_service = hmac(&k_region, b"s3");
    let k_signing = hmac(&k_service, b"aws4_request");
    let signature = hex(&hmac(&k_signing, string_to_sign.as_bytes()));
    headers.insert(
        "authorization".into(),
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
            target.key_id
        ),
    );
    Ok(headers)
}

fn hmac(key: &[u8], data: &[u8]) -> Zeroizing<Vec<u8>> {
    let key = ring_hmac::Key::new(ring_hmac::HMAC_SHA256, key);
    Zeroizing::new(ring_hmac::sign(&key, data).as_ref().to_vec())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HOST;
    const X_AMZ_DATE: HeaderName = HeaderName::from_static("x-amz-date");
    const X_AMZ_SECURITY_TOKEN: HeaderName = HeaderName::from_static("x-amz-security-token");


    const UUID_V4: &str = "550e8400-e29b-41d4-a716-446655440000";
    const NAME: &str = "p3-550e8400-e29b-41d4-a716-446655440000-7.p3delta";
    const AMZ_DATE: &str = "20231226T123456Z";
    const KEY_ID: &str = "TESTKEYID00000001";
    const SECRET: &str = "test-only-secret-key/0123456789+ABCDEFG";
    const TOKEN: &str = "synthetic-session-token-123+/=";

    fn webdav(endpoint: &str) -> Remote {
        Remote::WebDav {
            endpoint: endpoint.into(),
            username: "SENTINEL_USER".into(),
            password: "SENTINEL_PASS".into(),
        }
    }

    fn s3(endpoint: &str, token: Option<&str>) -> Remote {
        Remote::S3 {
            endpoint: endpoint.into(),
            bucket: "test-bucket".into(),
            region: "us-east-1".into(),
            key_id: KEY_ID.into(),
            secret: SECRET.into(),
            session_token: token.map(str::to_owned),
        }
    }

    fn delta_body() -> Vec<u8> {
        [MAGIC, b"synthetic-ciphertext-bytes"].concat()
    }

    fn header_text<'a>(map: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
        map.get(name).and_then(|value| value.to_str().ok())
    }

    fn assert_clean_error(err: &AppError) {
        let text = err.to_string();
        let json = serde_json::to_string(err).expect("AppError serializes");
        for forbidden in [
            "SENTINEL_USER",
            "SENTINEL_PASS",
            SECRET,
            TOKEN,
            KEY_ID,
            "test-bucket",
            "leak-sentinel-host",
            "secret-dir",
        ] {
            assert!(!text.contains(forbidden), "error leaked {forbidden}: {text}");
            assert!(!json.contains(forbidden), "json error leaked {forbidden}: {json}");
        }
    }

    #[test]
    fn serde_accepts_exact_camel_case_tagged_shapes() {
        let value: Remote = serde_json::from_str(
            r#"{"kind":"webDav","endpoint":"https://example.test/dav/","username":"u","password":"p"}"#,
        )
        .expect("webDav variant");
        assert!(matches!(value, Remote::WebDav { .. }));

        let without_token: Remote = serde_json::from_str(
            r#"{"kind":"s3","endpoint":"https://s3.example.test","bucket":"test-bucket","region":"us-east-1","keyId":"k","secret":"s"}"#,
        )
        .expect("s3 variant without optional sessionToken");
        match &without_token {
            Remote::S3 { session_token, .. } => assert!(session_token.is_none()),
            Remote::WebDav { .. } => panic!("expected S3"),
        }

        let with_token: Remote = serde_json::from_str(
            r#"{"kind":"s3","endpoint":"https://s3.example.test","bucket":"test-bucket","region":"us-east-1","keyId":"k","secret":"s","sessionToken":"tok"}"#,
        )
        .expect("s3 variant with sessionToken");
        match &with_token {
            Remote::S3 { session_token, .. } => {
                assert_eq!(session_token.as_deref(), Some("tok"));
            }
            Remote::WebDav { .. } => panic!("expected S3"),
        }
    }

    #[test]
    fn serde_rejects_unknown_snake_case_wrong_tags_and_duplicates() {
        for json in [
            r#"{"kind":"webdav","endpoint":"https://example.test/","username":"u","password":"p"}"#,
            r#"{"kind":"WebDav","endpoint":"https://example.test/","username":"u","password":"p"}"#,
            r#"{"kind":"s3Compatible","endpoint":"https://example.test/","bucket":"test-bucket","region":"us-east-1","keyId":"k","secret":"s"}"#,
            r#"{"endpoint":"https://example.test/","username":"u","password":"p"}"#,
            r#"{"kind":"webDav","endpoint":"https://example.test/","username":"u","password":"p","extra":1}"#,
            r#"{"kind":"webDav","endpoint":"https://example.test/","user_name":"u","password":"p"}"#,
            r#"{"kind":"webDav","endpoint":"https://example.test/","username":"u","password":"p","password":"q"}"#,
            r#"{"kind":"webDav","endpoint":"https://example.test/","username":"u"}"#,
            r#"{"kind":"s3","endpoint":"https://s3.example.test","bucket":"test-bucket","region":"us-east-1","key_id":"k","secret":"s"}"#,
            r#"{"kind":"s3","endpoint":"https://s3.example.test","bucket":"test-bucket","region":"us-east-1","keyId":"k","secret":"s","session_token":"t"}"#,
            r#"{"kind":"s3","endpoint":"https://s3.example.test","bucket":"test-bucket","region":"us-east-1","keyId":"k","secret":"s","prefix":"other"}"#,
        ] {
            assert!(
                serde_json::from_str::<Remote>(json).is_err(),
                "unexpectedly accepted {json}"
            );
        }
    }

    #[test]
    fn reviewed_target_is_reviewable_and_free_of_credentials() {
        let dav = webdav("https://dav.example.test:8443/remote.php/dav/files/u/deltas");
        assert_eq!(
            dav.reviewed_target().expect("valid WebDAV target"),
            "WebDAV directory https://dav.example.test:8443/remote.php/dav/files/u/deltas/"
        );
        let dav_slash = webdav("https://dav.example.test/deltas/");
        assert_eq!(
            dav_slash.reviewed_target().expect("valid WebDAV slash"),
            "WebDAV directory https://dav.example.test/deltas/"
        );
        let dav_root = webdav("https://dav.example.test");
        assert_eq!(
            dav_root.reviewed_target().expect("valid WebDAV root"),
            "WebDAV directory https://dav.example.test/"
        );
        let dav_port_default = webdav("https://dav.example.test:443/deltas");
        assert!(dav_port_default.reviewed_target().is_ok());
        let dav_escaped = webdav("https://dav.example.test/My%20Folder/");
        assert_eq!(
            dav_escaped.reviewed_target().expect("escaped folder"),
            "WebDAV directory https://dav.example.test/My%20Folder/"
        );

        for target in [
            dav,
            dav_slash,
            dav_root,
            dav_port_default,
            dav_escaped,
            s3("https://s3.example.test:9000/prefix", Some(TOKEN)),
            s3("https://s3.example.test", None),
            Remote::WebDav {
                endpoint: "https://[::1]:8443/dav/".into(),
                username: "SENTINEL_USER".into(),
                password: "SENTINEL_PASS".into(),
            },
        ] {
            let preview = target.reviewed_target().expect("reviewed target");
            assert!(preview.starts_with("WebDAV ") || preview.starts_with("S3 "));
            for secret in [
                "SENTINEL_USER",
                "SENTINEL_PASS",
                KEY_ID,
                SECRET,
                TOKEN,
            ] {
                assert!(!preview.contains(secret), "preview leaked credential");
            }
        }
        let s3_preview = s3("https://s3.example.test:9000/prefix", Some(TOKEN))
            .reviewed_target()
            .expect("s3 preview");
        assert!(s3_preview.contains("test-bucket"), "{s3_preview}");
        assert!(s3_preview.contains("s3.example.test:9000"), "{s3_preview}");
    }

    #[test]
    fn strict_urls_reject_userinfo_queries_fragments_and_path_tricks() {
        let bad = [
            "http://example.test/dav/",
            "HTTPS://example.test/dav/",
            "https://user:pw@example.test/dav/",
            "https://user@example.test/dav/",
            "https://example.test/dav/?token=x",
            "https://example.test/dav/?",
            "https://example.test/dav/#frag",
            "https://example.test:0/dav/",
            "https://example.test:99999/dav/",
            "https://EXAMPLE.test/dav/",
            "https://example.test/dav/ ",
            "https://example.test/dav\n/",
            "https://example.test/dav\t/",
            "https://example.test/dav\\evil/",
            "https://example.test/../dav/",
            "https://example.test/%2e%2e/dav/",
            "https://example.test/%2E%2E/dav/",
            "https://example.test/a/./b/",
            "https://example.test/a/../b/",
            "https://example.test//double/",
            "https://example.test/a//",
            "https://example.test/a%2fb/",
            "https://example.test/a%2Fb/",
            "https://example.test/a%5Cb/",
            "https://example.test/a%00b/",
            "https://example.test/a%1Fb/",
            "https://example.test/a%7Fb/",
            "https://example.test/a%25b/",
            "https://example.test/a%252Fb/",
            "https://example.test/%2e/b/",
            "https://%65xample.test/dav/",
            "https:///dav/",
            "not-a-url",
            "",
        ];
        for endpoint in bad {
            let dav = webdav(endpoint);
            let s3 = s3(endpoint, None);
            assert!(dav.reviewed_target().is_err(), "WebDAV accepted {endpoint}");
            assert!(s3.reviewed_target().is_err(), "S3 accepted {endpoint}");
            if let Err(err) = dav.reviewed_target() {
                assert!(!err.to_string().contains("example.test"));
            }
        }
        let huge = format!("https://example.test/{}", "a".repeat(MAX_URL));
        assert!(webdav(&huge).reviewed_target().is_err());
        assert!(webdav("https://example.test:443/").reviewed_target().is_ok());
    }

    #[test]
    fn bucket_region_and_credential_rules_are_strict() {
        for bucket in [
            "",
            "ab",
            "..",
            "../b",
            "a/b",
            "Bucket",
            "bucket/",
            ".bucket",
            "bucket.",
            "a..b",
            "-bucket",
            "bucket-",
            "192.168.0.1",
            "bucket?x=1",
            "bucket%2Fevil",
        ] {
            let remote = Remote::S3 {
                endpoint: "https://s3.example.test".into(),
                bucket: bucket.into(),
                region: "us-east-1".into(),
                key_id: KEY_ID.into(),
                secret: SECRET.into(),
                session_token: None,
            };
            assert!(remote.reviewed_target().is_err(), "accepted bucket {bucket}");
        }
        for region in [
            "",
            "us-east-1/",
            "us east 1",
            "us\neast",
            "US-EAST-1",
            "-us",
            "us-",
        ] {
            let remote = Remote::S3 {
                endpoint: "https://s3.example.test".into(),
                bucket: "test-bucket".into(),
                region: region.into(),
                key_id: KEY_ID.into(),
                secret: SECRET.into(),
                session_token: None,
            };
            assert!(remote.reviewed_target().is_err(), "accepted region {region:?}");
        }
        for token in [Some(""), Some("bad token"), Some("bad\r\ntoken"), Some("\0")] {
            assert!(s3("https://s3.example.test", token).reviewed_target().is_err());
        }
        assert!(s3("https://s3.example.test", Some(TOKEN))
            .reviewed_target()
            .is_ok());
        for key_id in ["", "id/with/slash", "id with space", "id,comma", "id\r\n"] {
            let remote = Remote::S3 {
                endpoint: "https://s3.example.test".into(),
                bucket: "test-bucket".into(),
                region: "us-east-1".into(),
                key_id: key_id.into(),
                secret: SECRET.into(),
                session_token: None,
            };
            assert!(remote.reviewed_target().is_err());
        }
        for (username, password) in [
            ("", "p"),
            ("   ", "p"),
            ("user:name", "p"),
            ("user\n", "p"),
            ("user", ""),
            ("user", "pw\r\n"),
        ] {
            let remote = Remote::WebDav {
                endpoint: "https://dav.example.test/dav/".into(),
                username: username.into(),
                password: password.into(),
            };
            assert!(remote.reviewed_target().is_err());
            if let Err(err) = remote.reviewed_target() {
                if password.len() >= 4 {
                    assert!(!err.to_string().contains(password));
                }
            }
        }
    }

    #[test]
    fn object_names_require_canonical_v4_uuid_and_positive_decimal_sequence() {
        for valid in [
            NAME,
            "p3-00000000-0000-4000-8000-000000000001-1.p3delta",
            "p3-ffffffff-ffff-4fff-bfff-ffffffffffff-18446744073709551615.p3delta",
        ] {
            assert!(object_name_valid(valid), "rejected valid {valid}");
        }
        let v1 = "p3-550e8400-e29b-11d4-a716-446655440000-1.p3delta";
        let bad = [
            "",
            "p3-",
            ".p3delta",
            "paste3000-550e8400-e29b-41d4-a716-446655440000-1.p3delta",
            "P3-550e8400-e29b-41d4-a716-446655440000-1.p3delta",
            "p3-550E8400-E29B-41D4-A716-446655440000-1.p3delta",
            "p3-550e8400e29b41d4a716446655440000-1.p3delta",
            "p3-{550e8400-e29b-41d4-a716-446655440000}-1.p3delta",
            "p3-urn:uuid:550e8400-e29b-41d4-a716-446655440000-1.p3delta",
            v1,
            "p3-00000000-0000-0000-0000-000000000000-1.p3delta",
            "p3-550e8400-e29b-41d4-0716-446655440000-1.p3delta",
            "p3-550e8400-e29b-41d4-c716-446655440000-1.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-0.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-00.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-01.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000--1.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-+1.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-18446744073709551616.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-1.0.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-１.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-1.P3DELTA",
            "p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta.bak",
            "p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta/",
            "folder/p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta",
            "../p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta",
            "p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta?acl=public",
            "p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta#frag",
            "p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta\n",
            "https://evil.test/p3-550e8400-e29b-41d4-a716-446655440000-1.p3delta",
        ];
        for name in bad {
            assert!(!object_name_valid(name), "accepted invalid name {name:?}");
        }
    }

    #[test]
    fn payload_requires_delta_magic_ciphertext_and_size_bound() {
        assert!(payload_valid(&delta_body()));
        assert!(payload_valid(&[MAGIC, b"x"].concat()));
        assert!(payload_valid(&[MAGIC, &vec![7u8; MAX_BYTES - MAGIC.len()]].concat()));
        for bad in [
            Vec::new(),
            MAGIC.to_vec(),
            b"PASTE3000DELTA1".to_vec(),
            b"paste3000delta1ciphertext".to_vec(),
            b"PASTE3000SYNC1-salt-nonce-tag-ciphertext".to_vec(),
            b"plain clipboard text".to_vec(),
            [MAGIC, &vec![0u8; MAX_BYTES - MAGIC.len() + 1]].concat(),
        ] {
            assert!(!payload_valid(&bad), "accepted invalid payload of {} bytes", bad.len());
        }
    }

    #[test]
    fn credentials_are_zeroized_before_drop() {
        let mut dav = webdav("https://dav.example.test/dav/");
        dav.clear_credentials();
        match &dav {
            Remote::WebDav {
                endpoint,
                username,
                password,
            } => {
                assert!(endpoint.is_empty() && username.is_empty() && password.is_empty());
            }
            Remote::S3 { .. } => panic!("wrong variant"),
        }
        drop(dav);

        let mut s3_remote = s3("https://s3.example.test", Some(TOKEN));
        s3_remote.clear_credentials();
        match &s3_remote {
            Remote::S3 {
                endpoint,
                bucket,
                region,
                key_id,
                secret,
                session_token,
            } => {
                assert!(endpoint.is_empty()
                    && bucket.is_empty()
                    && region.is_empty()
                    && key_id.is_empty()
                    && secret.is_empty());
                assert_eq!(session_token.as_deref(), Some(""));
            }
            Remote::WebDav { .. } => panic!("wrong variant"),
        }
    }

    #[test]
    fn hmac_and_sha256_match_published_vectors() {
        assert_eq!(
            hex(&hmac(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn sigv4_fixed_vectors_match_python_hashlib_hmac() {
        let uri = format!("/prefix/test-bucket/{NAME}");
        let body = delta_body();

        let get_plain = s3_headers(
            &s3("https://s3.example.test:9000/prefix", None).s3().expect("target"),
            &uri,
            None,
            AMZ_DATE,
        )
        .expect("get plain headers");
        assert_eq!(
            get_plain["authorization"],
            "AWS4-HMAC-SHA256 Credential=TESTKEYID00000001/20231226/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature=a59aefa5157bcbd0cd78c4645f755ba6c11d2f836688967eeb107016cfcc2856"
        );

        let put_plain = s3_headers(
            &s3("https://s3.example.test:9000/prefix", None).s3().expect("target"),
            &uri,
            Some(&body),
            AMZ_DATE,
        )
        .expect("put plain headers");
        assert_eq!(
            put_plain["authorization"],
            "AWS4-HMAC-SHA256 Credential=TESTKEYID00000001/20231226/us-east-1/s3/aws4_request, SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;x-amz-date, Signature=d73d663d65294d823b991809939dcf9618c495bafcd3b718c26c4786e45bd78b"
        );
        assert_eq!(put_plain["if-none-match"], "*");
        assert_eq!(put_plain["x-amz-content-sha256"], sha256_hex(&body));

        let put_token = s3_headers(
            &s3("https://s3.example.test:9000/prefix", Some(TOKEN))
                .s3()
                .expect("target"),
            &uri,
            Some(&body),
            AMZ_DATE,
        )
        .expect("put token headers");
        assert_eq!(
            put_token["authorization"],
            "AWS4-HMAC-SHA256 Credential=TESTKEYID00000001/20231226/us-east-1/s3/aws4_request, SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;x-amz-date;x-amz-security-token, Signature=5aa065930da4bc317d2ef29fab035a16e94353cd5677da3bc9abf6ccecb2e140"
        );
        assert_eq!(put_token["x-amz-security-token"], TOKEN);

        let get_token = s3_headers(
            &s3("https://s3.example.test:9000/prefix", Some(TOKEN))
                .s3()
                .expect("target"),
            &uri,
            None,
            AMZ_DATE,
        )
        .expect("get token headers");
        assert_eq!(
            get_token["authorization"],
            "AWS4-HMAC-SHA256 Credential=TESTKEYID00000001/20231226/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token, Signature=9646336181e8b4e1d438d6cc196d66be2f5551bf320f9b3f89cc8a6c81a6603a"
        );
    }

    #[test]
    fn sigv4_binds_secret_region_body_uri_and_condition() {
        let target = s3("https://s3.example.test:9000/prefix", Some(TOKEN));
        let t = target.s3().expect("target");
        let uri = format!("/prefix/test-bucket/{NAME}");
        let base = s3_headers(&t, &uri, None, AMZ_DATE)
            .expect("headers")["authorization"]
            .clone();
        let mut other_secret = s3("https://s3.example.test:9000/prefix", Some(TOKEN));
        if let Remote::S3 { secret, .. } = &mut other_secret {
            *secret = "different-secret".into();
        }
        let changed_uri = s3_headers(&t, &format!("/other/test-bucket/{NAME}"), None, AMZ_DATE)
            .expect("headers")["authorization"]
            .clone();
        assert_ne!(base, changed_uri);
        for other in [
            other_secret,
            s3("https://s3.example.test:9000/prefix", None),
            Remote::S3 {
                endpoint: "https://s3.example.test:9000/prefix".into(),
                bucket: "test-bucket".into(),
                region: "eu-west-1".into(),
                key_id: KEY_ID.into(),
                secret: SECRET.into(),
                session_token: Some(TOKEN.into()),
            },
        ] {
            let sig = s3_headers(&other.s3().expect("t"), &uri, None, AMZ_DATE)
                .expect("headers")["authorization"]
                .clone();
            assert_ne!(base, sig);
        }
        let changed_body = s3_headers(&t, &uri, Some(&delta_body()), AMZ_DATE)
            .expect("headers")["authorization"]
            .clone();
        assert_ne!(base, changed_body);
        assert!(s3_headers(&t, &uri, None, "bad-date").is_err());
    }

    #[test]
    fn webdav_requests_use_basic_auth_and_conditional_create_only() {
        for endpoint in [
            "https://dav.example.test:8443/remote.php/dav/files/u/deltas",
            "https://dav.example.test:8443/remote.php/dav/files/u/deltas/",
        ] {
            let remote = webdav(endpoint);
            let target = remote.webdav().expect("webdav target");
            let get = webdav_request(&target, NAME, None)
                .expect("get builder")
                .build()
                .expect("get request");
            assert_eq!(get.method(), &Method::GET);
            assert_eq!(
                get.url().as_str(),
                "https://dav.example.test:8443/remote.php/dav/files/u/deltas/p3-550e8400-e29b-41d4-a716-446655440000-7.p3delta"
            );
            assert!(!get.headers().contains_key(&IF_NONE_MATCH));
            assert!(!get.headers().contains_key(&CONTENT_TYPE));
            assert_eq!(get.body().and_then(|b| b.as_bytes()), None);
            let auth = get.headers().get(&AUTHORIZATION).expect("basic auth");
            assert!(auth.is_sensitive());
            assert_eq!(
                auth.to_str().expect("ascii"),
                format!("Basic {}", BASE64.encode(b"SENTINEL_USER:SENTINEL_PASS"))
            );

            let payload = delta_body();
            let put = webdav_request(&target, NAME, Some(&payload))
                .expect("put builder")
                .build()
                .expect("put request");
            assert_eq!(put.method(), &Method::PUT);
            assert_eq!(header_text(put.headers(), &IF_NONE_MATCH), Some("*"));
            assert_eq!(
                header_text(put.headers(), &CONTENT_TYPE),
                Some("application/octet-stream")
            );
            assert_eq!(put.body().and_then(|b| b.as_bytes()), Some(payload.as_slice()));
            assert!(webdav_request(&target, "../escape.p3delta", None).is_err());
        }
    }

    #[test]
    fn s3_requests_are_path_style_and_sign_every_condition() {
        let remote = s3("https://s3.example.test:9000/prefix", Some(TOKEN));
        let target = remote.s3().expect("s3 target");
        let get = s3_request(&target, NAME, None, AMZ_DATE)
            .expect("get builder")
            .build()
            .expect("get request");
        assert_eq!(get.method(), &Method::GET);
        assert_eq!(get.url().host_str(), Some("s3.example.test"));
        assert_eq!(
            get.url().path(),
            "/prefix/test-bucket/p3-550e8400-e29b-41d4-a716-446655440000-7.p3delta"
        );
        assert!(get.url().query().is_none());
        assert_eq!(header_text(get.headers(), &HOST), Some("s3.example.test:9000"));
        assert_eq!(header_text(get.headers(), &X_AMZ_DATE), Some(AMZ_DATE));
        assert!(!get.headers().contains_key(&IF_NONE_MATCH));
        assert!(!get.headers().contains_key(&CONTENT_TYPE));
        assert_eq!(
            header_text(get.headers(), &X_AMZ_SECURITY_TOKEN),
            Some(TOKEN)
        );
        assert!(get.headers().get(&X_AMZ_SECURITY_TOKEN).expect("token").is_sensitive());
        let get_auth = get.headers().get(&AUTHORIZATION).expect("auth");
        assert!(get_auth.is_sensitive());
        assert!(get_auth
            .to_str()
            .expect("ascii")
            .contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date;x-amz-security-token"));
        assert_eq!(get.body().and_then(|b| b.as_bytes()), None);

        let no_token = s3("https://s3.example.test", None);
        let root_put = s3_request(&no_token.s3().expect("t"), NAME, Some(&delta_body()), AMZ_DATE)
            .expect("put builder")
            .build()
            .expect("put request");
        assert_eq!(
            root_put.url().path(),
            "/test-bucket/p3-550e8400-e29b-41d4-a716-446655440000-7.p3delta"
        );
        assert!(!root_put.headers().contains_key(&X_AMZ_SECURITY_TOKEN));
        assert_eq!(header_text(root_put.headers(), &IF_NONE_MATCH), Some("*"));
        assert!(header_text(root_put.headers(), &AUTHORIZATION)
            .expect("auth")
            .contains("SignedHeaders=content-type;host;if-none-match;x-amz-content-sha256;x-amz-date"));

        let v6 = s3("https://[::1]:9000", None);
        let v6_req = s3_request(&v6.s3().expect("t"), NAME, None, AMZ_DATE)
            .expect("v6 builder")
            .build()
            .expect("v6 request");
        assert_eq!(header_text(v6_req.headers(), &HOST), Some("[::1]:9000"));
        assert!(s3_request(&target, "bad-name", None, AMZ_DATE).is_err());
    }

    #[test]
    fn status_mappings_separate_conflict_missing_and_failure() {
        assert_eq!(get_status(StatusCode::OK).expect("200 read"), true);
        assert!(!get_status(StatusCode::NOT_FOUND).expect("404 none"));
        assert!(webdav_create_status(StatusCode::CREATED).expect("201 created"));
        assert!(s3_create_status(StatusCode::OK).expect("200 put ok"));

        for status in [
            StatusCode::CREATED,
            StatusCode::NO_CONTENT,
            StatusCode::PARTIAL_CONTENT,
            StatusCode::MOVED_PERMANENTLY,
            StatusCode::FOUND,
            StatusCode::SEE_OTHER,
            StatusCode::TEMPORARY_REDIRECT,
            StatusCode::PERMANENT_REDIRECT,
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::REQUEST_TIMEOUT,
            StatusCode::CONFLICT,
            StatusCode::PRECONDITION_FAILED,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::INSUFFICIENT_STORAGE,
        ] {
            assert!(get_status(status).is_err(), "get accepted {status:?}");
        }
        assert!(get_status(StatusCode::OK).is_ok());
        assert!(get_status(StatusCode::NOT_FOUND).is_ok());

        for conflict in [StatusCode::CONFLICT, StatusCode::PRECONDITION_FAILED] {
            assert!(!webdav_create_status(conflict).expect("webdav conflict"));
            assert!(!s3_create_status(conflict).expect("s3 conflict"));
        }
        for rejected in [
            StatusCode::NO_CONTENT,
            StatusCode::MOVED_PERMANENTLY,
            StatusCode::FOUND,
            StatusCode::TEMPORARY_REDIRECT,
            StatusCode::PERMANENT_REDIRECT,
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::NOT_FOUND,
            StatusCode::INTERNAL_SERVER_ERROR,
        ] {
            assert!(webdav_create_status(rejected).is_err());
            assert!(s3_create_status(rejected).is_err());
        }
        assert!(webdav_create_status(StatusCode::OK).is_err(), "WebDAV 200 is not proof of creation");
        assert!(s3_create_status(StatusCode::CREATED).is_err(), "S3 create expects 200 OK");
        assert!(s3_create_status(StatusCode::OK).is_ok());
    }

    #[test]
    fn bounded_download_helpers_enforce_64kib_without_partial_extension() {
        assert!(!content_length_exceeds(None));
        assert!(!content_length_exceeds(Some(0)));
        assert!(!content_length_exceeds(Some(MAX_BYTES as u64)));
        assert!(content_length_exceeds(Some(MAX_BYTES as u64 + 1)));
        assert!(content_length_exceeds(Some(u64::MAX)));

        let mut buf = vec![1u8; 40_000];
        assert!(extend_bounded(&mut buf, &vec![2u8; MAX_BYTES - 40_000]).is_ok());
        assert_eq!(buf.len(), MAX_BYTES);
        assert!(extend_bounded(&mut buf, &[0]).is_err());
        assert_eq!(buf.len(), MAX_BYTES, "failed chunk must not mutate buffer");
        let mut small = Vec::new();
        assert!(extend_bounded(&mut small, &vec![0u8; MAX_BYTES + 1]).is_err());
        assert!(small.is_empty());
    }

    #[tokio::test]
    async fn async_pre_send_rejections_are_static_and_leak_nothing() {
        let valid_dav = webdav("https://leak-sentinel-host.invalid/secret-dir/");
        let valid_s3 = s3("https://leak-sentinel-host.invalid/secret-dir", Some(TOKEN));
        let delta = delta_body();
        for remote in [&valid_dav, &valid_s3] {
            let err = remote.get("bad-name").await.expect_err("bad name rejected");
            assert_clean_error(&err);
            assert_eq!(err.to_string(), invalid_name().to_string());

            let err = remote
                .create(NAME, b"plaintext clipboard content")
                .await
                .expect_err("plaintext rejected");
            assert_clean_error(&err);
            assert_eq!(err.to_string(), invalid_payload().to_string());

            let err = remote
                .create("p3-bad-1.p3delta", &delta)
                .await
                .expect_err("bad name rejected");
            assert_clean_error(&err);
        }

        let bad_endpoint = Remote::WebDav {
            endpoint: "http://leak-sentinel-host.invalid/secret-dir/?token=SENTINEL_PASS".into(),
            username: "SENTINEL_USER".into(),
            password: "SENTINEL_PASS".into(),
        };
        let err = bad_endpoint.reviewed_target().expect_err("http rejected");
        assert_clean_error(&err);
        let err = bad_endpoint
            .get(NAME)
            .await
            .expect_err("http get rejected before send");
        assert_clean_error(&err);
        let err = bad_endpoint
            .create(NAME, &delta)
            .await
            .expect_err("http put rejected before send");
        assert_clean_error(&err);
    }

    #[test]
    fn fixed_name_constants_stay_canonical() {
        assert_eq!(UUID_V4.len(), 36);
        assert!(object_name_valid(NAME));
    }
}
