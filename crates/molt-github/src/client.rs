//! The real client: `reqwest` over rustls with the OS trust store, HTTP/1.1 only.

use std::fmt;
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use molt_core::error::{NoReleasesReason, RateLimitKind, TokenSource};
use molt_core::release::{Asset, Release, ReleaseQuery};
use molt_core::version::cmp_version;
use molt_core::{MoltError, RepoRef, Timestamp};
use reqwest::StatusCode;
use reqwest::header::{
    ACCEPT, AUTHORIZATION, ETAG, HeaderMap, HeaderName, HeaderValue, IF_NONE_MATCH, RETRY_AFTER,
};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use crate::cache::{CachedBody, EtagCache, MemoryEtagCache};
use crate::checksums::{checksum_candidates, parse_checksums};
use crate::wire::RawRelease;
use crate::{
    ClientConfig, DownloadProgress, Expected, GithubToken, MAX_DOWNLOAD_BYTES, MAX_SUMS_BYTES,
    Quota, ReleaseSource, TAG_PREFIX_MAX_PAGES,
};

/// Automatic tries for a network failure (git-updater `NET_TRIES`).
pub const NET_TRIES: u32 = 3;
/// The wait before the second try; it doubles after each failure (400 ms, then 800 ms).
pub const NET_BASE_DELAY: Duration = Duration::from_millis(400);

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a connection may sit silent before the try fails (undici's body timeout, which
/// is what Node's `fetch` gave git-updater).
const READ_TIMEOUT: Duration = Duration::from_secs(300);

/// Where the `GITHUB_TOKEN` fallback comes from.
#[derive(Debug, Clone)]
enum EnvToken {
    /// Read the process environment on each request (git-updater `currentToken()`).
    Process,
    /// A fixed answer, so tests and callers don't depend on the host environment.
    Fixed(Option<GithubToken>),
}

/// Builds a [`GithubClient`] with non-default parts.
pub struct ClientBuilder {
    config: ClientConfig,
    cache: Option<Arc<dyn EtagCache>>,
    env_token: EnvToken,
    retry_delay: Duration,
    max_download: u64,
}

impl fmt::Debug for ClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientBuilder")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl ClientBuilder {
    /// Keep ETags and bodies here instead of in memory.
    pub fn cache(mut self, cache: Arc<dyn EtagCache>) -> Self {
        self.cache = Some(cache);
        self
    }

    /// The `GITHUB_TOKEN` fallback, given instead of read from the environment.
    /// `None` means "no environment token".
    pub fn env_token(mut self, token: Option<GithubToken>) -> Self {
        self.env_token = EnvToken::Fixed(token);
        self
    }

    /// Lower the download cap from [`MAX_DOWNLOAD_BYTES`] (tests use this to hit it cheaply).
    /// A higher value is ignored: the cap is a safety limit.
    pub fn max_download_bytes(mut self, cap: u64) -> Self {
        self.max_download = cap.min(MAX_DOWNLOAD_BYTES);
        self
    }

    /// The first wait between network tries (default [`NET_BASE_DELAY`]); tests shorten it.
    pub fn retry_base_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
    }

    pub fn build(self) -> Result<GithubClient, MoltError> {
        let http = reqwest::Client::builder()
            .http1_only()
            .user_agent(self.config.user_agent.as_str())
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .build()
            .map_err(|e| MoltError::Internal {
                detail: format!("couldn't build the HTTP client: {}", root_cause(&e)),
            })?;
        let token = self.config.token.clone();
        Ok(GithubClient {
            config: self.config,
            http,
            cache: self
                .cache
                .unwrap_or_else(|| Arc::new(MemoryEtagCache::new())),
            state: Mutex::new(State { token, quota: None }),
            env_token: self.env_token,
            retry_delay: self.retry_delay,
            max_download: self.max_download,
        })
    }
}

#[derive(Debug)]
struct State {
    token: Option<GithubToken>,
    quota: Option<Quota>,
}

