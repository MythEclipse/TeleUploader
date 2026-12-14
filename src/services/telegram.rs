//! The Telegram bot pool.
//!
//! Telegram is the storage backend: every object is one or more documents in a private
//! chat, and a `file_id` is the only handle the Bot API gives back. This module owns the
//! upload path and the `file_id → download path` lookup.
//!
//! The retry structure is not decorative, and each piece exists because of a failure that
//! was observed:
//!
//! * The filename sent to Telegram is deliberately neutral. Telegram decides whether to
//!   re-encode by looking at the file **extension**, not at the method. A `.gif` uploaded
//!   even through `sendDocument` came back as H.264/MP4 — 220154 bytes of GIF89a in,
//!   34395 bytes of MP4 out — and serving that under `Content-Type: image/gif` corrupted
//!   every GIF download. Uploading the same bytes as `blob.bin` returned them
//!   byte-identical. Nothing downstream reads the name Telegram stores.
//! * A 429 marks that bot rate-limited for the `retry_after` window and retries on a
//!   different bot. Without the pool, one throttled bot would stall every upload.
//! * An empty pool throws before the retry loop. The original computed
//!   `Math.min(...[]) === Infinity` and slept `Infinity` ms, which Node clamps to ~1 ms, so
//!   all ten attempts burned in a hot spin before a confusing "failed after all retries".

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use moka::future::Cache;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::{Mutex, Semaphore};

/// How long a single Bot API call may take before it is treated as a timeout.
const TELEGRAM_API_TIMEOUT: Duration = Duration::from_secs(120);
/// Inner retries for a transient error on one bot.
const MAX_TRANSIENT_RETRIES: u32 = 3;
/// Outer attempts across all bots.
const MAX_OUTER_RETRIES: u32 = 10;
/// How long a resolved `file_path` stays cached.
const FILE_INFO_TTL: Duration = Duration::from_secs(3600);
/// The most `file_id → file_path` entries to retain.
///
/// The cache exists to skip a `getFile` round trip per stored part on a download, but an
/// unbounded cache is a memory leak the workload controls: each chunk of a large object is a
/// distinct `file_id`, so a busy tenant would grow it without limit. 100k entries is enough
/// to hold the hot set for every realistic object and still caps memory at a few tens of MB.
const FILE_INFO_CACHE_CAPACITY: u64 = 100_000;

/// The bytes to upload.
///
/// A path is streamed rather than buffered: a chunk is up to 19 MiB, and holding a few of
/// those per concurrent upload is the difference between a working service and an OOM.
#[derive(Debug, Clone)]
pub enum FileChunk {
    Bytes(bytes::Bytes),
    Path(PathBuf),
}

/// Where a stored chunk lives, as Telegram identifies it.
#[derive(Debug, Clone)]
pub struct ForwardResult {
    pub telegram_file_id: String,
    pub telegram_file_unique_id: String,
    pub storage_message_id: i64,
}

/// What `getFile` reports about a stored document.
#[derive(Debug, Clone)]
pub struct TelegramFileInfo {
    pub file_size: i64,
    pub mime_type: String,
    pub file_path: String,
    pub bot_token: String,
}

/// A failure from the Bot API, carrying whether a retry could help.
#[derive(Debug, Clone)]
pub struct TelegramError {
    pub message: String,
    /// Seconds to wait, when the API answered 429.
    pub retry_after: Option<u64>,
}

impl std::fmt::Display for TelegramError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TelegramError {}

impl TelegramError {
    /// Whether the message names a condition that a retry can clear.
    ///
    /// The list mirrors the TypeScript one: socket errors, gateway errors, and timeouts.
    /// It is a substring match on purpose — the Bot API surfaces these through several
    /// different shapes and matching on a parsed code would miss some.
    fn is_transient(&self) -> bool {
        const PATTERNS: &[&str] = &[
            "timeout",
            "timed out",
            "etimedout",
            "econnrefused",
            "econnreset",
            "5xx",
            "502",
            "503",
            "504",
            "bad gateway",
            "service unavailable",
            "gateway timeout",
            "socket hang up",
            "socket closed",
            "fetch failed",
            "network error",
            "network timeout",
            "api closed",
            "write epipe",
        ];
        let lowered = self.message.to_ascii_lowercase();
        PATTERNS.iter().any(|p| lowered.contains(p))
    }
}

