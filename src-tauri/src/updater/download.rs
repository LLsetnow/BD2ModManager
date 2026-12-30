use super::commands::DownloadEvent;
use super::mod_preview::ModPreviewUpdateError;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as AsyncMutex, RwLock};

const DEFAULT_CHUNK_SIZE: u64 = 4 * 1024 * 1024;
const MAX_CONCURRENCY: usize = 6;
const WRITE_BUFFER_SIZE: usize = 256 * 1024;
const HASH_BUFFER_SIZE: usize = 1024 * 1024;
const PROGRESS_FLUSH_BYTES: u64 = 256 * 1024;
const PROGRESS_FLUSH_INTERVAL: Duration = Duration::from_millis(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const PROBE_ATTEMPTS: usize = 4;
const CHUNK_MAX_RETRIES: usize = 4;
const SINGLE_STREAM_ATTEMPTS: usize = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DownloadMeta {
    expected_hash: String,
    total_size: u64,
    chunk_size: u64,
    completed: Vec<bool>,
}

struct DownloadConfig {
    chunk_size: u64,
    concurrency: usize,
    retry_delay: Duration,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            chunk_size: DEFAULT_CHUNK_SIZE,
            concurrency: MAX_CONCURRENCY,
            retry_delay: Duration::from_millis(800),
        }
    }
}

struct ProgressReporter {
    pending: AtomicU64,
    last_flush: Mutex<Instant>,
    emit: Arc<dyn Fn(DownloadEvent) + Send + Sync>,
}

impl ProgressReporter {
    fn new(emit: Arc<dyn Fn(DownloadEvent) + Send + Sync>) -> Self {
        Self {
            pending: AtomicU64::new(0),
            last_flush: Mutex::new(Instant::now()),
            emit,
        }
    }

    fn emit_started(&self, total_size: Option<u64>) {
        self.pending.store(0, Ordering::Relaxed);
        if let Ok(mut last) = self.last_flush.lock() {
            *last = Instant::now();
        }
        (self.emit)(DownloadEvent::Started { total_size });
    }

    fn emit_immediate(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        self.send_bytes(bytes);
        if let Ok(mut last) = self.last_flush.lock() {
            *last = Instant::now();
        }
    }

    fn add(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let total_pending = self.pending.fetch_add(bytes, Ordering::Relaxed) + bytes;
        let should_flush = if total_pending >= PROGRESS_FLUSH_BYTES {
            true
        } else if let Ok(last) = self.last_flush.try_lock() {
            last.elapsed() >= PROGRESS_FLUSH_INTERVAL
        } else {
            false
        };
        if should_flush {
            self.flush();
        }
    }

    fn flush(&self) {
        let bytes = self.pending.swap(0, Ordering::Relaxed);
        if bytes > 0 {
            self.send_bytes(bytes);
            if let Ok(mut last) = self.last_flush.lock() {
                *last = Instant::now();
            }
        }
    }

    fn send_bytes(&self, mut bytes: u64) {
        while bytes > 0 {
            let chunk = bytes.min(usize::MAX as u64) as usize;
            (self.emit)(DownloadEvent::Progress { chunk_length: chunk });
            bytes -= chunk as u64;
        }
    }
}

pub(crate) fn format_error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![error.to_string()];
    let mut current = error.source();
    while let Some(source) = current {
        let text = source.to_string();
        if !parts.last().is_some_and(|prev| prev.contains(&text)) {
            parts.push(text);
        }
        current = source.source();
    }
    parts.join(": ")
}

fn meta_path_for(download_path: &Path) -> PathBuf {
    let mut name = download_path.as_os_str().to_os_string();
    name.push(".json");
    PathBuf::from(name)
}

fn chunk_count(total_size: u64, chunk_size: u64) -> usize {
    if total_size == 0 {
        return 0;
    }
    total_size.div_ceil(chunk_size) as usize
}

fn chunk_bounds(index: usize, total_size: u64, chunk_size: u64) -> (u64, u64) {
    let start = index as u64 * chunk_size;
    let end = (start + chunk_size - 1).min(total_size - 1);
    (start, end)
}

fn parse_content_range_total(header: &str) -> Option<u64> {
    let (_, total) = header.trim().split_once('/')?;
    if total == "*" {
        return None;
    }
    let parsed = total.trim().parse::<u64>().ok()?;
    (parsed > 0).then_some(parsed)
}

