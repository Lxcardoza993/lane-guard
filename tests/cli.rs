use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_lane-guard")
}

fn tmp(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("lane-guard-cli-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn lane(root: &Path, args: &[&str]) -> Out {
    let out = Command::new(bin())
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .expect("binary should run");
    Out {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).to_string(),
    }
}

#[test]
fn claim_writes_a_manifest_and_prints_a_receipt() {
    let root = tmp("claim-ok");
    let out = lane(
        &root,
        &["claim", "--lane", "A", "--own", "src/auth/**", "--branch", "lane-a/auth"],
    );
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(out.stdout.contains("Lane A"));
    assert!(out.stdout.contains("src/auth/**"));
    let manifest = root.join(".claude").join("lanes").join("A.manifest");
    assert!(manifest.exists());
}

#[test]
fn second_lane_claiming_the_same_paths_is_refused() {
    let root = tmp("claim-conflict");
    assert_eq!(lane(&root, &["claim", "--lane", "A", "--own", "src/**"]).code, 0);
    let out = lane(&root, &["claim", "--lane", "B", "--own", "src/auth/**"]);
    assert_eq!(out.code, 2, "stdout: {}", out.stdout);
    assert!(out.stderr.contains("src/**"), "stderr: {}", out.stderr);
    assert!(out.stderr.contains("src/auth/**"), "stderr: {}", out.stderr);
    assert!(!root.join(".claude").join("lanes").join("B.manifest").exists());
}

#[test]
fn disjoint_claims_with_separate_worktrees_both_succeed() {
    let root = tmp("claim-disjoint");
    assert_eq!(
        lane(
            &root,
            &["claim", "--lane", "A", "--own", "src/auth/**", "--branch", "lane-a", "--worktree", "/wt/a"]
        )
        .code,
        0
    );
    let out = lane(
        &root,
        &["claim", "--lane", "B", "--own", "src/db/**", "--branch", "lane-b", "--worktree", "/wt/b"],
    );
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
}

#[test]
fn check_reports_conflicts_without_writing_anything() {
    let root = tmp("check");
    assert_eq!(lane(&root, &["claim", "--lane", "A", "--own", "src/**"]).code, 0);
    let out = lane(&root, &["check", "--lane", "B", "--own", "src/auth/**"]);
    assert_eq!(out.code, 2);
    assert!(!root.join(".claude").join("lanes").join("B.manifest").exists());
}

#[test]
fn status_shows_both_lanes() {
    let root = tmp("status");
    assert_eq!(lane(&root, &["claim", "--lane", "A", "--own", "src/auth/**"]).code, 0);
    let out = lane(&root, &["status"]);
    assert_eq!(out.code, 0);
    assert!(out.stdout.contains("Lane A"));
    assert!(out.stdout.contains("Lane B"));
}