/// The file name handed to Telegram for each send classification.
///
/// Media types keep an extension that makes Telegram parse the container correctly, because
/// `sendPhoto`/`sendVideo`/`sendAnimation` refuse a mismatch — a JPEG sent as `.bin` through
/// `sendPhoto` fails outright. Documents get `.bin`, which Telegram treats as opaque, and
/// that is what stops the re-encode.
pub fn neutral_upload_file_name(file_type: &str) -> &'static str {
    match file_type {
        "photo" => "upload.jpg",
        "video" | "animation" => "upload.mp4",
        "audio" => "upload.mp3",
        "voice" => "upload.ogg",
        "sticker" => "upload.webp",
        _ => "upload.bin",
    }
}

/// The Bot API method that stores each classification.
fn send_method(file_type: &str) -> &'static str {
    match file_type {
        "photo" => "sendPhoto",
        "audio" => "sendAudio",
        "video" => "sendVideo",
        "voice" => "sendVoice",
        "animation" => "sendAnimation",
        "sticker" => "sendSticker",
        _ => "sendDocument",
    }
}

/// The caption for each classification. Stickers reject captions entirely.
fn send_caption(file_type: &str, file_name: &str) -> Option<String> {
    match file_type {
        "sticker" => None,
        "document" => Some(format!("📁 {file_name}")),
        _ => Some(file_name.to_owned()),
    }
}

#[derive(Debug, Deserialize)]
struct ApiResponse {
    ok: bool,
    result: Option<Value>,
    description: Option<String>,
    parameters: Option<Value>,
}

/// One bot and its upload slot.
struct BotEntry {
    index: usize,
    token: String,
    /// Bounds in-flight calls to this bot, matching `TELEGRAM_BOT_CONCURRENCY`.
    permits: Arc<Semaphore>,
    /// Epoch seconds until which this bot must not be used. 0 means available.
    rate_limited_until: Mutex<u64>,
    /// Number of uploads currently queued or running, for load-based selection.
    pending: Mutex<usize>,
}

/// The pool of bots sharing the storage chat.
///
/// `Clone` is cheap and shares everything: the bot entries are behind `Arc`, `reqwest::Client`
/// is an `Arc` internally, and the `moka` cache clones to the same underlying cache. It exists
/// so a streaming response can own a handle to the pool for its lifetime.
#[derive(Clone)]
pub struct BotPool {
    bots: Vec<Arc<BotEntry>>,
    chat_id: i64,
    http: reqwest::Client,
    file_info_cache: Cache<String, TelegramFileInfo>,
}

impl BotPool {
    /// Builds the pool from the configured tokens.
    ///
    /// An empty token list is allowed: the pool is inert rather than fatal, because the
    /// HTTP server and the migrator both construct the container and neither needs
    /// Telegram. `forward_to_storage` refuses instead, which is the first place the
    /// absence actually matters.
    pub fn new(tokens: Vec<String>, concurrency: usize, chat_id: i64) -> Self {
        let mut seen = std::collections::HashSet::new();
        let unique: Vec<String> = tokens
            .into_iter()
            .filter(|t| !t.is_empty() && seen.insert(t.clone()))
            .collect();

        let permits = concurrency.max(1);

        let bots = unique
            .into_iter()
            .enumerate()
            .map(|(index, token)| {
                Arc::new(BotEntry {
                    index,
                    token,
                    permits: Arc::new(Semaphore::new(permits)),
                    rate_limited_until: Mutex::new(0),
                    pending: Mutex::new(0),
                })
            })
            .collect();

        Self {
            bots,
            chat_id,
            http: reqwest::Client::builder()
                .timeout(TELEGRAM_API_TIMEOUT)
                .build()
                .expect("the HTTP client builder accepts a static timeout"),
            file_info_cache: Cache::builder()
                .time_to_live(FILE_INFO_TTL)
                .max_capacity(FILE_INFO_CACHE_CAPACITY)
                .build(),
        }
    }

    /// The number of bots in the pool.
    pub fn size(&self) -> usize {
        self.bots.len()
    }

    /// The pool's total upload concurrency.
    pub fn effective_concurrency(&self) -> usize {
        self.bots.len() * self.bots.first().map(|b| b.permits.available_permits()).unwrap_or(0)
    }

