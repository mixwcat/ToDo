use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use chrono::Local;
use rand::Rng;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::task_store::{TaskStore, TodoTask};

mod serde_f64_nan {
    use super::*;
    use serde::de::{self, Visitor};

    pub fn serialize<S: Serializer>(val: &f64, s: S) -> Result<S::Ok, S::Error> {
        if val.is_nan() {
            s.serialize_str("NaN")
        } else if val.is_infinite() {
            s.serialize_str(if val.is_sign_positive() {
                "Infinity"
            } else {
                "-Infinity"
            })
        } else {
            s.serialize_f64(*val)
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
        struct F64NanVisitor;
        impl<'de> Visitor<'de> for F64NanVisitor {
            type Value = f64;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a number, null, or NaN")
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<f64, E> {
                Ok(v)
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<f64, E> {
                Ok(v as f64)
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<f64, E> {
                Ok(v as f64)
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<f64, E> {
                match v {
                    "NaN" => Ok(f64::NAN),
                    "Infinity" => Ok(f64::INFINITY),
                    "-Infinity" => Ok(f64::NEG_INFINITY),
                    _ => v.parse::<f64>().map_err(de::Error::custom),
                }
            }
            fn visit_none<E: de::Error>(self) -> Result<f64, E> {
                Ok(f64::NAN)
            }
            fn visit_unit<E: de::Error>(self) -> Result<f64, E> {
                Ok(f64::NAN)
            }
        }
        d.deserialize_any(F64NanVisitor)
    }
}

fn default_version() -> i32 {
    1
}
fn default_true() -> bool {
    true
}
fn default_lang() -> String {
    "zh-CN".to_string()
}
fn default_ai_url() -> String {
    "https://api.openai.com/v1".to_string()
}
fn default_prev_poem() -> i32 {
    -1
}
fn default_nan() -> f64 {
    f64::NAN
}
fn default_height() -> f64 {
    780.0
}
fn default_shortcut() -> String {
    "F2".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppState {
    #[serde(default = "default_version")]
    pub version: i32,
    #[serde(default = "TaskStore::samples")]
    pub tasks: Vec<TodoTask>,
    #[serde(default = "default_true")]
    pub show_completed: bool,
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default)]
    pub dark: bool,
    #[serde(default)]
    pub compact: bool,
    #[serde(default)]
    pub close_to_tray: bool,
    #[serde(default = "default_ai_url")]
    pub ai_url: String,
    #[serde(default)]
    pub ai_model: String,
    #[serde(default)]
    pub remember_key: bool,
    #[serde(default = "default_prev_poem")]
    pub previous_poem: i32,
    #[serde(default = "default_nan", with = "serde_f64_nan")]
    pub left: f64,
    #[serde(default = "default_nan", with = "serde_f64_nan")]
    pub top: f64,
    #[serde(default = "default_height", with = "serde_f64_nan")]
    pub height: f64,
    #[serde(default = "default_shortcut")]
    pub note_shortcut: String,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            version: 1,
            tasks: TaskStore::samples(),
            show_completed: true,
            language: "zh-CN".to_string(),
            dark: false,
            compact: false,
            close_to_tray: false,
            ai_url: "https://api.openai.com/v1".to_string(),
            ai_model: String::new(),
            remember_key: false,
            previous_poem: -1,
            left: f64::NAN,
            top: f64::NAN,
            height: 780.0,
            note_shortcut: "F2".to_string(),
        }
    }
}

pub struct StateStorage {
    pub directory: PathBuf,
    pub load_warning: Option<&'static str>,
}

impl StateStorage {
    pub fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            load_warning: None,
        }
    }

    pub fn load(&mut self) -> AppState {
        let legacy_dir = self.directory.join("note-images");
        if legacy_dir.exists() {
            let _ = fs::remove_dir_all(&legacy_dir);
        }
        let path = self.directory.join("state.json");
        let bak = self.directory.join("state.json.bak");
        for file in [&path, &bak] {
            if !file.exists() {
                continue;
            }
            match fs::read_to_string(file) {
                Ok(raw) => match serde_json::from_str::<AppState>(&raw) {
                    Ok(s) if TaskStore::validate(&s.tasks).is_ok() => {
                        let lower = raw.to_ascii_lowercase();
                        if lower.contains("\"notes\"") || lower.contains("\"noteimagedir\"") {
                            let _ = self.save(&s);
                        }
                        return s;
                    }
                    _ => {
                        self.mark_corrupt(file);
                    }
                },
                Err(_) => {
                    self.mark_corrupt(file);
                }
            }
        }
        AppState::default()
    }

    fn mark_corrupt(&mut self, file: &Path) {
        self.load_warning = Some("本地数据读取失败，已尝试恢复备份。原文件已保留。");
        let ts = Local::now().format("%Y%m%d%H%M%S%3f");
        if let Some(name) = file.file_name().and_then(|n| n.to_str()) {
            let corrupt = file.with_file_name(format!("{name}.corrupt-{ts}"));
            if !corrupt.exists() {
                let _ = fs::copy(file, corrupt);
            }
        }
    }

    pub fn save(&self, state: &AppState) -> Result<(), String> {
        fs::create_dir_all(&self.directory).map_err(|e| e.to_string())?;
        let path = self.directory.join("state.json");
        let temp = self.directory.join("state.json.tmp");
        let bak = self.directory.join("state.json.bak");
        let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
        {
            let mut f = File::create(&temp).map_err(|e| e.to_string())?;
            f.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())?;
        }
        if path.exists() {
            let _ = fs::copy(&path, &bak);
        }
        fs::rename(&temp, &path).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub fn resolve_asset_path(name: &str) -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let p = dir.join("Assets").join(name);
            if p.exists() {
                return Some(p);
            }
        }
    }
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../shared/Assets")
        .join(name);
    if dev.exists() {
        return Some(dev);
    }
    None
}

