//! The cover picture that lies beside a video as a file of its own (`cover.jpg`).
//!
//! A cover inside the file is a stream and comes with the probe; this is the other habit.

use std::path::{Path, PathBuf};

use vc_core::media::cover_file_names;

/// The cover file in the folder of `source`, if there is one. With several, the first of
/// `vc_core::media::cover_file_names` wins. The picture is not opened: whether it is one
/// shows when the UI loads it.
pub fn find_cover(source: &Path) -> Option<PathBuf> {
    // A bare name has the empty folder as its parent, which would mean the working directory.
    // And a folder the user chose says nothing about the one around it, which they did not.
    let folder = source
        .parent()
        .filter(|_| source.is_absolute() && source.is_file())?;
    cover_file_names()
        .into_iter()
        .map(|name| folder.join(name))
        // `is_file` follows links, so a linked cover counts; a folder named `cover.jpg` not.
        .find(|candidate| candidate.is_file())
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (real files in temporary folders):
    //! 1. `cover.jpg` beside the video is its cover: returned path.
    //! 2. A folder without a cover file has none, also when it holds other pictures
    //!    (`folder.jpg`, `poster.png`, `cover.gif`, `film.jpg`): `None`.
    //! 3. With several cover files JPEG wins over PNG and PNG over WebP: returned path.
    //! 4. `Cover.PNG` and `COVER.JPG` are found: returned file, compared without letter case.
    //! 5. A folder named `cover.jpg` is no cover: `None`.
    //! 6. The cover counts for every video in the folder, and not for one in a folder below:
    //!    returned paths.
    //! 7. A source without a folder (a bare name, the root) has no cover and does not panic:
    //!    `None`.
    //! 8. A folder has no cover, neither the one in it nor the one beside it, and neither has
    //!    what is not there any more: `None`.

    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn folder() -> TempDir {
        tempfile::tempdir().unwrap()
    }

    fn touch(path: &Path) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
        path.to_owned()
    }

    /// The file name of `path` in lower case: the file system may or may not keep the case
    /// the candidate was asked for.
    fn lower_name(path: &Path) -> String {
        path.file_name().unwrap().to_string_lossy().to_lowercase()
    }

    #[test]
    fn cover_jpg_beside_the_video_is_its_cover() {
        let dir = folder();
        let film = touch(&dir.path().join("film.mkv"));
        let cover = touch(&dir.path().join("cover.jpg"));

        assert_eq!(find_cover(&film), Some(cover));
    }

    #[test]
    fn a_folder_without_a_cover_file_has_none() {
        let dir = folder();
        let film = touch(&dir.path().join("film.mkv"));
        assert_eq!(find_cover(&film), None);

        for other in ["folder.jpg", "poster.png", "cover.gif", "film.jpg", "cover"] {
            touch(&dir.path().join(other));
        }
        assert_eq!(find_cover(&film), None);
    }

    #[test]
    fn jpeg_wins_over_png_and_png_over_webp() {
        let dir = folder();
        let film = touch(&dir.path().join("film.mkv"));
        touch(&dir.path().join("cover.webp"));
        assert_eq!(lower_name(&find_cover(&film).unwrap()), "cover.webp");
        touch(&dir.path().join("cover.png"));
        assert_eq!(lower_name(&find_cover(&film).unwrap()), "cover.png");
        touch(&dir.path().join("cover.jpeg"));
        assert_eq!(lower_name(&find_cover(&film).unwrap()), "cover.jpeg");
        touch(&dir.path().join("cover.jpg"));
        assert_eq!(lower_name(&find_cover(&film).unwrap()), "cover.jpg");
    }

    #[test]
    fn other_usual_spellings_are_found() {
        for name in ["Cover.PNG", "COVER.JPG", "Cover.jpg", "cover.WEBP"] {
            let dir = folder();
            let film = touch(&dir.path().join("film.mkv"));
            touch(&dir.path().join(name));

            let found = find_cover(&film).unwrap_or_else(|| panic!("{name} not found"));
            assert_eq!(found.parent(), Some(dir.path()));
            assert_eq!(lower_name(&found), name.to_lowercase());
        }
    }

    #[test]
    fn a_folder_named_like_a_cover_is_none() {
        let dir = folder();
        let film = touch(&dir.path().join("film.mkv"));
        fs::create_dir(dir.path().join("cover.jpg")).unwrap();

        assert_eq!(find_cover(&film), None);
    }

    #[test]
    fn the_cover_counts_for_every_video_in_its_folder_only() {
        let dir = folder();
        let first = touch(&dir.path().join("episode 1.mkv"));
        let second = touch(&dir.path().join("episode 2.mkv"));
        let below = touch(&dir.path().join("extras").join("making of.mkv"));
        let cover = touch(&dir.path().join("cover.jpg"));

        assert_eq!(find_cover(&first), Some(cover.clone()));
        assert_eq!(find_cover(&second), Some(cover));
        assert_eq!(find_cover(&below), None);
    }

    #[test]
    fn a_folder_has_no_cover() {
        let dir = folder();
        let films = dir.path().join("films");
        touch(&films.join("cover.jpg"));
        touch(&dir.path().join("cover.jpg"));

        assert_eq!(find_cover(&films), None);
        assert_eq!(find_cover(&dir.path().join("gone")), None);
    }

    #[test]
    fn a_source_without_a_folder_has_no_cover() {
        assert_eq!(find_cover(Path::new("")), None);
        assert_eq!(find_cover(Path::new("/")), None);
        // A bare name has the empty folder as its parent: the working directory must not be
        // searched for a cover that happens to lie there. (`src-tauri` has none, but the rule
        // is the absolute path, which this pins through a name in a folder that has a cover.)
        let dir = folder();
        touch(&dir.path().join("cover.jpg"));
        assert_eq!(find_cover(Path::new("film.mkv")), None);
        assert_eq!(find_cover(Path::new("videos/film.mkv")), None);
    }
}
