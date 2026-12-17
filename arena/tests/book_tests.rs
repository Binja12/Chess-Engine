//! # The opening book download (arena)
//!
//! **What is tested.** `ensure_book(file, url)`: after it, the opening file is there, downloaded
//! and unpacked from the zip at `url` when it was missing.
//! - the file exists: nothing happens, the answer is `Ok(false)`, the file is not changed, also
//!   when the address cannot be reached;
//! - the file is missing: it is downloaded and unpacked, the answer is `Ok(true)`, the file has
//!   the content it has inside the zip, and no `.zip` is left in its folder;
//! - a missing folder (and its parents) is created;
//! - a second call gives `Ok(false)`;
//! - an address that cannot be reached is an error, with no file and no `.zip` left behind;
//! - a zip without a file of that name is an error, and the file does not exist afterwards;
//! - a download that is not a zip is an error;
//! - every error text starts with `opening book: `.
//!
//! **No network.** The "download" is a `file:///` address of a zip the test makes itself in a
//! temporary folder, with Windows' own `tar.exe`. Every test has its own folder under the
//! system's temporary folder and removes it at the end.
//!
//! Run only these tests with `cargo test -p arena --test book_tests`.

use arena::book::ensure_book;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Windows' own `tar.exe`, used to make the zips.
const TAR: &str = r"C:\Windows\System32\tar.exe";

/// The name of the opening file in most tests.
const BOOK_NAME: &str = "little_book.pgn";

/// The content of the opening file inside the zip.
const BOOK_TEXT: &str =
    "[Event \"?\"]\n\n1. e4 e5 2. Nf3 Nc6 1/2-1/2\n\n[Event \"?\"]\n\n1. d4 d5 *\n";

/// A folder of one test under the system's temporary folder. It is removed, with everything in
/// it, when the test ends, also when the test fails.
struct TestFolder {
    path: PathBuf,
}

