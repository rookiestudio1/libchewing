//! 使用者在中英混打時選過的英文字。

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use log::warn;

/// 使用者選過的英文字，不分大小寫。
///
/// 檔案每行一個字，`-字` 代表忘記，後面的行優先。只會在檔案最後加上新的行，
/// 所以多個程式同時使用時不會互相覆蓋。
#[derive(Debug, Default)]
pub struct ChosenWords {
    path: Option<PathBuf>,
    words: BTreeSet<String>,
    /// 上次讀取時的修改時間與長度。
    stamp: Option<(SystemTime, u64)>,
}

impl ChosenWords {
    /// 讀取檔案。`None` 代表只保存在記憶體。無法讀取時視為沒有內容。
    pub fn open(path: Option<PathBuf>) -> ChosenWords {
        let mut words = ChosenWords {
            path,
            ..ChosenWords::default()
        };
        words.reload_if_changed();
        words
    }
    pub fn contains(&self, word: &str) -> bool {
        self.words.contains(&word.to_ascii_lowercase())
    }
    /// 是否有選過的字以 `text` 開頭，包含完全相同的字。
    pub fn is_prefix(&self, text: &str) -> bool {
        let text = text.to_ascii_lowercase();
        let mut from = self.words.range(text.clone()..);
        !text.is_empty() && from.next().is_some_and(|word| word.starts_with(&text))
    }
    /// 記住一個字。無法寫入檔案時，只在這個程式中有效。
    pub fn add(&mut self, word: &str) {
        if let Some(word) = normalize(word)
            && !self.words.contains(&word)
        {
            self.append(&word);
            self.words.insert(word);
        }
    }
    /// 忘記一個字。
    pub fn remove(&mut self, word: &str) {
        if let Some(word) = normalize(word)
            && self.words.contains(&word)
        {
            self.append(&format!("-{word}"));
            self.words.remove(&word);
        }
    }
    /// 其他程式修改檔案之後重新讀取。
    pub fn reload_if_changed(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        let stamp = stamp(path);
        if stamp == self.stamp {
            return;
        }
        if stamp.is_none() {
            // 使用者刪除了檔案
            self.words.clear();
            self.stamp = None;
            return;
        }
        match fs::read(path) {
            Ok(bytes) => {
                self.words = parse(&bytes);
                self.stamp = stamp;
            }
            Err(error) => warn!("無法讀取選過的英文字：{error}"),
        }
    }
    fn append(&mut self, line: &str) {
        let Some(path) = &self.path else {
            return;
        };
        match append_line(path, line) {
            Ok(()) => self.reload_if_changed(),
            Err(error) => warn!("無法記住選過的英文字：{error}"),
        }
    }
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let metadata = fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// 2 到 30 個英文字母，轉成小寫。
fn normalize(word: &str) -> Option<String> {
    let valid = (2..=30).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_alphabetic());
    valid.then(|| word.to_ascii_lowercase())
}

fn parse(bytes: &[u8]) -> BTreeSet<String> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut words = BTreeSet::new();
    for line in bytes.split(|b| *b == b'\n') {
        let Ok(line) = str::from_utf8(line) else {
            continue;
        };
        let line = line.trim();
        if let Some(word) = line.strip_prefix('-').and_then(normalize) {
            words.remove(&word);
        } else if let Some(word) = normalize(line) {
            words.insert(word);
        }
    }
    words
}

/// 一次寫入一整行，與其他程式同時寫入時也不會交錯。
fn append_line(path: &Path, line: &str) -> io::Result<()> {
    let mut options = File::options();
    options.create(true).append(true).read(true);
    #[cfg(target_family = "unix")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    // 使用者自行編輯之後，最後一行可能沒有換行
    let mut last = [b'\n'];
    if file.seek(SeekFrom::End(0))? > 0 {
        file.seek(SeekFrom::End(-1))?;
        file.read_exact(&mut last)?;
    }
    let separator = if last == [b'\n'] { "" } else { "\n" };
    file.write_all(format!("{separator}{line}\n").as_bytes())
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf, time::Duration};

    use tempfile::TempDir;

    use super::ChosenWords;

    fn file() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("english_words.txt");
        (dir, path)
    }

    fn open(path: &PathBuf) -> ChosenWords {
        ChosenWords::open(Some(path.clone()))
    }

    #[test]
    fn remembers_across_instances() {
        let (_dir, path) = file();
        let mut words = open(&path);
        assert!(!words.contains("Claude"));
        words.add("Claude");
        words.add("claude");
        assert!(words.contains("CLAUDE") && words.is_prefix("cla"));
        assert!(!words.is_prefix("clb") && !words.is_prefix(""));
        assert!(open(&path).contains("claude"));
        assert_eq!("claude\n", fs::read_to_string(&path).unwrap());
    }

    #[test]
    fn forgets() {
        let (_dir, path) = file();
        let mut words = open(&path);
        words.add("by");
        words.remove("BY");
        words.remove("never");
        assert!(!words.contains("by"));
        assert!(!open(&path).contains("by"));
        words.add("by");
        assert!(open(&path).contains("by"));
    }

    #[test]
    fn two_instances_do_not_overwrite_each_other() {
        let (_dir, path) = file();
        let (mut one, mut two) = (open(&path), open(&path));
        one.add("alpha");
        two.add("beta");
        one.add("gamma");
        let all = open(&path);
        for word in ["alpha", "beta", "gamma"] {
            assert!(all.contains(word), "{word}");
        }
    }

    #[test]
    fn deleting_the_file_forgets_everything() {
        let (_dir, path) = file();
        let mut words = open(&path);
        words.add("you");
        fs::remove_file(&path).unwrap();
        words.reload_if_changed();
        assert!(!words.contains("you"));
        words.add("again");
        assert!(open(&path).contains("again"));
    }

    #[test]
    fn bad_lines_are_ignored() {
        let (_dir, path) = file();
        // 記事本會加上 BOM 與 CRLF，最後一行也可能沒有換行
        let mut bytes = b"\xEF\xBB\xBFgood\r\n\xFF\xFE\nm3\n\na\n".to_vec();
        bytes.extend([b'x'; 40]);
        bytes.extend(b"\n  Spaced \nlast");
        fs::write(&path, bytes).unwrap();
        let mut words = open(&path);
        for word in ["good", "spaced", "last"] {
            assert!(words.contains(word), "{word}");
        }
        assert!(!words.contains("m3") && !words.contains("a") && !words.contains(&"x".repeat(40)));
        words.add("next");
        let words = open(&path);
        assert!(words.contains("last") && words.contains("next"));
    }

    #[test]
    fn missing_or_read_only_file_is_harmless() {
        let mut words = ChosenWords::open(None);
        words.add("memory");
        assert!(words.contains("memory"));
        let (_dir, path) = file();
        fs::write(&path, "old\n").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        let mut words = open(&path);
        words.add("new");
        assert!(words.contains("old") && words.contains("new"));
        words.reload_if_changed();
        assert!(words.contains("new"));
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
        // 資料夾不存在
        let mut words = open(&path.join("no").join("such"));
        words.add("lost");
        assert!(words.contains("lost"));
    }

    #[test]
    fn reloads_when_file_changes() {
        let (_dir, path) = file();
        let mut words = open(&path);
        let mut other = open(&path);
        words.add("first");
        std::thread::sleep(Duration::from_millis(20));
        other.reload_if_changed();
        assert!(other.contains("first"));
        other.remove("first");
        words.reload_if_changed();
        assert!(!words.contains("first"));
    }
}
