//! Minimizing on Sway.
//!
//! Sway has nothing to minimize to, and ignores the request. Its scratchpad,
//! a hidden place for windows, is the closest thing.

use std::process::Command;

pub fn is_running() -> bool {
    std::env::var_os("SWAYSOCK").is_some()
}

/// Moves the player, but not the visualizer, to the scratchpad. Returns false if that didn't work.
pub fn hide_window() -> bool {
    let command = format!(
        "[pid={} app_id=\"^llamp$\"] move scratchpad",
        std::process::id()
    );
    Command::new("swaymsg")
        .args(["-q", &command])
        .status()
        .is_ok_and(|status| status.success())
}

/// The keys that bring a window back from the scratchpad, for example
/// `SUPER+MINUS`, or `None` if the configuration has no shortcut for it.
pub fn show_shortcut() -> Option<String> {
    let output = Command::new("swaymsg")
        .args(["-r", "-t", "get_config"])
        .output()
        .ok()?;
    let config = String::from_utf8_lossy(&output.stdout);
    // The answer leaves out included files, so look in those as well.
    find_shortcut(&config).or_else(|| {
        included_files(&config)
            .iter()
            .filter_map(|file| std::fs::read_to_string(file).ok())
            .find_map(|text| find_shortcut(&text))
    })
}

/// Sway's answer is JSON. Undoing its line breaks is all the parsing we need.
fn unescape(config: &str) -> String {
    // Cut off the start of the JSON, or it would stick to the first line.
    let text = config.split_once(r#""config": ""#);
    text.map_or(config, |(_, text)| text)
        .replace("\\n", "\n")
        .replace("\\t", " ")
        .replace("\\/", "/")
}

/// The files named by lines like `include /etc/sway/config`.
fn included_files(config: &str) -> Vec<String> {
    unescape(config)
        .lines()
        .filter_map(|line| line.split_once("include "))
        .map(|(_, file)| file.trim().to_owned())
        .collect()
}

/// Finds a line like `bindsym $mod+minus scratchpad show`.
fn find_shortcut(config: &str) -> Option<String> {
    let config = unescape(config);
    let keys: Vec<&str> = config
        .lines()
        .filter(|line| line.contains("scratchpad show"))
        .filter_map(|line| line.trim().strip_prefix("bindsym "))
        .filter_map(|rest| rest.split_whitespace().find(|word| !word.starts_with("--")))
        .collect();
    let names = keys.first()?.split('+').map(|key| match key {
        // A variable, set by a line like `set $mod Mod4`.
        key if key.starts_with('$') => {
            let mut lines = config.lines().map(str::split_whitespace);
            lines
                .find_map(|mut words| {
                    let is_it = words.next() == Some("set") && words.next() == Some(key);
                    is_it.then(|| words.next()).flatten()
                })
                .unwrap_or(&key[1..])
        }
        key => key,
    });
    let names = names.map(|key| match key {
        "Mod4" => "SUPER".to_owned(),
        "Mod1" => "ALT".to_owned(),
        key => key.to_uppercase(),
    });
    Some(names.collect::<Vec<_>>().join("+"))
}

#[cfg(test)]
mod tests {
    use super::{find_shortcut, included_files};

    #[test]
    fn finds_the_scratchpad_shortcut() {
        let raw = r#"{"config": "set $mod Mod4\n    bindsym $mod+Shift+minus move scratchpad\n    bindsym $mod+minus scratchpad show\n""#;
        assert_eq!(find_shortcut(raw).as_deref(), Some("SUPER+MINUS"));
        let alt = r##"{"config": "# hello\nbindsym --locked Mod1+x scratchpad show\n""##;
        assert_eq!(find_shortcut(alt).as_deref(), Some("ALT+X"));
        assert_eq!(find_shortcut("{}"), None);
        let answer = r#"{"config": "include \/etc\/sway\/config\noutput * bg x\n"}"#;
        assert_eq!(included_files(answer), ["/etc/sway/config"]);
    }
}
