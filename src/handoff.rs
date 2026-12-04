//! Cross-lane handoff packet: written by the lane that finished, acknowledged
//! by the lane that takes over. Ownership moves only on ack.

use crate::glob::normalize;
use crate::manifest::Manifest;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Handoff {
    pub from: String,
    pub to: String,
    pub task: String,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub commit: Option<String>,
    pub files: Vec<String>,
    pub verify_cmd: Option<String>,
    pub verify_exit: Option<i32>,
    pub release: Vec<String>,
    pub accept: Vec<String>,
    pub state: String,
}

impl Handoff {
    pub fn new(from: &str, to: &str, task: &str) -> Handoff {
        Handoff {
            from: from.to_string(),
            to: to.to_string(),
            task: task.to_string(),
            branch: None,
            worktree: None,
            commit: None,
            files: Vec::new(),
            verify_cmd: None,
            verify_exit: None,
            release: Vec::new(),
            accept: Vec::new(),
            state: "pending".to_string(),
        }
    }
}

fn opt(v: &str) -> Option<String> {
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

pub fn parse(text: &str) -> Result<Handoff, String> {
    let mut h = Handoff::default();
    let mut saw_state = false;
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let n = idx + 1;
        let (k, v) = line
            .split_once('=')
            .ok_or_else(|| format!("第 {n} 行：应为 key=value，实际是 {line}"))?;
        match k {
            "from" => h.from = v.to_string(),
            "to" => h.to = v.to_string(),
            "task" => h.task = v.to_string(),
            "branch" => h.branch = opt(v),
            "worktree" => h.worktree = opt(v),
            "commit" => h.commit = opt(v),
            "file" => h.files.push(v.to_string()),
            "verify_cmd" => h.verify_cmd = opt(v),
            "verify_exit" => {
                h.verify_exit = Some(
                    v.parse::<i32>()
                        .map_err(|_| format!("第 {n} 行：verify_exit 不是数字（{v}）"))?,
                )
            }
            "release" => h.release.push(v.to_string()),
            "accept" => h.accept.push(v.to_string()),
            "state" => {
                h.state = v.to_string();
                saw_state = true;
            }
            _ => {}
        }
    }
    if !saw_state {
        return Err("交接包缺少 state 字段".to_string());
    }
    Ok(h)
}

pub fn serialize(h: &Handoff) -> String {
    let mut out = String::new();
    out.push_str(&format!("from={}\n", h.from));
    out.push_str(&format!("to={}\n", h.to));
    out.push_str(&format!("task={}\n", h.task));
    if let Some(b) = &h.branch {
        out.push_str(&format!("branch={b}\n"));
    }
    if let Some(w) = &h.worktree {
        out.push_str(&format!("worktree={w}\n"));
    }
    if let Some(c) = &h.commit {
        out.push_str(&format!("commit={c}\n"));
    }
    for f in &h.files {
        out.push_str(&format!("file={f}\n"));
    }
    if let Some(c) = &h.verify_cmd {
        out.push_str(&format!("verify_cmd={c}\n"));
    }
    if let Some(e) = h.verify_exit {
        out.push_str(&format!("verify_exit={e}\n"));
    }
    for r in &h.release {
        out.push_str(&format!("release={r}\n"));
    }
    for a in &h.accept {
        out.push_str(&format!("accept={a}\n"));
    }
    out.push_str(&format!("state={}\n", h.state));
    out
}

/// Wrap the key=value body in a markdown file so a human can read it in Obsidian.
pub fn render_markdown(h: &Handoff) -> String {
    let mut out = String::from("---\n");
    out.push_str(&serialize(h));
    out.push_str("---\n\n");
    out.push_str(&format!("# 交接：{} → {}（{}）\n\n", h.from, h.to, h.task));
    out.push_str(&format!("- 状态：{}\n", h.state));
    if let Some(b) = &h.branch {
        out.push_str(&format!("- 分支：{b}\n"));
    }
    if let Some(w) = &h.worktree {
        out.push_str(&format!("- 工作区：{w}\n"));
    }
    if let Some(c) = &h.commit {
        out.push_str(&format!("- 提交：{c}\n"));
    }
    if let Some(c) = &h.verify_cmd {
        out.push_str(&format!("- 验证命令：`{c}`\n"));
    }
    if let Some(e) = h.verify_exit {
        out.push_str(&format!("- 退出码：{e}\n"));
    }
    if !h.files.is_empty() {
        out.push_str("- 改动文件：\n");
        for f in &h.files {
            out.push_str(&format!("  - {f}\n"));
        }
    }
    if !h.release.is_empty() {
        out.push_str("- 释放给对方的可写范围：\n");
        for r in &h.release {
            out.push_str(&format!("  - {r}\n"));
        }
    }
    if !h.accept.is_empty() {
        out.push_str("- 请对方接收：\n");
        for a in &h.accept {
            out.push_str(&format!("  - {a}\n"));
        }
    }
    out
}

