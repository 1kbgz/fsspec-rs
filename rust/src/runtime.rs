use std::{
    io,
    sync::{Arc, OnceLock},
};

use tokio::runtime::Runtime;

use crate::{FsError, FsResult};

// Process-owned: dropping an adapter never drops a runtime inside async code.
pub(crate) fn runtime() -> FsResult<&'static Arc<Runtime>> {
    static RUNTIME: OnceLock<io::Result<Arc<Runtime>>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .max_blocking_threads(8)
                .enable_all()
                .build()
                .map(Arc::new)
        })
        .as_ref()
        .map_err(|e| FsError::Other(format!("managed runtime: {e}")))
}
