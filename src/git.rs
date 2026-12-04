//! The only git operation this tool performs: adding an isolated worktree.

use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("无法调用 git：{e}"))
}

pub fn worktree_add(root: &Path, path: &Path, branch: &str) -> Result<String, String> {
    let inside = git(root, &["rev-parse", "--is-inside-work-tree"])?;
    if !inside.status.success() {
        return Err(format!("{} 不是一个 git 仓库", root.display()));
    }
    if path.exists() {
        return Err(format!("目标目录已存在：{}", path.display()));
    }

    let probe = format!("refs/heads/{branch}");
    let exists = git(root, &["rev-parse", "--verify", "--quiet", &probe])?
        .status
        .success();

    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(root).arg("worktree").arg("add");
    if exists {
        cmd.arg(path).arg(branch);
    } else {
        cmd.arg("-b").arg(branch).arg(path);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("无法调用 git worktree：{e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git worktree add 失败：{}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(format!(
        "已创建独立工作区 {}（分支 {branch}）",
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("lane-guard-git-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn git(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .expect("git must be available");
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn seed_repo(name: &str) -> PathBuf {
        let root = tmp(name);
        git(&root, &["init"]);
        std::fs::write(root.join("README.md"), "seed\n").unwrap();
        git(&root, &["add", "."]);
        git(
            &root,
            &[
                "-c",
                "user.email=t@example.com",
                "-c",
                "user.name=t",
                "commit",
                "-m",
                "init",
            ],
        );
        root
    }

    #[test]
    fn worktree_add_creates_a_new_branch_and_directory() {
        let root = seed_repo("add-new");
        let wt = root.join("wt-a");
        let msg = worktree_add(&root, &wt, "lane-a/auth").unwrap();
        assert!(msg.contains("lane-a/auth"));
        assert!(wt.join("README.md").exists());
        let branches = git(&root, &["branch", "--list", "lane-a/auth"]);
        assert!(branches.contains("lane-a/auth"));
    }

    #[test]
    fn worktree_add_reuses_an_existing_branch() {
        let root = seed_repo("add-existing");
        git(&root, &["branch", "lane-b/db"]);
        let wt = root.join("wt-b");
        worktree_add(&root, &wt, "lane-b/db").unwrap();
        assert!(wt.join("README.md").exists());
    }

    #[test]
    fn worktree_add_fails_when_the_target_directory_exists() {
        let root = seed_repo("add-conflict");
        let wt = root.join("wt-taken");
        std::fs::create_dir_all(&wt).unwrap();
        assert!(worktree_add(&root, &wt, "lane-a/dup").is_err());
    }

    #[test]
    fn worktree_add_fails_outside_a_git_repository() {
        let root = tmp("not-a-repo");
        let wt = root.join("wt");
        assert!(worktree_add(&root, &wt, "lane-a/x").is_err());
    }
}
