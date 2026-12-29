//! Searches files for things that must never be published.
//!
//! This PC's own user name, computer name and mail address are read when the check runs. They
//! are never written into the tool, because the tool is public too.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Files that hold full paths by design and must not be shipped.
const FORBIDDEN_NAMES: [&str; 3] = [".pdb", ".trim-paths.json", ".dmp"];

/// Starts of well-known secret formats, with the least number of characters that follow.
const SECRETS: [(&str, usize); 8] = [
    ("ghp_", 30),
    ("github_pat_", 30),
    ("gho_", 30),
    ("AKIA", 16),
    ("AIza", 30),
    ("xoxb-", 20),
    ("sk-", 32),
    ("-----BEGIN ", 12),
];

#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    what: &'static str,
    text: String,
}

pub fn run(targets: &[String]) -> ExitCode {
    let files = if targets.is_empty() {
        tracked_files()
    } else {
        targets.iter().flat_map(|t| walk(Path::new(t))).collect()
    };
    if files.is_empty() {
        eprintln!("audit: no files to check");
        return ExitCode::FAILURE;
    }
    let own = own_details();
    let mut problems = 0;
    for file in &files {
        let name = file.to_string_lossy();
        if !targets.is_empty() && FORBIDDEN_NAMES.iter().any(|end| name.ends_with(end)) {
            println!("{name}: this kind of file must not be shipped");
            problems += 1;
        }
        let Ok(bytes) = std::fs::read(file) else {
            continue;
        };
        for finding in scan(&bytes, &own) {
            println!("{name}: {} \"{}\"", finding.what, finding.text);
            problems += 1;
        }
    }
    println!("audit: {} files, {problems} problems", files.len());
    if problems == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Names that identify whoever runs this, taken from the system.
fn own_details() -> Vec<String> {
    let git = |key| {
        Command::new("git")
            .args(["config", "--global", key])
            .output()
            .ok()
    };
    let from_git = ["user.email", "user.name"].into_iter().filter_map(git);
    let mut list: Vec<String> = from_git
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .collect();
    list.extend(
        ["USERNAME", "COMPUTERNAME"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok()),
    );
    // Build machines use names that are no secret and turn up in ordinary text.
    list.retain(|name| {
        name.len() >= 4 && !["runneradmin", "runner", "user", "admin"].contains(&name.as_str())
    });
    list
}

/// Checks the bytes as they are, and again as if they were UTF-16.
fn scan(bytes: &[u8], own: &[String]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for text in [
        printable(bytes.iter().copied()),
        wide(bytes, 0),
        wide(bytes, 1),
    ] {
        for run in text.split('\0').filter(|run| run.len() >= 4) {
            check(run, own, &mut findings);
        }
    }
    findings.dedup();
    findings.truncate(20);
    findings
}

fn printable(bytes: impl Iterator<Item = u8>) -> String {
    bytes
        .map(|b| {
            if (0x20..0x7f).contains(&b) {
                char::from(b)
            } else {
                '\0'
            }
        })
        .collect()
}

fn wide(bytes: &[u8], offset: usize) -> String {
    let (pairs, _) = bytes.get(offset..).unwrap_or_default().as_chunks::<2>();
    printable(
        pairs
            .iter()
            .map(|&[low, high]| if high == 0 { low } else { 0 }),
    )
}

fn check(run: &str, own: &[String], findings: &mut Vec<Finding>) {
    let lower = run.to_lowercase();
    let mut report = |what, at: usize, length: usize| {
        let text = run
            .get(at..(at + length).min(run.len()))
            .unwrap_or(run)
            .to_owned();
        findings.push(Finding { what, text });
    };
    for name in own {
        if let Some(at) = whole_word(&lower, &name.to_lowercase()) {
            report("a personal detail of this PC", at, name.len());
        }
    }
    for separator in ["\\users\\", "/users/", "\\\\users\\\\"] {
        if let Some(at) = lower.find(separator) {
            let name = &lower[at + separator.len()..];
            let end = name.find(['\\', '/', '"', ' ']).unwrap_or(name.len());
            // Placeholders in documentation are fine.
            if end > 0 && !name.starts_with(['<', '%', '$', '{']) && !name.starts_with("public") {
                report("a home folder", at, separator.len() + end);
            }
        }
    }
    if let Some((at, length)) = mail_address(run) {
        report("a mail address", at, length);
    }
    for (start, least) in SECRETS {
        // A key starts its own word. "mask-size" is not one.
        let own_word = |at: usize| !run[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
        if let Some(at) = run
            .match_indices(start)
            .map(|(at, _)| at)
            .find(|&at| own_word(at))
        {
            let rest = &run[at + start.len()..];
            let length = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || "_- ".contains(c)))
                .unwrap_or(rest.len());
            if length >= least && (start != "-----BEGIN " || rest.contains("PRIVATE KEY")) {
                report("a secret", at, start.len() + 6);
            }
        }
    }
}