impl TestFolder {
    /// A new empty folder for the test called `test`.
    fn new(test: &str) -> TestFolder {
        let path =
            std::env::temp_dir().join(format!("arena_book_tests_{}_{test}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("the test folder must be created");
        TestFolder { path }
    }

    /// The path of `name` inside the folder.
    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// A new empty folder called `name` inside the folder.
    fn subfolder(&self, name: &str) -> PathBuf {
        let path = self.join(name);
        fs::create_dir_all(&path).expect("the subfolder must be created");
        path
    }
}

impl Drop for TestFolder {
    /// Removes the folder and everything in it.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Makes `<folder>/<zip_name>`, a zip that holds one file called `inner_name` with the content
/// `text`, and gives the zip's path. Only the zip is left in `folder`.
fn make_zip(folder: &Path, zip_name: &str, inner_name: &str, text: &str) -> PathBuf {
    fs::write(folder.join(inner_name), text).expect("the file to zip must be written");
    let status = Command::new(TAR)
        .args(["-a", "-c", "-f", zip_name, inner_name])
        .current_dir(folder)
        .status()
        .expect("tar.exe must start");
    assert!(status.success(), "tar.exe must make the zip");
    fs::remove_file(folder.join(inner_name)).expect("the zipped file must be removed");
    let zip = folder.join(zip_name);
    assert!(zip.is_file(), "the zip must exist: {}", zip.display());
    zip
}

/// The `file:///` address of `path`, with forward slashes.
fn file_url(path: &Path) -> String {
    format!("file:///{}", path.display().to_string().replace('\\', "/"))
}

/// The names of the `.zip` files in `folder`. None when the folder does not exist.
fn zips_in(folder: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .map(|entry| entry.expect("the folder must be readable").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| name.to_lowercase().ends_with(".zip"))
        .collect()
}

/// Checks that an error text starts with `opening book: `.
fn assert_book_error_text(text: &str) {
    assert!(
        text.starts_with("opening book: "),
        "the error must start with `opening book: `: {text}"
    );
}

// 1. The file exists: the answer is Ok(false) and the file is not changed, even though the
//    address cannot be reached.
#[test]
fn an_existing_file_is_left_alone_when_the_address_cannot_be_reached() {
    let folder = TestFolder::new("existing_unreachable");
    let file = folder.join(BOOK_NAME);
    fs::write(&file, "my own book").unwrap();
    let url = file_url(&folder.join("no_such_download.zip"));

    let answer = ensure_book(&file, &url);

    assert_eq!(answer.ok(), Some(false));
    assert_eq!(fs::read_to_string(&file).unwrap(), "my own book");
    assert!(zips_in(&folder.path).is_empty());
}

// 2. The file exists and the address has a zip with another content: nothing is downloaded, the
//    file keeps its own content.
#[test]
fn an_existing_file_is_not_replaced_by_the_download() {
    let folder = TestFolder::new("existing_reachable");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    let zip = make_zip(&source, "little_book.pgn.zip", BOOK_NAME, BOOK_TEXT);
    let file = target.join(BOOK_NAME);
    fs::write(&file, "my own book").unwrap();

    let answer = ensure_book(&file, &file_url(&zip));

    assert_eq!(answer.ok(), Some(false));
    assert_eq!(fs::read_to_string(&file).unwrap(), "my own book");
    assert!(zips_in(&target).is_empty());
}

// 3. The file is missing: the answer is Ok(true), the file exists with the content it has inside
//    the zip, and no .zip is left in its folder.
#[test]
fn a_missing_file_is_downloaded_and_unpacked() {
    let folder = TestFolder::new("missing");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    let zip = make_zip(&source, "little_book.pgn.zip", BOOK_NAME, BOOK_TEXT);
    let file = target.join(BOOK_NAME);

    let answer = ensure_book(&file, &file_url(&zip));

    assert_eq!(answer.ok(), Some(true));
    assert!(file.is_file(), "the opening file must exist");
    assert_eq!(fs::read_to_string(&file).unwrap(), BOOK_TEXT);
    assert!(zips_in(&target).is_empty(), "no .zip may be left behind");
}

// 4. The zip at the address is still there after the download, unchanged.
#[test]
fn the_zip_at_the_address_is_not_touched() {
    let folder = TestFolder::new("source_kept");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    let zip = make_zip(&source, "little_book.pgn.zip", BOOK_NAME, BOOK_TEXT);
    let before = fs::read(&zip).unwrap();
    let file = target.join(BOOK_NAME);

    let answer = ensure_book(&file, &file_url(&zip));

    assert_eq!(answer.ok(), Some(true));
    assert_eq!(fs::read(&zip).unwrap(), before);
}

// 5. The folder of the file, and its parents, are missing: they are created, and the file is
//    downloaded into them.
#[test]
fn a_missing_folder_and_its_parents_are_created() {
    let folder = TestFolder::new("missing_folder");
    let source = folder.subfolder("source");
    let zip = make_zip(&source, "little_book.pgn.zip", BOOK_NAME, BOOK_TEXT);
    let deep = folder.join("target").join("books").join("eight_moves");
    let file = deep.join(BOOK_NAME);
    assert!(!folder.join("target").exists());

    let answer = ensure_book(&file, &file_url(&zip));

    assert_eq!(answer.ok(), Some(true));
    assert_eq!(fs::read_to_string(&file).unwrap(), BOOK_TEXT);
    assert!(zips_in(&deep).is_empty(), "no .zip may be left behind");
}

// 6. A second call after a download gives Ok(false) and leaves the file as it is.
#[test]
fn a_second_call_downloads_nothing() {
    let folder = TestFolder::new("second_call");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    let zip = make_zip(&source, "little_book.pgn.zip", BOOK_NAME, BOOK_TEXT);
    let url = file_url(&zip);
    let file = target.join(BOOK_NAME);

    assert_eq!(ensure_book(&file, &url).ok(), Some(true));
    assert_eq!(ensure_book(&file, &url).ok(), Some(false));

    assert_eq!(fs::read_to_string(&file).unwrap(), BOOK_TEXT);
    assert!(zips_in(&target).is_empty());
}

// 7. A second call gives Ok(false) also when the address cannot be reached any more.
#[test]
fn a_second_call_does_not_need_the_address() {
    let folder = TestFolder::new("second_call_offline");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    let zip = make_zip(&source, "little_book.pgn.zip", BOOK_NAME, BOOK_TEXT);
    let url = file_url(&zip);
    let file = target.join(BOOK_NAME);

    assert_eq!(ensure_book(&file, &url).ok(), Some(true));
    fs::remove_file(&zip).unwrap();
    assert_eq!(ensure_book(&file, &url).ok(), Some(false));

    assert_eq!(fs::read_to_string(&file).unwrap(), BOOK_TEXT);
}

// 8. The zip holds more files than the opening file: the opening file is there afterwards with
//    its own content.
#[test]
fn a_zip_with_more_files_gives_the_opening_file() {
    let folder = TestFolder::new("more_files");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    fs::write(source.join(BOOK_NAME), BOOK_TEXT).unwrap();
    fs::write(source.join("readme.txt"), "about the book").unwrap();
    let status = Command::new(TAR)
        .args(["-a", "-c", "-f", "books.zip", "readme.txt", BOOK_NAME])
        .current_dir(&source)
        .status()
        .expect("tar.exe must start");
    assert!(status.success(), "tar.exe must make the zip");
    let file = target.join(BOOK_NAME);

    let answer = ensure_book(&file, &file_url(&source.join("books.zip")));

    assert_eq!(answer.ok(), Some(true));
    assert_eq!(fs::read_to_string(&file).unwrap(), BOOK_TEXT);
    assert!(zips_in(&target).is_empty(), "no .zip may be left behind");
}

// 9. The address cannot be reached: the answer is an error that starts with `opening book: `,
//    the file does not exist afterwards, and no .zip is left behind.
#[test]
fn an_address_that_cannot_be_reached_is_an_error() {
    let folder = TestFolder::new("unreachable");
    let target = folder.subfolder("target");
    let file = target.join(BOOK_NAME);
    let url = file_url(&folder.join("no_such_download.zip"));

    let answer = ensure_book(&file, &url);

    let error = answer.expect_err("an address that cannot be reached must be an error");
    assert_book_error_text(&error.to_string());
    assert!(!file.exists(), "the opening file must not exist");
    assert!(zips_in(&target).is_empty(), "no .zip may be left behind");
}

// 10. The address cannot be reached and the folder of the file is missing too: an error, no
//     file, and no .zip left behind.
#[test]
fn an_address_that_cannot_be_reached_is_an_error_in_a_missing_folder() {
    let folder = TestFolder::new("unreachable_missing_folder");
    let target = folder.join("target").join("books");
    let file = target.join(BOOK_NAME);
    let url = file_url(&folder.join("no_such_download.zip"));

    let answer = ensure_book(&file, &url);

    let error = answer.expect_err("an address that cannot be reached must be an error");
    assert_book_error_text(&error.to_string());
    assert!(!file.exists(), "the opening file must not exist");
    assert!(zips_in(&target).is_empty(), "no .zip may be left behind");
}

// 11. The zip has no file with the name of the opening file: the answer is an error that starts
//     with `opening book: `, and the opening file does not exist afterwards.
#[test]
fn a_zip_without_the_opening_file_is_an_error() {
    let folder = TestFolder::new("other_name");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    let zip = make_zip(&source, "other_book.pgn.zip", "other_book.pgn", BOOK_TEXT);
    let file = target.join(BOOK_NAME);

    let answer = ensure_book(&file, &file_url(&zip));

    let error = answer.expect_err("a zip without the opening file must be an error");
    assert_book_error_text(&error.to_string());
    assert!(!file.exists(), "the opening file must not exist");
}

// 12. What is downloaded is not a zip: the answer is an error that starts with `opening book: `.
#[test]
fn a_download_that_is_not_a_zip_is_an_error() {
    let folder = TestFolder::new("not_a_zip");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    let not_a_zip = source.join("little_book.pgn.zip");
    fs::write(&not_a_zip, "this is plain text, not a zip").unwrap();
    let file = target.join(BOOK_NAME);

    let answer = ensure_book(&file, &file_url(&not_a_zip));

    let error = answer.expect_err("a download that is not a zip must be an error");
    assert_book_error_text(&error.to_string());
}

// 13. After an error, a call with an address that works downloads the file.
#[test]
fn a_download_works_after_an_error() {
    let folder = TestFolder::new("after_error");
    let source = folder.subfolder("source");
    let target = folder.subfolder("target");
    let zip = make_zip(&source, "little_book.pgn.zip", BOOK_NAME, BOOK_TEXT);
    let file = target.join(BOOK_NAME);
    let bad_url = file_url(&folder.join("no_such_download.zip"));

    assert!(ensure_book(&file, &bad_url).is_err());
    let answer = ensure_book(&file, &file_url(&zip));

    assert_eq!(answer.ok(), Some(true));
    assert_eq!(fs::read_to_string(&file).unwrap(), BOOK_TEXT);
    assert!(zips_in(&target).is_empty(), "no .zip may be left behind");
}
