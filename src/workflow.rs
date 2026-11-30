use crate::{Error, Result};
use einstar_vega::{
    CancellationToken, Client, DownloadSpec, OutputDirectory, Progress, ProjectInfo, RemotePath,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub enum DownloadEvent {
    /// A project's file list is about to be requested.
    Scanning {
        name: String,
        remote: RemotePath,
    },
    /// The project's files are known and its downloads are about to begin.
    Found {
        name: String,
        files: usize,
    },
    /// The project's files could not be listed; later projects still run.
    ListFailed {
        name: String,
        error: String,
    },
    /// The file's size is known and its transfer is about to begin.
    Started {
        path: PathBuf,
        index: usize,
        total: usize,
        size: u64,
    },
    Progress {
        path: PathBuf,
        progress: Progress,
    },
    Published(PathBuf),
    Failed {
        path: PathBuf,
        error: String,
    },
}

#[derive(Debug, Default)]
pub struct Summary {
    pub completed: usize,
    pub published: usize,
    pub failures: Vec<String>,
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "downloaded:{} published:{} failed:{}",
            self.completed,
            self.published,
            self.failures.len()
        )
    }
}

fn interrupted(summary: Summary, cause: Error) -> Error {
    Error::Download {
        summary,
        cause: Box::new(cause),
    }
}

/// Selects one exact project, or every project in name order.
pub async fn targets(
    client: &Client,
    name: Option<&str>,
    token: &CancellationToken,
) -> Result<Vec<(String, ProjectInfo)>> {
    let mut projects = client.projects(token).await?;
    if let Some(name) = name {
        let project = projects.remove(name).ok_or_else(|| Error::MissingProject {
            name: name.into(),
            available: projects.keys().cloned().collect::<Vec<_>>().join(", "),
        })?;
        return Ok(vec![(name.to_owned(), project)]);
    }
    Ok(projects.into_iter().collect())
}

async fn jobs(
    client: &Client,
    name: &str,
    project: &ProjectInfo,
    token: &CancellationToken,
) -> Result<Vec<DownloadSpec>> {
    let paths = client.list_files(&project.path, token).await?;
    // Keep the device's order, requesting a repeated path once.
    let mut seen = BTreeSet::new();
    Ok(paths
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .map(|path| DownloadSpec::new(name, project.path.clone(), path))
        .collect::<einstar_vega::Result<Vec<_>>>()?)
}

/// Lists and downloads each project in turn. With several projects, one that
/// cannot be listed is recorded as a failure and the others still run.
pub async fn download_projects(
    client: &Client,
    output: &Path,
    targets: &[(String, ProjectInfo)],
    token: &CancellationToken,
    mut event: impl FnMut(DownloadEvent) -> std::io::Result<()>,
) -> Result<Summary> {
    let mut summary = Summary::default();
    for (name, project) in targets {
        let scanning = DownloadEvent::Scanning {
            name: name.clone(),
            remote: project.path.clone(),
        };
        if let Err(error) = event(scanning) {
            return Err(interrupted(summary, error.into()));
        }
        let jobs = match jobs(client, name, project, token).await {
            Ok(jobs) => jobs,
            Err(Error::Vega(einstar_vega::Error::Cancelled)) => {
                return Err(interrupted(summary, Error::Cancelled));
            }
            Err(error) if targets.len() == 1 => return Err(error),
            Err(error) => {
                summary.failures.push(format!("listing {name}: {error}"));
                if let Err(error) = event(DownloadEvent::ListFailed {
                    name: name.clone(),
                    error: error.to_string(),
                }) {
                    return Err(interrupted(summary, error.into()));
                }
                continue;
            }
        };
        if let Err(error) = event(DownloadEvent::Found {
            name: name.clone(),
            files: jobs.len(),
        }) {
            return Err(interrupted(summary, error.into()));
        }
        summary = download_files(client, output, &jobs, token, &mut event, summary).await?;
    }
    Ok(summary)
}

/// Each file is independently atomically published. A failure never becomes a
/// successful all-files result; cancellation awaits staging cleanup.
pub async fn download(
    client: &Client,
    output: &Path,
    jobs: &[DownloadSpec],
    token: &CancellationToken,
    mut event: impl FnMut(DownloadEvent) -> std::io::Result<()>,
) -> Result<Summary> {
    download_files(client, output, jobs, token, &mut event, Summary::default()).await
}

async fn download_files(
    client: &Client,
    output: &Path,
    jobs: &[DownloadSpec],
    token: &CancellationToken,
    event: &mut impl FnMut(DownloadEvent) -> std::io::Result<()>,
    mut summary: Summary,
) -> Result<Summary> {
    let directory = match OutputDirectory::open(output) {
        Ok(directory) => directory,
        Err(error) => return Err(interrupted(summary, error.into())),
    };
    let token = token.child_token();
    for (index, job) in jobs.iter().enumerate() {
        if token.is_cancelled() {
            return Err(interrupted(summary, Error::Cancelled));
        }
        let path = output.join(job.relative_path());
        let mut write_error = None;
        let mut started = false;
        let result = directory
            .download(client, job, &token, |progress| {
                // The first report precedes the transfer and carries the size.
                let update = if started {
                    DownloadEvent::Progress {
                        path: path.clone(),
                        progress,
                    }
                } else {
                    started = true;
                    DownloadEvent::Started {
                        path: path.clone(),
                        index: index + 1,
                        total: jobs.len(),
                        size: progress.total,
                    }
                };
                if write_error.is_none()
                    && let Err(error) = event(update)
                {
                    write_error = Some(error);
                    token.cancel();
                }
            })
            .await;
        if let Some(error) = write_error {
            let cause = match result {
                Err(einstar_vega::Error::Cancelled) => error.into(),
                Err(cleanup) => {
                    if matches!(cleanup, einstar_vega::Error::Published { .. }) {
                        summary.published += 1;
                    }
                    summary
                        .failures
                        .push(format!("{}: {cleanup}", path.display()));
                    Error::Shutdown {
                        cause: Box::new(error.into()),
                        shutdown: Box::new(cleanup.into()),
                    }
                }
                Ok(_) => {
                    summary.completed += 1;
                    summary.published += 1;
                    error.into()
                }
            };
            return Err(interrupted(summary, cause));
        }
        match result {
            Ok(_) => {
                summary.completed += 1;
                summary.published += 1;
                if let Err(error) = event(DownloadEvent::Published(path)) {
                    return Err(interrupted(summary, error.into()));
                }
            }
            Err(einstar_vega::Error::Cancelled) => {
                return Err(interrupted(summary, Error::Cancelled));
            }
            Err(error) => {
                if matches!(error, einstar_vega::Error::Published { .. }) {
                    summary.published += 1;
                }
                let message = format!("{}: {error}", path.display());
                summary.failures.push(message);
                if let Err(error) = event(DownloadEvent::Failed {
                    path,
                    error: error.to_string(),
                }) {
                    return Err(interrupted(summary, error.into()));
                }
            }
        }
    }
    Ok(summary)
}
