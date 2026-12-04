//! On-disk state: manifests, handoff packets, and the lock that makes
//! claim/ack atomic across two terminals.

use crate::handoff::{self, Handoff};
use crate::manifest::{self, Manifest};
use std::fs;
use std::path::{Path, PathBuf};

pub fn lanes_dir(root: &Path) -> PathBuf {
    root.join(".claude").join("lanes")
}

pub fn manifest_path(root: &Path, lane: &str) -> PathBuf {
    lanes_dir(root).join(format!("{lane}.manifest"))
}

pub fn handoff_dir(root: &Path) -> PathBuf {
    root.join(".claude").join("handoff")
}

pub fn handoff_path(root: &Path, from: &str, to: &str, task: &str) -> PathBuf {
    handoff_dir(root).join(format!("{from}-to-{to}-{task}.md"))
}

pub fn load_manifest(root: &Path, lane: &str) -> Result<Option<Manifest>, String> {
    let path = manifest_path(root, lane);
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    manifest::parse(&text).map(Some)
}

pub fn save_manifest(root: &Path, m: &Manifest) -> Result<(), String> {
    let dir = lanes_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("创建 {} 失败：{e}", dir.display()))?;
    let path = manifest_path(root, &m.lane);
    fs::write(&path, manifest::serialize(m))
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))
}

pub fn write_handoff(root: &Path, h: &Handoff) -> Result<PathBuf, String> {
    let dir = handoff_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("创建 {} 失败：{e}", dir.display()))?;
    let path = handoff_path(root, &h.from, &h.to, &h.task);
    fs::write(&path, handoff::render_markdown(h))
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    Ok(path)
}

pub fn read_handoff(path: &Path) -> Result<Handoff, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("读取 {} 失败：{e}", path.display()))?;
    handoff::parse_markdown(&text)
}

pub fn delete_manifest(root: &Path, lane: &str) -> Result<bool, String> {
    let path = manifest_path(root, lane);
    if !path.exists() {
        return Ok(false);
    }
    fs::remove_file(&path).map_err(|e| format!("删除 {} 失败：{e}", path.display()))?;
    Ok(true)
}

/// Exclusive lock over the lanes directory. Released on drop.
pub struct Lock {
    path: PathBuf,
}

impl Lock {
    pub fn acquire(root: &Path) -> Result<Lock, String> {
        let dir = lanes_dir(root);
        fs::create_dir_all(&dir).map_err(|e| format!("创建 {} 失败：{e}", dir.display()))?;
        let path = dir.join(".lock");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                format!(
                    "lock 已被占用（{}）：另一个终端正在操作，先等它结束或用 release 释放：{e}",
                    path.display()
                )
            })?;
        Ok(Lock { path })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("lane-guard-store-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn manifest_path_lives_under_dot_claude_lanes() {
        let root = Path::new(r"C:\repos\demo");
        let p = manifest_path(root, "A");
        assert!(p.ends_with("lanes/A.manifest") || p.ends_with(r"lanes\A.manifest"));
    }

    #[test]
    fn handoff_path_names_both_lanes_and_the_task() {
        let root = Path::new(r"C:\repos\demo");
        let p = handoff_path(root, "A", "B", "auth-login");
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(name, "A-to-B-auth-login.md");
    }

    #[test]
    fn load_missing_manifest_returns_none() {
        let root = tmp("missing");
        assert_eq!(load_manifest(&root, "A").unwrap(), None);
    }

    #[test]
    fn save_then_load_roundtrips() {
        let root = tmp("roundtrip");
        let mut m = Manifest::new("A", root.to_string_lossy().as_ref());
        m.own = vec!["src/**".into()];
        save_manifest(&root, &m).unwrap();
        assert_eq!(load_manifest(&root, "A").unwrap(), Some(m));
    }

    #[test]
    fn write_then_read_handoff_roundtrips() {
        let root = tmp("handoff");
        let h = Handoff::new("A", "B", "t1");
        let path = write_handoff(&root, &h).unwrap();
        assert_eq!(read_handoff(&path).unwrap(), h);
    }

    #[test]
    fn delete_manifest_reports_whether_it_existed() {
        let root = tmp("delete");
        let m = Manifest::new("A", "/r");
        save_manifest(&root, &m).unwrap();
        assert!(delete_manifest(&root, "A").unwrap());
        assert!(!delete_manifest(&root, "A").unwrap());
    }

    #[test]
    fn lock_is_released_when_dropped() {
        let root = tmp("lock-drop");
        {
            let _lock = Lock::acquire(&root).unwrap();
            assert!(lanes_dir(&root).join(".lock").exists());
        }
        assert!(!lanes_dir(&root).join(".lock").exists());
    }

    #[test]
    fn second_lock_fails_while_the_first_is_held() {
        let root = tmp("lock-held");
        let _first = Lock::acquire(&root).unwrap();
        assert!(Lock::acquire(&root).is_err());
    }
}
