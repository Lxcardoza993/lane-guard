//! Pre-PR 4-item gate: change manifest, secret scan, `git merge-tree`
//! conflict pre-check with risk-tier classification, and build/test command.

use crate::glob::normalize;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone)]
pub struct GateOptions {
    pub root: PathBuf,
    pub base: Option<String>,
    pub test_cmd: Option<String>,
    pub out_log: Option<PathBuf>,
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GateReport {
    pub passed: bool,
    pub base: String,
    pub diff_stat: String,
    pub status_porcelain: String,
    pub secret_hits: Vec<String>,
    pub conflict_tier: String, // "none" | "low" | "high"
    pub conflict_files: Vec<String>,
    pub test_cmd: Option<String>,
    pub test_exit: Option<i32>,
    pub test_tail: String,
    pub log_path: Option<String>,
}

const HIGH_RISK_PREFIXES: &[&str] = &[
    "auth/",
    "migrations/",
    "sql/",
    "deploy/",
    ".github/workflows/",
];

fn is_high_risk_path(path: &str) -> bool {
    let n = normalize(path);
    if HIGH_RISK_PREFIXES.iter().any(|p| n.starts_with(p)) {
        return true;
    }
    let file = n.rsplit('/').next().unwrap_or(&n);
    file == "config.yaml"
        || file == "config.yml"
        || (file.starts_with("docker-compose") && (file.ends_with(".yml") || file.ends_with(".yaml")))
}

fn is_env_filename(path: &str) -> bool {
    let n = normalize(path);
    let file = n.rsplit('/').next().unwrap_or(&n);
    matches!(file, ".env" | ".env.local" | ".env.production" | ".env.staging")
}

fn git_out(root: &Path, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("无法调用 git：{e}"))
}

fn resolve_base(root: &Path, requested: Option<&str>) -> Result<String, String> {
    if let Some(b) = requested {
        let probe = format!("refs/heads/{b}");
        if git_out(root, &["rev-parse", "--verify", "--quiet", &probe])?
            .status
            .success()
            || git_out(root, &["rev-parse", "--verify", "--quiet", b])?
                .status
                .success()
        {
            return Ok(b.to_string());
        }
        return Err(format!("找不到基线分支/引用：{b}"));
    }
    for candidate in ["main", "master"] {
        let probe = format!("refs/heads/{candidate}");
        if git_out(root, &["rev-parse", "--verify", "--quiet", &probe])?
            .status
            .success()
        {
            return Ok(candidate.to_string());
        }
    }
    Ok("HEAD".to_string())
}

fn scan_secrets_in_text(text: &str, label: &str, hits: &mut Vec<String>) {
    let literal_markers = [
        "BEGIN RSA PRIVATE KEY",
        "BEGIN OPENSSH PRIVATE KEY",
        "BEGIN EC PRIVATE KEY",
        "BEGIN PRIVATE KEY",
        "tvly-",
    ];
    for (idx, line) in text.lines().enumerate() {
        // Only scan added lines in unified diffs to avoid flagging removed secrets.
        if label.starts_with("diff:") && (!line.starts_with('+') || line.starts_with("+++")) {
            continue;
        }
        for marker in literal_markers {
            if line.contains(marker) {
                hits.push(format!("{label}:{}: 命中 {marker}", idx + 1));
            }
        }
        for prefix in ["sk-", "ghp_", "gho_"] {
            if let Some(pos) = line.find(prefix) {
                let tail: String = line[pos + prefix.len()..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .collect();
                if tail.len() >= 16 {
                    hits.push(format!("{label}:{}: 命中疑似密钥 ({prefix}...)", idx + 1));
                }
            }
        }
    }
}

fn parse_conflict_files(stdout: &str) -> Vec<String> {
    let mut files = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("CONFLICT (") {
            if let Some(pos) = rest.find(" in ") {
                let f = rest[pos + 4..].trim();
                if !f.is_empty() && !files.contains(&f.to_string()) {
                    files.push(normalize(f));
                }
            }
        } else if let Some(rest) = trimmed.strip_prefix("Auto-merging ") {
            let _ = rest;
        }
    }
    // Fallback: parse stage-conflict lines from merge-tree tree output (`<mode> <oid> <stage>\t<path>`)
    if files.is_empty() {
        for line in stdout.lines() {
            if let Some((meta, path)) = line.split_once('\t') {
                let parts: Vec<&str> = meta.split_whitespace().collect();
                if parts.len() == 3 && matches!(parts[2], "1" | "2" | "3") {
                    let p = normalize(path.trim());
                    if !p.is_empty() && !files.contains(&p) {
                        files.push(p);
                    }
                }
            }
        }
    }
    files
}