/// The real client: `reqwest` + `rustls-platform-verifier`, `http1_only()` (PLAN §5.2).
///
/// `reqwest` also reads the OS proxy settings on Windows and macOS and the usual
/// `HTTPS_PROXY`/`NO_PROXY` variables everywhere; PAC scripts are not supported (PLAN R2).
pub struct GithubClient {
    config: ClientConfig,
    http: reqwest::Client,
    cache: Arc<dyn EtagCache>,
    state: Mutex<State>,
    env_token: EnvToken,
    retry_delay: Duration,
    max_download: u64,
}

impl fmt::Debug for GithubClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GithubClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// What one try at a request produced, apart from a transport failure.
enum Fail {
    /// DNS, TLS, reset, refused, timed out: retried.
    Net(reqwest::Error),
    /// Not a network problem: returned as is.
    Final(MoltError),
}

/// The parts of an API response the client acts on.
struct ApiReply {
    status: StatusCode,
    quota_headers: Option<(u32, u32, i64)>,
    remaining_is_zero: bool,
    reset_secs: i64,
    retry_after: u64,
    etag: Option<String>,
    body: Vec<u8>,
}

impl GithubClient {
    /// A client with an in-memory ETag cache and the process environment's `GITHUB_TOKEN`
    /// fallback. `config.cache_dir` is not used here: Molt's disk cache is a
    /// [`EtagCache`] handed to [`GithubClient::builder`].
    pub fn new(config: ClientConfig) -> Result<Self, MoltError> {
        Self::builder(config).build()
    }

    pub fn builder(config: ClientConfig) -> ClientBuilder {
        ClientBuilder {
            config,
            cache: None,
            env_token: EnvToken::Process,
            retry_delay: NET_BASE_DELAY,
            max_download: MAX_DOWNLOAD_BYTES,
        }
    }

