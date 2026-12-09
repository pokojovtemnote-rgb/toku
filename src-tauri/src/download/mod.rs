pub(crate) mod paths;
#[cfg(test)]
mod tests;
pub(crate) mod transfer;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use tokio::sync::watch;

use self::transfer::Transfer;
use crate::error::{AppError, AppResult};
use crate::hf::{self, HfClient, ModelFile};
use crate::models::{import_paths, split_name, LocalModel};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadReq {
    repo: String,
    files: Vec<String>,
    mmproj: Option<String>,
    model_name: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DownloadPhase {
    Connecting,
    Downloading,
    Verifying,
    Done,
    Paused,
    Failed,
    Cancelled,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    download_id: String,
    repo: String,
    filename: String,
    file_index: usize,
    file_count: usize,
    received: u64,
    total: u64,
    file_received: u64,
    file_total: u64,
    percent: f64,
    bytes_per_sec: u64,
    phase: DownloadPhase,
    message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Control {
    Run,
    Pause,
    Cancel,
}

struct Job {
    repo: String,
    files: Vec<String>,
    control: Option<watch::Sender<Control>>,
}

#[derive(Default)]
pub(crate) struct Downloads {
    jobs: Mutex<HashMap<String, Job>>,
}

impl Downloads {
    fn lock(&self) -> AppResult<MutexGuard<'_, HashMap<String, Job>>> {
        self.jobs
            .lock()
            .map_err(|_| failed("Реестр загрузок недоступен"))
    }

    fn start(&self, id: &str, repo: &str, files: &[String]) -> AppResult<ActiveJob<'_>> {
        let mut jobs = self.lock()?;
        if jobs.get(id).is_some_and(|job| job.control.is_some())
            || jobs
                .values()
                .any(|job| same_repo_tree(&job.repo, repo) && job.control.is_some())
        {
            return Err(failed("Загрузка из этого репозитория уже выполняется"));
        }
        // A new selection can reuse partial files. Cancelling an older ID must
        // no longer touch those files, but can still remove its other partials.
        let claimed: HashSet<_> = files
            .iter()
            .map(|file| format!("{repo}/{file}").to_lowercase())
            .collect();
        jobs.retain(|key, job| {
            if key != id && same_repo_tree(&job.repo, repo) {
                job.files.retain(|file| {
                    !claimed.contains(&format!("{}/{file}", job.repo).to_lowercase())
                });
            }
            !job.files.is_empty()
        });
        let (control, receiver) = watch::channel(Control::Run);
        jobs.insert(
            id.into(),
            Job {
                repo: repo.into(),
                files: files.to_vec(),
                control: Some(control),
            },
        );
        Ok(ActiveJob {
            downloads: self,
            id: id.into(),
            receiver,
            finished: false,
        })
    }

    pub fn pause(&self, id: &str) -> AppResult<bool> {
        let jobs = self.lock()?;
        let control = jobs.get(id).and_then(|job| job.control.as_ref());
        Ok(control.is_some_and(|control| {
            control.send_if_modified(|current| {
                if *current == Control::Run {
                    *current = Control::Pause;
                    true
                } else {
                    false
                }
            })
        }))
    }

    pub fn cancel(&self, id: &str, root: &std::path::Path) -> AppResult<bool> {
        let mut jobs = self.lock()?;
        let Some(job) = jobs.get(id) else {
            return Ok(false);
        };
        if let Some(control) = &job.control {
            return Ok(control.send(Control::Cancel).is_ok());
        }
        if jobs
            .values()
            .any(|other| other.control.is_some() && same_repo_tree(&job.repo, &other.repo))
        {
            return Err(failed(
                "Дождитесь окончания активной загрузки из этого репозитория",
            ));
        }
        cleanup(root, job)?;
        jobs.remove(id);
        Ok(true)
    }

    pub fn without_active<T>(
        &self,
        repo: &str,
        action: impl FnOnce() -> AppResult<T>,
    ) -> AppResult<T> {
        let jobs = self.lock()?;
        if jobs
            .values()
            .any(|job| same_repo_tree(&job.repo, repo) && job.control.is_some())
        {
            return Err(failed(
                "Сначала дождитесь окончания загрузки из этого репозитория",
            ));
        }
        action()
    }
}

fn same_repo_tree(a: &str, b: &str) -> bool {
    let a = a.to_ascii_lowercase();
    let b = b.to_ascii_lowercase();
    a == b
        || a.strip_prefix(&b).is_some_and(|tail| tail.starts_with('/'))
        || b.strip_prefix(&a).is_some_and(|tail| tail.starts_with('/'))
}

struct ActiveJob<'a> {
    downloads: &'a Downloads,
    id: String,
    receiver: watch::Receiver<Control>,
    finished: bool,
}