fn save_error(path: &Path, source: std::io::Error) -> ModPreviewUpdateError {
    ModPreviewUpdateError::SaveFailed {
        path: path.to_string_lossy().into_owned(),
        source,
    }
}

async fn hash_file(path: PathBuf) -> Result<Option<String>, ModPreviewUpdateError> {
    tokio::task::spawn_blocking(move || {
        let file = match std::fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(save_error(&path, source)),
        };
        let mut reader = BufReader::with_capacity(HASH_BUFFER_SIZE, file);
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; HASH_BUFFER_SIZE];
        loop {
            let read = reader.read(&mut buf).map_err(|source| save_error(&path, source))?;
            if read == 0 {
                break;
            }
            hasher.update(&buf[..read]);
        }
        Ok(Some(format!("{:x}", hasher.finalize())))
    })
    .await
    .map_err(|error| ModPreviewUpdateError::DownloadFailed {
        reason: error.to_string(),
    })?
}

fn persist_meta(meta_path: &Path, meta: &DownloadMeta) -> Result<(), ModPreviewUpdateError> {
    let bytes = serde_json::to_vec(meta).map_err(|error| ModPreviewUpdateError::DownloadFailed {
        reason: error.to_string(),
    })?;
    let mut temp_name = meta_path.as_os_str().to_os_string();
    temp_name.push(".tmp");
    let temp_path = PathBuf::from(temp_name);
    std::fs::write(&temp_path, &bytes).map_err(|source| save_error(&temp_path, source))?;
    std::fs::rename(&temp_path, meta_path).map_err(|source| save_error(meta_path, source))?;
    Ok(())
}

fn load_valid_meta(
    meta_path: &Path,
    download_path: &Path,
    expected_hash: &str,
    total_size: u64,
) -> Option<DownloadMeta> {
    let bytes = std::fs::read(meta_path).ok()?;
    let meta: DownloadMeta = serde_json::from_slice(&bytes).ok()?;
    if !meta.expected_hash.eq_ignore_ascii_case(expected_hash)
        || meta.total_size != total_size
        || meta.chunk_size == 0
    {
        return None;
    }
    if meta.completed.len() != chunk_count(total_size, meta.chunk_size) {
        return None;
    }
    let file_len = std::fs::metadata(download_path).ok()?.len();
    if file_len != total_size {
        return None;
    }
    Some(meta)
}

fn write_slice_at(
    file: &Arc<Mutex<std::fs::File>>,
    path: &Path,
    offset: u64,
    data: &[u8],
) -> Result<(), ModPreviewUpdateError> {
    let mut guard = file.lock().map_err(|_| ModPreviewUpdateError::DownloadFailed {
        reason: "Download file lock poisoned".into(),
    })?;
    guard
        .seek(SeekFrom::Start(offset))
        .and_then(|_| guard.write_all(data))
        .map_err(|source| save_error(path, source))
}

fn build_request(client: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
    let mut request = client.get(url).header("User-Agent", "BD2ModManager");
    if url.starts_with("https://api.github.com/") {
        request = request.header("Accept", "application/octet-stream");
    }
    request
}

enum ProbeResult {
    RangeSupported {
        final_url: String,
        total_size: u64,
    },
    SingleStream(reqwest::Response),
}

async fn probe_download(
    client: &reqwest::Client,
    download_urls: &[&str],
    retry_delay: Duration,
) -> Result<ProbeResult, ModPreviewUpdateError> {
    let mut last_error: Option<ModPreviewUpdateError> = None;
    for attempt in 0..PROBE_ATTEMPTS {
        let url = download_urls[attempt % download_urls.len()];
        if attempt > 0 && !retry_delay.is_zero() {
            tokio::time::sleep(retry_delay * attempt as u32).await;
        }
        let response = match build_request(client, url)
            .header(reqwest::header::RANGE, "bytes=0-0")
            .send()
            .await
            .and_then(|resp| resp.error_for_status())
        {
            Ok(resp) => resp,
            Err(error) => {
                log::warn!(
                    "Tool probe attempt {}/{} failed for {}: {}",
                    attempt + 1,
                    PROBE_ATTEMPTS,
                    url,
                    format_error_chain(&error)
                );
                last_error = Some(ModPreviewUpdateError::DownloadFailed {
                    reason: format_error_chain(&error),
                });
                continue;
            }
        };

        if response.status() == reqwest::StatusCode::PARTIAL_CONTENT {
            let total_size = response
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                .and_then(parse_content_range_total);
            if let Some(total_size) = total_size {
                let final_url = response.url().to_string();
                drop(response);
                return Ok(ProbeResult::RangeSupported {
                    final_url,
                    total_size,
                });
            }
        }
        return Ok(ProbeResult::SingleStream(response));
    }

    Err(last_error.unwrap_or_else(|| ModPreviewUpdateError::DownloadFailed {
        reason: "Failed to probe download URL".into(),
    }))
}

