//! A separate Rust executable linked to the plugin and the same libfsspec.
use std::time::Duration;

use fsspec_rs::{ChangeKind, Condition, FsOptions, WriteOptions};
use fsspec_sys::{fsspec_status, FSSPEC_OK};

extern "C" {
    fn register_scratch() -> fsspec_status;
}

fn main() {
    fsspec_sys::use_shared_registry();
    assert_eq!(unsafe { register_scratch() }, FSSPEC_OK);
    let schema = fsspec_sys::storage_options_schema("scratch").unwrap();
    if let Some(schema) = schema {
        assert!(schema.contains(r#""additionalProperties":false"#));
    }

    let options = FsOptions::new();
    let (reader, root) = fsspec_rs::url_to_fs("scratch://first/", &options).unwrap();
    let watch = reader.watch(&root, false).unwrap();
    let (writer, path) = fsspec_sys::url_to_fs("scratch://first/item", &options).unwrap();
    assert!(writer.io_capabilities().write_missing);
    writer
        .write(
            &path,
            b"hello",
            WriteOptions {
                condition: Some(Condition::Missing),
            },
        )
        .unwrap();
    let event = watch.wait(Some(Duration::from_secs(5))).unwrap().unwrap();
    assert_eq!(event.kind, ChangeKind::Created);
    assert_eq!(reader.cat_file(&event.path, None, None).unwrap(), b"hello");
}