fn tail_lines(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        return text.trim().to_string();
    }
    lines[lines.len() - max_lines..].join("\n")
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn format_json(r: &GateReport) -> String {
    let secrets = r
        .secret_hits
        .iter()
        .map(|s| json_escape(s))
        .collect::<Vec<_>>()
        .join(", ");
    let conflicts = r
        .conflict_files
        .iter()
        .map(|s| json_escape(s))
        .collect::<Vec<_>>()
        .join(", ");
    let test_cmd = match &r.test_cmd {
        Some(c) => json_escape(c),
        None => "null".to_string(),
    };
    let test_exit = match r.test_exit {
        Some(e) => e.to_string(),
        None => "null".to_string(),
    };
    let log_path = match &r.log_path {
        Some(p) => json_escape(p),
        None => "null".to_string(),
    };
    format!(
        "{{\"passed\":{},\"base\":{},\"diff_stat\":{},\"status_porcelain\":{},\"secret_hits\":[{}],\"conflict_tier\":{},\"conflict_files\":[{}],\"test_cmd\":{},\"test_exit\":{},\"test_tail\":{},\"log_path\":{}}}",
        r.passed,
        json_escape(&r.base),
        json_escape(&r.diff_stat),
        json_escape(&r.status_porcelain),
        secrets,
        json_escape(&r.conflict_tier),
        conflicts,
        test_cmd,
        test_exit,
        json_escape(&r.test_tail),
        log_path
    )
}

pub fn format_human(r: &GateReport) -> String {
    let mut out = String::new();
    let badge = if r.passed { "通过" } else { "阻断" };
    out.push_str(&format!("=== lane-guard gate: {badge} (base={}) ===\n", r.base));
    out.push_str("[1/4 改动清单]\n");
    if r.diff_stat.trim().is_empty() && r.status_porcelain.trim().is_empty() {
        out.push_str("  (无改动)\n");
    } else {
        if !r.diff_stat.trim().is_empty() {
            out.push_str(&format!("{}\n", r.diff_stat.trim()));
        }
        if !r.status_porcelain.trim().is_empty() {
            out.push_str(&format!("{}\n", r.status_porcelain.trim()));
        }
    }
    out.push_str(&format!("[2/4 密钥扫描] 命中 {} 项\n", r.secret_hits.len()));
    for h in &r.secret_hits {
        out.push_str(&format!("  - {h}\n"));
    }
    out.push_str(&format!(
        "[3/4 冲突预检] tier={}, 文件 {} 个\n",
        r.conflict_tier,
        r.conflict_files.len()
    ));
    for f in &r.conflict_files {
        out.push_str(&format!("  - {f}\n"));
    }
    out.push_str("[4/4 构建与单测]\n");
    match (&r.test_cmd, r.test_exit) {
        (Some(cmd), Some(code)) => {
            out.push_str(&format!("  cmd={cmd} exit={code}\n"));
            if !r.test_tail.is_empty() {
                out.push_str(&format!("{}\n", r.test_tail));
            }
        }
        _ => out.push_str("  (未指定 --test-cmd)\n"),
    }
    out
}

