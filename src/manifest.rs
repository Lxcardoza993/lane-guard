//! Lane manifest: what one terminal claims to own.
//!
//! Serialized as plain `key=value` lines so it can be read by humans, by
//! other tools, and by this binary without a JSON dependency.

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Manifest {
    pub lane: String,
    pub root: String,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub config_owner: String,
    pub port_base: Option<u32>,
    pub max_agents: u32,
    pub own: Vec<String>,
    pub ro: Vec<String>,
    pub tasks: Vec<String>,
}

impl Manifest {
    pub fn new(lane: &str, root: &str) -> Manifest {
        Manifest {
            lane: lane.to_string(),
            root: root.to_string(),
            branch: None,
            worktree: None,
            config_owner: "none".to_string(),
            port_base: None,
            max_agents: 0,
            own: Vec::new(),
            ro: Vec::new(),
            tasks: Vec::new(),
        }
    }
}

fn num<T: std::str::FromStr>(v: &str, line: usize, key: &str) -> Result<T, String> {
    v.parse::<T>()
        .map_err(|_| format!("第 {line} 行：{key} 不是数字（{v}）"))
}

pub fn parse(text: &str) -> Result<Manifest, String> {
    let mut m = Manifest::default();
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
            "lane" => m.lane = v.to_string(),
            "root" => m.root = v.to_string(),
            "branch" => m.branch = if v.is_empty() { None } else { Some(v.to_string()) },
            "worktree" => m.worktree = if v.is_empty() { None } else { Some(v.to_string()) },
            "config_owner" => m.config_owner = v.to_string(),
            "port_base" => m.port_base = Some(num::<u32>(v, n, "port_base")?),
            "max_agents" => m.max_agents = num::<u32>(v, n, "max_agents")?,
            "own" => m.own.push(v.to_string()),
            "ro" => m.ro.push(v.to_string()),
            "task" => m.tasks.push(v.to_string()),
            _ => {}
        }
    }
    Ok(m)
}

pub fn serialize(m: &Manifest) -> String {
    let mut out = String::new();
    out.push_str(&format!("lane={}\n", m.lane));
    out.push_str(&format!("root={}\n", m.root));
    if let Some(b) = &m.branch {
        out.push_str(&format!("branch={b}\n"));
    }
    if let Some(w) = &m.worktree {
        out.push_str(&format!("worktree={w}\n"));
    }
    out.push_str(&format!("config_owner={}\n", m.config_owner));
    if let Some(p) = m.port_base {
        out.push_str(&format!("port_base={p}\n"));
    }
    out.push_str(&format!("max_agents={}\n", m.max_agents));
    for g in &m.own {
        out.push_str(&format!("own={g}\n"));
    }
    for g in &m.ro {
        out.push_str(&format!("ro={g}\n"));
    }
    for t in &m.tasks {
        out.push_str(&format!("task={t}\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        let mut m = Manifest::new("A", r"C:\repos\demo");
        m.branch = Some("lane-a/auth".to_string());
        m.worktree = Some(r"C:\worktrees\demo-a".to_string());
        m.config_owner = "A".to_string();
        m.port_base = Some(19000);
        m.max_agents = 3;
        m.own = vec!["src/auth/**".to_string(), "tests/auth/**".to_string()];
        m.ro = vec!["src/db/**".to_string()];
        m.tasks = vec!["auth-login".to_string()];
        m
    }

    #[test]
    fn new_defaults_config_owner_to_none() {
        let m = Manifest::new("B", r"C:\repos\demo");
        assert_eq!(m.config_owner, "none");
        assert_eq!(m.max_agents, 0);
        assert!(m.own.is_empty());
    }

    #[test]
    fn serialize_then_parse_roundtrips_every_field() {
        let m = sample();
        let back = parse(&serialize(&m)).expect("parse should succeed");
        assert_eq!(back, m);
    }

    #[test]
    fn parse_repeated_own_keys_collect_into_a_vec() {
        let text = "lane=A\nroot=/r\nown=src/a/**\nown=src/b/**\n";
        let m = parse(text).unwrap();
        assert_eq!(m.own, vec!["src/a/**".to_string(), "src/b/**".to_string()]);
    }

    #[test]
    fn parse_ignores_blank_lines_and_unknown_keys() {
        let text = "lane=A\n\nroot=/r\nfuture_field=whatever\n";
        let m = parse(text).unwrap();
        assert_eq!(m.lane, "A");
        assert_eq!(m.root, "/r");
    }

    #[test]
    fn parse_treats_empty_branch_as_absent() {
        let m = parse("lane=A\nroot=/r\nbranch=\n").unwrap();
        assert_eq!(m.branch, None);
    }

    #[test]
    fn parse_rejects_a_line_without_equals() {
        assert!(parse("lane=A\nthis is not a pair\n").is_err());
    }

    #[test]
    fn parse_rejects_a_non_numeric_port_base() {
        assert!(parse("lane=A\nroot=/r\nport_base=abc\n").is_err());
    }

    #[test]
    fn serialize_omits_absent_optional_fields() {
        let mut m = Manifest::new("A", "/r");
        m.own = vec!["src/**".to_string()];
        let text = serialize(&m);
        assert!(!text.contains("branch="));
        assert!(!text.contains("worktree="));
        assert!(text.contains("config_owner=none"));
    }
}
