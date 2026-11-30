//! Running-state detection: derives the program a command line starts and matches it
//! against `/proc/*/cmdline` (one scan per refresh, no extra subprocess).

use std::collections::HashSet;
use std::fs;
use std::path::Path;

const SHELLS: [&str; 4] = ["sh", "bash", "dash", "zsh"];
const INTERPRETERS: [&str; 5] = ["perl", "node", "ruby", "lua", "gjs"];
const BACKGROUND_SUFFIX: char = '&';

/// Shell-like word split: whitespace separated, single and double quotes group words.
pub fn split_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut in_word = false;
    for c in line.chars() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), c) => current.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                in_word = true;
            }
            (None, c) if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut current));
                    in_word = false;
                }
            }
            (None, c) => {
                current.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(current);
    }
    words
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn is_interpreter(program: &str) -> bool {
    program.starts_with("python") || INTERPRETERS.contains(&program)
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// Last command of a `sh -c` script (`sleep 5; exec foo -d` -> `foo -d`).
fn last_shell_command(script: &str) -> &str {
    let last = script.rsplit([';', '\n']).map(str::trim).find(|part| !part.is_empty()).unwrap_or("");
    last.rsplit("&&").next().unwrap_or(last).trim().trim_start_matches("exec ").trim()
}

/// Name of the program a command line keeps running: skips `env` and `VAR=value`,
/// follows `sh -c` scripts and names the script for interpreters (`python3 rotor.py` -> `rotor.py`).
pub fn program_name(command: &str) -> Option<String> {
    let words = split_words(command.trim_end().trim_end_matches(BACKGROUND_SUFFIX));
    let mut rest = words.iter().map(String::as_str).skip_while(|word| *word == "env" || is_assignment(word));
    let program = basename(rest.next()?);
    if SHELLS.contains(&program) {
        let mut args = rest.skip_while(|arg| *arg != "-c");
        return args.nth(1).and_then(|script| program_name(last_shell_command(script)));
    }
    if is_interpreter(program) {
        return rest.find(|arg| !arg.starts_with('-')).map(|script| basename(script).to_owned());
    }
    Some(program.to_owned())
}

/// Names a process is known by: its executable, plus the script for interpreters.
fn process_names(argv: &[&str]) -> impl Iterator<Item = String> {
    let program = argv.first().map(|arg0| basename(arg0)).unwrap_or_default();
    let script = is_interpreter(program).then(|| argv[1..].iter().find(|arg| !arg.starts_with('-'))).flatten();
    std::iter::once(program.to_owned()).chain(script.map(|script| basename(script).to_owned()))
}

/// Program names of every process visible in `/proc`.
pub fn running_programs() -> HashSet<String> {
    let Ok(entries) = fs::read_dir("/proc") else { return HashSet::new() };
    entries
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(|name| name.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|entry| fs::read(Path::new(&entry.path()).join("cmdline")).ok())
        .flat_map(|raw| {
            let text = String::from_utf8_lossy(&raw).into_owned();
            let argv: Vec<&str> = text.split('\0').filter(|arg| !arg.is_empty()).collect();
            process_names(&argv).collect::<Vec<_>>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_group_words() {
        assert_eq!(split_words(r#"sh -c 'sleep 5; exec foo -d'"#), ["sh", "-c", "sleep 5; exec foo -d"]);
    }

    #[test]
    fn program_skips_env_and_background() {
        assert_eq!(program_name("env GUAKE_ENABLE_WAYLAND=1 guake &").as_deref(), Some("guake"));
        assert_eq!(program_name("/home/u/.local/bin/topbar &").as_deref(), Some("topbar"));
    }

    #[test]
    fn program_names_interpreted_script() {
        assert_eq!(program_name("python3 /x/rotor.py -bg /pics/").as_deref(), Some("rotor.py"));
    }

    #[test]
    fn program_follows_shell_script() {
        assert_eq!(program_name("sh -c 'sleep 5; exec keyd-application-mapper -d'").as_deref(), Some("keyd-application-mapper"));
    }

    #[test]
    fn interpreter_process_is_known_by_script() {
        let names: Vec<_> = process_names(&["/usr/bin/python3", "-u", "/usr/bin/guake"]).collect();
        assert_eq!(names, ["python3", "guake"]);
    }
}