    pub fn config(&self) -> &ClientConfig {
        &self.config
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The token a request carries, and where it came from: a candidate under test, else the
    /// saved one, else `GITHUB_TOKEN`.
    fn token_for(&self, candidate: Option<&GithubToken>) -> Option<(GithubToken, TokenSource)> {
        if let Some(t) = candidate {
            return Some((t.clone(), TokenSource::Saved));
        }
        if let Some(t) = self.state().token.clone() {
            return Some((t, TokenSource::Saved));
        }
        let env = match &self.env_token {
            EnvToken::Fixed(t) => t.clone(),
            EnvToken::Process => std::env::var("GITHUB_TOKEN")
                .ok()
                .and_then(|v| GithubToken::new(&v)),
        };
        env.map(|t| (t, TokenSource::Env))
    }

    fn api_url(&self, path: &str) -> String {
        format!("{}{}", self.config.api_base.trim_end_matches('/'), path)
    }

    fn repo_path(repo: &RepoRef, rest: &str) -> String {
        format!(
            "/repos/{}/{}{rest}",
            encode_segment(&repo.owner),
            encode_segment(&repo.repo)
        )
    }

    /// Run `attempt`, retrying transport failures (3 tries, 400 ms then 800 ms; never for a
    /// certificate that isn't trusted). Cancelling drops the in-flight try.
    async fn retry<T, F, Fut>(
        &self,
        url: &str,
        cancel: Option<&CancellationToken>,
        mut attempt: F,
    ) -> Result<T, MoltError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, Fail>>,
    {
        let mut tries = 1u32;
        loop {
            let outcome = match cancel {
                Some(c) => {
                    tokio::select! {
                        biased;
                        () = c.cancelled() => return Err(MoltError::Cancelled),
                        r = attempt() => r,
                    }
                }
                None => attempt().await,
            };
            match outcome {
                Ok(v) => return Ok(v),
                Err(Fail::Final(e)) => return Err(e),
                Err(Fail::Net(e)) => {
                    let tls = is_tls_untrusted(&e);
                    if tls || tries >= NET_TRIES {
                        return Err(network_error(&e, url, tls));
                    }
                    let wait = self.retry_delay * 2u32.pow(tries - 1);
                    match cancel {
                        Some(c) => {
                            tokio::select! {
                                biased;
                                () = c.cancelled() => return Err(MoltError::Cancelled),
                                () = tokio::time::sleep(wait) => {}
                            }
                        }
                        None => tokio::time::sleep(wait).await,
                    }
                    tries += 1;
                }
            }
        }
    }

    /// One try at an API GET, conditional when the cache has this URL.
    async fn send_api(
        &self,
        url: &str,
        token: Option<&GithubToken>,
        cached: Option<&CachedBody>,
    ) -> Result<ApiReply, Fail> {
        let mut req = self
            .http
            .get(url)
            .header(ACCEPT, "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        if let Some(t) = token {
            let mut value =
                HeaderValue::from_str(&format!("Bearer {}", t.expose())).map_err(|_| {
                    Fail::Final(MoltError::BadToken {
                        token: TokenSource::Saved,
                    })
                })?;
            value.set_sensitive(true);
            req = req.header(AUTHORIZATION, value);
        }
        if let Some(c) = cached
            && let Ok(v) = HeaderValue::from_str(&c.etag)
        {
            req = req.header(IF_NONE_MATCH, v);
        }
        let resp = req.send().await.map_err(Fail::Net)?;
        let status = resp.status();
        let h = resp.headers();
        let num = |name: &str| -> Option<i64> {
            h.get(HeaderName::from_bytes(name.as_bytes()).ok()?)?
                .to_str()
                .ok()?
                .trim()
                .parse()
                .ok()
        };
        let quota_headers = match (
            num("x-ratelimit-limit"),
            num("x-ratelimit-remaining"),
            num("x-ratelimit-reset"),
        ) {
            (Some(l), Some(r), Some(t)) => Some((
                u32::try_from(l).unwrap_or(u32::MAX),
                u32::try_from(r).unwrap_or(u32::MAX),
                t,
            )),
            _ => None,
        };
        let remaining_is_zero = h
            .get("x-ratelimit-remaining")
            .is_some_and(|v| v.as_bytes() == b"0");
        let reset_secs = num("x-ratelimit-reset").unwrap_or(0);
        let retry_after = h
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let etag = header_string(h, &ETAG);
        let body = if status == StatusCode::OK {
            resp.bytes().await.map_err(Fail::Net)?.to_vec()
        } else {
            Vec::new()
        };
        Ok(ApiReply {
            status,
            quota_headers,
            remaining_is_zero,
            reset_secs,
            retry_after,
            etag,
            body,
        })
    }

    /// GET an API path and return its JSON body: from the network, or from the cache on a 304.
    /// Applies git-updater's `ghJson` status rules. A candidate token is used for this call
    /// only and its quota is not recorded.
    async fn api_get(
        &self,
        path: &str,
        candidate: Option<&GithubToken>,
    ) -> Result<Vec<u8>, MoltError> {
        let url = self.api_url(path);
        let token = self.token_for(candidate);
        let authed = token.is_some();
        let cached = self.cache.get(&url);
        let reply = self
            .retry(&url, None, || {
                self.send_api(&url, token.as_ref().map(|(t, _)| t), cached.as_ref())
            })
            .await?;

        if candidate.is_none()
            && let Some((limit, remaining, reset)) = reply.quota_headers
        {
            self.state().quota = Some(Quota {
                limit,
                remaining,
                reset: Timestamp::from_unix_secs(reset),
                authenticated: authed,
            });
        }

        let status = reply.status;
        if status == StatusCode::UNAUTHORIZED && authed {
            let source = token.map_or(TokenSource::Saved, |(_, s)| s);
            return Err(MoltError::BadToken { token: source });
        }
        // Primary limit: quota exhausted. Secondary: too many requests too fast, as a 429, or
        // a 403 with Retry-After, while quota is left.
        if (status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS)
            && (reply.remaining_is_zero
                || reply.retry_after > 0
                || status == StatusCode::TOO_MANY_REQUESTS)
        {
            let limit = if reply.remaining_is_zero {
                RateLimitKind::Primary {
                    reset: (reply.reset_secs > 0)
                        .then(|| Timestamp::from_unix_secs(reply.reset_secs)),
                }
            } else {
                RateLimitKind::Secondary {
                    retry_after_secs: (reply.retry_after > 0).then_some(reply.retry_after),
                }
            };
            return Err(MoltError::RateLimited {
                limit,
                authenticated: authed,
            });
        }
        if status == StatusCode::NOT_MODIFIED
            && let Some(c) = cached
        {
            return Ok(c.body);
        }
        if status != StatusCode::OK {
            return Err(MoltError::Http {
                status: status.as_u16(),
                url,
            });
        }
        if let Some(etag) = reply.etag {
            self.cache.put(
                &url,
                CachedBody {
                    etag,
                    body: reply.body.clone(),
                },
            );
        }
        Ok(reply.body)
    }

    async fn api_json<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, MoltError> {
        let body = self.api_get(path, None).await?;
        serde_json::from_slice(&body).map_err(|_| not_json(&self.api_url(path)))
    }

    /// Turn a 404 or an empty search into the right "nothing to follow" error by asking
    /// whether the repo exists. D8-F15: git-updater counts any probe failure as "not
    /// missing" and so shows a rate limit or an outage as "no releases". Molt returns the
    /// probe's own error instead: only a 200 means `NoReleases`, only a 404 `RepoMissing`.
    async fn not_found(&self, repo: &RepoRef, prefix: Option<&str>) -> MoltError {
        match self.api_get(&Self::repo_path(repo, ""), None).await {
            Ok(_) => MoltError::NoReleases {
                why: match prefix {
                    Some(p) => NoReleasesReason::NoneWithPrefix {
                        prefix: p.to_owned(),
                    },
                    None => NoReleasesReason::None,
                },
            },
            Err(MoltError::Http { status: 404, .. }) => MoltError::RepoMissing,
            Err(e) => e,
        }
    }

    /// `None` is git-updater's synthesized 404: the lookup found nothing.
    async fn find_release(
        &self,
        repo: &RepoRef,
        prerelease: bool,
        prefix: Option<&str>,
    ) -> Result<Option<RawRelease>, MoltError> {
        if let Some(prefix) = prefix {
            for page in 1..=TAG_PREFIX_MAX_PAGES {
                let path = Self::repo_path(repo, &format!("/releases?per_page=100&page={page}"));
                let list: Option<Vec<RawRelease>> = self.api_json(&path).await?;
                let list = list.unwrap_or_default();
                if list.is_empty() {
                    break;
                }
                let full_page = list.len() >= 100;
                let hit = list.into_iter().find(|r| {
                    !r.is_draft()
                        && (prerelease || !r.is_prerelease())
                        && r.tag().starts_with(prefix)
                });
                if hit.is_some() {
                    return Ok(hit);
                }
                if !full_page {
                    break;
                }
            }
            return Ok(None);
        }
        if prerelease {
            let path = Self::repo_path(repo, "/releases?per_page=10");
            let list: Option<Vec<RawRelease>> = self.api_json(&path).await?;
            return Ok(list.unwrap_or_default().into_iter().find(|r| !r.is_draft()));
        }
        let path = Self::repo_path(repo, "/releases/latest");
        Ok(Some(self.api_json::<RawRelease>(&path).await?))
    }

    /// One attempt at streaming an asset into `dest`. Returns the bytes written.
    async fn download_once(
        &self,
        asset: &Asset,
        dest: &Path,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
    ) -> Result<u64, Fail> {
        let url = &asset.download_url;
        // No token here: asset downloads go to other hosts (git-updater sends only the UA).
        let mut resp = self.http.get(url).send().await.map_err(Fail::Net)?;
        let status = resp.status();
        if !status.is_success() {
            return Err(Fail::Final(MoltError::DownloadFailed {
                status: Some(status.as_u16()),
                detail: format!("download {} for {url}", status.as_u16()),
            }));
        }
        let declared = resp.content_length().filter(|n| *n > 0);
        if let Some(n) = declared
            && n > self.max_download
        {
            return Err(Fail::Final(MoltError::AssetTooLarge {
                file: asset.name.clone(),
                bytes: n,
                cap: self.max_download,
            }));
        }
        let io_err = |op: &str, e: std::io::Error| {
            Fail::Final(MoltError::Io {
                op: op.to_owned(),
                path: dest.display().to_string(),
                detail: e.to_string(),
            })
        };
        let mut file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| io_err("create the download", e))?;
        let mut seen = 0u64;
        progress(DownloadProgress {
            bytes: 0,
            total: declared,
        });
        while let Some(chunk) = resp.chunk().await.map_err(Fail::Net)? {
            seen += chunk.len() as u64;
            if seen > self.max_download {
                return Err(Fail::Final(MoltError::AssetTooLarge {
                    file: asset.name.clone(),
                    bytes: seen,
                    cap: self.max_download,
                }));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| io_err("write the download", e))?;
            progress(DownloadProgress {
                bytes: seen,
                total: declared,
            });
        }
        file.flush()
            .await
            .map_err(|e| io_err("write the download", e))?;
        Ok(seen)
    }