pub fn run_gate(opts: &GateOptions) -> Result<GateReport, String> {
    let inside = git_out(&opts.root, &["rev-parse", "--is-inside-work-tree"])?;
    if !inside.status.success() {
        return Err(format!("{} 不是一个 git 仓库", opts.root.display()));
    }
    let base = resolve_base(&opts.root, opts.base.as_deref())?;

    // 1. Change manifest
    let range = format!("{base}...HEAD");
    let diff_stat = String::from_utf8_lossy(&git_out(&opts.root, &["diff", "--stat", &range])?.stdout)
        .trim()
        .to_string();
    let status_porcelain = String::from_utf8_lossy(&git_out(&opts.root, &["status", "--porcelain"])?.stdout)
        .trim()
        .to_string();

    // 2. Secret scan
    let mut secret_hits = Vec::new();
    let diff_branch = String::from_utf8_lossy(&git_out(&opts.root, &["diff", &range])?.stdout).to_string();
    scan_secrets_in_text(&diff_branch, "diff:branch", &mut secret_hits);
    let diff_cached = String::from_utf8_lossy(&git_out(&opts.root, &["diff", "--cached"])?.stdout).to_string();
    scan_secrets_in_text(&diff_cached, "diff:staged", &mut secret_hits);

    let changed_names = String::from_utf8_lossy(&git_out(&opts.root, &["diff", "--name-only", &range])?.stdout).to_string();
    let staged_names = String::from_utf8_lossy(&git_out(&opts.root, &["diff", "--cached", "--name-only"])?.stdout).to_string();
    for line in changed_names.lines().chain(staged_names.lines()) {
        let p = line.trim();
        if !p.is_empty() && is_env_filename(p) {
            let msg = format!("file:{p}: 禁止直接提交环境密钥文件");
            if !secret_hits.contains(&msg) {
                secret_hits.push(msg);
            }
        }
    }

    // 3. git merge-tree conflict pre-check (non-destructive)
    let mut conflict_files = Vec::new();
    let mut conflict_tier = "none".to_string();
    if base != "HEAD" {
        let mt = git_out(&opts.root, &["merge-tree", "--write-tree", &base, "HEAD"])?;
        if !mt.status.success() {
            let combined = format!(
                "{}\n{}",
                String::from_utf8_lossy(&mt.stdout),
                String::from_utf8_lossy(&mt.stderr)
            );
            conflict_files = parse_conflict_files(&combined);
            if conflict_files.iter().any(|f| is_high_risk_path(f)) {
                conflict_tier = "high".to_string();
            } else {
                conflict_tier = "low".to_string();
            }
        }
    }

    // 4. Build/test command
    let (test_exit, test_tail) = if let Some(cmd_str) = &opts.test_cmd {
        let output = if cfg!(target_os = "windows") {
            Command::new("cmd")
                .args(["/C", cmd_str])
                .current_dir(&opts.root)
                .output()
        } else {
            Command::new("sh")
                .args(["-c", cmd_str])
                .current_dir(&opts.root)
                .output()
        }
        .map_err(|e| format!("无法执行 --test-cmd：{e}"))?;
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (Some(output.status.code().unwrap_or(1)), tail_lines(&combined, 40))
    } else {
        (None, String::new())
    };

    let passed = secret_hits.is_empty()
        && conflict_tier == "none"
        && test_exit.unwrap_or(0) == 0;

    let mut report = GateReport {
        passed,
        base,
        diff_stat,
        status_porcelain,
        secret_hits,
        conflict_tier,
        conflict_files,
        test_cmd: opts.test_cmd.clone(),
        test_exit,
        test_tail,
        log_path: None,
    };

    if let Some(out_path) = &opts.out_log {
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let log_text = format_human(&report);
        std::fs::write(out_path, log_text)
            .map_err(|e| format!("无法写入 gate.log ({}): {e}", out_path.display()))?;
        report.log_path = Some(out_path.display().to_string());
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("lane-guard-gate-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn g(root: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .expect("git must be available");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn commit(root: &Path, msg: &str) {
        g(root, &["add", "."]);
        g(
            root,
            &[
                "-c",
                "user.email=t@example.com",
                "-c",
                "user.name=t",
                "commit",
                "-m",
                msg,
            ],
        );
    }

    fn seed_repo(name: &str) -> PathBuf {
        let root = tmp(name);
        g(&root, &["init", "-b", "main"]);
        std::fs::write(root.join("app.txt"), "line1\n").unwrap();
        commit(&root, "init");
        root
    }

    #[test]
    fn gate_passes_on_clean_branch() {
        let root = seed_repo("clean");
        g(&root, &["checkout", "-b", "feat/ok"]);
        std::fs::write(root.join("feature.txt"), "hello world\n").unwrap();
        commit(&root, "add feature");
        let log = root.join("artifacts/gate.log");
        let r = run_gate(&GateOptions {
            root: root.clone(),
            base: Some("main".to_string()),
            test_cmd: Some("echo ok".to_string()),
            out_log: Some(log.clone()),
            json: false,
        })
        .unwrap();
        assert!(r.passed);
        assert_eq!(r.conflict_tier, "none");
        assert!(r.secret_hits.is_empty());
        assert!(log.exists());
    }

    #[test]
    fn gate_blocks_on_secret_leak() {
        let root = seed_repo("secret");
        g(&root, &["checkout", "-b", "feat/leak"]);
        let fake_key = format!("API_KEY={}1234567890abcdefghijklmnop\n", "sk-");
        std::fs::write(root.join("cfg.txt"), fake_key).unwrap();
        commit(&root, "oops");
        let r = run_gate(&GateOptions {
            root,
            base: Some("main".to_string()),
            test_cmd: None,
            out_log: None,
            json: false,
        })
        .unwrap();
        assert!(!r.passed);
        assert!(!r.secret_hits.is_empty());
    }

    #[test]
    fn gate_classifies_low_risk_conflict() {
        let root = seed_repo("low-conflict");
        g(&root, &["checkout", "-b", "feat/low"]);
        std::fs::write(root.join("app.txt"), "from feat\n").unwrap();
        commit(&root, "feat edit");
        g(&root, &["checkout", "main"]);
        std::fs::write(root.join("app.txt"), "from main\n").unwrap();
        commit(&root, "main edit");
        g(&root, &["checkout", "feat/low"]);
        let r = run_gate(&GateOptions {
            root,
            base: Some("main".to_string()),
            test_cmd: None,
            out_log: None,
            json: false,
        })
        .unwrap();
        assert!(!r.passed);
        assert_eq!(r.conflict_tier, "low");
        assert!(r.conflict_files.contains(&"app.txt".to_string()));
    }

    #[test]
    fn gate_classifies_high_risk_conflict() {
        let root = seed_repo("high-conflict");
        std::fs::create_dir_all(root.join("migrations")).unwrap();
        std::fs::write(root.join("migrations/001.sql"), "CREATE TABLE a (id INT);\n").unwrap();
        commit(&root, "add migration");
        g(&root, &["checkout", "-b", "feat/high"]);
        std::fs::write(root.join("migrations/001.sql"), "CREATE TABLE a (id BIGINT);\n").unwrap();
        commit(&root, "feat migration");
        g(&root, &["checkout", "main"]);
        std::fs::write(root.join("migrations/001.sql"), "CREATE TABLE a (id TEXT);\n").unwrap();
        commit(&root, "main migration");
        g(&root, &["checkout", "feat/high"]);
        let r = run_gate(&GateOptions {
            root,
            base: Some("main".to_string()),
            test_cmd: None,
            out_log: None,
            json: false,
        })
        .unwrap();
        assert!(!r.passed);
        assert_eq!(r.conflict_tier, "high");
        assert!(r.conflict_files.iter().any(|f| f.contains("migrations/001.sql")));
    }

    #[test]
    fn gate_blocks_on_failing_test_cmd() {
        let root = seed_repo("fail-test");
        g(&root, &["checkout", "-b", "feat/fail"]);
        std::fs::write(root.join("x.txt"), "x\n").unwrap();
        commit(&root, "change");
        let r = run_gate(&GateOptions {
            root,
            base: Some("main".to_string()),
            test_cmd: Some("exit 7".to_string()),
            out_log: None,
            json: false,
        })
        .unwrap();
        assert!(!r.passed);
        assert_eq!(r.test_exit, Some(7));
    }
}