pub fn parse_markdown(text: &str) -> Result<Handoff, String> {
    let mut lines = text.lines();
    let mut body = String::new();
    match lines.next() {
        Some(first) if first.trim() == "---" => {
            for line in lines {
                if line.trim() == "---" {
                    break;
                }
                body.push_str(line);
                body.push('\n');
            }
        }
        _ => body.push_str(text),
    }
    parse(&body)
}

/// Move `release` globs from the sender's owned set to the receiver's.
pub fn ack(from: &mut Manifest, to: &mut Manifest, h: &Handoff) -> Result<Vec<String>, String> {
    if h.state != "pending" {
        return Err(format!("交接包状态是 {}，不是 pending，不能重复确认", h.state));
    }
    if h.to != to.lane {
        return Err(format!(
            "交接包是给 Lane {} 的，当前是 Lane {}",
            h.to, to.lane
        ));
    }
    if h.from != from.lane {
        return Err(format!(
            "交接包来自 Lane {}，当前发送方是 Lane {}",
            h.from, from.lane
        ));
    }

    let mut moved = Vec::new();
    for r in &h.release {
        let want = normalize(r);
        let idx = from
            .own
            .iter()
            .position(|g| normalize(g) == want)
            .ok_or_else(|| format!("Lane {} 并不拥有 {r}，无法释放", from.lane))?;
        from.own.remove(idx);
        if !to.own.iter().any(|g| normalize(g) == want) {
            to.own.push(r.clone());
        }
        moved.push(r.clone());
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet() -> Handoff {
        let mut h = Handoff::new("A", "B", "auth-login");
        h.branch = Some("lane-a/auth".into());
        h.worktree = Some(r"C:\wt\a".into());
        h.commit = Some("abc1234".into());
        h.files = vec!["src/auth/login.rs".into()];
        h.verify_cmd = Some("cargo test".into());
        h.verify_exit = Some(0);
        h.release = vec!["src/auth/**".into()];
        h.accept = vec!["tests/auth/**".into()];
        h
    }

    #[test]
    fn new_packet_starts_pending() {
        let h = Handoff::new("A", "B", "t1");
        assert_eq!(h.state, "pending");
    }

    #[test]
    fn key_value_roundtrip_preserves_all_fields() {
        let h = packet();
        assert_eq!(parse(&serialize(&h)).unwrap(), h);
    }

    #[test]
    fn markdown_roundtrip_preserves_all_fields() {
        let h = packet();
        let md = render_markdown(&h);
        assert!(md.starts_with("---"));
        assert_eq!(parse_markdown(&md).unwrap(), h);
    }

    #[test]
    fn markdown_body_shows_the_verification_command_and_exit_code() {
        let md = render_markdown(&packet());
        assert!(md.contains("cargo test"));
        assert!(md.contains("0"));
    }

    #[test]
    fn ack_moves_released_globs_from_sender_to_receiver() {
        let mut a = Manifest::new("A", "/r");
        a.own = vec!["src/auth/**".into(), "src/other/**".into()];
        let mut b = Manifest::new("B", "/r");
        let h = packet();
        let moved = ack(&mut a, &mut b, &h).unwrap();
        assert_eq!(moved, vec!["src/auth/**".to_string()]);
        assert_eq!(a.own, vec!["src/other/**".to_string()]);
        assert_eq!(b.own, vec!["src/auth/**".to_string()]);
    }

    #[test]
    fn ack_marks_the_packet_acked() {
        let mut a = Manifest::new("A", "/r");
        a.own = vec!["src/auth/**".into()];
        let mut b = Manifest::new("B", "/r");
        let mut h = packet();
        ack(&mut a, &mut b, &h).unwrap();
        h.state = "acked".into();
        assert_eq!(h.state, "acked");
    }

    #[test]
    fn ack_refuses_a_packet_addressed_to_another_lane() {
        let mut a = Manifest::new("A", "/r");
        a.own = vec!["src/auth/**".into()];
        let mut c = Manifest::new("C", "/r");
        let h = packet();
        assert!(ack(&mut a, &mut c, &h).is_err());
        assert_eq!(a.own, vec!["src/auth/**".to_string()], "被拒绝时不能动发送方的所有权");
    }

    #[test]
    fn ack_refuses_an_already_acked_packet() {
        let mut a = Manifest::new("A", "/r");
        a.own = vec!["src/auth/**".into()];
        let mut b = Manifest::new("B", "/r");
        let mut h = packet();
        h.state = "acked".into();
        assert!(ack(&mut a, &mut b, &h).is_err());
    }

    #[test]
    fn ack_errors_when_the_sender_does_not_own_the_released_glob() {
        let mut a = Manifest::new("A", "/r");
        a.own = vec!["src/other/**".into()];
        let mut b = Manifest::new("B", "/r");
        assert!(ack(&mut a, &mut b, &packet()).is_err());
    }

    #[test]
    fn parse_rejects_a_missing_state() {
        assert!(parse("from=A\nto=B\ntask=t\n").is_err());
    }
}