    /// A checksums file's text, or `None` on any failure (git-updater skips to the next
    /// candidate silently). Reads at most [`MAX_SUMS_BYTES`].
    async fn fetch_sums_text(&self, url: &str) -> Option<String> {
        let mut resp = self.http.get(url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.ok()? {
            body.extend_from_slice(&chunk);
            if body.len() as u64 > MAX_SUMS_BYTES {
                return None;
            }
        }
        Some(String::from_utf8_lossy(&body).into_owned())
    }
}

impl ReleaseSource for GithubClient {
    async fn latest_release(
        &self,
        repo: &RepoRef,
        query: &ReleaseQuery,
    ) -> Result<Release, MoltError> {
        // An empty prefix is falsy in git-updater: no filtering.
        let prefix = query.tag_prefix.as_deref().filter(|p| !p.is_empty());
        match self.find_release(repo, query.prerelease, prefix).await {
            Ok(Some(raw)) => Ok(raw.into_release()),
            Ok(None) | Err(MoltError::Http { status: 404, .. }) => {
                Err(self.not_found(repo, prefix).await)
            }
            Err(e) => Err(e),
        }
    }

    async fn releases_since(
        &self,
        repo: &RepoRef,
        query: &ReleaseQuery,
        installed_tag: &str,
    ) -> Result<Vec<Release>, MoltError> {
        let prefix = query.tag_prefix.as_deref().filter(|p| !p.is_empty());
        let path = Self::repo_path(repo, "/releases?per_page=30");
        let list: Option<Vec<RawRelease>> = match self.api_json(&path).await {
            Ok(l) => l,
            Err(MoltError::Http { status: 404, .. }) => {
                return Err(self.not_found(repo, prefix).await);
            }
            Err(e) => return Err(e),
        };
        Ok(list
            .unwrap_or_default()
            .into_iter()
            .filter(|r| {
                !r.is_draft()
                    && (query.prerelease || !r.is_prerelease())
                    && prefix.is_none_or(|p| r.tag().starts_with(p))
                    && cmp_version(r.tag(), installed_tag).is_gt()
            })
            .map(RawRelease::into_release)
            .collect())
    }

