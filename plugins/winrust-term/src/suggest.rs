//! Real-time predictive command & filesystem path suggestions with persistent history.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SugKind {
    History,
    Command,
    Dir,
    File,
}

impl SugKind {
    pub fn badge(self) -> &'static str {
        match self {
            SugKind::History => "HIST",
            SugKind::Command => "CMD",
            SugKind::Dir => "DIR",
            SugKind::File => "FILE",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub kind: SugKind,
    /// Full display label shown inside the floating popup.
    pub label: String,
    /// Exact suffix characters to send into ConPTY when accepted.
    pub suffix: String,
}

const BUILTINS: &[&str] = &[
    "dir",
    "ls",
    "cd ",
    "cls",
    "clear",
    "exit",
    "pwd",
    "cat ",
    "echo ",
    "mkdir ",
    "rmdir ",
    "copy ",
    "move ",
    "Get-ChildItem",
    "Get-Content",
    "Get-Process",
    "Get-Service",
    "Get-Location",
    "Get-Command",
    "Get-Help",
    "Set-Location",
    "New-Item",
    "Remove-Item",
    "Copy-Item",
    "Move-Item",
    "Select-String",
    "Select-Object",
    "Where-Object",
    "Sort-Object",
    "Format-Table -AutoSize",
    "Stop-Process -Name ",
    "Start-Process ",
    "Test-Path ",
    "cargo build",
    "cargo build --release",
    "cargo test",
    "cargo check",
    "cargo run",
    "git status",
    "git diff",
    "git log --oneline -n 15",
    "git add .",
    "git commit -m \"",
    "git pull",
    "git push",
    "git branch",
    "git checkout ",
    "python ",
    "node ",
    "npm run ",
    "ipconfig /all",
    "ping ",
    "netstat -ano",
    "winget search ",
    "whoami",
    "tasklist",
];

fn history_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("winrust-term").join("history.txt"))
}

pub struct Suggester {
    history: Vec<String>,
    last_input: String,
    last_cwd: String,
    pub items: Vec<Suggestion>,
}

impl Suggester {
    pub fn new() -> Self {
        let history = history_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|txt| {
                txt.lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .rev()
                    .take(1000)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            history,
            last_input: String::new(),
            last_cwd: String::new(),
            items: Vec::new(),
        }
    }

    pub fn record(&mut self, cmd: &str) {
        let trimmed = cmd.trim();
        if trimmed.len() < 2 {
            return;
        }
        self.history.retain(|h| h != trimmed);
        self.history.insert(0, trimmed.to_string());
        self.history.truncate(1000);
        if let Some(p) = history_path() {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            // Write oldest → newest so reloading reverses back nicely.
            let body: String = self.history.iter().rev().map(|s| format!("{s}\n")).collect();
            let _ = fs::write(p, body);
        }
        self.last_input.clear();
    }

    pub fn inline_ghost(&self) -> Option<&str> {
        self.items.first().map(|s| s.suffix.as_str()).filter(|s| !s.is_empty())
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.last_input.clear();
    }

    /// Updates suggestion list if `input` or `cwd` changed. Cheap when unchanged.
    pub fn update(&mut self, input: &str, cwd: Option<&str>) {
        let cwd_s = cwd.unwrap_or("");
        if input == self.last_input && cwd_s == self.last_cwd {
            return;
        }
        self.last_input = input.to_string();
        self.last_cwd = cwd_s.to_string();
        self.items.clear();

        let trimmed_start = input.trim_start();
        if trimmed_start.is_empty() {
            return;
        }
        let lower_in = trimmed_start.to_ascii_lowercase();
        let mut seen = Vec::<String>::new();

        // 1. Live filesystem path completion for the active trailing token (when it looks like a path).
        if let Some(base_cwd) = cwd.filter(|c| !c.is_empty()) {
            let path_sugs = complete_path_token(trimmed_start, base_cwd);
            for s in path_sugs {
                if !seen.iter().any(|x| x.eq_ignore_ascii_case(&s.label)) {
                    seen.push(s.label.clone());
                    self.items.push(s);
                }
                if self.items.len() >= 5 {
                    break;
                }
            }
        }

        // 2. Personal command history (prefix match, most recent first).
        for h in &self.history {
            if self.items.len() >= 6 {
                break;
            }
            if h.len() > trimmed_start.len() && h.to_ascii_lowercase().starts_with(&lower_in) {
                let suf = h[trimmed_start.len()..].to_string();
                if !suf.is_empty() && !seen.iter().any(|x| x.eq_ignore_ascii_case(h)) {
                    seen.push(h.clone());
                    self.items.push(Suggestion { kind: SugKind::History, label: h.clone(), suffix: suf });
                }
            }
        }

        // 3. Built-in PowerShell / CLI dictionary (prefix match).
        for &cmd in BUILTINS {
            if self.items.len() >= 6 {
                break;
            }
            if cmd.len() > trimmed_start.len() && cmd.to_ascii_lowercase().starts_with(&lower_in) {
                let suf = cmd[trimmed_start.len()..].to_string();
                if !suf.is_empty() && !seen.iter().any(|x| x.eq_ignore_ascii_case(cmd)) {
                    seen.push(cmd.to_string());
                    self.items.push(Suggestion { kind: SugKind::Command, label: cmd.to_string(), suffix: suf });
                }
            }
        }

        // 4. Lightweight fuzzy substring match on history if prefix found nothing.
        if self.items.is_empty() && lower_in.len() >= 2 {
            for h in &self.history {
                if self.items.len() >= 4 {
                    break;
                }
                if h.to_ascii_lowercase().contains(&lower_in) && h != trimmed_start {
                    self.items.push(Suggestion { kind: SugKind::History, label: h.clone(), suffix: String::new() });
                }
            }
        }
    }
}

