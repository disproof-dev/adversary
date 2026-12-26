//! Publish a new bundle with the completion marker durable after its payloads.
use std::{fs, io::Write, path::Path};

use super::io_error;
use crate::AdapterError;

#[derive(Clone, Copy)]
pub(crate) struct FailureFiles<'a> {
    pub trace: &'a [u8],
    pub record: &'a [u8],
}

pub(crate) fn publish_bundle(
    destination: &Path,
    summary: &[u8],
    failure: Option<FailureFiles<'_>>,
) -> Result<(), AdapterError> {
    match failure {
        Some(FailureFiles { trace, record }) => {
            create_directory(destination, "create bundle directory")?;
            publish_file(destination, "trace.jsonl", trace)?;
            publish_file(destination, "summary.json", summary)?;
            // Persist preceding directory entries before the completion marker.
            sync_directory(destination)?;
            publish_file(destination, "failure.json", record)?;
        }
        None => {
            create_directory(destination, "create summary directory")?;
            publish_file(destination, "summary.json", summary)?;
        }
    }
    sync_bundle(destination)
}

fn create_directory(path: &Path, context: &str) -> Result<(), AdapterError> {
    fs::create_dir(path).map_err(io_error(context))
}

fn publish_file(directory: &Path, filename: &str, bytes: &[u8]) -> Result<(), AdapterError> {
    let temporary = directory.join(format!(".{filename}.tmp"));
    let final_path = directory.join(filename);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(io_error("create temporary artifact"))?;

    file.write_all(bytes).map_err(io_error("write artifact"))?;
    file.sync_all().map_err(io_error("sync artifact"))?;
    drop(file);

    // A hard link atomically claims the final filename without overwriting it.
    fs::hard_link(&temporary, &final_path).map_err(io_error("publish artifact"))?;
    fs::remove_file(&temporary).map_err(io_error("remove temporary artifact"))?;
    Ok(())
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> Result<(), AdapterError> {
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(io_error("sync directory"))
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> Result<(), AdapterError> {
    // File contents are still synchronized before publication.
    Ok(())
}

fn sync_bundle(destination: &Path) -> Result<(), AdapterError> {
    sync_directory(destination)?;

    if let Some(parent) = destination.parent() {
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        sync_directory(parent)?;
    }

    Ok(())
}