    async fn quota(&self, token: Option<&GithubToken>) -> Result<Quota, MoltError> {
        #[derive(Deserialize)]
        struct Core {
            limit: Option<u32>,
            remaining: Option<u32>,
            reset: Option<i64>,
        }
        #[derive(Deserialize)]
        struct Resources {
            core: Option<Core>,
        }
        #[derive(Deserialize)]
        struct Body {
            resources: Option<Resources>,
            rate: Option<Core>,
        }
        let url = self.api_url("/rate_limit");
        let body = self.api_get("/rate_limit", token).await?;
        let parsed: Body = serde_json::from_slice(&body).map_err(|_| not_json(&url))?;
        let core = parsed.resources.and_then(|r| r.core).or(parsed.rate);
        match core {
            Some(Core {
                limit: Some(limit),
                remaining: Some(remaining),
                reset: Some(reset),
            }) => Ok(Quota {
                limit,
                remaining,
                reset: Timestamp::from_unix_secs(reset),
                authenticated: self.token_for(token).is_some(),
            }),
            _ => Err(not_json(&url)),
        }
    }

    fn last_quota(&self) -> Option<Quota> {
        self.state().quota
    }

    fn set_token(&self, token: Option<GithubToken>) {
        self.state().token = token;
    }

    async fn download(
        &self,
        asset: &Asset,
        dest: &Path,
        progress: &(dyn Fn(DownloadProgress) + Send + Sync),
        cancel: &CancellationToken,
    ) -> Result<u64, MoltError> {
        let result = self
            .retry(&asset.download_url, Some(cancel), || {
                self.download_once(asset, dest, progress)
            })
            .await;
        if result.is_err() {
            // A partial file never survives (the retry above truncates it on its own).
            let _ = tokio::fs::remove_file(dest).await;
        }
        result
    }

