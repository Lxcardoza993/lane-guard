//! CLI entry point. Returns a process exit code:
//! 0 = ok, 1 = usage or IO error, 2 = lane conflict (refuse to proceed).

use crate::conflict;
use crate::gate;
use crate::git;
use crate::glob::normalize;
use crate::handoff::{self, Handoff};
use crate::manifest::Manifest;
use crate::store::{self, Lock};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const EXIT_OK: i32 = 0;
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_CONFLICT: i32 = 2;

const VALUE_FLAGS: &[&str] = &[
    "--root",
    "--lane",
    "--own",
    "--ro",
    "--branch",
    "--worktree",
    "--path",
    "--to",
    "--task",
    "--commit",
    "--file",
    "--verify-cmd",
    "--verify-exit",
    "--release",
    "--accept",
    "--handoff",
    "--config-owner",
    "--port-base",
    "--max-agents",
    "--mode",
    "--base",
    "--test-cmd",
    "--out",
];

const BOOL_FLAGS: &[&str] = &["--json"];

struct Args {
    sub: String,
    flags: Vec<(String, String)>,
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut sub = String::new();
    let mut flags = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a.starts_with("--") {
            if BOOL_FLAGS.contains(&a.as_str()) {
                flags.push((a.clone(), "true".to_string()));
                i += 1;
                continue;
            }
            if !VALUE_FLAGS.contains(&a.as_str()) {
                return Err(format!("未知参数：{a}"));
            }
            let v = args
                .get(i + 1)
                .ok_or_else(|| format!("参数 {a} 缺少取值"))?;
            flags.push((a.clone(), v.clone()));
            i += 2;
        } else if sub.is_empty() {
            sub = a.clone();
            i += 1;
        } else {
            return Err(format!("多余的位置参数：{a}"));
        }
    }
    Ok(Args { sub, flags })
}

fn one(args: &Args, name: &str) -> Option<String> {
    args.flags
        .iter()
        .rev()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
}

fn many(args: &Args, name: &str) -> Vec<String> {
    args.flags
        .iter()
        .filter(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .collect()
}

fn need(args: &Args, name: &str) -> Result<String, String> {
    one(args, name).ok_or_else(|| format!("缺少必需参数 {name}"))
}

fn need_lane(args: &Args) -> Result<String, String> {
    let lane = need(args, "--lane")?;
    if lane != "A" && lane != "B" {
        return Err(format!("--lane 只能是 A 或 B，实际是 {lane}"));
    }
    Ok(lane)
}

fn other_lane(lane: &str) -> &'static str {
    if lane == "A" {
        "B"
    } else {
        "A"
    }
}

fn build_manifest(args: &Args, lane: &str, root: &str) -> Manifest {
    let mut m = Manifest::new(lane, root);
    m.branch = one(args, "--branch");
    m.worktree = one(args, "--worktree");
    m.config_owner = one(args, "--config-owner").unwrap_or_else(|| "none".to_string());
    m.port_base = one(args, "--port-base").and_then(|v| v.parse::<u32>().ok());
    m.max_agents = one(args, "--max-agents")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    m.own = many(args, "--own");
    m.ro = many(args, "--ro");
    m.tasks = many(args, "--task");
    m
}

fn print_receipt(m: &Manifest) {
    println!("Lane {} 所有权收据", m.lane);
    println!("  工作目录：{}", m.root);
    println!("  分支：{}", m.branch.as_deref().unwrap_or("(未指定)"));
    println!("  工作区：{}", m.worktree.as_deref().unwrap_or("(未指定)"));
    println!("  配置 owner：{}", m.config_owner);
    if let Some(p) = m.port_base {
        println!("  端口段：{p}");
    }
    for g in &m.own {
        println!("  可写：{g}");
    }
    for g in &m.ro {
        println!("  只读：{g}");
    }
    println!("  任务数：{}", m.tasks.len());
}