    fn now_epoch_seconds() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    /// Picks the least-loaded bot that is neither rate-limited nor already tried.
    async fn select_bot(&self, skip: &std::collections::HashSet<usize>) -> Option<Arc<BotEntry>> {
        let now = Self::now_epoch_seconds();
        let mut best: Option<(usize, Arc<BotEntry>)> = None;

        for bot in &self.bots {
            if skip.contains(&bot.index) {
                continue;
            }
            if *bot.rate_limited_until.lock().await > now {
                continue;
            }
            let pending = *bot.pending.lock().await;
            if best.as_ref().is_none_or(|(best_pending, _)| pending < *best_pending) {
                best = Some((pending, Arc::clone(bot)));
            }
        }

        best.map(|(_, bot)| bot)
    }

    /// Sends one Bot API request and maps a non-OK body to an error.
    async fn call_api(
        &self,
        bot: &BotEntry,
        method: &str,
        form: reqwest::multipart::Form,
    ) -> Result<Value, TelegramError> {
        let url = format!("https://api.telegram.org/bot{}/{method}", bot.token);

        let response = self
            .http
            .post(&url)
            .multipart(form)
            .send()
            .await
            .map_err(|e| TelegramError {
                message: format!("telegram transport error: {e}"),
                retry_after: None,
            })?;

        let status = response.status();
        let text = response.text().await.unwrap_or_default();

        let parsed: ApiResponse = serde_json::from_str(&text).unwrap_or(ApiResponse {
            ok: false,
            result: None,
            description: Some(text.clone()),
            parameters: None,
        });

        if parsed.ok {
            return parsed.result.ok_or_else(|| TelegramError {
                message: format!("telegram {method} returned ok without a result"),
                retry_after: None,
            });
        }

        // A 429 carries `parameters.retry_after`; the plain-text form is the fallback
        // because older responses only put it in the description.
        let retry_after = parsed
            .parameters
            .as_ref()
            .and_then(|p| p.get("retry_after"))
            .and_then(|v| v.as_u64())
            .or_else(|| {
                let description = parsed.description.clone().unwrap_or_default();
                let lowered = description.to_ascii_lowercase();
                let position = lowered.find("retry after")?;
                lowered[position..]
                    .split_whitespace()
                    .find_map(|word| word.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<u64>().ok())
            });

        Err(TelegramError {
            message: format!(
                "telegram {method} failed ({status}): {}",
                parsed.description.unwrap_or_else(|| "no description".to_owned())
            ),
            retry_after,
        })
    }