    async fn checksum_from_release(
        &self,
        release: &Release,
        asset_name: &str,
    ) -> Result<Option<Expected>, MoltError> {
        for candidate in checksum_candidates(&release.assets, asset_name) {
            let Some(text) = self.fetch_sums_text(&candidate.download_url).await else {
                continue;
            };
            if let Some(digest) = parse_checksums(&text, &candidate.name, asset_name) {
                return Ok(Some(Expected {
                    digest,
                    checksums_file: Some(candidate.name.clone()),
                }));
            }
        }
        Ok(None)
    }
}

fn header_string(h: &HeaderMap, name: &HeaderName) -> Option<String> {
    h.get(name)?.to_str().ok().map(str::to_owned)
}

/// `owner` and `repo` come from the config; keep anything odd out of the path.
fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A 200 that isn't the JSON we asked for: a captive portal or a filtering proxy.
fn not_json(url: &str) -> MoltError {
    MoltError::Network {
        host: host_of(url),
        detail: "the reply was not the expected JSON".to_owned(),
        tls_untrusted: false,
    }
}

/// `host[:port]`, as git-updater names the unreachable host.
fn host_of(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(u) => match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_owned(),
            _ => url.to_owned(),
        },
        Err(_) => url.to_owned(),
    }
}

/// The innermost cause, which is what names the problem ("Connection refused").
fn root_cause(e: &(dyn std::error::Error + 'static)) -> String {
    let mut cur = e;
    while let Some(next) = cur.source() {
        cur = next;
    }
    cur.to_string()
}

fn network_error(e: &reqwest::Error, url: &str, tls_untrusted: bool) -> MoltError {
    let detail = if e.is_timeout() {
        "timed out".to_owned()
    } else {
        root_cause(e)
    };
    MoltError::Network {
        host: host_of(url),
        detail,
        tls_untrusted,
    }
}

/// Did the handshake fail because the certificate isn't trusted? That is a TLS-inspecting
/// proxy or EDR whose root isn't installed, and it never recovers on retry.
///
/// It is the verifier's own verdict, `rustls::CertificateError::UnknownIssuer`, found in
/// the error's source chain (R2 F13). An expired certificate, a wrong host name or a
/// revoked one also mention "certificate" but are a different problem with different
/// advice, and they get the ordinary retry.
///
/// One platform needs a second form. On macOS `rustls-platform-verifier` maps only
/// `errSecCreateChainFailed` to `UnknownIssuer`; a root nobody trusts evaluates to
/// `errSecNotTrusted` (-67843), which it reports as `CertificateError::Other` with the OS's
/// text ending in `: -67843` (measured on the macOS CI runner). The status code is what is
/// matched, not the word "certificate".
fn is_tls_untrusted(e: &reqwest::Error) -> bool {
    chain_has_unknown_issuer(e)
}

/// Security.framework's `errSecNotTrusted`, as it ends the text `rustls-platform-verifier`
/// builds for an error it has no rustls kind for.
const APPLE_NOT_TRUSTED: &str = ": -67843";

fn is_untrusted_verdict(e: &rustls::Error) -> bool {
    match e {
        rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer) => true,
        rustls::Error::InvalidCertificate(rustls::CertificateError::Other(other)) => {
            other.to_string().ends_with(APPLE_NOT_TRUSTED)
        }
        _ => false,
    }
}

