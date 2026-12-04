//! Collision rules between the two lanes' manifests.

use crate::glob::may_overlap;
use crate::manifest::Manifest;

#[derive(Debug, Clone, PartialEq)]
pub enum Conflict {
    OwnOverlap { ours: String, theirs: String },
    Branch { branch: String },
    SharedTree { root: String },
    ConfigOwner { ours: String, theirs: String },
    Port { port: u32 },
}

impl Conflict {
    pub fn describe(&self) -> String {
        match self {
            Conflict::OwnOverlap { ours, theirs } => {
                format!("可写范围重叠：{ours} 与 {theirs}")
            }
            Conflict::Branch { branch } => format!("同一分支：{branch}"),
            Conflict::SharedTree { root } => {
                format!("同一工作目录且双方都要写：{root}")
            }
            Conflict::ConfigOwner { ours, theirs } => {
                format!("双方都声称是配置 owner：{ours} / {theirs}")
            }
            Conflict::Port { port } => format!("端口段冲突：{port}"),
        }
    }
}

/// Compare two paths for "same directory on disk".
///
/// Separators are normalized first, so a Windows-style path and its
/// forward-slash form compare equal on every platform. Case is only ignored
/// where the filesystem ignores it: on Linux `/repos/Demo` and `/repos/demo`
/// are two different directories, and treating them as one would report a
/// collision that cannot actually happen.
fn same_path(a: &str, b: &str) -> bool {
    let a = a.replace('\\', "/");
    let b = b.replace('\\', "/");
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

pub fn conflicts(ours: &Manifest, theirs: &Manifest) -> Vec<Conflict> {
    if ours.lane == theirs.lane {
        return Vec::new();
    }
    let mut found = Vec::new();

    for o in &ours.own {
        for t in &theirs.own {
            if may_overlap(o, t) {
                found.push(Conflict::OwnOverlap {
                    ours: o.clone(),
                    theirs: t.clone(),
                });
            }
        }
    }

    if let (Some(a), Some(b)) = (&ours.branch, &theirs.branch) {
        if a == b {
            found.push(Conflict::Branch { branch: a.clone() });
        }
    }

    let both_write = !ours.own.is_empty() && !theirs.own.is_empty();
    let same_tree = match (&ours.worktree, &theirs.worktree) {
        (Some(a), Some(b)) => same_path(a, b),
        (None, None) => true,
        _ => false,
    };
    if both_write && same_path(&ours.root, &theirs.root) && same_tree {
        found.push(Conflict::SharedTree {
            root: ours.root.clone(),
        });
    }

    if ours.config_owner != "none" && theirs.config_owner != "none" {
        found.push(Conflict::ConfigOwner {
            ours: ours.config_owner.clone(),
            theirs: theirs.config_owner.clone(),
        });
    }

    if let (Some(a), Some(b)) = (ours.port_base, theirs.port_base) {
        if a == b {
            found.push(Conflict::Port { port: a });
        }
    }

    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(lane: &str) -> Manifest {
        let mut m = Manifest::new(lane, r"C:\repos\demo");
        m.max_agents = 3;
        m
    }

    #[test]
    fn overlapping_own_globs_conflict() {
        let mut a = base("A");
        a.own = vec!["src/**".into()];
        a.worktree = Some(r"C:\wt\a".into());
        a.branch = Some("lane-a".into());
        let mut b = base("B");
        b.own = vec!["src/auth/**".into()];
        b.worktree = Some(r"C:\wt\b".into());
        b.branch = Some("lane-b".into());
        let found = conflicts(&a, &b);
        assert_eq!(found.len(), 1);
        assert!(matches!(found[0], Conflict::OwnOverlap { .. }));
    }

    #[test]
    fn disjoint_own_globs_in_separate_worktrees_are_clean() {
        let mut a = base("A");
        a.own = vec!["src/auth/**".into()];
        a.worktree = Some(r"C:\wt\a".into());
        a.branch = Some("lane-a".into());
        let mut b = base("B");
        b.own = vec!["src/db/**".into()];
        b.worktree = Some(r"C:\wt\b".into());
        b.branch = Some("lane-b".into());
        assert!(conflicts(&a, &b).is_empty());
    }

    #[test]
    fn same_branch_conflicts_even_with_disjoint_globs() {
        let mut a = base("A");
        a.own = vec!["src/auth/**".into()];
        a.worktree = Some(r"C:\wt\a".into());
        a.branch = Some("feat/shared".into());
        let mut b = base("B");
        b.own = vec!["src/db/**".into()];
        b.worktree = Some(r"C:\wt\b".into());
        b.branch = Some("feat/shared".into());
        let found = conflicts(&a, &b);
        assert!(found.iter().any(|c| matches!(c, Conflict::Branch { .. })));
    }

    #[test]
    fn same_root_and_same_worktree_with_both_writing_conflicts() {
        let mut a = base("A");
        a.own = vec!["src/auth/**".into()];
        let mut b = base("B");
        b.own = vec!["src/db/**".into()];
        let found = conflicts(&a, &b);
        assert!(found.iter().any(|c| matches!(c, Conflict::SharedTree { .. })));
    }

    #[test]
    fn same_root_is_fine_when_only_one_lane_writes() {
        let mut a = base("A");
        a.own = vec!["src/auth/**".into()];
        let b = base("B");
        assert!(conflicts(&a, &b).is_empty());
    }

    #[test]
    fn paths_differing_only_in_case_are_distinct_on_case_sensitive_filesystems() {
        // On Linux /repos/Demo and /repos/demo are two different directories, so
        // treating them as the same tree would report a collision that can't happen.
        // Windows is case-insensitive, where they really are the same tree.
        if cfg!(windows) {
            return;
        }
        let mut a = Manifest::new("A", "/repos/Demo");
        a.own = vec!["src/auth/**".into()];
        a.worktree = Some("/wt/a".into());
        a.branch = Some("lane-a".into());
        let mut b = Manifest::new("B", "/repos/demo");
        b.own = vec!["src/db/**".into()];
        b.worktree = Some("/wt/b".into());
        b.branch = Some("lane-b".into());
        assert!(
            !conflicts(&a, &b)
                .iter()
                .any(|c| matches!(c, Conflict::SharedTree { .. })),
            "case-only difference must not be a shared-tree collision on Linux"
        );
    }

    #[test]
    fn paths_with_backslashes_still_compare_equal() {
        // A Windows-style path and its forward-slash form name the same tree.
        let mut a = Manifest::new("A", r"C:\repos\demo");
        a.own = vec!["src/auth/**".into()];
        let mut b = Manifest::new("B", "C:/repos/demo");
        b.own = vec!["src/db/**".into()];
        assert!(conflicts(&a, &b)
            .iter()
            .any(|c| matches!(c, Conflict::SharedTree { .. })));
    }

    #[test]
    fn two_config_owners_conflict() {
        let mut a = base("A");
        a.config_owner = "A".into();
        let mut b = base("B");
        b.config_owner = "B".into();
        let found = conflicts(&a, &b);
        assert!(found.iter().any(|c| matches!(c, Conflict::ConfigOwner { .. })));
    }

    #[test]
    fn one_config_owner_and_one_none_is_fine() {
        let mut a = base("A");
        a.config_owner = "A".into();
        let b = base("B");
        assert!(conflicts(&a, &b).is_empty());
    }

    #[test]
    fn identical_port_bases_conflict() {
        let mut a = base("A");
        a.port_base = Some(19000);
        a.worktree = Some(r"C:\wt\a".into());
        let mut b = base("B");
        b.port_base = Some(19000);
        b.worktree = Some(r"C:\wt\b".into());
        let found = conflicts(&a, &b);
        assert!(found.iter().any(|c| matches!(c, Conflict::Port { port: 19000 })));
    }

    #[test]
    fn different_port_bases_do_not_conflict() {
        let mut a = base("A");
        a.port_base = Some(19000);
        a.worktree = Some(r"C:\wt\a".into());
        let mut b = base("B");
        b.port_base = Some(19100);
        b.worktree = Some(r"C:\wt\b".into());
        assert!(conflicts(&a, &b).is_empty());
    }

    #[test]
    fn a_lane_never_conflicts_with_itself() {
        let mut a = base("A");
        a.own = vec!["src/**".into()];
        a.branch = Some("lane-a".into());
        assert!(conflicts(&a, &a).is_empty());
    }

    #[test]
    fn describe_mentions_the_offending_patterns() {
        let c = Conflict::OwnOverlap {
            ours: "src/**".into(),
            theirs: "src/auth/**".into(),
        };
        let text = c.describe();
        assert!(text.contains("src/**"));
        assert!(text.contains("src/auth/**"));
    }
}