    /// Uploads a chunk to the storage chat.
    ///
    /// The chunk is uploaded by whichever bot is least loaded, retried on a different bot
    /// when the first one is throttled or fails transiently.
    pub async fn forward_to_storage(
        &self,
        chunk: FileChunk,
        file_name: &str,
        file_type: &str,
    ) -> Result<ForwardResult, TelegramError> {
        if self.bots.is_empty() {
            return Err(TelegramError {
                message: "No bot tokens configured (BOT_TOKENS / BOT_TOKEN / ADDITIONAL_BOT_TOKENS); \
                          cannot forward files to Telegram storage."
                    .to_owned(),
                retry_after: None,
            });
        }

        let upload_name = neutral_upload_file_name(file_type);
        let method = send_method(file_type);
        let caption = send_caption(file_type, file_name);

        let mut attempted: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut transient_attempts: u32 = 0;
        let mut last_error: Option<TelegramError> = None;

        for _ in 0..MAX_OUTER_RETRIES {
            let Some(bot) = self.select_bot(&attempted).await else {
                if !attempted.is_empty() {
                    // Every usable bot was tried and failed; give them a moment.
                    tokio::time::sleep(Duration::from_millis(5000)).await;
                    attempted.clear();
                    continue;
                }

                // Every bot is rate-limited. Wait for the shortest cooldown.
                let now = Self::now_epoch_seconds();
                let mut earliest = u64::MAX;
                for candidate in &self.bots {
                    let until = *candidate.rate_limited_until.lock().await;
                    if until > 0 && until < earliest {
                        earliest = until;
                    }
                }
                let wait_ms = if earliest == u64::MAX {
                    1000
                } else {
                    (earliest.saturating_sub(now)).saturating_mul(1000).max(1000)
                };
                tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                attempted.clear();
                continue;
            };

            attempted.insert(bot.index);

            {
                let mut pending = bot.pending.lock().await;
                *pending += 1;
            }
            let _permit = bot.permits.acquire().await;

            let mut inner_retry = 0u32;
            let outcome = loop {
                // The multipart body is rebuilt per attempt: a `Form` is consumed by `send`.
                let form = match self.build_form(chunk.clone(), upload_name, caption.as_deref()).await {
                    Ok(form) => form,
                    Err(error) => break Err(error),
                };

                match self.call_api(&bot, method, form).await {
                    Ok(result) => break Ok(result),
                    Err(error) => {
                        if let Some(seconds) = error.retry_after {
                            *bot.rate_limited_until.lock().await = Self::now_epoch_seconds() + seconds;
                            break Err(error);
                        }
                        if inner_retry < MAX_TRANSIENT_RETRIES && error.is_transient() {
                            let backoff = Duration::from_millis((1000u64 << inner_retry).min(10_000));
                            tokio::time::sleep(backoff).await;
                            inner_retry += 1;
                            continue;
                        }
                        break Err(error);
                    }
                }
            };

            {
                let mut pending = bot.pending.lock().await;
                *pending = pending.saturating_sub(1);
            }

            match outcome {
                Ok(result) => {
                    let uploaded = extract_uploaded_file(&result, file_type);
                    let message_id =
                        result
                            .get("message_id")
                            .and_then(|v| v.as_i64())
                            .ok_or_else(|| TelegramError {
                                message: "telegram response had no message_id".to_owned(),
                                retry_after: None,
                            })?;

                    return Ok(ForwardResult {
                        telegram_file_id: uploaded
                            .as_ref()
                            .and_then(|f| f.get("file_id"))
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_owned(),
                        telegram_file_unique_id: uploaded
                            .as_ref()
                            .and_then(|f| f.get("file_unique_id"))
                            .and_then(|v| v.as_str())
                            .unwrap_or_default()
                            .to_owned(),
                        storage_message_id: message_id,
                    });
                }
                Err(error) => {
                    if error.retry_after.is_some() {
                        last_error = Some(error);
                        continue;
                    }
                    if transient_attempts < MAX_TRANSIENT_RETRIES && error.is_transient() {
                        transient_attempts += 1;
                        last_error = Some(error);
                        continue;
                    }
                    return Err(error);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| TelegramError {
            message: "Failed to forward file after all retries".to_owned(),
            retry_after: None,
        }))
    }

    /// Builds the multipart body for one upload attempt.
    async fn build_form(
        &self,
        chunk: FileChunk,
        upload_name: &str,
        caption: Option<&str>,
    ) -> Result<reqwest::multipart::Form, TelegramError> {
        let part = match chunk {
            FileChunk::Bytes(bytes) => {
                let length = bytes.len() as u64;
                reqwest::multipart::Part::stream_with_length(bytes, length).file_name(upload_name.to_owned())
            }
            FileChunk::Path(path) => {
                let file = tokio::fs::File::open(&path).await.map_err(|e| TelegramError {
                    message: format!("cannot open {} for upload: {e}", path.display()),
                    retry_after: None,
                })?;
                let length = file.metadata().await.map(|m| m.len()).unwrap_or(0);
                let stream = tokio_util::io::ReaderStream::new(file);
                reqwest::multipart::Part::stream_with_length(reqwest::Body::wrap_stream(stream), length)
                    .file_name(upload_name.to_owned())
            }
        };

        let mut form = reqwest::multipart::Form::new()
            .text("chat_id", self.chat_id.to_string())
            .part("document", part);

        if let Some(caption) = caption {
            form = form.text("caption", caption.to_owned());
        }

        Ok(form)
    }

    /// Resolves a `file_id` to its download path, cached for an hour.
    ///
    /// The mapping is stable for the lifetime of a file, so caching it removes a Bot API
    /// round-trip from every S3 GET and HEAD of the same object. Every bot is tried,
    /// because only the bot that uploaded a document may download it.
    pub async fn get_file_info(&self, telegram_file_id: &str) -> Result<TelegramFileInfo, TelegramError> {
        if self.bots.is_empty() {
            return Err(TelegramError {
                message: "No bot tokens configured (BOT_TOKENS / BOT_TOKEN / ADDITIONAL_BOT_TOKENS); \
                          cannot resolve Telegram file info."
                    .to_owned(),
                retry_after: None,
            });
        }

        let cache_key = format!("file_info_{telegram_file_id}");
        if let Some(cached) = self.file_info_cache.get(&cache_key).await {
            return Ok(cached);
        }

        let mut last_error: Option<TelegramError> = None;

        for bot in &self.bots {
            let mut retry = 0u32;
            loop {
                let form = reqwest::multipart::Form::new().text("file_id", telegram_file_id.to_owned());

                match self.call_api(bot, "getFile", form).await {
                    Ok(result) => {
                        let info = TelegramFileInfo {
                            file_size: result.get("file_size").and_then(|v| v.as_i64()).unwrap_or(0),
                            mime_type: result
                                .get("mime_type")
                                .and_then(|v| v.as_str())
                                .unwrap_or("application/octet-stream")
                                .to_owned(),
                            file_path: result
                                .get("file_path")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default()
                                .to_owned(),
                            bot_token: bot.token.clone(),
                        };
                        self.file_info_cache.insert(cache_key.clone(), info.clone()).await;
                        return Ok(info);
                    }
                    Err(error) => {
                        let lowered = error.message.to_ascii_lowercase();
                        // These two mean this bot cannot serve the file at all, so a
                        // retry on the same bot is pointless.
                        if lowered.contains("wrong file_id") || lowered.contains("file is temporarily unavailable") {
                            last_error = Some(error);
                            break;
                        }
                        if retry < MAX_TRANSIENT_RETRIES && error.is_transient() {
                            let backoff = Duration::from_millis((1000u64 << (retry + 1)).min(5000));
                            tokio::time::sleep(backoff).await;
                            retry += 1;
                            // Kept so a later bot's success is not the only evidence: if
                            // every bot fails transiently, this is the error reported.
                            continue;
                        }
                        last_error = Some(error);
                        break;
                    }
                }
            }
        }

        Err(last_error.unwrap_or_else(|| TelegramError {
            message: format!("no bot could resolve file info for {telegram_file_id}"),
            retry_after: None,
        }))
    }

    /// Downloads a stored document's bytes from the Bot API file server.
    ///
    /// The download host is derived from the owning bot's token, so this goes through the
    /// same bot that `get_file_info` reported.
    pub async fn download_file(&self, info: &TelegramFileInfo) -> Result<reqwest::Response, TelegramError> {
        self.download_file_partial(info, None).await
    }

    /// Opens a stored document, optionally asking for a byte range.
    async fn download_file_partial(
        &self,
        info: &TelegramFileInfo,
        range: Option<(u64, u64)>,
    ) -> Result<reqwest::Response, TelegramError> {
        let url = format!("https://api.telegram.org/file/bot{}/{}", info.bot_token, info.file_path);

        let mut request = self.http.get(&url);
        if let Some((start, end)) = range {
            request = request.header("range", format!("bytes={start}-{end}"));
        }

        let response = request.send().await.map_err(|e| TelegramError {
            message: format!("telegram file download failed: {e}"),
            retry_after: None,
        })?;

        if !response.status().is_success() {
            return Err(TelegramError {
                message: format!("telegram file download returned {}", response.status()),
                retry_after: None,
            });
        }

        Ok(response)
    }

    /// Downloads a stored document into memory.
    pub async fn download_to_bytes(&self, info: &TelegramFileInfo) -> Result<Vec<u8>, TelegramError> {
        let response = self.download_file(info).await?;
        collect_body(response).await
    }

    /// Downloads a byte range of a stored document.
    ///
    /// Telegram's file endpoint honours `Range`, so seeking into a 19 MiB chunk costs one
    /// request for the bytes actually wanted instead of a whole-chunk download and decode.
    /// When the endpoint answers `200` rather than `206` it ignored the header, in which
    /// case the full body is read and sliced: still the requested bytes, just at the old
    /// cost. Only callers that know the bytes are stored raw can use this — a gzip part has
    /// no offset mapping.
    pub async fn download_byte_range(
        &self,
        info: &TelegramFileInfo,
        start: u64,
        length: u64,
    ) -> Result<Vec<u8>, TelegramError> {
        if length == 0 {
            return Ok(Vec::new());
        }

        let end = start.saturating_add(length - 1);
        let response = self.download_file_partial(info, Some((start, end))).await?;
        let partial = response.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        let body = collect_body(response).await?;

        if partial {
            return Ok(body);
        }

        // The server sent the whole document. Slice it, and say so rather than returning a
        // short answer if the range starts past the end of what it holds.
        let from = start as usize;
        let to = from.saturating_add(length as usize).min(body.len());
        if from >= body.len() {
            return Err(TelegramError {
                message: format!(
                    "telegram returned {} bytes, fewer than the requested range started at {from}",
                    body.len()
                ),
                retry_after: None,
            });
        }

        Ok(body[from..to].to_vec())
    }
}

/// Reads a downloaded response into memory.
///
/// Deliberately not pre-sized from `file_size`: that number comes from the response, and
/// reserving it up front would let a wrong or hostile size claim allocate memory the body
/// never fills. The buffer grows as bytes actually arrive.
async fn collect_body(response: reqwest::Response) -> Result<Vec<u8>, TelegramError> {
    let mut stream = response.bytes_stream();
    let mut buffer = Vec::new();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| TelegramError {
            message: format!("telegram file stream failed: {e}"),
            retry_after: None,
        })?;
        buffer.extend_from_slice(&chunk);
    }

    Ok(buffer)
}