impl ActiveJob<'_> {
    fn finish(
        &mut self,
        state: &AppState,
        result: AppResult<LocalModel>,
    ) -> (DownloadPhase, AppResult<LocalModel>) {
        let finish = || -> AppResult<_> {
            let mut jobs = self.downloads.lock()?;
            let job = jobs
                .get_mut(&self.id)
                .ok_or_else(|| failed("Загрузка не найдена"))?;
            let control = *self.receiver.borrow();
            let outcome = match control {
                Control::Cancel => {
                    cleanup(&state.models_dir, job)?;
                    (DownloadPhase::Cancelled, Err(interrupted(control)))
                }
                Control::Pause => (DownloadPhase::Paused, Err(interrupted(control))),
                Control::Run => match result.and_then(|model| {
                    state
                        .db
                        .save_models(vec![model])
                        .map(|mut models| models.remove(0))
                }) {
                    Ok(model) => (DownloadPhase::Done, Ok(model)),
                    Err(error) => (DownloadPhase::Failed, Err(error)),
                },
            };
            if matches!(outcome.0, DownloadPhase::Done | DownloadPhase::Cancelled) {
                jobs.remove(&self.id);
            } else {
                job.control = None;
            }
            Ok(outcome)
        };
        match finish() {
            Ok(outcome) => {
                self.finished = true;
                outcome
            }
            Err(error) => (DownloadPhase::Failed, Err(error)),
        }
    }
}

impl Drop for ActiveJob<'_> {
    fn drop(&mut self) {
        if !self.finished {
            if let Ok(mut jobs) = self.downloads.lock() {
                if let Some(job) = jobs.get_mut(&self.id) {
                    job.control = None;
                }
            }
        }
    }
}

fn cleanup(root: &std::path::Path, job: &Job) -> AppResult<()> {
    for file in &job.files {
        let path = paths::destination(root, &job.repo, file, false)?;
        paths::remove(&paths::with_suffix(&path, ".part"))?;
        paths::remove(&paths::with_suffix(&path, ".part.json"))?;
    }
    Ok(())
}

pub(crate) async fn download_model(
    state: &AppState,
    req: DownloadReq,
    event: impl Fn(DownloadProgress) + Send + Sync,
) -> AppResult<LocalModel> {
    let names = req.validated_names()?;
    let id = req.id();
    let mut job = state.downloads.start(&id, &req.repo, &names)?;
    let mut progress = Progress {
        id: &id,
        repo: &req.repo,
        filename: &names[0],
        index: 0,
        count: names.len(),
        event: &event,
        received: 0,
        total: None,
        file_received: 0,
        file_total: None,
    };
    progress.emit(DownloadPhase::Connecting, 0, None);
    let result = fetch_model(state, &req, &names, &mut job.receiver, &mut progress).await;
    let (phase, result) = job.finish(state, result);
    progress.emit(
        phase,
        0,
        result.as_ref().err().map(|error| error.message.clone()),
    );
    result
}

impl DownloadReq {
    fn id(&self) -> String {
        let mut digest = Sha1::new();
        digest.update(&self.repo);
        for file in &self.files {
            digest.update(file);
        }
        if let Some(projector) = &self.mmproj {
            digest.update(projector);
        }
        format!("{:x}", digest.finalize())
    }

    fn validated_names(&self) -> AppResult<Vec<String>> {
        hf::repo_parts(&self.repo)?;
        if self.files.is_empty() {
            return Err(failed("Не выбраны файлы модели"));
        }
        let names = self
            .files
            .iter()
            .chain(self.mmproj.iter())
            .cloned()
            .collect::<Vec<_>>();
        let mut seen = HashSet::new();
        for name in &names {
            paths::relative_parts(name)?;
            if !crate::models::is_gguf(name) || !seen.insert(name.to_lowercase()) {
                return Err(failed(format!(
                    "Недопустимый или повторный файл загрузки: {name}"
                )));
            }
        }
        validate_selection(&self.files)?;
        Ok(names)
    }
}

fn validate_selection(files: &[String]) -> AppResult<()> {
    if let Some((base, _, count)) = split_name(&files[0]) {
        let complete = count as usize == files.len()
            && files.iter().all(|file| {
                split_name(file).is_some_and(|(other_base, index, other_count)| {
                    other_base == base && other_count == count && (1..=count).contains(&index)
                })
            });
        if !complete {
            return Err(AppError {
                code: "gguf_incomplete",
                message: format!("Выберите все шарды GGUF для «{base}»"),
                retryable: false,
            });
        }
    } else if files.len() != 1 {
        return Err(failed("Выберите один вариант модели или все его шарды"));
    }
    Ok(())
}