fn complete_path_token(input: &str, cwd: &str) -> Vec<Suggestion> {
    // Grab the last whitespace-delimited token (or inside trailing quotes).
    let (tok, _quoted) = if let Some(qpos) = input.rfind('"') {
        let before = input[..qpos].matches('"').count();
        if before % 2 == 0 {
            (&input[qpos + 1..], true)
        } else {
            (input.rsplit_once(' ').map_or(input, |(_, r)| r), false)
        }
    } else {
        (input.rsplit_once(' ').map_or(input, |(_, r)| r), false)
    };

    if tok.is_empty() {
        return Vec::new();
    }
    let looks_like_path = tok.starts_with('.')
        || tok.contains('\\')
        || tok.contains('/')
        || (tok.len() >= 2 && tok.as_bytes()[1] == b':');
    let cmd_wants_path = {
        let first = input.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        matches!(first.as_str(), "cd" | "dir" | "ls" | "cat" | "type" | "set-location" | "get-childitem" | "get-content" | "mkdir" | "rm" | "del" | "remove-item")
            && input.contains(' ')
    };
    if !looks_like_path && !cmd_wants_path {
        return Vec::new();
    }

    let sep_pos = tok.rfind(['\\', '/']);
    let (dir_part, leaf_prefix) = match sep_pos {
        Some(pos) => (&tok[..=pos], &tok[pos + 1..]),
        None => ("", tok),
    };
    let search_dir: PathBuf = if dir_part.is_empty() {
        PathBuf::from(cwd)
    } else if Path::new(dir_part).is_absolute() {
        PathBuf::from(dir_part)
    } else {
        Path::new(cwd).join(dir_part)
    };
    let Ok(rd) = fs::read_dir(&search_dir) else {
        return Vec::new();
    };
    let lp_low = leaf_prefix.to_ascii_lowercase();
    let mut out = Vec::new();
    for ent in rd.flatten() {
        let fname = ent.file_name().to_string_lossy().to_string();
        if !lp_low.is_empty() && !fname.to_ascii_lowercase().starts_with(&lp_low) {
            continue;
        }
        if fname.eq_ignore_ascii_case(leaf_prefix) {
            continue;
        }
        let is_dir = ent.file_type().is_ok_and(|t| t.is_dir());
        let suffix = if fname.len() > leaf_prefix.len() {
            let mut s = fname[leaf_prefix.len()..].to_string();
            if is_dir {
                s.push('\\');
            }
            s
        } else {
            continue;
        };
        let label = format!("{dir_part}{fname}{}", if is_dir { "\\" } else { "" });
        out.push(Suggestion {
            kind: if is_dir { SugKind::Dir } else { SugKind::File },
            label,
            suffix,
        });
        if out.len() >= 6 {
            break;
        }
    }
    out.sort_by(|a, b| a.label.cmp(&b.label));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_builtins_and_history() {
        let mut s = Suggester::new();
        s.history.clear();
        s.record("git status --short");
        s.update("git st", None);
        assert_eq!(s.inline_ghost(), Some("atus --short"));
        assert_eq!(s.items[0].kind, SugKind::History);
        s.update("Get-Ch", None);
        assert_eq!(s.inline_ghost(), Some("ildItem"));
        assert_eq!(s.items[0].kind, SugKind::Command);
    }

    #[test]
    fn suggests_real_directories_from_cwd() {
        let mut s = Suggester::new();
        s.history.clear();
        s.update("cd Us", Some(r"C:\"));
        assert!(s.items.iter().any(|i| i.kind == SugKind::Dir && i.label.eq_ignore_ascii_case("Users\\")));
    }
}