/// Finds the uploaded file reference in a send response.
///
/// Telegram puts it under a key named after the media type, and `photo` is an array of
/// sizes with the largest last.
fn extract_uploaded_file(result: &Value, file_type: &str) -> Option<Value> {
    for key in [
        "document",
        "video",
        "audio",
        "voice",
        "animation",
        "sticker",
        "video_note",
    ] {
        if let Some(value) = result.get(key) {
            return Some(value.clone());
        }
    }
    if let Some(photo) = result.get("photo").and_then(|p| p.as_array()) {
        return photo.last().cloned();
    }
    result.get(file_type).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retry_shares_the_upload_buffer() {
        let payload = bytes::Bytes::from(vec![42; 4096]);
        let chunk = FileChunk::Bytes(payload.clone());
        let FileChunk::Bytes(retry) = chunk.clone() else {
            unreachable!()
        };
        assert_eq!(retry.as_ptr(), payload.as_ptr());
        assert_eq!(retry, payload);

        let pool = BotPool::new(Vec::new(), 1, 42);
        for attempt in [chunk.clone(), chunk] {
            let form = pool.build_form(attempt, "upload.bin", None).await.unwrap();
            let mut request = reqwest::Client::new()
                .post("http://localhost/")
                .multipart(form)
                .build()
                .unwrap();
            let body = request.body_mut().take().unwrap();
            let data = http_body_util::BodyExt::collect(body).await.unwrap().to_bytes();
            assert_eq!(request.headers()["content-length"], data.len().to_string());
            assert!(data.windows(payload.len()).any(|window| window == payload));
        }
    }

    #[test]
    fn documents_get_an_opaque_extension() {
        assert_eq!(neutral_upload_file_name("document"), "upload.bin");
        assert_eq!(neutral_upload_file_name("video_note"), "upload.bin");
        assert_eq!(neutral_upload_file_name("unknown"), "upload.bin");
    }

    #[test]
    fn media_types_keep_their_container() {
        assert_eq!(neutral_upload_file_name("photo"), "upload.jpg");
        assert_eq!(neutral_upload_file_name("video"), "upload.mp4");
        assert_eq!(neutral_upload_file_name("animation"), "upload.mp4");
        assert_eq!(neutral_upload_file_name("audio"), "upload.mp3");
        assert_eq!(neutral_upload_file_name("voice"), "upload.ogg");
        assert_eq!(neutral_upload_file_name("sticker"), "upload.webp");
    }

    #[test]
    fn stickers_have_no_caption() {
        assert_eq!(send_caption("sticker", "a.webp"), None);
        assert_eq!(send_caption("document", "a.pdf").as_deref(), Some("📁 a.pdf"));
        assert_eq!(send_caption("photo", "a.jpg").as_deref(), Some("a.jpg"));
    }

    #[test]
    fn transient_classification_matches_socket_failures() {
        let transient = TelegramError {
            message: "read ECONNRESET".to_owned(),
            retry_after: None,
        };
        assert!(transient.is_transient());

        let permanent = TelegramError {
            message: "Bad Request: wrong file_id".to_owned(),
            retry_after: None,
        };
        assert!(!permanent.is_transient());
    }

    #[test]
    fn empty_pool_is_inert_but_present() {
        let pool = BotPool::new(Vec::new(), 1, -100);
        assert_eq!(pool.size(), 0);
    }

    #[test]
    fn duplicate_tokens_collapse() {
        let pool = BotPool::new(vec!["a".to_owned(), "a".to_owned(), "b".to_owned()], 2, -100);
        assert_eq!(pool.size(), 2);
    }
}