async fn fetch_model<'a>(
    state: &AppState,
    req: &DownloadReq,
    names: &'a [String],
    control: &mut watch::Receiver<Control>,
    progress: &mut Progress<'a>,
) -> AppResult<LocalModel> {
    let client = wait_for_io(control, HfClient::from_secrets(&state.secrets)).await?;
    let available = wait_for_io(control, client.repo_files(&req.repo)).await?;
    let files = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let kind = if index < req.files.len() {
                "model"
            } else {
                "mmproj"
            };
            available
                .iter()
                .find(|file| file.filename == *name && file.kind == kind)
                .ok_or_else(|| failed(format!("Файл не найден в репозитории: {name}")))
        })
        .collect::<AppResult<Vec<&ModelFile>>>()?;
    let size = |file: &ModelFile| (file.size_bytes > 0).then_some(file.size_bytes);
    progress.total = files
        .iter()
        .try_fold(0u64, |sum, file| sum.checked_add(size(file)?));
    let mut destinations = Vec::<PathBuf>::new();
    for (index, (file, name)) in files.into_iter().zip(names).enumerate() {
        check_control(control)?;
        progress.index = index;
        progress.filename = name;
        progress.file_received = 0;
        progress.file_total = size(file);
        let path = paths::destination(&state.models_dir, &req.repo, name, true)?;
        let url = hf::resolve_url(&req.repo, name)?;
        let mut transfer = Transfer::new(
            &client,
            url,
            path.clone(),
            size(file),
            file.sha256.as_deref(),
        );
        let received = transfer
            .run(control, |phase, received, total, rate| {
                progress.file_received = received;
                progress.file_total = total;
                progress.emit(phase, rate, None);
            })
            .await?;
        if index + 1 == names.len() {
            progress.file_received = received;
            progress.file_total = Some(received);
            progress.total = Some(progress.received.saturating_add(received));
        } else {
            progress.received = progress.received.saturating_add(received);
        }
        destinations.push(path);
    }
    check_control(control)?;

    let count = req.files.len();
    let mut model = tokio::task::spawn_blocking(move || {
        import_paths(
            &destinations[..count],
            destinations.get(count).map(PathBuf::as_path),
        )
    })
    .await
    .map_err(failed)??
    .into_iter()
    .next()
    .ok_or_else(|| failed("Скачанные файлы не образуют модель GGUF"))?;
    model.source = "huggingface".into();
    model.source_repo = Some(req.repo.clone());
    if req.mmproj.is_none() {
        model.mmproj_path = None;
    }
    if let Some(name) = req
        .model_name
        .as_ref()
        .filter(|name| !name.trim().is_empty())
    {
        model.name.clone_from(name);
    }
    Ok(model)
}

struct Progress<'a> {
    id: &'a str,
    repo: &'a str,
    filename: &'a str,
    index: usize,
    count: usize,
    event: &'a (dyn Fn(DownloadProgress) + Send + Sync),
    received: u64,
    total: Option<u64>,
    file_received: u64,
    file_total: Option<u64>,
}

impl Progress<'_> {
    fn emit(&self, phase: DownloadPhase, rate: u64, message: Option<String>) {
        let received = self.received.saturating_add(self.file_received);
        let total = self.total.unwrap_or(0);
        let percent = if matches!(phase, DownloadPhase::Done) {
            100.0
        } else if total > 0 {
            (received as f64 * 100.0 / total as f64).min(100.0)
        } else {
            0.0
        };
        (self.event)(DownloadProgress {
            download_id: self.id.into(),
            repo: self.repo.into(),
            filename: self.filename.into(),
            file_index: self.index,
            file_count: self.count,
            received,
            total,
            file_received: self.file_received,
            file_total: self.file_total.unwrap_or(0),
            percent,
            bytes_per_sec: rate,
            phase,
            message,
        });
    }
}

pub(crate) fn failed(error: impl ToString) -> AppError {
    AppError {
        code: "download_failed",
        message: error.to_string(),
        retryable: true,
    }
}

fn interrupted(control: Control) -> AppError {
    let (code, message) = if control == Control::Pause {
        ("download_paused", "Загрузка приостановлена")
    } else {
        ("download_cancelled", "Загрузка отменена")
    };
    AppError {
        code,
        message: message.into(),
        retryable: control == Control::Pause,
    }
}

fn check_control(receiver: &watch::Receiver<Control>) -> AppResult<()> {
    let control = *receiver.borrow();
    if control == Control::Run {
        Ok(())
    } else {
        Err(interrupted(control))
    }
}

async fn wait_for_io<T>(
    receiver: &mut watch::Receiver<Control>,
    future: impl std::future::Future<Output = AppResult<T>>,
) -> AppResult<T> {
    check_control(receiver)?;
    tokio::select! {
        biased;
        _ = receiver.changed() => Err(interrupted(*receiver.borrow())),
        result = future => result,
    }
}