fn whole_word(text: &str, word: &str) -> Option<usize> {
    text.match_indices(word).map(|(at, _)| at).find(|&at| {
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_ascii_alphanumeric());
        edge(text[..at].chars().next_back()) && edge(text[at + word.len()..].chars().next())
    })
}

/// Finds a mail address, except the kinds that are meant to be public.
fn mail_address(text: &str) -> Option<(usize, usize)> {
    text.match_indices('@').find_map(|(at, _)| {
        let part = |c: char| c.is_ascii_alphanumeric() || ".-_+".contains(c);
        let from = text[..at].rfind(|c| !part(c)).map_or(0, |i| i + 1);
        let rest = &text[at + 1..];
        let to = rest.find(|c| !part(c)).unwrap_or(rest.len());
        let (name, domain) = (&text[from..at], rest[..to].trim_end_matches('.'));
        let ending = domain.rsplit_once('.').map_or("", |d| d.1);
        let real =
            name.len() >= 2 && ending.len() >= 2 && ending.chars().all(|c| c.is_ascii_lowercase());
        let public = ["users.noreply.github.com", "example.com", "example.org"].contains(&domain)
            || ["fsf.org", "gnu.org"].contains(&domain);
        (real && !public).then_some((from, at - from + 1 + domain.len()))
    })
}

fn tracked_files() -> Vec<PathBuf> {
    let list = Command::new("git")
        .args(["ls-files", "--cached", "--others", "--exclude-standard"])
        .output();
    let Ok(output) = list else { return Vec::new() };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(PathBuf::from)
        .collect()
}

fn walk(path: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(path) else {
        return vec![path.to_owned()];
    };
    entries
        .flatten()
        .flat_map(|entry| walk(&entry.path()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Assembled at run time, so the audit does not flag its own source.
    fn join(parts: &[&str]) -> String {
        parts.concat()
    }

    fn found(text: &[u8], own: &[&str]) -> Vec<&'static str> {
        let own: Vec<String> = own.iter().map(|s| (*s).to_owned()).collect();
        scan(text, &own).into_iter().map(|f| f.what).collect()
    }

    #[test]
    fn finds_home_folders_in_both_encodings() {
        let path = join(&["C:\\Us", "ers\\someone\\project\\main.rs"]);
        assert_eq!(found(path.as_bytes(), &[]), ["a home folder"]);
        let wide: Vec<u8> = path.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(found(&wide, &[]), ["a home folder"]);
        let shifted: Vec<u8> = std::iter::once(7).chain(wide).collect();
        assert_eq!(found(&shifted, &[]), ["a home folder"]);
    }

    #[test]
    fn finds_personal_names_only_as_whole_words() {
        assert_eq!(
            found(b"built by marvin today", &["Marvin"]),
            ["a personal detail of this PC"]
        );
        assert!(found(b"marvinous", &["Marvin"]).is_empty());
    }

    #[test]
    fn finds_mail_addresses_but_not_public_ones() {
        let address = join(&["someone.else", "@", "mail.net"]);
        assert_eq!(found(address.as_bytes(), &[]), ["a mail address"]);
        assert!(
            found(
                join(&["1+dev", "@", "users.noreply.github.com"]).as_bytes(),
                &[]
            )
            .is_empty()
        );
        assert!(found(b"decorated name ?f@@YAXXZ and x @ y", &[]).is_empty());
    }

    #[test]
    fn finds_secrets() {
        let token = join(&["gh", "p_", "abcdefghijklmnopqrstuvwxyz0123456789"]);
        assert_eq!(found(token.as_bytes(), &[]), ["a secret"]);
        assert!(found(b"mask-sizeunknownpropertyvaluewithoutanyspacesinit", &[]).is_empty());
    }

    #[test]
    fn accepts_placeholders() {
        assert!(
            found(
                join(&["%USERPROFILE% and \\Us", "ers\\<name>\\"]).as_bytes(),
                &[]
            )
            .is_empty()
        );
    }
}