#[test]
fn release_removes_a_lane_claim() {
    let root = tmp("release");
    assert_eq!(lane(&root, &["claim", "--lane", "A", "--own", "src/**"]).code, 0);
    assert_eq!(lane(&root, &["release", "--lane", "A"]).code, 0);
    let out = lane(&root, &["claim", "--lane", "B", "--own", "src/auth/**"]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
}

#[test]
fn handoff_then_ack_transfers_ownership() {
    let root = tmp("handoff-ack");
    assert_eq!(
        lane(&root, &["claim", "--lane", "A", "--own", "src/auth/**", "--branch", "lane-a", "--worktree", "/wt/a"]).code,
        0
    );
    assert_eq!(
        lane(&root, &["claim", "--lane", "B", "--own", "src/db/**", "--branch", "lane-b", "--worktree", "/wt/b"]).code,
        0
    );
    let written = lane(
        &root,
        &[
            "handoff", "--lane", "A", "--to", "B", "--task", "auth-login",
            "--commit", "abc1234", "--file", "src/auth/login.rs",
            "--verify-cmd", "cargo test", "--verify-exit", "0",
            "--release", "src/auth/**",
        ],
    );
    assert_eq!(written.code, 0, "stderr: {}", written.stderr);
    let packet = root.join(".claude").join("handoff").join("A-to-B-auth-login.md");
    assert!(packet.exists());

    let acked = lane(&root, &["ack", "--lane", "B", "--handoff", packet.to_str().unwrap()]);
    assert_eq!(acked.code, 0, "stderr: {}", acked.stderr);

    let a = std::fs::read_to_string(root.join(".claude").join("lanes").join("A.manifest")).unwrap();
    let b = std::fs::read_to_string(root.join(".claude").join("lanes").join("B.manifest")).unwrap();
    assert!(!a.contains("own=src/auth/**"), "A manifest: {a}");
    assert!(b.contains("own=src/auth/**"), "B manifest: {b}");
}

#[test]
fn ack_twice_is_refused() {
    let root = tmp("ack-twice");
    lane(&root, &["claim", "--lane", "A", "--own", "src/auth/**", "--branch", "lane-a", "--worktree", "/wt/a"]);
    lane(&root, &["claim", "--lane", "B", "--own", "src/db/**", "--branch", "lane-b", "--worktree", "/wt/b"]);
    lane(
        &root,
        &["handoff", "--lane", "A", "--to", "B", "--task", "t1", "--release", "src/auth/**"],
    );
    let packet = root.join(".claude").join("handoff").join("A-to-B-t1.md");
    assert_eq!(lane(&root, &["ack", "--lane", "B", "--handoff", packet.to_str().unwrap()]).code, 0);
    let second = lane(&root, &["ack", "--lane", "B", "--handoff", packet.to_str().unwrap()]);
    assert_eq!(second.code, 1, "stdout: {}", second.stdout);
}

#[test]
fn claim_warns_when_the_declared_worktree_does_not_exist() {
    let root = tmp("claim-missing-worktree");
    let out = lane(
        &root,
        &["claim", "--lane", "A", "--own", "src/auth/**", "--branch", "lane-a", "--worktree", "/definitely/not/here"],
    );
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(
        out.stdout.contains("不存在") || out.stderr.contains("不存在"),
        "应提示 worktree 路径不存在；stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
}

#[test]
fn claim_does_not_warn_when_the_declared_worktree_exists() {
    let root = tmp("claim-present-worktree");
    let wt = root.join("wt-a");
    std::fs::create_dir_all(&wt).unwrap();
    let out = lane(
        &root,
        &["claim", "--lane", "A", "--own", "src/auth/**", "--branch", "lane-a", "--worktree", wt.to_str().unwrap()],
    );
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(!out.stdout.contains("不存在"), "stdout: {}", out.stdout);
}

#[test]
fn claim_warns_when_the_declared_branch_is_not_in_the_repo() {
    let root = tmp("claim-missing-branch");
    let git = |args: &[&str]| {
        Command::new("git").arg("-C").arg(&root).args(args).output().unwrap()
    };
    git(&["init"]);
    std::fs::write(root.join("README.md"), "seed\n").unwrap();
    git(&["add", "."]);
    git(&["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-m", "init"]);

    let out = lane(
        &root,
        &["claim", "--lane", "A", "--own", "src/auth/**", "--branch", "lane-a/never-created"],
    );
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(
        out.stdout.contains("不存在") || out.stderr.contains("不存在"),
        "应提示分支不存在；stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
}

#[test]
fn no_lock_file_is_left_behind_after_a_successful_claim() {
    let root = tmp("lock-clean");
    assert_eq!(lane(&root, &["claim", "--lane", "A", "--own", "src/**"]).code, 0);
    assert!(!root.join(".claude").join("lanes").join(".lock").exists());
}

#[test]
fn a_held_lock_makes_claim_fail_instead_of_racing() {
    let root = tmp("lock-held");
    let lanes = root.join(".claude").join("lanes");
    std::fs::create_dir_all(&lanes).unwrap();
    std::fs::write(lanes.join(".lock"), "held").unwrap();
    let out = lane(&root, &["claim", "--lane", "A", "--own", "src/**"]);
    assert_eq!(out.code, 1);
    assert!(out.stderr.to_lowercase().contains("lock"), "stderr: {}", out.stderr);
}

#[test]
fn worktree_subcommand_creates_an_isolated_checkout() {
    let root = tmp("worktree");
    let git = |args: &[&str]| {
        Command::new("git").arg("-C").arg(&root).args(args).output().unwrap()
    };
    git(&["init"]);
    std::fs::write(root.join("README.md"), "seed\n").unwrap();
    git(&["add", "."]);
    git(&[
        "-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-m", "init",
    ]);

    let wt = root.join("wt-a");
    let out = lane(&root, &["worktree", "--lane", "A", "--path", wt.to_str().unwrap(), "--branch", "lane-a/auth"]);
    assert_eq!(out.code, 0, "stderr: {}", out.stderr);
    assert!(wt.join("README.md").exists());
}
