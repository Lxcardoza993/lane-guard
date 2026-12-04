//! Glob matching and a conservative "may these two globs overlap?" test.
//!
//! `may_overlap` deliberately errs toward `true`: a false conflict costs one
//! clarifying message, a missed conflict costs two terminals editing one file.

use std::collections::HashSet;

/// Normalize separators and strip redundant leading "./".
pub fn normalize(pattern: &str) -> String {
    let mut s = pattern.replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    s
}

fn segments(s: &str) -> Vec<String> {
    normalize(s)
        .split('/')
        .filter(|p| !p.is_empty())
        .map(|p| p.to_string())
        .collect()
}

/// Single-segment match with `*` (any run of chars) and `?` (exactly one).
fn seg_match(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = pi;
            mark = si;
            pi += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn path_match(p: &[String], s: &[String]) -> bool {
    if p.is_empty() {
        return s.is_empty();
    }
    if p[0] == "**" {
        for i in 0..=s.len() {
            if path_match(&p[1..], &s[i..]) {
                return true;
            }
        }
        return false;
    }
    if s.is_empty() {
        return false;
    }
    let pc: Vec<char> = p[0].chars().collect();
    let sc: Vec<char> = s[0].chars().collect();
    if !seg_match(&pc, &sc) {
        return false;
    }
    path_match(&p[1..], &s[1..])
}

pub fn glob_match(pattern: &str, path: &str) -> bool {
    let p = segments(pattern);
    let s = segments(path);
    path_match(&p, &s)
}

fn has_wildcard(seg: &str) -> bool {
    seg.contains('*') || seg.contains('?')
}

/// Is there any single segment string that both patterns accept?
fn segs_intersect(a: &str, b: &str) -> bool {
    let p: Vec<char> = a.chars().collect();
    let q: Vec<char> = b.chars().collect();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    while let Some((i, j)) = stack.pop() {
        if !seen.insert((i, j)) {
            continue;
        }
        if i == p.len() && j == q.len() {
            return true;
        }
        if i < p.len() && p[i] == '*' {
            stack.push((i + 1, j));
        }
        if j < q.len() && q[j] == '*' {
            stack.push((i, j + 1));
        }
        if i < p.len() && j < q.len() {
            let (pi, qj) = (p[i], q[j]);
            let p_any = pi == '*' || pi == '?';
            let q_any = qj == '*' || qj == '?';
            let compatible = if p_any || q_any { true } else { pi == qj };
            if compatible {
                let ni = if pi == '*' { i } else { i + 1 };
                let nj = if qj == '*' { j } else { j + 1 };
                stack.push((ni, nj));
            }
        }
    }
    false
}

/// Conservative per-segment overlap: two wildcards are assumed to overlap,
/// because deciding otherwise would need full pattern intersection.
fn segs_may_overlap(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    if has_wildcard(a) && has_wildcard(b) {
        return true;
    }
    segs_intersect(a, b)
}

fn path_overlap(p: &[String], q: &[String]) -> bool {
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    while let Some((i, j)) = stack.pop() {
        if !seen.insert((i, j)) {
            continue;
        }
        if i == p.len() && j == q.len() {
            return true;
        }
        let pi = p.get(i).map(|s| s.as_str());
        let qj = q.get(j).map(|s| s.as_str());
        if pi == Some("**") {
            stack.push((i + 1, j));
        }
        if qj == Some("**") {
            stack.push((i, j + 1));
        }
        match (pi, qj) {
            (Some("**"), Some(_)) => stack.push((i, j + 1)),
            (Some(_), Some("**")) => stack.push((i + 1, j)),
            (Some(a), Some(b)) => {
                if segs_may_overlap(a, b) {
                    stack.push((i + 1, j + 1));
                }
            }
            _ => {}
        }
    }
    false
}

pub fn may_overlap(a: &str, b: &str) -> bool {
    let p = segments(a);
    let q = segments(b);
    path_overlap(&p, &q)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_converts_backslashes_and_strips_dot_slash() {
        assert_eq!(normalize(r".\src\auth\**"), "src/auth/**");
        assert_eq!(normalize("src/auth/**"), "src/auth/**");
    }

    #[test]
    fn glob_match_handles_double_star_across_segments() {
        assert!(glob_match("src/**", "src/auth/login.rs"));
        assert!(glob_match("src/**", "src/login.rs"));
        assert!(!glob_match("src/**", "docs/login.rs"));
    }

    #[test]
    fn glob_match_single_star_stays_within_one_segment() {
        assert!(glob_match("src/*.rs", "src/a.rs"));
        assert!(!glob_match("src/*.rs", "src/nested/a.rs"));
    }

    #[test]
    fn glob_match_question_mark_is_one_char() {
        assert!(glob_match("v?.txt", "v1.txt"));
        assert!(!glob_match("v?.txt", "v10.txt"));
    }

    #[test]
    fn glob_match_leading_double_star_matches_any_depth() {
        assert!(glob_match("**/*.md", "a/b/c.md"));
        assert!(glob_match("**/*.md", "c.md"));
    }

    #[test]
    fn may_overlap_detects_nested_directories() {
        assert!(may_overlap("src/**", "src/auth/**"));
        assert!(may_overlap("src/auth/**", "src/**"));
    }

    #[test]
    fn may_overlap_is_false_for_disjoint_directories() {
        assert!(!may_overlap("src/a/**", "src/b/**"));
        assert!(!may_overlap("docs/**", "src/**"));
    }

    #[test]
    fn may_overlap_is_conservative_for_two_wildcards() {
        assert!(may_overlap("src/*.rs", "src/*.ts"));
    }

    #[test]
    fn may_overlap_respects_literal_suffix_against_wildcard() {
        assert!(!may_overlap("src/*.rs", "src/auth"));
        assert!(may_overlap("src/*.rs", "src/auth.rs"));
    }

    #[test]
    fn may_overlap_identical_patterns_overlap() {
        assert!(may_overlap("src/**", "src/**"));
    }

    #[test]
    fn may_overlap_bare_double_star_covers_everything() {
        assert!(may_overlap("**", "src/auth/**"));
        assert!(may_overlap("src/auth/**", "**"));
    }
}