async fn refresh_final_url(
    client: &reqwest::Client,
    download_urls: &[&str],
    retry_delay: Duration,
) -> Option<String> {
    match probe_download(client, download_urls, retry_delay).await {
        Ok(ProbeResult::RangeSupported { final_url, .. }) => Some(final_url),
        _ => None,
    }
}

async fn download_single_stream(
    client: &reqwest::Client,
    download_urls: &[&str],
    initial_response: Option<reqwest::Response>,
    download_path: &Path,
    expected_hash: &str,
    reporter: &ProgressReporter,
    retry_delay: Duration,
) -> Result<(), ModPreviewUpdateError> {
    let mut pending_initial = initial_response;
    let mut last_error: Option<ModPreviewUpdateError> = None;

    for attempt in 0..SINGLE_STREAM_ATTEMPTS {
        let response = if let Some(resp) = pending_initial.take() {
            resp
        } else {
            let url = download_urls[attempt % download_urls.len()];
            if attempt > 0 && !retry_delay.is_zero() {
                tokio::time::sleep(retry_delay * attempt as u32).await;
            }
            match build_request(client, url)
                .send()
                .await
                .and_then(|resp| resp.error_for_status())
            {
                Ok(resp) => resp,
                Err(error) => {
                    log::warn!(
                        "Single-stream attempt {}/{} failed for {}: {}",
                        attempt + 1,
                        SINGLE_STREAM_ATTEMPTS,
                        url,
                        format_error_chain(&error)
                    );
                    last_error = Some(ModPreviewUpdateError::DownloadFailed {
                        reason: format_error_chain(&error),
                    });
                    continue;
                }
            }
        };

        reporter.emit_started(response.content_length());
        let path_owned = download_path.to_path_buf();
        let file = std::fs::File::create(&path_owned).map_err(|source| save_error(&path_owned, source))?;
        let writer = Arc::new(Mutex::new(BufWriter::with_capacity(WRITE_BUFFER_SIZE, file)));
        let mut hasher = Sha256::new();
        let mut stream = response.bytes_stream();
        let mut stream_error = None;

        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(chunk) => {
                    hasher.update(&chunk);
                    let len = chunk.len() as u64;
                    let writer_clone = Arc::clone(&writer);
                    let path_clone = path_owned.clone();
                    tokio::task::spawn_blocking(move || {
                        let mut guard = writer_clone.lock().map_err(|_| {
                            ModPreviewUpdateError::DownloadFailed {
                                reason: "Writer lock poisoned".into(),
                            }
                        })?;
                        guard.write_all(&chunk).map_err(|source| save_error(&path_clone, source))
                    })
                    .await
                    .map_err(|error| ModPreviewUpdateError::DownloadFailed {
                        reason: error.to_string(),
                    })??;
                    reporter.add(len);
                }
                Err(error) => {
                    stream_error = Some(ModPreviewUpdateError::DownloadFailed {
                        reason: format_error_chain(&error),
                    });
                    break;
                }
            }
        }

        if let Some(error) = stream_error {
            drop(writer);
            let _ = tokio::fs::remove_file(download_path).await;
            last_error = Some(error);
            continue;
        }

        let writer_clone = Arc::clone(&writer);
        let path_clone = path_owned.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = writer_clone.lock().map_err(|_| {
                ModPreviewUpdateError::DownloadFailed {
                    reason: "Writer lock poisoned".into(),
                }
            })?;
            guard.flush().map_err(|source| save_error(&path_clone, source))
        })
        .await
        .map_err(|error| ModPreviewUpdateError::DownloadFailed {
            reason: error.to_string(),
        })??;
        drop(writer);
        reporter.flush();

        if !format!("{:x}", hasher.finalize()).eq_ignore_ascii_case(expected_hash) {
            let _ = tokio::fs::remove_file(download_path).await;
            return Err(ModPreviewUpdateError::DownloadFailed {
                reason: "The downloaded file does not match the release hash".into(),
            });
        }

        return Ok(());
    }

    Err(last_error.unwrap_or_else(|| ModPreviewUpdateError::DownloadFailed {
        reason: "Download failed".into(),
    }))
}