fn chain_has_unknown_issuer(err: &(dyn std::error::Error + 'static)) -> bool {
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(err) = cur {
        if err
            .downcast_ref::<rustls::Error>()
            .is_some_and(is_untrusted_verdict)
        {
            return true;
        }
        // `io::Error::source` skips the error it wraps, and the TLS layer reports the
        // verifier's `rustls::Error` inside one. Look at what it holds ourselves.
        if let Some(inner) = err
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            && chain_has_unknown_issuer(inner)
        {
            return true;
        }
        cur = err.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::fmt;

    use rustls::CertificateError;

    use super::chain_has_unknown_issuer;

    /// One link of a source chain, like the layers reqwest and hyper put around a TLS error.
    #[derive(Debug)]
    struct Layer(&'static str, Option<Box<dyn Error + Send + Sync>>);

    impl fmt::Display for Layer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(self.0)
        }
    }

    impl Error for Layer {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            self.1.as_deref().map(|e| e as &(dyn Error + 'static))
        }
    }

    fn wrapped(cert: CertificateError) -> Layer {
        let tls = rustls::Error::InvalidCertificate(cert);
        // As the TLS connector reports it: the rustls error inside an io::Error.
        let io = std::io::Error::other(tls);
        Layer(
            "error sending request",
            Some(Box::new(Layer(
                "client error (Connect)",
                Some(Box::new(io)),
            ))),
        )
    }

    #[test]
    fn only_the_verifiers_unknown_issuer_counts_as_an_untrusted_certificate() {
        assert!(chain_has_unknown_issuer(&wrapped(
            CertificateError::UnknownIssuer
        )));
        // Each of these says "certificate" in its text and is something else (R2 F13).
        for other in [
            CertificateError::Expired,
            CertificateError::NotValidForName,
            CertificateError::Revoked,
            CertificateError::BadSignature,
        ] {
            let e = wrapped(other.clone());
            assert!(
                e.source()
                    .and_then(Error::source)
                    .is_some_and(|io| io.to_string().to_ascii_lowercase().contains("certificate")),
                "{other:?}: the text still mentions a certificate"
            );
            assert!(!chain_has_unknown_issuer(&e), "{other:?}");
        }
        // macOS reports an untrusted root as `Other`, carrying errSecNotTrusted (measured on
        // CI); another status code, or the same words with no code, is not that.
        let apple = |text: &str| {
            let tls =
                rustls::Error::InvalidCertificate(CertificateError::Other(rustls::OtherError(
                    std::sync::Arc::from(Box::<dyn Error + Send + Sync>::from(text.to_owned())),
                )));
            Layer(
                "error sending request",
                Some(Box::new(std::io::Error::other(tls))),
            )
        };
        assert!(chain_has_unknown_issuer(&apple(
            "\u{201c}some cert\u{201d} certificate is not trusted: -67843"
        )));
        assert!(!chain_has_unknown_issuer(&apple(
            "certificate has expired: -67818"
        )));
        assert!(!chain_has_unknown_issuer(&apple(
            "certificate is not trusted"
        )));
        // Wording alone proves nothing.
        let text_only = Layer("invalid peer certificate: UnknownIssuer", None);
        assert!(!chain_has_unknown_issuer(&text_only));
        assert!(!chain_has_unknown_issuer(&std::io::Error::other(
            "unknown issuer certificate"
        )));
    }
}
