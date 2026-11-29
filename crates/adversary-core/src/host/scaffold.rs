use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

use crate::AdapterError;

/// Publishes a complete scaffold with file paths relative to its root.
pub fn initialize(path: &Path, bundle: &[u8]) -> Result<PathBuf, AdapterError> {
    let target = resolve_target(path)?;
    let destination = target.join(".adv");
    match fs::symlink_metadata(&destination) {
        Ok(_) => return Err(already_exists(&destination)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(init_error(&destination, error)),
    }

    let temporary = super::temporary_directory(&target, ".adv-init")
        .map_err(|error| init_error(&destination, error))?;
    let result = unpack(&temporary, bundle).and_then(|()| publish(&temporary, &destination));

    if let Err(error) = result {
        let message = if error.kind() == io::ErrorKind::AlreadyExists
            || fs::symlink_metadata(&destination).is_ok()
        {
            already_exists(&destination)
        } else {
            init_error(&destination, error)
        };

        if let Err(cleanup) = fs::remove_dir_all(&temporary) {
            return Err(AdapterError::new(format!(
                "{message} Temporary files remain at {}: {cleanup}",
                temporary.display()
            )));
        }
        return Err(message);
    }
    Ok(target)
}

fn unpack(directory: &Path, bundle: &[u8]) -> io::Result<()> {
    let mut archive = tar::Archive::new(bundle);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?;
        if !entry.header().entry_type().is_file()
            || name.as_os_str().is_empty()
            || name
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid scaffold archive entry",
            ));
        }
        let path = directory.join(name);
        fs::create_dir_all(path.parent().expect("scaffold file has a parent"))?;
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)?;
        io::copy(&mut entry, &mut file)?;
    }
    Ok(())
}

fn resolve_target(path: &Path) -> Result<PathBuf, AdapterError> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| {
                AdapterError::new(format!("cannot determine the current directory: {error}"))
            })?
            .join(path)
    };
    let resolve_error = |error: io::Error| match error.kind() {
        io::ErrorKind::NotFound => AdapterError::new(format!(
            "target directory does not exist: {}",
            absolute.display()
        )),
        io::ErrorKind::NotADirectory => AdapterError::new(format!(
            "target path must be a directory: {}",
            absolute.display()
        )),
        _ => AdapterError::new(format!(
            "cannot resolve target directory {}: {error}",
            absolute.display()
        )),
    };
    let target = fs::canonicalize(&absolute).map_err(resolve_error)?;
    if !fs::metadata(&target).map_err(resolve_error)?.is_dir() {
        return Err(AdapterError::new(format!(
            "target path must be a directory: {}",
            target.display()
        )));
    }
    Ok(target)
}

fn already_exists(destination: &Path) -> AdapterError {
    AdapterError::new(format!(
        "{} already exists. Use a different target directory to create a new scaffold.",
        destination.display()
    ))
}

fn init_error(destination: &Path, error: impl std::fmt::Display) -> AdapterError {
    AdapterError::new(format!(
        "cannot initialize {}: {error}",
        destination.display()
    ))
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn publish(source: &Path, destination: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE).map_err(io::Error::from)
}

#[cfg(windows)]
fn publish(source: &Path, destination: &Path) -> io::Result<()> {
    atomicwrites::move_atomic(source, destination)
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple",
    windows
)))]
fn publish(_source: &Path, _destination: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic directory creation is unavailable on this platform",
    ))
}