#[allow(clippy::too_many_arguments)]
async fn download_chunk(
    client: &reqwest::Client,
    active_url: &RwLock<String>,
    download_urls: &[String],
    file: &Arc<Mutex<std::fs::File>>,
    download_path: &Path,
    start: u64,
    end: u64,
    reporter: &ProgressReporter,
    retry_delay: Duration,
) -> Result<(), ModPreviewUpdateError> {
    let expected_len = end - start + 1;
    let mut reported_for_chunk: u64 = 0;
    let mut last_error: Option<ModPreviewUpdateError> = None;

    for attempt in 0..CHUNK_MAX_RETRIES {
        if attempt > 0 && !retry_delay.is_zero() {
            tokio::time::sleep(retry_delay * attempt as u32).await;
        }

        let url = if attempt == 0 {
            active_url.read().await.clone()
        } else {
            let fallback_refs: Vec<&str> = download_urls.iter().map(String::as_str).collect();
            if let Some(refreshed) = refresh_final_url(client, &fallback_refs, Duration::ZERO).await {
                *active_url.write().await = refreshed.clone();
                refreshed
            } else {
                download_urls[attempt % download_urls.len()].clone()
            }
        };

        let range_header = format!("bytes={start}-{end}");
        let response = match build_request(client, &url)
            .header(reqwest::header::RANGE, &range_header)
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(error) => {
                log::warn!(
                    "Chunk {start}-{end} attempt {}/{} connect failed: {}",
                    attempt + 1,
                    CHUNK_MAX_RETRIES,
                    format_error_chain(&error)
                );
                last_error = Some(ModPreviewUpdateError::DownloadFailed {
                    reason: format_error_chain(&error),
                });
                continue;
            }
        };

        if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            let status = response.status();
            log::warn!(
                "Chunk {start}-{end} attempt {}/{} returned unexpected status {}",
                attempt + 1,
                CHUNK_MAX_RETRIES,
                status
            );
            last_error = Some(ModPreviewUpdateError::DownloadFailed {
                reason: format!("Unexpected HTTP status {status} for range {range_header}"),
            });
            continue;
        }

        let mut stream = response.bytes_stream();
        let mut written: u64 = 0;
        let mut flushed: u64 = 0;
        let mut buffer = Vec::with_capacity(WRITE_BUFFER_SIZE);
        let mut stream_err = None;

        while let Some(piece) = stream.next().await {
            match piece {
                Ok(bytes) => {
                    if written + bytes.len() as u64 > expected_len {
                        stream_err = Some(ModPreviewUpdateError::DownloadFailed {
                            reason: format!(
                                "Range {range_header} returned more bytes than expected"
                            ),
                        });
                        break;
                    }
                    buffer.extend_from_slice(&bytes);
                    written += bytes.len() as u64;
                    if written > reported_for_chunk {
                        reporter.add(written - reported_for_chunk);
                        reported_for_chunk = written;
                    }
                    if buffer.len() >= WRITE_BUFFER_SIZE {
                        let offset = start + flushed;
                        let chunk_buf = std::mem::replace(
                            &mut buffer,
                            Vec::with_capacity(WRITE_BUFFER_SIZE),
                        );
                        flushed += chunk_buf.len() as u64;
                        let file_clone = Arc::clone(file);
                        let path_clone = download_path.to_path_buf();
                        tokio::task::spawn_blocking(move || {
                            write_slice_at(&file_clone, &path_clone, offset, &chunk_buf)
                        })
                        .await
                        .map_err(|error| ModPreviewUpdateError::DownloadFailed {
                            reason: error.to_string(),
                        })??;
                    }
                }
                Err(error) => {
                    log::warn!(
                        "Chunk {start}-{end} attempt {}/{} stream failed: {}",
                        attempt + 1,
                        CHUNK_MAX_RETRIES,
                        format_error_chain(&error)
                    );
                    stream_err = Some(ModPreviewUpdateError::DownloadFailed {
                        reason: format_error_chain(&error),
                    });
                    break;
                }
            }
        }

        if let Some(error) = stream_err {
            last_error = Some(error);
            continue;
        }

        if !buffer.is_empty() {
            let offset = start + flushed;
            let file_clone = Arc::clone(file);
            let path_clone = download_path.to_path_buf();
            tokio::task::spawn_blocking(move || {
                write_slice_at(&file_clone, &path_clone, offset, &buffer)
            })
            .await
            .map_err(|error| ModPreviewUpdateError::DownloadFailed {
                reason: error.to_string(),
            })??;
        }

        if written != expected_len {
            log::warn!(
                "Chunk {start}-{end} attempt {}/{} truncated: got {} of {} bytes",
                attempt + 1,
                CHUNK_MAX_RETRIES,
                written,
                expected_len
            );
            last_error = Some(ModPreviewUpdateError::DownloadFailed {
                reason: format!(
                    "Incomplete range {range_header}: received {written} of {expected_len} bytes"
                ),
            });
            continue;
        }

        return Ok(());
    }

    Err(last_error.unwrap_or_else(|| ModPreviewUpdateError::DownloadFailed {
        reason: format!("Failed to download range {start}-{end}"),
    }))
}

