//! How a renamed file's row names where the file was.
use unicode_width::UnicodeWidthStr;

/// `old_path` as read from the folder of `new_path` when that is shorter, else whole:
/// `src/a/old.rs` is `./old.rs` for `src/a/new.rs`, and `../a/old.rs` for `src/b/new.rs`.
/// A relative path always starts with `./` or `../`, so a path with neither is the whole one.
pub(super) fn old_path_beside(old_path: &str, new_path: &str) -> String {
    let relative = relative_to_folder_of(old_path, new_path);
    if relative.width() < old_path.width() { relative } else { old_path.to_owned() }
}

fn relative_to_folder_of(path: &str, file: &str) -> String {
    let from: Vec<&str> = file.split('/').collect();
    let to: Vec<&str> = path.split('/').collect();
    let (from_folders, to_folders) = (&from[..from.len() - 1], &to[..to.len() - 1]);
    let shared = from_folders.iter().zip(to_folders).take_while(|(a, b)| a == b).count();
    let folders_up = from_folders.len() - shared;
    let start = if folders_up == 0 { "./".to_owned() } else { "../".repeat(folders_up) };
    format!("{start}{}", to[shared..].join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_renamed_in_its_folder_reads_by_its_old_name() {
        assert_eq!(old_path_beside("apps/a/src/x/old.ts", "apps/a/src/x/new.ts"), "./old.ts");
    }

    #[test]
    fn a_file_from_a_sibling_folder_goes_up_once() {
        assert_eq!(old_path_beside("apps/a/src/y/old.ts", "apps/a/src/x/new.ts"), "../y/old.ts");
    }

    #[test]
    fn a_file_from_a_deeper_or_a_higher_folder_reads_from_the_new_one() {
        assert_eq!(old_path_beside("apps/a/src/x/deep/er/old.ts", "apps/a/src/x/new.ts"), "./deep/er/old.ts");
        assert_eq!(old_path_beside("apps/a/old.ts", "apps/a/src/x/new.ts"), "../../old.ts");
    }

    #[test]
    fn a_file_moved_from_or_to_the_root_keeps_its_full_path() {
        assert_eq!(old_path_beside("old.ts", "new.ts"), "old.ts");
        assert_eq!(old_path_beside("root.txt", "src/root.txt"), "root.txt");
        assert_eq!(old_path_beside("src/old.ts", "new.ts"), "src/old.ts");
    }

    #[test]
    fn a_file_from_a_folder_with_nothing_in_common_keeps_its_full_path() {
        assert_eq!(old_path_beside("docs/old.md", "src/x/new.md"), "docs/old.md");
    }

    #[test]
    fn a_relative_path_as_long_as_the_full_one_gives_way_to_it() {
        assert_eq!(old_path_beside("ab/old.ts", "ab/x/new.ts"), "ab/old.ts");
        assert_eq!(old_path_beside("a/old.ts", "a/new.ts"), "a/old.ts");
    }

    #[test]
    fn folders_that_only_start_alike_are_not_shared() {
        assert_eq!(old_path_beside("packages/pay/old.ts", "packages/payments/new.ts"), "../pay/old.ts");
    }
}