pub struct PoemCatalog {
    path: PathBuf,
    offsets: Vec<u32>,
}

impl PoemCatalog {
    pub fn open(source: &Path) -> std::io::Result<Self> {
        let len = fs::metadata(source)?.len();
        let idx_path = source.with_extension("idx");
        if let Ok(offsets) = Self::read_index(&idx_path, len) {
            return Ok(Self {
                path: source.to_path_buf(),
                offsets,
            });
        }
        let mut f = File::open(source)?;
        let mut list = vec![0u32];
        let mut pos: u64 = 0;
        let mut buf = [0u8; 65536];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            for (i, &b) in buf[..n].iter().enumerate() {
                if b == 10 && pos + (i as u64) + 1 < len {
                    list.push((pos + (i as u64) + 1) as u32);
                }
            }
            pos += n as u64;
        }
        Ok(Self {
            path: source.to_path_buf(),
            offsets: list,
        })
    }

    fn read_index(idx_path: &Path, len: u64) -> std::io::Result<Vec<u32>> {
        let mut f = File::open(idx_path)?;
        let file_len = f.metadata()?.len();
        let mut hdr = [0u8; 16];
        f.read_exact(&mut hdr)?;
        let magic = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let expected_len = i64::from_le_bytes(hdr[4..12].try_into().unwrap());
        let count = i32::from_le_bytes(hdr[12..16].try_into().unwrap());
        if magic != 0x3150_4A59
            || expected_len as u64 != len
            || count < 1
            || count > 1_000_000
            || file_len != 16 + (count as u64) * 4
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid poem index",
            ));
        }
        let mut raw = vec![0u8; (count as usize) * 4];
        f.read_exact(&mut raw)?;
        let mut offsets = Vec::with_capacity(count as usize);
        let mut prev = 0u32;
        for n in 0..(count as usize) {
            let v = u32::from_le_bytes(raw[n * 4..(n + 1) * 4].try_into().unwrap());
            if (v as u64) >= len || (n > 0 && v <= prev) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "corrupt poem offset",
                ));
            }
            offsets.push(v);
            prev = v;
        }
        Ok(offsets)
    }

    pub fn pick(&self, previous: i32) -> (i32, String) {
        let count = self.offsets.len();
        let mut rng = rand::thread_rng();
        let mut i = rng.gen_range(0..count);
        if count > 1 && i as i32 == previous {
            i = (i + 1 + rng.gen_range(0..count - 1)) % count;
        }
        let text = self.read(i).unwrap_or_default();
        (i as i32, text)
    }

    pub fn read(&self, i: usize) -> std::io::Result<String> {
        let mut f = File::open(&self.path)?;
        f.seek(SeekFrom::Start(self.offsets[i] as u64))?;
        let mut reader = BufReader::with_capacity(256, f);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        Ok(line
            .trim_start_matches('\u{FEFF}')
            .trim_end_matches(&['\r', '\n'][..])
            .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_save_load_and_backup_recovery() {
        let dir = std::env::temp_dir().join(format!("yijian-storage-test-{}", uuid::Uuid::new_v4()));
        let mut storage = StateStorage::new(dir.clone());
        let mut s = AppState::default();
        s.dark = true;
        s.language = "en-US".to_string();
        storage.save(&s).unwrap();
        // Save a second time to create .bak
        s.compact = true;
        storage.save(&s).unwrap();

        let loaded = storage.load();
        assert!(loaded.dark);
        assert!(loaded.compact);
        assert_eq!(loaded.language, "en-US");
        assert!(storage.load_warning.is_none());

        // Corrupt primary and verify backup recovery
        fs::write(dir.join("state.json"), "{corrupt").unwrap();
        let recovered = storage.load();
        assert!(recovered.dark);
        assert!(storage.load_warning.is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn poem_catalog_reads_bundled_corpus() {
        if let Some(path) = resolve_asset_path("poem-lines.txt") {
            let cat = PoemCatalog::open(&path).unwrap();
            assert!(!cat.offsets.is_empty());
            let (_idx, line) = cat.pick(-1);
            assert!(!line.is_empty());
        }
    }
}