async fn download_chunked_resumable(
    client: &reqwest::Client,
    final_url: String,
    download_urls: &[&str],
    total_size: u64,
    download_path: &Path,
    meta_path: &Path,
    expected_hash: &str,
    reporter: &ProgressReporter,
    config: &DownloadConfig,
) -> Result<(), ModPreviewUpdateError> {
    let existing = load_valid_meta(meta_path, download_path, expected_hash, total_size);
    let meta = if let Some(meta) = existing {
        meta
    } else {
        let file = std::fs::File::create(download_path)
            .map_err(|source| save_error(download_path, source))?;
        file.set_len(total_size)
            .map_err(|source| save_error(download_path, source))?;
        drop(file);
        let fresh = DownloadMeta {
            expected_hash: expected_hash.to_ascii_lowercase(),
            total_size,
            chunk_size: config.chunk_size,
            completed: vec![false; chunk_count(total_size, config.chunk_size)],
        };
        persist_meta(meta_path, &fresh)?;
        fresh
    };

    let chunk_size = meta.chunk_size;
    let mut pending_chunks = VecDeque::new();
    let mut already_downloaded: u64 = 0;
    for (idx, done) in meta.completed.iter().enumerate() {
        let (start, end) = chunk_bounds(idx, total_size, chunk_size);
        if *done {
            already_downloaded += end - start + 1;
        } else {
            pending_chunks.push_back(idx);
        }
    }

    reporter.emit_started(Some(total_size));
    if already_downloaded > 0 {
        reporter.emit_immediate(already_downloaded);
    }

    if !pending_chunks.is_empty() {
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(download_path)
            .map_err(|source| save_error(download_path, source))?;
        let file = Arc::new(Mutex::new(file));
        let queue = Arc::new(AsyncMutex::new(pending_chunks));
        let meta_state = Arc::new(AsyncMutex::new(meta));
        let active_url = Arc::new(RwLock::new(final_url));
        let urls_owned: Arc<Vec<String>> =
            Arc::new(download_urls.iter().map(|s| (*s).to_string()).collect());
        let failed = Arc::new(AtomicBool::new(false));
        let first_error: Arc<AsyncMutex<Option<ModPreviewUpdateError>>> =
            Arc::new(AsyncMutex::new(None));

        let worker_count = config.concurrency.max(1).min(chunk_count(total_size, chunk_size).max(1));
        let shared_reporter = Arc::new(ProgressReporter::new(Arc::clone(&reporter.emit)));
        let mut tasks = Vec::with_capacity(worker_count);

        for _ in 0..worker_count {
            let client = client.clone();
            let active_url = Arc::clone(&active_url);
            let urls_owned = Arc::clone(&urls_owned);
            let file = Arc::clone(&file);
            let queue = Arc::clone(&queue);
            let meta_state = Arc::clone(&meta_state);
            let failed = Arc::clone(&failed);
            let first_error = Arc::clone(&first_error);
            let download_path = download_path.to_path_buf();
            let meta_path = meta_path.to_path_buf();
            let worker_reporter = Arc::clone(&shared_reporter);
            let retry_delay = config.retry_delay;

            tasks.push(tokio::spawn(async move {
                loop {
                    if failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let next_idx = {
                        let mut guard = queue.lock().await;
                        guard.pop_front()
                    };
                    let Some(idx) = next_idx else {
                        break;
                    };
                    let (start, end) = chunk_bounds(idx, total_size, chunk_size);
                    match download_chunk(
                        &client,
                        &active_url,
                        &urls_owned,
                        &file,
                        &download_path,
                        start,
                        end,
                        &worker_reporter,
                        retry_delay,
                    )
                    .await
                    {
                        Ok(()) => {
                            let mut guard = meta_state.lock().await;
                            guard.completed[idx] = true;
                            if let Err(err) = persist_meta(&meta_path, &guard) {
                                failed.store(true, Ordering::Relaxed);
                                let mut err_slot = first_error.lock().await;
                                if err_slot.is_none() {
                                    *err_slot = Some(err);
                                }
                                break;
                            }
                        }
                        Err(err) => {
                            failed.store(true, Ordering::Relaxed);
                            let mut err_slot = first_error.lock().await;
                            if err_slot.is_none() {
                                *err_slot = Some(err);
                            }
                            break;
                        }
                    }
                }
            }));
        }

        for task in tasks {
            if let Err(join_err) = task.await {
                return Err(ModPreviewUpdateError::DownloadFailed {
                    reason: join_err.to_string(),
                });
            }
        }
        shared_reporter.flush();

        if let Some(error) = first_error.lock().await.take() {
            return Err(error);
        }

        let file_clone = Arc::clone(&file);
        let path_clone = download_path.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let mut guard = file_clone.lock().map_err(|_| {
                ModPreviewUpdateError::DownloadFailed {
                    reason: "Download file lock poisoned".into(),
                }
            })?;
            guard.flush().map_err(|source| save_error(&path_clone, source))
        })
        .await
        .map_err(|error| ModPreviewUpdateError::DownloadFailed {
            reason: error.to_string(),
        })??;
    }

    let computed = hash_file(download_path.to_path_buf()).await?;
    if !computed
        .as_deref()
        .is_some_and(|digest| digest.eq_ignore_ascii_case(expected_hash))
    {
        let _ = tokio::fs::remove_file(download_path).await;
        let _ = tokio::fs::remove_file(meta_path).await;
        return Err(ModPreviewUpdateError::DownloadFailed {
            reason: "The downloaded file does not match the release hash".into(),
        });
    }

    let _ = tokio::fs::remove_file(meta_path).await;
    Ok(())
}

