//! Path events are hints. Re-read the affected paths after a notification.
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use async_channel::{Receiver, Sender, TrySendError};
use futures_lite::future::{block_on, or};
use futures_timer::Delay;

use crate::{FileInfo, FsError, FsResult, SharedFileSystem};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChangeKind {
    Created,
    Modified,
    Removed,
    /// Events were lost or coalesced. Refresh the watched root.
    Rescan,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PathEvent {
    pub path: String,
    pub kind: ChangeKind,
}

/// Producer half of a bounded path watch. Sending never waits for the reader.
#[derive(Clone)]
pub struct WatchSender {
    root: String,
    tx: Sender<FsResult<PathEvent>>,
}

impl WatchSender {
    pub fn send(&self, event: PathEvent) {
        if let Err(TrySendError::Full(_)) = self.tx.try_send(Ok(event)) {
            let _ = self.tx.force_send(Ok(PathEvent {
                path: self.root.clone(),
                kind: ChangeKind::Rescan,
            }));
        }
    }

    pub fn fail(&self, error: FsError) {
        let _ = self.tx.force_send(Err(error));
        self.tx.close();
    }
}

/// One subscription. Drop or cancel to release backend resources and wake readers.
pub struct PathWatch {
    rx: Receiver<FsResult<PathEvent>>,
    guard: Mutex<Option<Box<dyn Send>>>,
}

impl PathWatch {
    /// Prefer native events. Only fall back to metadata polling with explicit consent.
    pub fn open(
        fs: SharedFileSystem,
        path: &str,
        recursive: bool,
        poll_interval: Option<Duration>,
    ) -> FsResult<Self> {
        if poll_interval
            .is_some_and(|d| d.is_zero() || std::time::Instant::now().checked_add(d).is_none())
        {
            return Err(FsError::InvalidArgument("invalid poll interval".into()));
        }
        match (fs.watch(path, recursive), poll_interval) {
            (Err(FsError::NotSupported(_)), Some(interval)) => {
                Self::poll(fs, path.to_owned(), recursive, interval)
            }
            (result, _) => result,
        }
    }

    /// Backends retain the sender until the subscription ends.
    pub fn channel(root: &str) -> (WatchSender, Self) {
        let (tx, rx) = async_channel::bounded(256);
        (
            WatchSender {
                root: root.into(),
                tx,
            },
            Self {
                rx,
                guard: Mutex::new(None),
            },
        )
    }

    /// Keep a backend subscription alive until cancellation or drop.
    pub fn with_guard(mut self, guard: impl Send + 'static) -> Self {
        *self.guard.get_mut().unwrap() = Some(Box::new(guard));
        self
    }

    /// Returns None after the producer disconnects or the watch is cancelled.
    pub async fn next(&self) -> FsResult<Option<PathEvent>> {
        self.rx.recv().await.ok().transpose()
    }

    /// None means the wait timed out or the watch ended. A timeout leaves it usable.
    pub fn wait(&self, timeout: Option<Duration>) -> FsResult<Option<PathEvent>> {
        match timeout {
            None => block_on(self.next()),
            Some(t) if t.is_zero() => self.rx.try_recv().ok().transpose(),
            Some(t) => {
                if std::time::Instant::now().checked_add(t).is_none() {
                    return Err(FsError::InvalidArgument("invalid timeout".into()));
                }
                block_on(or(self.next(), async {
                    Delay::new(t).await;
                    Ok(None)
                }))
            }
        }
    }

    pub fn cancel(&self) {
        self.rx.close();
        while self.rx.try_recv().is_ok() {}
        self.guard.lock().unwrap().take();
    }

    fn poll(
        fs: SharedFileSystem,
        path: String,
        recursive: bool,
        interval: Duration,
    ) -> FsResult<Self> {
        let (sender, watch) = Self::channel(&path);
        let mut previous = snapshot(&fs, &path, recursive, &sender)?;
        std::thread::Builder::new().spawn(move || loop {
            block_on(or(sender.tx.closed(), Delay::new(interval)));
            if sender.tx.is_closed() {
                break;
            }
            let current = match snapshot(&fs, &path, recursive, &sender) {
                Ok(entries) => entries,
                Err(error) => {
                    sender.fail(error);
                    break;
                }
            };
            for (name, info) in &current {
                let kind = match previous.get(name) {
                    None => ChangeKind::Created,
                    Some(old) if old != info => ChangeKind::Modified,
                    _ => continue,
                };
                sender.send(PathEvent {
                    path: name.clone(),
                    kind,
                });
            }
            for name in previous.keys().filter(|name| !current.contains_key(*name)) {
                sender.send(PathEvent {
                    path: name.clone(),
                    kind: ChangeKind::Removed,
                });
            }
            previous = current;
        })?;
        Ok(watch)
    }
}

fn snapshot(
    fs: &SharedFileSystem,
    path: &str,
    recursive: bool,
    sender: &WatchSender,
) -> FsResult<BTreeMap<String, FileInfo>> {
    let mut entries = BTreeMap::new();
    let root = match fs.info(path) {
        Ok(info) => info,
        Err(FsError::NotFound(_)) => return Ok(entries),
        Err(error) => return Err(error),
    };
    let mut pending = Vec::new();
    if root.is_dir() {
        pending.push(root.name.clone());
    }
    entries.insert(root.name.clone(), root);
    while let Some(dir) = pending.pop() {
        // A listing in progress can finish after cancellation. Do not start
        // more requests for the remaining directories.
        if sender.tx.is_closed() {
            break;
        }
        let children = match fs.ls(&dir, true) {
            Ok(children) => children,
            // A directory can disappear between discovery and listing.
            Err(FsError::NotFound(_)) => {
                entries.remove(&dir);
                continue;
            }
            Err(error) => return Err(error),
        };
        for info in children {
            if recursive && info.is_dir() && !entries.contains_key(&info.name) {
                pending.push(info.name.clone());
            }
            entries.insert(info.name.clone(), info);
        }
    }
    Ok(entries)
}

pub(crate) fn local(path: &str, recursive: bool) -> FsResult<PathWatch> {
    use notify::{
        event::{ModifyKind, RenameMode},
        Event, EventKind, RecursiveMode, Watcher,
    };
    use std::path::Path;

    let requested = Path::new(path);
    // Watch the parent of a file so atomic replacement and initial creation work.
    let directory = requested.is_dir();
    let parent = if directory {
        requested
    } else {
        requested
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    }
    .canonicalize()?;
    let root = if directory {
        parent.clone()
    } else {
        parent.join(
            requested
                .file_name()
                .ok_or_else(|| FsError::InvalidArgument("missing file name".into()))?,
        )
    };
    let (sender, watch) = PathWatch::channel(path);
    let mode = if directory && recursive {
        RecursiveMode::Recursive
    } else {
        RecursiveMode::NonRecursive
    };
    let mut watcher = notify::RecommendedWatcher::new(
        move |result: notify::Result<Event>| {
            let event = match result {
                Ok(event) => event,
                Err(error) => {
                    sender.fail(FsError::Other(error.to_string()));
                    return;
                }
            };
            if event.need_rescan() || event.paths.is_empty() {
                sender.send(PathEvent {
                    path: sender.root.clone(),
                    kind: ChangeKind::Rescan,
                });
                return;
            }
            for (index, changed) in event.paths.iter().enumerate() {
                let Ok(relative) = changed.strip_prefix(&root) else {
                    continue;
                };
                if !directory && !relative.as_os_str().is_empty()
                    || !recursive && relative.components().count() > 1
                {
                    continue;
                }
                let kind = match event.kind {
                    EventKind::Access(_) => continue,
                    EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                        ChangeKind::Created
                    }
                    EventKind::Remove(_)
                    | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => ChangeKind::Removed,
                    EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                        if index == 0 {
                            ChangeKind::Removed
                        } else {
                            ChangeKind::Created
                        }
                    }
                    EventKind::Modify(ModifyKind::Name(_)) if !changed.exists() => {
                        ChangeKind::Removed
                    }
                    EventKind::Modify(_) => ChangeKind::Modified,
                    _ => ChangeKind::Rescan,
                };
                let path = if relative.as_os_str().is_empty() || kind == ChangeKind::Rescan {
                    sender.root.clone()
                } else {
                    Path::new(&sender.root)
                        .join(relative)
                        .to_string_lossy()
                        .into_owned()
                };
                sender.send(PathEvent { path, kind });
            }
        },
        notify::Config::default().with_follow_symlinks(false),
    )
    .map_err(|e| FsError::Other(e.to_string()))?;
    watcher
        .watch(&parent, mode)
        .map_err(|e| FsError::Other(e.to_string()))?;
    Ok(watch.with_guard(watcher))
}
