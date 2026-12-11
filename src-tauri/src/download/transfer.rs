use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::{header, Response, StatusCode, Url};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::fs::{self, File, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;

use super::{check_control, failed, paths, wait_for_io, Control, DownloadPhase};
use crate::error::AppResult;
use crate::hf::{http_error, HfClient};

#[derive(Serialize, Deserialize)]
pub(crate) struct PartState {
    pub(crate) etag: Option<String>,
    pub(crate) total: Option<u64>,
    pub(crate) url: String,
}

pub(crate) struct Transfer<'a> {
    client: &'a HfClient,
    pub(crate) url: Url,
    path: PathBuf,
    size: Option<u64>,
    sha256: Option<&'a str>,
}

type Report<'a> = dyn FnMut(DownloadPhase, u64, Option<u64>, u64) + Send + 'a;

impl<'a> Transfer<'a> {
    pub(crate) fn new(
        client: &'a HfClient,
        url: Url,
        path: PathBuf,
        size: Option<u64>,
        sha256: Option<&'a str>,
    ) -> Self {
        Self {
            client,
            url,
            path,
            size,
            sha256,
        }
    }

    pub(crate) fn part(&self) -> PathBuf {
        paths::with_suffix(&self.path, ".part")
    }

    pub(crate) fn sidecar(&self) -> PathBuf {
        paths::with_suffix(&self.path, ".part.json")
    }

    pub(crate) async fn run(
        &mut self,
        control: &mut watch::Receiver<Control>,
        mut report: impl FnMut(DownloadPhase, u64, Option<u64>, u64) + Send,
    ) -> AppResult<u64> {
        check_control(control)?;
        let part = self.part();
        let sidecar = self.sidecar();
        paths::file_length(&part)?;
        paths::file_length(&sidecar)?;
        if let Some(len) = paths::file_length(&self.path)? {
            if self.sha256.is_some() && self.size.map_or(true, |size| len == size) {
                report(DownloadPhase::Verifying, len, Some(len), 0);
                if self.verify(&self.path, control).await? {
                    paths::remove(&part)?;
                    paths::remove(&sidecar)?;
                    return Ok(len);
                }
            }
        }

        let (offset, state, response) = self.connect(&part, &sidecar, control, &mut report).await?;
        let received = if let Some(response) = response {
            save_state(&sidecar, &state)?;
            write_body(&part, offset, state.total, response, control, &mut report).await?
        } else {
            offset
        };
        check_control(control)?;
        report(
            DownloadPhase::Verifying,
            received,
            state.total.or(Some(received)),
            0,
        );
        if !self.verify(&part, control).await? {
            paths::remove(&part)?;
            paths::remove(&sidecar)?;
            return Err(failed(format!(
                "SHA256 mismatch for {}",
                self.path.display()
            )));
        }
        check_control(control)?;
        fs::rename(&part, &self.path).await.map_err(failed)?;
        paths::remove(&sidecar)?;
        Ok(received)
    }

    async fn connect(
        &self,
        part: &Path,
        sidecar: &Path,
        control: &mut watch::Receiver<Control>,
        report: &mut Report<'_>,
    ) -> AppResult<(u64, PartState, Option<Response>)> {
        let url = self.url.to_string();
        let offset = paths::file_length(part)?.unwrap_or(0);
        let previous = read_state(sidecar).filter(|state| {
            state.url == url
                && state.total.map_or(true, |total| offset <= total)
                && self.size.map_or(true, |size| {
                    offset <= size && state.total.map_or(true, |total| total == size)
                })
        });
        report(DownloadPhase::Connecting, 0, self.size, 0);
        if let Some(previous) = previous.filter(|_| offset > 0) {
            if let Some(etag) = previous
                .etag
                .as_deref()
                .filter(|etag| !etag.starts_with("W/") && !etag.is_empty())
            {
                let response = wait_for_io(
                    control,
                    self.client.get(self.url.clone(), Some((offset, etag))),
                )
                .await?;
                let matched = header_text(&response, header::ETAG) == Some(etag);
                if matched && response.status() == StatusCode::PARTIAL_CONTENT {
                    if let Some(total) = valid_range(&response, offset).filter(|&total| {
                        [previous.total, self.size]
                            .into_iter()
                            .flatten()
                            .all(|known| known == total)
                    }) {
                        let state = PartState {
                            total: Some(total),
                            ..previous
                        };
                        return Ok((offset, state, Some(response)));
                    }
                } else if response.status() == StatusCode::RANGE_NOT_SATISFIABLE
                    && (matched
                        || (header_text(&response, header::ETAG).is_none()
                            && self.sha256.is_some()))
                    && header_text(&response, header::CONTENT_RANGE)
                        .and_then(|value| value.strip_prefix("bytes */"))
                        .and_then(|value| value.parse::<u64>().ok())
                        == Some(offset)
                    && [previous.total, self.size]
                        .into_iter()
                        .flatten()
                        .all(|known| known == offset)
                {
                    return Ok((
                        offset,
                        PartState {
                            total: Some(offset),
                            ..previous
                        },
                        None,
                    ));
                } else if !matches!(
                    response.status(),
                    StatusCode::OK
                        | StatusCode::PARTIAL_CONTENT
                        | StatusCode::RANGE_NOT_SATISFIABLE
                ) {
                    return Err(failed(format!(
                        "Hugging Face returned HTTP {}",
                        response.status()
                    )));
                }
            }
        }
        paths::remove(part)?;
        paths::remove(sidecar)?;
        let response = wait_for_io(control, self.client.get(self.url.clone(), None)).await?;
        if response.status() != StatusCode::OK {
            return Err(failed(format!(
                "Hugging Face returned HTTP {}",
                response.status()
            )));
        }
        let content_length = response.content_length();
        if let (Some(expected), Some(actual)) = (self.size, content_length) {
            if expected != actual {
                return Err(failed("File size differs from the Hugging Face catalog"));
            }
        }
        let state = PartState {
            etag: header_text(&response, header::ETAG).map(str::to_owned),
            total: self.size.or(content_length),
            url,
        };
        Ok((0, state, Some(response)))
    }