/// Declared worktree/branch that don't actually exist make the whole manifest
/// untrustworthy to the other terminal — say so loudly instead of staying silent.
fn warn_if_declarations_are_unreal(root: &Path, m: &Manifest) {
    if let Some(wt) = &m.worktree {
        if !Path::new(wt).exists() {
            eprintln!(
                "警告：声明的工作区 {wt} 不存在——另一个终端可能因此不信任这份清单。先用 worktree 子命令创建，或去掉 --worktree。"
            );
        }
    }
    if let Some(branch) = &m.branch {
        let probe = format!("refs/heads/{branch}");
        let out = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["rev-parse", "--verify", "--quiet", &probe])
            .output();
        match out {
            Ok(o) if o.status.success() => {}
            Ok(_) => eprintln!(
                "警告：声明的分支 {branch} 在 {} 里不存在——先创建分支，或去掉 --branch。",
                root.display()
            ),
            Err(_) => {}
        }
    }
}

fn cmd_claim(args: &Args, write: bool) -> i32 {
    let lane = match need_lane(args) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };
    let root = match need(args, "--root") {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    if many(args, "--own").is_empty() {
        return fail("必须至少给一个 --own 可写范围，否则无法判断撞车");
    }

    let root_path = PathBuf::from(&root);
    let ours = build_manifest(args, &lane, &root);

    let _lock = match Lock::acquire(&root_path) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };

    let theirs = match store::load_manifest(&root_path, other_lane(&lane)) {
        Ok(m) => m,
        Err(e) => return fail(&e),
    };

    if let Some(theirs) = theirs {
        let found = conflict::conflicts(&ours, &theirs);
        if !found.is_empty() {
            eprintln!("Lane {lane} 与 Lane {} 撞车，拒绝派发：", theirs.lane);
            for c in &found {
                eprintln!("  - {}", c.describe());
            }
            eprintln!("改法：收窄 --own 范围，或让其中一个 Lane 用独立 --worktree / --branch。");
            return EXIT_CONFLICT;
        }
    }

    if write {
        if let Err(e) = store::save_manifest(&root_path, &ours) {
            return fail(&e);
        }
        print_receipt(&ours);
        warn_if_declarations_are_unreal(&root_path, &ours);
    } else {
        println!("Lane {lane} 检查通过，没有撞车。");
        print_receipt(&ours);
    }
    EXIT_OK
}

fn cmd_status(args: &Args) -> i32 {
    let root = match need(args, "--root") {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let root_path = PathBuf::from(&root);
    for lane in ["A", "B"] {
        match store::load_manifest(&root_path, lane) {
            Ok(Some(m)) => {
                println!("Lane {lane}：已声明");
                print_receipt(&m);
            }
            Ok(None) => println!("Lane {lane}：未声明"),
            Err(e) => return fail(&e),
        }
    }
    EXIT_OK
}

fn cmd_release(args: &Args) -> i32 {
    let lane = match need_lane(args) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };
    let root = match need(args, "--root") {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let root_path = PathBuf::from(&root);
    let _lock = match Lock::acquire(&root_path) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };
    match store::delete_manifest(&root_path, &lane) {
        Ok(true) => {
            println!("Lane {lane} 已释放。");
            EXIT_OK
        }
        Ok(false) => {
            println!("Lane {lane} 本来就没有声明。");
            EXIT_OK
        }
        Err(e) => fail(&e),
    }
}