pub(crate) async fn install_tool_release_with_callback(
    dest_path: PathBuf,
    download_urls: &[&str],
    digest: Option<&str>,
    on_event: Arc<dyn Fn(DownloadEvent) + Send + Sync>,
) -> Result<(), ModPreviewUpdateError> {
    install_tool_release_inner(
        dest_path,
        download_urls,
        digest,
        on_event,
        DownloadConfig::default(),
    )
    .await
}

async fn install_tool_release_inner(
    dest_path: PathBuf,
    download_urls: &[&str],
    digest: Option<&str>,
    on_event: Arc<dyn Fn(DownloadEvent) + Send + Sync>,
    config: DownloadConfig,
) -> Result<(), ModPreviewUpdateError> {
    let download_path = dest_path.with_extension("exe.download");
    let meta_path = meta_path_for(&download_path);
    let expected_hash = digest
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| ModPreviewUpdateError::CheckFailed {
            reason: "The release does not provide a SHA-256 hash".into(),
        })?;

    if let Some(parent) = dest_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|source| save_error(parent, source))?;
    }

    // Reuse an already-completed download whose hash matches.
    let download_matches = hash_file(download_path.clone())
        .await?
        .is_some_and(|hash| hash.eq_ignore_ascii_case(expected_hash));

    if !download_matches {
        if download_urls.is_empty() {
            return Err(ModPreviewUpdateError::DownloadFailed {
                reason: "No download URL is available".into(),
            });
        }
        let client = super::http::build_github_client(
            download_urls[0],
            CONNECT_TIMEOUT,
            Some(READ_TIMEOUT),
            None,
            None,
        )
        .await
        .map_err(|error| ModPreviewUpdateError::DownloadFailed {
            reason: format_error_chain(&error),
        })?;

        let reporter = ProgressReporter::new(Arc::clone(&on_event));
        match probe_download(&client, download_urls, config.retry_delay).await? {
            ProbeResult::RangeSupported {
                final_url,
                total_size,
            } => {
                match download_chunked_resumable(
                    &client,
                    final_url,
                    download_urls,
                    total_size,
                    &download_path,
                    &meta_path,
                    expected_hash,
                    &reporter,
                    &config,
                )
                .await
                {
                    Ok(()) => {}
                    Err(chunked_error @ ModPreviewUpdateError::DownloadFailed { .. }) => {
                        log::warn!(
                            "Concurrent chunked download failed ({chunked_error}); falling back to single-stream download"
                        );
                        let _ = tokio::fs::remove_file(&meta_path).await;
                        let _ = tokio::fs::remove_file(&download_path).await;
                        download_single_stream(
                            &client,
                            download_urls,
                            None,
                            &download_path,
                            expected_hash,
                            &reporter,
                            config.retry_delay,
                        )
                        .await?;
                    }
                    Err(other) => return Err(other),
                }
            }
            ProbeResult::SingleStream(response) => {
                let _ = tokio::fs::remove_file(&meta_path).await;
                download_single_stream(
                    &client,
                    download_urls,
                    Some(response),
                    &download_path,
                    expected_hash,
                    &reporter,
                    config.retry_delay,
                )
                .await?;
            }
        }
    } else {
        let _ = tokio::fs::remove_file(&meta_path).await;
    }

    tokio::fs::rename(&download_path, &dest_path)
        .await
        .map_err(|source| ModPreviewUpdateError::InstallFailed { source })?;
    on_event(DownloadEvent::Finished);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn sha256_digest(bytes: &[u8]) -> String {
        format!("sha256:{:x}", Sha256::digest(bytes))
    }

    async fn spawn_mock_server(
        payload: Vec<u8>,
        support_range: bool,
        fail_first_range_requests: usize,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let payload = Arc::new(payload);
        let seen_ranges = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen_ranges);
        let fail_counter = Arc::new(AtomicUsize::new(0));

        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let payload = Arc::clone(&payload);
                let seen_clone = Arc::clone(&seen_clone);
                let fail_counter = Arc::clone(&fail_counter);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = socket.read(&mut buf).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let range_header = req
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("range").then(|| v.trim().to_string())
                        });

                    if let Some(ref r) = range_header {
                        seen_clone.lock().unwrap().push(r.clone());
                    }

                    if support_range {
                        if let Some(range) = range_header.and_then(|v| v.strip_prefix("bytes=").map(str::to_string)) {
                            let (s, e) = range.split_once('-').unwrap();
                            let start: usize = s.parse().unwrap();
                            let end: usize = e.parse().unwrap();
                            // Simulate transient drop on non-probe range requests
                            if !(start == 0 && end == 0) {
                                let count = fail_counter.fetch_add(1, Ordering::SeqCst);
                                if count < fail_first_range_requests {
                                    let _ = socket.shutdown().await;
                                    return;
                                }
                            }
                            let slice = &payload[start..=end];
                            let header = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                                slice.len(),
                                start,
                                end,
                                payload.len()
                            );
                            let _ = socket.write_all(header.as_bytes()).await;
                            let _ = socket.write_all(slice).await;
                            let _ = socket.shutdown().await;
                            return;
                        }
                    }

                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(&payload).await;
                    let _ = socket.shutdown().await;
                });
            }
        });

        (format!("http://{addr}/asset.exe"), seen_ranges)
    }

    #[tokio::test]
    async fn downloads_concurrently_with_retries_and_verifies_hash() {
        let payload: Vec<u8> = (0..(150 * 1024)).map(|i| (i % 251) as u8).collect();
        let digest = sha256_digest(&payload);
        let (url, _seen) = spawn_mock_server(payload.clone(), true, 2).await;

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("BDModder.exe");
        let reported = Arc::new(AtomicU64::new(0));
        let reported_clone = Arc::clone(&reported);
        let config = DownloadConfig {
            chunk_size: 32 * 1024,
            concurrency: 4,
            retry_delay: Duration::from_millis(5),
        };

        install_tool_release_inner(
            dest.clone(),
            &[url.as_str()],
            Some(&digest),
            Arc::new(move |event| {
                if let DownloadEvent::Progress { chunk_length } = event {
                    reported_clone.fetch_add(chunk_length as u64, Ordering::Relaxed);
                }
            }),
            config,
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        assert_eq!(reported.load(Ordering::Relaxed), payload.len() as u64);
        assert!(!meta_path_for(&dest.with_extension("exe.download")).exists());
    }

    #[tokio::test]
    async fn resumes_from_partial_chunks_without_redownloading_completed_ones() {
        let payload: Vec<u8> = (0..(128 * 1024)).map(|i| ((i * 7) % 256) as u8).collect();
        let digest = sha256_digest(&payload);
        let expected_hash = digest.strip_prefix("sha256:").unwrap().to_string();
        let (url, seen) = spawn_mock_server(payload.clone(), true, 0).await;

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("BDModder.exe");
        let download_path = dest.with_extension("exe.download");
        let meta_path = meta_path_for(&download_path);

        // Pre-populate chunks 0 and 1 (first 64 KiB) as already completed.
        let mut partial = vec![0u8; payload.len()];
        partial[..(64 * 1024)].copy_from_slice(&payload[..(64 * 1024)]);
        std::fs::write(&download_path, &partial).unwrap();
        let meta = DownloadMeta {
            expected_hash,
            total_size: payload.len() as u64,
            chunk_size: 32 * 1024,
            completed: vec![true, true, false, false],
        };
        persist_meta(&meta_path, &meta).unwrap();

        let reported = Arc::new(AtomicU64::new(0));
        let reported_clone = Arc::clone(&reported);
        let config = DownloadConfig {
            chunk_size: 32 * 1024,
            concurrency: 2,
            retry_delay: Duration::from_millis(5),
        };

        install_tool_release_inner(
            dest.clone(),
            &[url.as_str()],
            Some(&digest),
            Arc::new(move |event| {
                if let DownloadEvent::Progress { chunk_length } = event {
                    reported_clone.fetch_add(chunk_length as u64, Ordering::Relaxed);
                }
            }),
            config,
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        assert_eq!(reported.load(Ordering::Relaxed), payload.len() as u64);

        let ranges = seen.lock().unwrap();
        // Should only have probe (0-0) + chunks 2 and 3, never chunks 0 or 1.
        assert!(!ranges.iter().any(|r| r == "bytes=0-32767"));
        assert!(!ranges.iter().any(|r| r == "bytes=32768-65535"));
        assert!(ranges.iter().any(|r| r == "bytes=65536-98303"));
        assert!(ranges.iter().any(|r| r == "bytes=98304-131071"));
    }

    #[tokio::test]
    async fn falls_back_to_single_stream_when_range_unsupported() {
        let payload: Vec<u8> = (0..(96 * 1024)).map(|i| ((i * 13) % 256) as u8).collect();
        let digest = sha256_digest(&payload);
        let (url, _seen) = spawn_mock_server(payload.clone(), false, 0).await;

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("BDModder.exe");
        let config = DownloadConfig {
            chunk_size: 32 * 1024,
            concurrency: 4,
            retry_delay: Duration::from_millis(5),
        };

        install_tool_release_inner(
            dest.clone(),
            &[url.as_str()],
            Some(&digest),
            Arc::new(|_| {}),
            config,
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read(&dest).unwrap(), payload);
    }

    #[tokio::test]
    async fn falls_back_to_single_stream_when_chunked_range_fails() {
        let payload: Vec<u8> = (0..(96 * 1024)).map(|i| ((i * 17) % 256) as u8).collect();
        let digest = sha256_digest(&payload);
        // Fail every non-probe chunked range request so chunked download exhausts retries,
        // while full GET (single-stream fallback) still returns 200 OK.
        let (url, _seen) = spawn_mock_server(payload.clone(), true, 100).await;

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("BD2ModPreview.exe");
        let config = DownloadConfig {
            chunk_size: 32 * 1024,
            concurrency: 2,
            retry_delay: Duration::from_millis(5),
        };

        install_tool_release_inner(
            dest.clone(),
            &[url.as_str()],
            Some(&digest),
            Arc::new(|_| {}),
            config,
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read(&dest).unwrap(), payload);
        assert!(!meta_path_for(&dest.with_extension("exe.download")).exists());
    }

    #[test]
    fn parses_content_range_headers() {
        assert_eq!(parse_content_range_total("bytes 0-0/111493098"), Some(111493098));
        assert_eq!(parse_content_range_total("bytes 0-1023/2048"), Some(2048));
        assert_eq!(parse_content_range_total("bytes 0-0/*"), None);
        assert_eq!(parse_content_range_total("invalid"), None);
    }
}