    async fn verify(&self, path: &Path, control: &watch::Receiver<Control>) -> AppResult<bool> {
        let Some(expected) = self.sha256 else {
            return Ok(true);
        };
        let mut file = File::open(path).await.map_err(failed)?;
        let mut digest = Sha256::new();
        let mut buffer = vec![0; 256 << 10];
        loop {
            check_control(control)?;
            let count = file.read(&mut buffer).await.map_err(failed)?;
            if count == 0 {
                break;
            }
            digest.update(&buffer[..count]);
        }
        Ok(format!("{:x}", digest.finalize()).eq_ignore_ascii_case(expected))
    }
}

fn header_text(response: &Response, name: header::HeaderName) -> Option<&str> {
    response.headers().get(name)?.to_str().ok()
}

fn valid_range(response: &Response, offset: u64) -> Option<u64> {
    let (range, total) = header_text(response, header::CONTENT_RANGE)?
        .strip_prefix("bytes ")?
        .split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let start = start.parse::<u64>().ok()?;
    let end = end.parse::<u64>().ok()?;
    let total = total.parse::<u64>().ok()?;
    (start == offset
        && start <= end
        && end.checked_add(1) == Some(total)
        && response
            .content_length()
            .map_or(true, |len| len == total - start))
    .then_some(total)
}

fn read_state(path: &Path) -> Option<PartState> {
    (paths::file_length(path).ok().flatten()? <= 64 << 10).then_some(())?;
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn save_state(path: &Path, state: &PartState) -> AppResult<()> {
    let directory = path
        .parent()
        .ok_or_else(|| failed("Download directory not found"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(failed)?;
    serde_json::to_writer(&mut temporary, state).map_err(failed)?;
    temporary.flush().map_err(failed)?;
    temporary.persist(path).map_err(failed)?;
    Ok(())
}

async fn write_body(
    part: &Path,
    offset: u64,
    total: Option<u64>,
    mut response: Response,
    control: &mut watch::Receiver<Control>,
    report: &mut Report<'_>,
) -> AppResult<u64> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(part)
        .await
        .map_err(failed)?;
    let started = Instant::now();
    let mut last_report = started;
    let mut received = offset;
    report(DownloadPhase::Downloading, received, total, 0);
    let result = async {
        while let Some(chunk) = wait_for_io(control, async {
            response.chunk().await.map_err(http_error)
        })
        .await?
        {
            let next = received
                .checked_add(chunk.len() as u64)
                .ok_or_else(|| failed("File is too large"))?;
            if total.is_some_and(|total| next > total) {
                return Err(failed("Response exceeds the expected file size"));
            }
            file.write_all(&chunk).await.map_err(failed)?;
            received = next;
            let now = Instant::now();
            if now.duration_since(last_report) >= Duration::from_millis(150)
                || Some(received) == total
            {
                let rate = ((received - offset) as f64 / started.elapsed().as_secs_f64()) as u64;
                report(DownloadPhase::Downloading, received, total, rate);
                last_report = now;
            }
        }
        if total.is_some_and(|len| len != received) {
            return Err(failed("Download ended before all bytes arrived"));
        }
        Ok(received)
    }
    .await;
    file.flush().await.map_err(failed)?;
    if result.is_ok() {
        file.sync_all().await.map_err(failed)?;
    }
    result
}
