#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;
use std::time::Duration;

use fsspec_rs::{ChangeKind, FileSystem, LocalFs, MemoryFs, OpenMode, PathWatch};

#[test]
fn memory_watch_filters_siblings_and_reports_publication() {
    let fs = MemoryFs::new();
    let direct = fs.watch("/orders", false).unwrap();
    let tree = fs.watch("/orders/", true).unwrap();
    fs.pipe_file("/orders-old/a", b"ignore").unwrap();
    let mut file = fs.open("/orders/day/a", OpenMode::Write, None).unwrap();
    file.write_all(b"new").unwrap();
    assert!(tree.wait(Some(Duration::ZERO)).unwrap().is_none());
    file.commit().unwrap();
    assert!(direct.wait(Some(Duration::ZERO)).unwrap().is_none());
    let event = futures_lite::future::block_on(tree.next())
        .unwrap()
        .unwrap();
    assert_eq!(event.path, "/orders/day/a");
    assert_eq!(event.kind, ChangeKind::Created);
    fs.pipe_file("/orders/day/a", b"old").unwrap();
    fs.rm_file("/orders/day/a").unwrap();
    for kind in [ChangeKind::Modified, ChangeKind::Removed] {
        assert_eq!(tree.wait(Some(Duration::ZERO)).unwrap().unwrap().kind, kind);
    }
}

#[test]
fn cancellation_wakes_blocked_wait_and_stops_delivery() {
    let fs = MemoryFs::new();
    let watch = Arc::new(fs.watch("/", true).unwrap());
    let waiter = watch.clone();
    let task = std::thread::spawn(move || waiter.wait(None).unwrap());
    watch.cancel();
    watch.cancel();
    fs.pipe_file("/orders", b"a").unwrap();
    assert!(task.join().unwrap().is_none());
    assert!(watch.wait(None).unwrap().is_none());
}

#[test]
fn overflow_signals_rescan_without_blocking_the_writer() {
    let fs = MemoryFs::new();
    let watch = fs.watch("/data", true).unwrap();
    for i in 0..1000 {
        fs.pipe_file(&format!("/data/{i}"), b"a").unwrap();
    }
    let mut events = Vec::new();
    while let Some(event) = watch.wait(Some(Duration::ZERO)).unwrap() {
        events.push(event);
    }
    assert!(events.len() < 1000);
    assert!(events
        .iter()
        .any(|event| event.kind == ChangeKind::Rescan && event.path == "/data"));
}

#[test]
fn local_watch_handles_new_file_and_ignores_siblings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orders");
    let watch = LocalFs::new().watch(file.to_str().unwrap(), false).unwrap();
    std::fs::write(dir.path().join("elsewhere"), b"x").unwrap();
    std::fs::write(&file, b"a").unwrap();
    let event = watch.wait(Some(Duration::from_secs(4))).unwrap().unwrap();
    assert_eq!(event.path, file.to_str().unwrap());
}

#[test]
fn watch_rejects_zero_poll_interval() {
    assert!(PathWatch::open(Arc::new(MemoryFs::new()), "/", false, Some(Duration::ZERO)).is_err());
}

#[test]
fn backend_error_ends_a_subscription() {
    let (sender, watch) = PathWatch::channel("/orders");
    sender.fail(fsspec_rs::FsError::PermissionDenied("/orders".into()));
    assert!(matches!(
        watch.wait(None),
        Err(fsspec_rs::FsError::PermissionDenied(_))
    ));
    assert_eq!(watch.wait(None).unwrap(), None);
}

#[test]
fn memory_directory_events_respect_recursion_and_discard() {
    let fs = MemoryFs::new();
    let root = fs.watch("/", false).unwrap();
    let tree = fs.watch("/", true).unwrap();
    fs.mkdir("/orders/day", true).unwrap();
    let mut file = fs.open("/orders/day/part", OpenMode::Write, None).unwrap();
    file.write_all(b"pending").unwrap();
    file.discard().unwrap();
    fs.rmdir("/orders/day").unwrap();
    for (path, kind) in [
        ("/orders", ChangeKind::Created),
        ("/orders/day", ChangeKind::Created),
        ("/orders/day", ChangeKind::Removed),
    ] {
        let event = tree.wait(Some(Duration::ZERO)).unwrap().unwrap();
        assert_eq!((event.path.as_str(), event.kind), (path, kind));
    }
    assert_eq!(
        root.wait(Some(Duration::ZERO)).unwrap().unwrap().path,
        "/orders"
    );
    assert_eq!(root.wait(Some(Duration::ZERO)).unwrap(), None);
    assert_eq!(tree.wait(Some(Duration::ZERO)).unwrap(), None);
}
