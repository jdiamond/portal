/// Query zoxide's frecency database for directory scores.
///
/// Shells out to `zoxide query -l -s` at startup. If zoxide isn't
/// installed or the command fails, returns an empty map — frecency
/// sort degrades gracefully to alphabetical.
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;

/// Run `zoxide query -l -s` and return a map from absolute path to score.
///
/// Output format:
/// ```text
///   156.0 /Users/jdiamond/code
///    90.0 /Users/jdiamond/dotfiles
/// ```
///
/// Lines that fail to parse are silently skipped.
pub fn query_scores() -> HashMap<PathBuf, f64> {
    let output = match Command::new("zoxide").args(["query", "-l", "-s"]).output() {
        Ok(output) if output.status.success() => output.stdout,
        _ => return HashMap::new(),
    };

    let mut scores = HashMap::new();
    for line in String::from_utf8_lossy(&output).lines() {
        let trimmed = line.trim_start();
        if let Some((score_str, path_str)) = trimmed.split_once(char::is_whitespace)
            && let Ok(score) = score_str.parse::<f64>()
        {
            scores.insert(PathBuf::from(path_str.trim()), score);
        }
    }
    scores
}
