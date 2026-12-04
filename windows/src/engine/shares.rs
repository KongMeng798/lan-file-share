//! Local share records. Sharing never copies or uploads the source file.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::group::GroupStore;
use super::state::FileEntry;
use super::util::{
    file_name_of, is_lower_hex_32, is_lower_hex_64, read_json_file, validate_basename,
    write_json_file,
};

const SHARES_FILE: &str = "shares.json";
const BUFFER_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareRecord {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group_id: Option<String>,
    pub path: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
    pub modified_ms: u64,
}

impl ShareRecord {
    pub fn in_group(&self, group: Option<&GroupStore>) -> bool {
        match &self.group_id {
            Some(id) => group.is_some_and(|group| group.root_id() == id),
            None => group.is_none_or(GroupStore::includes_legacy_shares),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileSnapshot {
    pub size: u64,
    pub sha256: String,
    pub modified_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SharesFile {
    version: u32,
    shares: Vec<ShareRecord>,
}

pub fn load_shares(data_dir: &Path) -> Result<Vec<ShareRecord>> {
    let Some(stored) = read_json_file::<SharesFile>(&data_dir.join(SHARES_FILE))? else {
        return Ok(Vec::new());
    };
    if stored.version != 1 {
        bail!("共享记录版本不受支持");
    }
    let mut shares = Vec::new();
    for record in stored.shares {
        // Keep the recorded size/hash pair. A changed source is reported as
        // unavailable (or `changed` after rehashing) instead of silently
        // adopting the new size while keeping the old hash.
        if !is_lower_hex_32(&record.id)
            || !is_lower_hex_64(&record.sha256)
            || validate_basename(&record.name).is_err()
        {
            continue;
        }
        // A moved/deleted source stays in the list so the UI can ask for it
        // again, but it is never silently served.
        shares.push(record);
        if shares.len() >= super::state::MAX_FILES_PER_PEER {
            break;
        }
    }
    Ok(shares)
}

pub fn save_shares(data_dir: &Path, shares: &[ShareRecord]) -> Result<()> {
    let stored = SharesFile {
        version: 1,
        shares: shares.to_vec(),
    };
    write_json_file(&data_dir.join(SHARES_FILE), &stored)
}

/// Adds or refreshes a share after the caller has already hashed `path`.
pub fn upsert_share(
    shares: &mut Vec<ShareRecord>,
    path: &Path,
    snapshot: &FileSnapshot,
    new_id: String,
    group: Option<&GroupStore>,
) -> Result<ShareRecord> {
    let canonical =
        fs::canonicalize(path).with_context(|| format!("无法读取 {}", path.display()))?;
    if !canonical.is_file() {
        bail!("只能共享文件，不能共享文件夹");
    }
    let name = file_name_of(&canonical)?;
    let path_text = canonical.to_string_lossy().into_owned();
    if !is_lower_hex_32(&new_id) {
        bail!("内部共享 ID 无效");
    }
    let group_id = group.map(|group| group.root_id().to_string());
    if let Some(record) = shares.iter_mut().find(|record| record.path == path_text) {
        if !record.in_group(group) {
            record.id = new_id;
        }
        record.group_id = group_id;
        record.name = name;
        record.size = snapshot.size;
        record.sha256 = snapshot.sha256.clone();
        record.modified_ms = snapshot.modified_ms;
        return Ok(record.clone());
    }
    let record = ShareRecord {
        id: new_id,
        group_id,
        path: path_text,
        name,
        size: snapshot.size,
        sha256: snapshot.sha256.clone(),
        modified_ms: snapshot.modified_ms,
    };
    shares.push(record.clone());
    Ok(record)
}

pub fn remove_share(shares: &mut Vec<ShareRecord>, id: &str) -> bool {
    let before = shares.len();
    shares.retain(|record| record.id != id);
    before != shares.len()
}

pub fn hash_file(path: &Path) -> Result<FileSnapshot> {
    let metadata = fs::metadata(path).with_context(|| format!("无法读取 {}", path.display()))?;
    if !metadata.is_file() {
        bail!("不是文件");
    }
    let mut file = File::open(path).with_context(|| format!("无法打开 {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; BUFFER_SIZE];
    let mut size = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .with_context(|| format!("读取 {} 失败", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    let modified_ms = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0);
    Ok(FileSnapshot {
        size,
        sha256: super::util::hex_lower(&hasher.finalize()),
        modified_ms,
    })
}

pub fn is_available(record: &ShareRecord) -> bool {
    match fs::metadata(&record.path) {
        Ok(metadata) => metadata.is_file() && metadata.len() == record.size,
        Err(_) => false,
    }
}

pub fn entry_for(record: &ShareRecord) -> FileEntry {
    FileEntry {
        id: record.id.clone(),
        name: record.name.clone(),
        size: record.size,
        sha256: record.sha256.clone(),
    }
}

/// Confirms that a requested share still refers to the recorded source
/// version. A changed mtime triggers a full re-hash before serving.
pub fn verify_source(record: &mut ShareRecord) -> Result<()> {
    validate_basename(&record.name)?;
    let metadata = fs::metadata(&record.path).map_err(|_| anyhow::anyhow!("源文件不可读"))?;
    if !metadata.is_file() {
        bail!("源文件不可读");
    }
    if metadata.len() != record.size {
        bail!("源文件已变化");
    }
    let modified_ms = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0);
    if modified_ms == record.modified_ms {
        return Ok(());
    }
    let snapshot = hash_file(Path::new(&record.path))?;
    if snapshot.size != record.size || snapshot.sha256 != record.sha256 {
        bail!("源文件已变化");
    }
    record.modified_ms = snapshot.modified_ms;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_refresh_share() {
        let directory = std::env::temp_dir().join(format!(
            "lfs-share-{}-{}",
            std::process::id(),
            super::super::util::random_hex(4).unwrap()
        ));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("a.txt");
        fs::write(&path, b"hello").unwrap();
        let snapshot = hash_file(&path).unwrap();
        assert_eq!(snapshot.size, 5);
        let mut shares = Vec::new();
        let record = upsert_share(&mut shares, &path, &snapshot, "a".repeat(32), None).unwrap();
        assert!(is_available(&record));
        fs::write(&path, b"changed").unwrap();
        let mut record = record;
        assert!(verify_source(&mut record).is_err());
        let _ = fs::remove_dir_all(directory);
    }
}