fn cmd_handoff(args: &Args) -> i32 {
    let lane = match need_lane(args) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };
    let root = match need(args, "--root") {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let to = match need(args, "--to") {
        Ok(t) => t,
        Err(e) => return fail(&e),
    };
    let task = match need(args, "--task") {
        Ok(t) => t,
        Err(e) => return fail(&e),
    };
    if to != "A" && to != "B" {
        return fail(&format!("--to 只能是 A 或 B，实际是 {to}"));
    }
    if to == lane {
        return fail("交接对象不能是自己");
    }

    let root_path = PathBuf::from(&root);
    let _lock = match Lock::acquire(&root_path) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };

    let ours = match store::load_manifest(&root_path, &lane) {
        Ok(Some(m)) => m,
        Ok(None) => return fail(&format!("Lane {lane} 还没有声明所有权，先 claim")),
        Err(e) => return fail(&e),
    };

    let release = many(args, "--release");
    for r in &release {
        let want = normalize(r);
        if !ours.own.iter().any(|g| normalize(g) == want) {
            return fail(&format!("Lane {lane} 并不拥有 {r}，不能释放"));
        }
    }

    let mut h = Handoff::new(&lane, &to, &task);
    h.branch = one(args, "--branch").or(ours.branch.clone());
    h.worktree = one(args, "--worktree").or(ours.worktree.clone());
    h.commit = one(args, "--commit");
    h.files = many(args, "--file");
    h.verify_cmd = one(args, "--verify-cmd");
    h.verify_exit = one(args, "--verify-exit").and_then(|v| v.parse::<i32>().ok());
    h.release = release;
    h.accept = many(args, "--accept");

    match store::write_handoff(&root_path, &h) {
        Ok(path) => {
            println!("交接包已写入：{}", path.display());
            println!("所有权仍在 Lane {lane}，直到 Lane {to} 用 ack 确认。");
            EXIT_OK
        }
        Err(e) => fail(&e),
    }
}

fn cmd_ack(args: &Args) -> i32 {
    let lane = match need_lane(args) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };
    let root = match need(args, "--root") {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let packet = match need(args, "--handoff") {
        Ok(p) => p,
        Err(e) => return fail(&e),
    };

    let root_path = PathBuf::from(&root);
    let _lock = match Lock::acquire(&root_path) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };

    let mut h = match store::read_handoff(Path::new(&packet)) {
        Ok(h) => h,
        Err(e) => return fail(&e),
    };

    let mut from = match store::load_manifest(&root_path, &h.from) {
        Ok(Some(m)) => m,
        Ok(None) => return fail(&format!("Lane {} 没有声明所有权，无法交接", h.from)),
        Err(e) => return fail(&e),
    };
    let mut to = match store::load_manifest(&root_path, &lane) {
        Ok(Some(m)) => m,
        Ok(None) => return fail(&format!("Lane {lane} 还没有声明所有权，先 claim")),
        Err(e) => return fail(&e),
    };

    let moved = match handoff::ack(&mut from, &mut to, &h) {
        Ok(m) => m,
        Err(e) => return fail(&e),
    };

    if let Err(e) = store::save_manifest(&root_path, &from) {
        return fail(&e);
    }
    if let Err(e) = store::save_manifest(&root_path, &to) {
        return fail(&e);
    }

    h.state = "acked".to_string();
    if let Err(e) = store::write_handoff(&root_path, &h) {
        return fail(&e);
    }

    println!("Lane {lane} 已确认接收：");
    for g in &moved {
        println!("  接管：{g}");
    }
    EXIT_OK
}

fn cmd_worktree(args: &Args) -> i32 {
    let root = match need(args, "--root") {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let path = match need(args, "--path") {
        Ok(p) => p,
        Err(e) => return fail(&e),
    };
    let branch = match need(args, "--branch") {
        Ok(b) => b,
        Err(e) => return fail(&e),
    };

    let root_path = PathBuf::from(&root);
    match git::worktree_add(&root_path, Path::new(&path), &branch) {
        Ok(msg) => {
            println!("{msg}");
            if let Some(lane) = one(args, "--lane") {
                if lane == "A" || lane == "B" {
                    if let Ok(Some(mut m)) = store::load_manifest(&root_path, &lane) {
                        m.worktree = Some(path.clone());
                        m.branch = Some(branch.clone());
                        if let Err(e) = store::save_manifest(&root_path, &m) {
                            return fail(&e);
                        }
                        println!("Lane {lane} 的工作区已记录。");
                    }
                }
            }
            EXIT_OK
        }
        Err(e) => fail(&e),
    }
}

fn fail(msg: &str) -> i32 {
    eprintln!("{msg}");
    EXIT_ERROR
}

fn cmd_gate(args: &Args) -> i32 {
    let root = match need(args, "--root") {
        Ok(r) => PathBuf::from(r),
        Err(e) => return fail(&e),
    };
    let opts = gate::GateOptions {
        root,
        base: one(args, "--base"),
        test_cmd: one(args, "--test-cmd"),
        out_log: one(args, "--out").map(PathBuf::from),
        json: one(args, "--json").is_some(),
    };
    match gate::run_gate(&opts) {
        Ok(report) => {
            if opts.json {
                println!("{}", gate::format_json(&report));
            } else {
                print!("{}", gate::format_human(&report));
            }
            if report.passed {
                EXIT_OK
            } else {
                EXIT_CONFLICT
            }
        }
        Err(e) => fail(&e),
    }
}

pub fn run(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("{}", usage());
        return EXIT_ERROR;
    }
    let parsed = match parse_args(args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}\n\n{}", usage());
            return EXIT_ERROR;
        }
    };
    if parsed.sub.is_empty() {
        eprintln!("缺少子命令\n\n{}", usage());
        return EXIT_ERROR;
    }
    match parsed.sub.as_str() {
        "claim" => cmd_claim(&parsed, true),
        "check" => cmd_claim(&parsed, false),
        "status" => cmd_status(&parsed),
        "release" => cmd_release(&parsed),
        "handoff" => cmd_handoff(&parsed),
        "ack" => cmd_ack(&parsed),
        "worktree" => cmd_worktree(&parsed),
        "gate" => cmd_gate(&parsed),
        other => {
            eprintln!("未知子命令：{other}\n\n{}", usage());
            EXIT_ERROR
        }
    }
}

