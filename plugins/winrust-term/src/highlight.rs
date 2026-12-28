//! Real-time syntax highlighting, prompt CWD extraction, and clean tab title formatting.

use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TokenKind {
    Plain,
    Command,
    Flag,
    String,
    Path,
    Operator,
    Variable,
    Number,
}

/// Finds the starting column of the user's editable input after a prompt (`> `, `$ `, `❯ `).
pub fn prompt_end_col(line: &str) -> Option<usize> {
    let chars: Vec<char> = line.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if i >= 120 {
            break;
        }
        if matches!(ch, '>' | '$' | '❯') && chars.get(i + 1) == Some(&' ') {
            return Some(i + 2);
        }
    }
    None
}

/// Extracts the active working directory from prompts like `PS C:\Users\Name> cmd` or `C:\Users> cmd`.
pub fn prompt_cwd(line: &str) -> Option<String> {
    let end = prompt_end_col(line)?;
    let prefix: String = line.chars().take(end.saturating_sub(2)).collect();
    let p = prefix.trim();
    let stripped = p.strip_prefix("PS ").unwrap_or(p).trim();
    if stripped.len() >= 2 && stripped.as_bytes().get(1) == Some(&b':') {
        Some(stripped.to_string())
    } else {
        None
    }
}

/// Converts raw shell titles like `C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe`
/// into clean human-readable tab labels (`PowerShell`, `PowerShell 7`, `CMD`, or current folder).
pub fn format_tab_title(raw: &str, cwd: Option<&str>) -> String {
    let r = raw.trim();
    let low = r.to_ascii_lowercase();
    let shell_name = if low.ends_with("powershell.exe") || low == "winrust term" || r.is_empty() {
        "PowerShell"
    } else if low.ends_with("pwsh.exe") {
        "PowerShell 7"
    } else if low.ends_with("cmd.exe") {
        "CMD"
    } else if low.ends_with("bash.exe") {
        "Bash"
    } else if low.ends_with("wsl.exe") {
        "WSL"
    } else if r.contains('\\') || r.contains('/') {
        Path::new(r).file_name().and_then(|n| n.to_str()).unwrap_or(r)
    } else {
        r
    };
    if let Some(dir) = cwd {
        let trimmed = dir.trim_end_matches(['\\', '/']);
        let base = if trimmed.len() <= 2 && trimmed.ends_with(':') {
            trimmed.to_string()
        } else {
            Path::new(trimmed).file_name().and_then(|n| n.to_str()).unwrap_or(trimmed).to_string()
        };
        if !base.is_empty() {
            return format!("{base}  ·  {shell_name}");
        }
    }
    shell_name.to_string()
}

/// Computes a per-column [`TokenKind`] for the editable command portion of `line` (starting at `start`).
pub fn highlight_command(line: &str, start: usize) -> Vec<TokenKind> {
    let chars: Vec<char> = line.chars().collect();
    let mut kinds = vec![TokenKind::Plain; chars.len()];
    if start >= chars.len() {
        return kinds;
    }

    let mut i = start;
    let mut expect_cmd = true;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let q = ch;
            let s0 = i;
            i += 1;
            while i < chars.len() {
                let c = chars[i];
                i += 1;
                if c == q {
                    break;
                }
                if c == '`' && i < chars.len() {
                    i += 1;
                }
            }
            for k in &mut kinds[s0..i] {
                *k = TokenKind::String;
            }
            expect_cmd = false;
            continue;
        }
        if matches!(ch, '|' | ';' | '&' | '>' | '<') {
            let s0 = i;
            while i < chars.len() && matches!(chars[i], '|' | ';' | '&' | '>' | '<') {
                i += 1;
            }
            for k in &mut kinds[s0..i] {
                *k = TokenKind::Operator;
            }
            if chars[s0] != '>' && chars[s0] != '<' {
                expect_cmd = true;
            }
            continue;
        }
        let s0 = i;
        while i < chars.len() && !chars[i].is_whitespace() && !matches!(chars[i], '|' | ';' | '&' | '>' | '<' | '"' | '\'') {
            i += 1;
        }
        let word: String = chars[s0..i].iter().collect();
        let kind = if word.starts_with('$') {
            TokenKind::Variable
        } else if word.starts_with('-') && word.len() > 1 {
            TokenKind::Flag
        } else if word.chars().all(|c| c.is_ascii_digit() || c == '.') && word.chars().any(|c| c.is_ascii_digit()) {
            TokenKind::Number
        } else if word.contains('\\') || word.contains('/') || (word.len() >= 2 && word.as_bytes()[1] == b':') {
            TokenKind::Path
        } else if expect_cmd {
            TokenKind::Command
        } else {
            TokenKind::Plain
        };
        for k in &mut kinds[s0..i] {
            *k = kind;
        }
        expect_cmd = false;
    }
    kinds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_powershell_command_tokens() {
        let line = r#"PS C:\> Get-ChildItem -Path "D:\Games" -Recurse | Select-Object -First 10"#;
        let start = prompt_end_col(line).expect("prompt end");
        let h = highlight_command(line, start);
        assert_eq!(h[start], TokenKind::Command);
        assert_eq!(h[line.find("-Path").unwrap()], TokenKind::Flag);
        assert_eq!(h[line.find('"').unwrap()], TokenKind::String);
        assert_eq!(h[line.find('|').unwrap()], TokenKind::Operator);
        assert_eq!(h[line.find("Select-Object").unwrap()], TokenKind::Command);
        assert_eq!(h[line.find("10").unwrap()], TokenKind::Number);
    }

    #[test]
    fn extracts_cwd_and_formats_tab_titles() {
        assert_eq!(prompt_cwd(r"PS C:\Users\Steklish> dir").as_deref(), Some(r"C:\Users\Steklish"));
        assert_eq!(
            format_tab_title(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", Some(r"C:\Users")),
            "Users  ·  PowerShell"
        );
        assert_eq!(format_tab_title(r"C:\Program Files\PowerShell\7\pwsh.exe", None), "PowerShell 7");
    }
}
