//! The downloaded opening book: makes sure the file is there, downloading it again when it is
//! missing.
//!
//! The download and the unpacking are done by two programs that come with Windows, `curl.exe`
//! and `tar.exe`, so the arena needs no crates for HTTP and zip files.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Makes sure the opening file `file` exists. When it is missing, the zip at `url` is downloaded
/// into the file's folder (made when it is missing too) and the file is unpacked from it; the
/// zip is removed again. Gives `true` when the file was downloaded, `false` when it was already
/// there. After an error the file does not exist.
pub fn ensure_book(file: &Path, url: &str) -> Result<bool, BookError> {
    if file.exists() {
        return Ok(false);
    }
    let name = file
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| BookError::new(&format!("`{}` is not a file name", file.display())))?;
    // a file name alone has an empty parent: the current folder
    let folder = match file.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    fs::create_dir_all(folder)
        .map_err(|error| BookError::new(&format!("cannot make the folder: {error}")))?;

    let zip = folder.join(format!("{name}.download.zip"));
    let unpacked = download(url, &zip).and_then(|()| unpack(&zip, folder, name));
    // the zip is only needed for the unpacking, whether it worked or not
    let _ = fs::remove_file(&zip);
    if let Err(error) = unpacked {
        // do not leave half a file behind
        let _ = fs::remove_file(file);
        return Err(error);
    }
    if file.exists() {
        Ok(true)
    } else {
        Err(BookError::new(&format!(
            "the zip has no file called `{name}`"
        )))
    }
}

/// Downloads `url` into the file `zip`, with `curl`.
fn download(url: &str, zip: &Path) -> Result<(), BookError> {
    let mut curl = Command::new(system_tool("curl"));
    // -sS: quiet, but show errors; -f: an HTTP error is a failure; -L: follow redirects
    curl.args(["-sS", "-f", "-L", "-o"])
        .arg(zip)
        .args(["--url", url]);
    run(curl, "the download")
}

/// Unpacks the file called `name` from `zip` into `folder`, with `tar`.
fn unpack(zip: &Path, folder: &Path, name: &str) -> Result<(), BookError> {
    let mut tar = Command::new(system_tool("tar"));
    tar.arg("-x")
        .arg("-f")
        .arg(zip)
        .arg("-C")
        .arg(folder)
        .arg(name);
    run(tar, "the unpacking")
}

/// Runs `command` to its end. An error, naming `step`, when it cannot be started or it fails.
fn run(mut command: Command, step: &str) -> Result<(), BookError> {
    let output = command
        .output()
        .map_err(|error| BookError::new(&format!("{step} could not be started: {error}")))?;
    if output.status.success() {
        Ok(())
    } else {
        let said = String::from_utf8_lossy(&output.stderr);
        Err(BookError::new(&format!("{step} failed: {}", said.trim())))
    }
}

/// Where the Windows program `name` is: `System32\name.exe` in the Windows folder, so that a
/// different program of the same name earlier in the `PATH` (Git's `tar` cannot unpack a zip) is
/// not run instead. Without a Windows folder, the bare name.
fn system_tool(name: &str) -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(|root| {
            PathBuf::from(root)
                .join("System32")
                .join(format!("{name}.exe"))
        })
        .filter(|tool| tool.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Why the opening book could not be made available.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookError {
    /// What went wrong.
    problem: String,
}

impl BookError {
    /// The error with what went wrong.
    pub fn new(problem: &str) -> BookError {
        BookError {
            problem: problem.to_string(),
        }
    }
}

impl fmt::Display for BookError {
    /// Writes the error as `opening book: ...`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "opening book: {}", self.problem)
    }
}
