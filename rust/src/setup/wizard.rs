//! The same selection and confirmation rules drive the key and line interfaces.
use super::host::{Client, Mode, State, Target, absolute};
use anyhow::{Result, ensure};
use console::{Key, Term};
use std::{
    env,
    io::{self, Write},
    path::PathBuf,
};

pub(super) trait Terminal {
    fn draw(&mut self, text: &str) -> io::Result<()>;
    fn key(&mut self) -> io::Result<Key>;
    fn line(&mut self) -> io::Result<String>;
    fn plain(&self) -> bool;
}

pub(super) struct Screen {
    term: Term,
    plain: bool,
    lines: usize,
}
impl Screen {
    pub fn new(plain: bool, row_count: usize) -> Self {
        let term = Term::stdout();
        let (height, width) = term.size();
        let plain = plain
            || env::var_os("TERM").is_some_and(|s| s == "dumb")
            || width < 64
            || usize::from(height) < (row_count + 7).max(14);
        Self {
            term,
            plain,
            lines: 0,
        }
    }
    pub fn finish(&mut self) {
        self.lines = 0;
    }
}
impl Terminal for Screen {
    fn key(&mut self) -> io::Result<Key> {
        self.term.read_key_raw()
    }
    fn line(&mut self) -> io::Result<String> {
        self.finish();
        print!("> ");
        io::stdout().flush()?;
        let mut line = String::new();
        if io::stdin().read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(line.trim().to_owned())
    }
    fn draw(&mut self, text: &str) -> io::Result<()> {
        if !self.plain && self.lines > 0 {
            self.term.clear_last_lines(self.lines)?;
        }
        let (height, width) = self.term.size();
        let used = text
            .lines()
            .map(|s| {
                console::measure_text_width(s)
                    .max(1)
                    .div_ceil(usize::from(width).max(1))
            })
            .sum::<usize>();
        self.lines = if used < usize::from(height) { used } else { 0 };
        self.term.write_line(text)
    }
    fn plain(&self) -> bool {
        self.plain
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Nav {
    Next,
    Back,
    Cancel,
}

fn numbers(s: &str, n: usize, multi: bool) -> Option<Vec<usize>> {
    let mut choices: Vec<usize> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<usize>().ok()?.checked_sub(1).filter(|v| *v < n))
        .collect::<Option<_>>()?;
    choices.sort_unstable();
    choices.dedup();
    if choices.is_empty() || (!multi && choices.len() != 1) {
        None
    } else {
        Some(choices)
    }
}
fn pick(
    term: &mut impl Terminal,
    title: &str,
    rows: &[String],
    selected: &mut Vec<usize>,
    multi: bool,
) -> io::Result<Nav> {
    if rows.is_empty() {
        return Ok(Nav::Cancel);
    }
    let mut cursor = if multi {
        0
    } else {
        selected
            .first()
            .copied()
            .unwrap_or_default()
            .min(rows.len() - 1)
    };
    let mut warning = "";
    loop {
        let mut view = format!("\n HexMem  /  {title}\n\n");
        for (index, label) in rows.iter().enumerate() {
            let marker = if term.plain() {
                format!("{:>2}.", index + 1)
            } else if index == cursor {
                "  ›".into()
            } else {
                "   ".into()
            };
            let flag = if multi && selected.contains(&index) {
                "[x] "
            } else if multi {
                "[ ] "
            } else {
                ""
            };
            view.push_str(&format!("{marker} {flag}{label}\n"));
        }
        view.push('\n');
        view.push_str(warning);
        view.push_str(if term.plain() {
            if multi {
                " Numbers separated by commas · b back · q cancel"
            } else {
                " Enter a number · b back · q cancel"
            }
        } else if multi {
            " ↑↓ Move   Space Select   Enter Continue   b Back   Esc Cancel"
        } else {
            " ↑↓ Move   Enter Choose   b Back   Esc Cancel"
        });
        term.draw(&view)?;
        if term.plain() {
            let s = term.line()?;
            match s.as_str() {
                "q" | "Q" | "" => return Ok(Nav::Cancel),
                "b" | "B" => return Ok(Nav::Back),
                _ => {}
            }
            if let Some(indices) = numbers(&s, rows.len(), multi) {
                *selected = indices;
                return Ok(Nav::Next);
            }
            warning = " Invalid selection.\n";
            continue;
        }
        match term.key()? {
            Key::ArrowUp | Key::Char('k') => cursor = (cursor + rows.len() - 1) % rows.len(),
            Key::ArrowDown | Key::Char('j') => cursor = (cursor + 1) % rows.len(),
            Key::Char(' ') if multi => {
                if selected.contains(&cursor) {
                    selected.retain(|&i| i != cursor)
                } else {
                    selected.push(cursor)
                }
                warning = "";
            }
            Key::Enter if multi && selected.is_empty() => {
                warning = " Select at least one row with Space.\n"
            }
            Key::Enter => {
                if !multi {
                    *selected = vec![cursor]
                };
                selected.sort_unstable();
                return Ok(Nav::Next);
            }
            Key::Char('b' | 'B') | Key::ArrowLeft | Key::Backspace => return Ok(Nav::Back),
            Key::Char('q' | 'Q' | '\u{4}') | Key::CtrlC | Key::Escape => return Ok(Nav::Cancel),
            _ => {}
        }
    }
}

fn answer(term: &mut impl Terminal) -> io::Result<String> {
    let c = if term.plain() {
        term.line()?.to_ascii_lowercase()
    } else {
        match term.key()? {
            Key::Char(c) => c.to_ascii_lowercase().to_string(),
            Key::Backspace | Key::ArrowLeft => "b".into(),
            _ => String::new(),
        }
    };
    Ok(c)
}
pub(super) fn review(term: &mut impl Terminal, summary: &str, details: &str) -> io::Result<Nav> {
    let mut expanded = false;
    loop {
        let files = if expanded { details } else { "" };
        let toggle = if expanded {
            "Hide files"
        } else {
            "Show file changes"
        };
        term.draw(&format!(
            "{summary}{files}\n  a Apply   d {toggle}   b Back   Esc Cancel"
        ))?;
        let c = answer(term)?;
        if matches!(c.as_str(), "d" | "details") {
            expanded = !expanded;
            continue;
        }
        return Ok(decide(&c));
    }
}
pub(super) fn confirm(term: &mut impl Terminal) -> io::Result<Nav> {
    Ok(decide(&answer(term)?))
}
fn decide(c: &str) -> Nav {
    match c {
        "apply" | "a" => Nav::Next,
        "back" | "b" => Nav::Back,
        _ => Nav::Cancel,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operation {
    Install(Mode),
    Keep,
    Check,
    Repair,
    Disconnect,
    Finish,
}
#[derive(Clone, Debug)]
pub(super) struct Choice {
    pub target: Target,
    pub operation: Operation,
}
#[derive(Default)]
pub(super) struct Choices {
    selected: Vec<usize>,
    modes: Vec<Mode>,
}

pub(super) fn choose(
    rows: &mut [Target],
    state: &mut Choices,
    term: &mut impl Terminal,
    uninstall: bool,
) -> Result<Option<Vec<Choice>>> {
    if state.modes.is_empty() {
        state.modes = rows.iter().map(|row| row.modes()[0]).collect();
    }
    'targets: loop {
        let labels: Vec<_> = rows
            .iter()
            .map(|r| {
                let label = r.label();
                if rows.iter().filter(|other| other.label() == label).count() > 1 {
                    format!("{label} · {} · {}", r.home.display(), r.state.label())
                } else {
                    let status = if r.client == Client::Manual && r.state == State::Available {
                        "manual import · read only"
                    } else {
                        r.state.label()
                    };
                    format!("{label:<28} {status}")
                }
            })
            .collect();
        let title = if uninstall {
            "Disconnect which agents?  ·  Memory is kept"
        } else {
            "1 / 3   Where should HexMem work?"
        };
        if pick(term, title, &labels, &mut state.selected, true)? != Nav::Next {
            return Ok(None);
        }
        if state.selected.len() > 1
            && state
                .selected
                .iter()
                .any(|&i| rows[i].client == Client::Cli)
        {
            state.selected.retain(|&i| rows[i].client != Client::Cli);
        }
        let group: Vec<_> = state
            .selected
            .iter()
            .copied()
            .filter(|&i| {
                rows[i].client != Client::Cli
                    && matches!(
                        rows[i].state,
                        State::Detected | State::Available | State::Missing
                    )
            })
            .collect();
        let mut common = None;
        if group.len() > 1 && !uninstall {
            let first = group[0];
            let mut modes = rows[first].modes();
            modes.retain(|mode| group.iter().all(|&i| rows[i].modes().contains(mode)));
            let mut options: Vec<String> = modes.iter().map(|m| m.label().into()).collect();
            options.push("Choose separately for each agent".into());
            let mut idx = vec![
                modes
                    .iter()
                    .position(|m| group.iter().all(|&i| state.modes[i] == *m))
                    .unwrap_or(options.len() - 1),
            ];
            let title = format!(
                "2 / 3   {} new connections · separate private memories\n Records are local plaintext. Retrieved text may reach your model provider.\n Automatic saves cover confirmed non-sensitive decisions only, never chats.",
                group.len()
            );
            match pick(term, &title, &options, &mut idx, false)? {
                Nav::Cancel => return Ok(None),
                Nav::Back => continue 'targets,
                Nav::Next => common = modes.get(idx[0]).copied(),
            }
        }
        let mut result = Vec::new();
        for &i in &state.selected {
            let target = &mut rows[i];
            if target.state == State::Missing {
                term.draw(" Enter the absolute directory containing this client's configuration, or b to go back.")?;
                let s = term.line()?;
                if s == "b" {
                    continue 'targets;
                }
                if s.is_empty() {
                    return Ok(None);
                }
                let path = PathBuf::from(s);
                ensure!(
                    absolute(&path) && path.is_dir(),
                    "expected an existing absolute configuration directory"
                );
                target.home = path;
                target.state = State::Detected;
            }
            let operation = if uninstall {
                Operation::Disconnect
            } else if target.client == Client::Cli {
                Operation::Install(Mode::ReadOnly)
            } else if matches!(
                target.state,
                State::Existing | State::Managed | State::Conflict
            ) {
                let mut ops = vec![
                    ("Keep unchanged", Operation::Keep),
                    ("Check connection", Operation::Check),
                ];
                if target.state == State::Managed {
                    if target.modes().len() > 1 {
                        ops.push(("Change what gets saved", Operation::Install(Mode::ReadOnly)));
                    }
                    ops.extend([
                        ("Finish setup", Operation::Finish),
                        ("Repair or update", Operation::Repair),
                        ("Disconnect · keep memory", Operation::Disconnect),
                    ])
                }
                let mut idx = vec![0];
                match pick(
                    term,
                    &target.label(),
                    &ops.iter().map(|x| x.0.into()).collect::<Vec<_>>(),
                    &mut idx,
                    false,
                )? {
                    Nav::Back => continue 'targets,
                    Nav::Cancel => return Ok(None),
                    Nav::Next => ops[idx[0]].1,
                }
            } else {
                Operation::Install(state.modes[i])
            };
            let operation = if matches!(operation, Operation::Install(_))
                && target.client != Client::Cli
            {
                if let Some(mode) = common.filter(|_| group.contains(&i)) {
                    state.modes[i] = mode;
                    result.push(Choice {
                        target: target.clone(),
                        operation: Operation::Install(mode),
                    });
                    continue;
                }
                let modes = target.modes();
                let mut idx = vec![modes.iter().position(|m| *m == state.modes[i]).unwrap_or(0)];
                let title = format!(
                    "2 / 3   {} · private memory\n Choose what the agent may save. Local records are plaintext.\n Retrieved passages may reach the agent's model provider.\n Automatic: only confirmed, non-sensitive decisions. Never transcripts.",
                    target.label()
                );
                let options = modes.iter().map(|m| m.label().into()).collect::<Vec<_>>();
                match pick(term, &title, &options, &mut idx, false)? {
                    Nav::Back => continue 'targets,
                    Nav::Cancel => return Ok(None),
                    Nav::Next => {
                        state.modes[i] = modes[idx[0]];
                        Operation::Install(modes[idx[0]])
                    }
                }
            } else {
                operation
            };
            result.push(Choice {
                target: target.clone(),
                operation,
            });
        }
        return Ok(Some(result));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    #[derive(Default)]
    struct Keys {
        keys: VecDeque<Key>,
        frames: Vec<String>,
    }
    impl Terminal for Keys {
        fn draw(&mut self, s: &str) -> io::Result<()> {
            self.frames.push(s.into());
            Ok(())
        }
        fn key(&mut self) -> io::Result<Key> {
            self.keys
                .pop_front()
                .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
        }
        fn line(&mut self) -> io::Result<String> {
            Err(io::ErrorKind::UnexpectedEof.into())
        }
        fn plain(&self) -> bool {
            false
        }
    }
    #[test]
    fn only_explicit_targets() {
        use Key::*;
        let rows = vec![
            "Hermes / first".to_string(),
            "Hermes / second".to_string(),
            "CLI only".to_string(),
        ];
        let mut t = Keys {
            keys: [
                Char(' '),
                ArrowDown,
                Char(' '),
                Enter,
                Char('b'),
                ArrowDown,
                Char(' '),
                Enter,
            ]
            .into(),
            ..Default::default()
        };
        let mut selected = vec![];
        assert_eq!(
            pick(&mut t, "Targets", &rows, &mut selected, true).unwrap(),
            Nav::Next
        );
        assert_eq!(selected, vec![0, 1]);
        assert_eq!(
            pick(&mut t, "Mode", &["Read only".into()], &mut vec![0], false).unwrap(),
            Nav::Back
        );
        assert_eq!(
            pick(&mut t, "Targets", &rows, &mut selected, true).unwrap(),
            Nav::Next
        );
        assert_eq!(selected, vec![0]);
        assert!(t.frames.iter().any(|s| s.contains("[x] Hermes / second")));
        for key in [Enter, CtrlC, Escape, Char('q')] {
            t.keys.push_back(key);
            assert_eq!(confirm(&mut t).unwrap(), Nav::Cancel);
        }
        assert!(confirm(&mut t).is_err());
        t.keys.push_back(Char('a'));
        assert_eq!(confirm(&mut t).unwrap(), Nav::Next);
        assert_eq!(numbers("2, 1 2", 3, true), Some(vec![0, 1]));
        for bad in ["0", "-1", "1,4", "yes", "", "1 3"] {
            assert!(numbers(bad, 3, false).is_none());
        }
    }
}
