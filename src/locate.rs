// Copyright (C) 2026 Bruno Macherel
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finds where a file the web page uploaded lives on this computer.
//!
//! Browsers don't tell a page where a chosen or dropped file is: only its name, size and bytes.
//! To offer it as a link (to keep it as a favorite), vcam looks for a file with that name and
//! size in the user's folders (pictures, videos, downloads, desktop, documents, then the rest of
//! the home folder), and checks that its bytes are the ones uploaded.

use std::collections::VecDeque;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Deepest folder looked into, below a starting folder.
const MAX_DEPTH: usize = 8;
/// Most folder entries looked at, and the longest search.
const MAX_ENTRIES: usize = 200_000;
const MAX_TIME: Duration = Duration::from_secs(3);

/// The folders to look into, most likely first: the user's pictures, videos, downloads, desktop
/// and documents folders (as named in `~/.config/user-dirs.dirs` on Linux), then the home folder.
fn roots(home: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Ok(dirs) = std::fs::read_to_string(home.join(".config/user-dirs.dirs")) {
        for key in [
            "XDG_PICTURES_DIR",
            "XDG_VIDEOS_DIR",
            "XDG_DOWNLOAD_DIR",
            "XDG_DESKTOP_DIR",
            "XDG_DOCUMENTS_DIR",
        ] {
            let value = dirs
                .lines()
                .find_map(|l| l.trim().strip_prefix(key)?.strip_prefix('='));
            if let Some(v) = value {
                let v = v.trim().trim_matches('"');
                let dir = match v.strip_prefix("$HOME") {
                    Some(rest) => home.join(rest.trim_start_matches('/')),
                    None => PathBuf::from(v),
                };
                if dir != home {
                    roots.push(dir);
                }
            }
        }
    }
    for name in [
        "Pictures",
        "Images",
        "Videos",
        "Vidéos",
        "Downloads",
        "Téléchargements",
        "Desktop",
        "Bureau",
        "Documents",
    ] {
        roots.push(home.join(name));
    }
    roots.push(home.to_path_buf());
    let mut seen = Vec::new();
    roots.retain(|r| {
        r.is_dir() && !seen.contains(r) && {
            seen.push(r.clone());
            true
        }
    });
    roots
}

/// The first file named `name`, `size` bytes long, for which `same` holds, under `roots`
/// (breadth first, hidden folders and links to folders skipped, folders already searched not
/// searched again).
fn find_in(
    roots: &[PathBuf],
    name: &str,
    size: u64,
    same: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let started = Instant::now();
    let mut entries = 0;
    let mut done: Vec<&Path> = Vec::new();
    for root in roots {
        let mut queue = VecDeque::from([(root.clone(), 0)]);
        while let Some((dir, depth)) = queue.pop_front() {
            if roots
                .iter()
                .any(|r| r != root && *r == dir && done.contains(&r.as_path()))
            {
                continue; // searched already, as a starting folder
            }
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in read.flatten() {
                entries += 1;
                if entries > MAX_ENTRIES || started.elapsed() > MAX_TIME {
                    return None;
                }
                let file_name = entry.file_name();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    let hidden = file_name.to_string_lossy().starts_with('.');
                    if !hidden && depth < MAX_DEPTH {
                        queue.push_back((entry.path(), depth + 1));
                    }
                } else if file_name == name
                    && entry
                        .metadata()
                        .is_ok_and(|m| m.is_file() && m.len() == size)
                    && same(&entry.path())
                {
                    return Some(entry.path());
                }
            }
        }
        done.push(root);
    }
    None
}

/// Where the file named `name`, `size` bytes long, whose bytes are those of `uploaded` (when
/// given), is in the user's folders.
pub fn find(name: &str, size: u64, uploaded: Option<&Path>) -> Option<PathBuf> {
    if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
        return None;
    }
    let home = std::env::home_dir()?;
    let same = |path: &Path| uploaded.is_none_or(|u| same_bytes(path, u));
    find_in(&roots(&home), name, size, &same)
}

/// Whether two files have the same bytes.
fn same_bytes(a: &Path, b: &Path) -> bool {
    let (Ok(mut a), Ok(mut b)) = (File::open(a), File::open(b)) else {
        return false;
    };
    let (mut x, mut y) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let n = match read_full(&mut a, &mut x) {
            Ok(n) => n,
            Err(_) => return false,
        };
        match read_full(&mut b, &mut y) {
            Ok(m) if m == n => {}
            _ => return false,
        }
        if x[..n] != y[..n] {
            return false;
        }
        if n == 0 {
            return true;
        }
    }
}

/// Fills `buf` as far as the file goes.
fn read_full(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_uploaded_file() {
        let dir = std::env::temp_dir().join(format!("vcam-locate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pics = dir.join("Pictures/xmas");
        let other = dir.join("Other");
        let hidden = dir.join(".cache");
        for d in [&pics, &other, &hidden] {
            std::fs::create_dir_all(d).unwrap();
        }
        // Same name and size, other bytes: not it.
        std::fs::write(other.join("snow.jpg"), b"aaaa").unwrap();
        std::fs::write(pics.join("snow.jpg"), b"bbbb").unwrap();
        std::fs::write(hidden.join("hid.jpg"), b"cccc").unwrap();
        let uploaded = dir.join("uploaded");
        std::fs::write(&uploaded, b"bbbb").unwrap();
        let same = |p: &Path| same_bytes(p, &uploaded);
        let roots = vec![dir.join("Pictures"), dir.clone()];
        assert_eq!(
            find_in(&roots, "snow.jpg", 4, &same),
            Some(pics.join("snow.jpg"))
        );
        // From the home folder only, the other one comes first but differs.
        assert_eq!(
            find_in(std::slice::from_ref(&dir), "snow.jpg", 4, &same),
            Some(pics.join("snow.jpg"))
        );
        assert_eq!(find_in(&roots, "snow.jpg", 5, &|_| true), None);
        assert_eq!(
            find_in(&roots, "hid.jpg", 4, &|_| true),
            None,
            "hidden folders are skipped"
        );
        assert!(same_bytes(&uploaded, &pics.join("snow.jpg")));
        assert!(!same_bytes(&uploaded, &other.join("snow.jpg")));
        assert!(find("../x", 1, None).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