pub fn usage() -> String {
    let mut s = String::new();
    s.push_str("lane-guard — 双终端所有权守卫\n\n");
    s.push_str("用法：lane-guard --root <仓库根目录> <子命令> [参数]\n\n");
    s.push_str("子命令：\n");
    s.push_str("  claim    声明本 Lane 的可写范围并落盘；撞车则拒绝（退出码 2）\n");
    s.push_str("  check    只检查撞车，不写任何文件\n");
    s.push_str("  status   显示两个 Lane 当前声明\n");
    s.push_str("  release  释放本 Lane 的声明\n");
    s.push_str("  handoff  写交接包（所有权不转移）\n");
    s.push_str("  ack      确认接收交接包，所有权此刻才转移\n");
    s.push_str("  worktree 为本 Lane 建独立 git 工作区\n");
    s.push_str("  gate     PR 前 4 项硬检测（改动清单/密钥/冲突分级/单测）\n\n");
    s.push_str("常用参数：--lane A|B  --own <glob>  --ro <glob>  --branch <名>  --worktree <路径>\n");
    s.push_str("交接参数：--to A|B  --task <id>  --commit <sha>  --file <路径>  --verify-cmd <命令>  --verify-exit <码>  --release <glob>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_arguments_prints_usage_and_fails() {
        assert_eq!(run(&[]), EXIT_ERROR);
    }

    #[test]
    fn unknown_subcommand_fails() {
        assert_eq!(run(&["frobnicate".to_string()]), EXIT_ERROR);
    }

    #[test]
    fn usage_lists_every_subcommand() {
        let text = usage();
        for sub in ["claim", "check", "status", "release", "handoff", "ack", "worktree"] {
            assert!(text.contains(sub), "usage should mention {sub}");
        }
    }

    #[test]
    fn claim_without_lane_fails() {
        let args: Vec<String> = ["claim", "--root", "/r"].iter().map(|s| s.to_string()).collect();
        assert_eq!(run(&args), EXIT_ERROR);
    }

    #[test]
    fn claim_rejects_a_lane_other_than_a_or_b() {
        let args: Vec<String> = ["claim", "--lane", "C", "--root", "/r"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(run(&args), EXIT_ERROR);
    }

    #[test]
    fn claim_requires_at_least_one_own_glob() {
        let args: Vec<String> = ["claim", "--lane", "A", "--root", "/r"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(run(&args), EXIT_ERROR);
    }

    #[test]
    fn handoff_requires_a_task_id() {
        let args: Vec<String> = ["handoff", "--lane", "A", "--root", "/r", "--to", "B"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(run(&args), EXIT_ERROR);
    }

    #[test]
    fn a_flag_without_a_value_fails() {
        let args: Vec<String> = ["claim", "--lane", "A", "--root", "/r", "--own"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(run(&args), EXIT_ERROR);
    }
}
