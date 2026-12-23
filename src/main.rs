use anyhow::Result;
use clap::{Arg, ArgAction, Command};
use clap::parser::ValueSource;
use crossterm::{
    execute, queue,
    terminal::{Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
    cursor::{MoveTo, Hide, Show},
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::{
    io::{stdin, stdout, Read, Write, IsTerminal},
    path::Path,
    time::{Duration, Instant},
    process::{Command as ProcCommand, ExitStatus, Stdio},
    env,
    sync::mpsc,
};
use difference::Changeset;
use chrono::Local;
use regex::Regex;
use unicode_width::UnicodeWidthChar;

fn main() -> Result<()> {
    let matches = Command::new("rwatch")
        .version(env!("CARGO_PKG_VERSION"))
        // watch uses -v for --version; keep clap's -V working too.
        .disable_version_flag(true)
        .about("execute a program periodically, showing output fullscreen")
        .arg(Arg::new("differences")
            .short('d')
            .long("differences")
            .value_name("permanent")
            .num_args(0..=1)
            .require_equals(true)
            .help("Highlight changes between runs; with '=permanent', keep highlighting everything that has changed since the first run"))
        .arg(Arg::new("diff_style")
            .long("diff-style")
            .value_name("style")
            .value_parser(["highlight", "lines"])
            .default_value("highlight")
            .help("How -d shows changes: 'highlight' changed characters in reverse video (like watch), or mark added/removed 'lines' with +/- (implies -d)"))
        .arg(Arg::new("interval")
            .short('n').long("interval")
            .value_name("seconds")
            .help("Seconds between runs (0.1 to 31 days); default: $WATCH_INTERVAL, else 2"))
        .arg(Arg::new("precise")
            .short('p').long("precise")
            .action(ArgAction::SetTrue)
            .help("Start a run every interval, however long the command takes, instead of waiting the interval after each run ends"))
        .arg(Arg::new("no_title")
            .short('t').long("no-title")
            .action(ArgAction::SetTrue)
            .help("Turn off header"))
        .arg(Arg::new("beep")
            .short('b').long("beep")
            .action(ArgAction::SetTrue)
            .help("Beep if command exits non-zero"))
        .arg(Arg::new("errexit")
            .short('e').long("errexit")
            .action(ArgAction::SetTrue)
            .help("Freeze on error and exit after a key press, with the command's exit status"))
        .arg(Arg::new("chgexit")
            .short('g').long("chgexit")
            .action(ArgAction::SetTrue)
            .help("Exit when output changes from the previous run"))
        .arg(Arg::new("equexit")
            .short('q').long("equexit")
            .value_name("cycles")
            .value_parser(clap::value_parser!(u32).range(1..))
            .help("Exit when output does not change for the given number of cycles (1 or more)"))
        .arg(Arg::new("color")
            .short('c').long("color")
            .action(ArgAction::SetTrue)
            .overrides_with("no_color")
            .help("Interpret ANSI color sequences"))
        .arg(Arg::new("no_color")
            .short('C').long("no-color")
            .action(ArgAction::SetTrue)
            .overrides_with("color")
            .help("Don't interpret ANSI color sequences (the default); overrides an earlier -c"))
        .arg(Arg::new("exec")
            .short('x').long("exec")
            .action(ArgAction::SetTrue)
            .help("Run the command directly instead of through a shell; each argument is passed as-is"))
        .arg(Arg::new("no_wrap")
            .short('w').long("no-wrap")
            .action(ArgAction::SetTrue)
            .help("Turn off line wrapping; long lines are cut at the screen width"))
        .arg(Arg::new("follow")
            .short('f').long("follow")
            .action(ArgAction::SetTrue)
            .conflicts_with_all(["differences", "diff_style", "chgexit", "equexit"])
            .help("Scroll each run's output below the last, like tail -f, instead of redrawing the screen (can't be used with -d, -g or -q)"))
        .arg(Arg::new("no_rerun")
            .short('r').long("no-rerun")
            .action(ArgAction::SetTrue)
            .help("Don't run the command again when the terminal is resized; just redraw its last output"))
        .arg(Arg::new("shotsdir")
            .short('s').long("shotsdir")
            .value_name("dir")
            .help("Directory to save screenshots (taken with the s key) into; default: the current directory"))
        .arg(Arg::new("powershell")
            .long("powershell")
            .action(ArgAction::SetTrue)
            .help("Run the command using PowerShell on Windows (instead of cmd)"))
        .arg(Arg::new("version")
            .short('v').short_alias('V').long("version")
            .action(ArgAction::Version)
            .help("Print version"))
        .arg(Arg::new("command")
            .help("Command to watch")
            .required(true)
            .trailing_var_arg(true)
            .num_args(1..))
        .try_get_matches()
        .unwrap_or_else(|e| {
            // Like watch: --help and --version exit 0, usage errors exit 1.
            if e.use_stderr() {
                let _ = e.print();
                std::process::exit(1);
            }
            e.exit()
        });

    // Asking for a diff style also turns diffs on.
    let style_given = matches.value_source("diff_style") == Some(ValueSource::CommandLine);
    let diff_flag = matches.contains_id("differences") || style_given;
    let diff_lines = matches.get_one::<String>("diff_style").is_some_and(|s| s == "lines");
    let perm_flag = matches.get_one::<String>("differences").map(|v| v == "permanent").unwrap_or(false);
    // Like watch: WATCH_INTERVAL must be valid if set, and -n overrides it.
    let mut interval_secs = 2.0;
    if let Ok(env_val) = env::var("WATCH_INTERVAL") {
        interval_secs = parse_interval(&env_val)
            .ok_or_else(|| anyhow::anyhow!("could not parse interval from WATCH_INTERVAL: '{}'", env_val))?;
    }
    if let Some(ValueSource::CommandLine) = matches.value_source("interval") {
        let arg = matches.get_one::<String>("interval").unwrap();
        interval_secs = parse_interval(arg)
            .ok_or_else(|| anyhow::anyhow!("failed to parse interval: '{}'", arg))?;
    }
    let interval = Duration::from_secs_f64(interval_secs);
    let precise = matches.get_flag("precise");
    let no_title = matches.get_flag("no_title");
    let beep = matches.get_flag("beep");
    let errexit = matches.get_flag("errexit");
    let chgexit = matches.get_flag("chgexit");
    let equexit = matches.get_one::<u32>("equexit").copied();
    let color = matches.get_flag("color");
    let exec_flag = matches.get_flag("exec");
    let no_wrap = matches.get_flag("no_wrap");
    let no_rerun = matches.get_flag("no_rerun");
    let follow = matches.get_flag("follow");
    let shotsdir = matches.get_one::<String>("shotsdir").map(std::path::PathBuf::from);
    // Only used on Windows; the flag is still parsed on all platforms for consistent help text.
    #[cfg_attr(not(windows), allow(unused_variables))]
    let powershell_flag = matches.get_flag("powershell");

    let cmd_vec: Vec<&str> = matches.get_many::<String>("command").unwrap()
        .map(|s| s.as_str())
        .collect();
    let cmd_str = cmd_vec.join(" ");

    let cwd = env::current_dir()?;
    let hostname = gethostname::gethostname().to_string_lossy().into_owned();

    // Only use terminal-specific features (alternate screen, cursor hide, clear) when stdout
    // is connected to a real TTY. When piped or redirected, emit plain output instead.
    let is_tty = stdout().is_terminal();

    let entered_alt = is_tty && execute!(stdout(), EnterAlternateScreen, Hide).is_ok();
    // Space and q work only when someone is at a terminal to press them.
    let keys = is_tty && stdin().is_terminal();

    // Ctrl+C sends on this channel so the loop can clean up before exiting.
    let (ctrlc_tx, ctrlc_rx) = mpsc::channel::<()>();
    let _ = ctrlc::set_handler(move || { let _ = ctrlc_tx.send(()); });

    // Output of the previous run; None until the first run completes, so the
    // first run is never treated as "changed" (-g) or "unchanged" (-q).
    let mut prev: Option<String> = None;
    let mut base: Option<String> = None;
    // For -d=permanent highlighting: every (line, char) position that has changed so far.
    let mut changed_cells: Vec<Vec<bool>> = Vec::new();
    let mut equal_count = 0u32;
    let mut next = Instant::now();
    let ansi_regex = Regex::new(r"\x1b\[.*?[@-~]").unwrap();
    // Like watch, rwatch exits 0 however it stops, except with -e, where it
    // exits with the failing command's status.
    let mut exit_code = 0i32;
    // What's on screen, so -r can lay it out again after a resize.
    let mut last_title: Option<Header> = None;
    let mut last_body = String::new();
    let mut drawn_size: Option<(u16, u16)> = None;
    // -f: the output of every run so far, newest last (only the end is kept).
    let mut follow_buf = String::new();

    // IIFE so that `?` errors still reach the cleanup below.
    let loop_result: Result<()> = (|| {
        'watch: loop {
            next += interval;

            // Check for Ctrl+C that arrived before or during the previous sleep.
            match ctrlc_rx.try_recv() {
                Ok(()) | Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) => {}
            }

            let run_size = if is_tty { crossterm::terminal::size().ok() } else { None };
            let mut cmd = if exec_flag {
                // Pass the arguments straight through, so ones containing spaces
                // survive. A single argument (e.g. -x -- "ls -l") is still split
                // into words, as before.
                let split;
                let argv: Vec<&str> = if cmd_vec.len() == 1 {
                    split = shell_words::split(cmd_vec[0])?;
                    split.iter().map(|s| s.as_str()).collect()
                } else {
                    cmd_vec.clone()
                };
                let (prog, args) = argv.split_first()
                    .ok_or_else(|| anyhow::anyhow!("--exec: empty command"))?;
                let mut c = ProcCommand::new(prog);
                c.args(args);
                c
            } else {
                #[cfg(windows)]
                let c = if powershell_flag {
                    let mut c = ProcCommand::new("powershell.exe");
                    c.args(["-Command", &cmd_str]);
                    c
                } else {
                    // Pass the command line to cmd.exe verbatim. Rust's normal
                    // argument quoting escapes embedded quotes as \", which
                    // cmd.exe doesn't understand (breaking e.g. findstr "a b"),
                    // so wrap it in one pair of quotes ourselves: /S makes cmd
                    // strip exactly that outer pair and run the rest as-is.
                    let mut c = ProcCommand::new("cmd");
                    c.args(["/S", "/C"]).raw_arg(format!("\"{}\"", cmd_str));
                    c
                };
                #[cfg(not(windows))]
                let c = {
                    let mut c = ProcCommand::new("sh");
                    c.arg("-c").arg(&cmd_str);
                    c
                };
                c
            };

            // Like watch, tell the command the screen size, so programs that
            // fit their output to the terminal (e.g. ls) do so here too.
            if let Some((cols, rows)) = run_size {
                cmd.env("COLUMNS", cols.to_string()).env("LINES", rows.to_string());
            }
            let started = Instant::now();
            let (status_code, raw_output) = run_combined(cmd, &cwd)
                .map_err(|e| anyhow::Error::new(ExecError(e.to_string())))?;
            let took = started.elapsed();
            let failed = status_code != 0;

            if beep && failed {
                write!(stdout(), "\x07")?; stdout().flush()?;
            }

            let mut stdout_str = String::from_utf8_lossy(&raw_output).to_string();
            if !color {
                stdout_str = ansi_regex.replace_all(&stdout_str, "").to_string();
            }

            // By default long lines are left alone and the terminal wraps them.
            // With --no-wrap, cut them at the screen width (like watch -w). Only
            // meaningful on a TTY: piped output has no screen width to fit.
            if no_wrap && is_tty && !follow {
                if let Ok((cols, _)) = crossterm::terminal::size() {
                    stdout_str = stdout_str.lines()
                        .map(|l| truncate_visible(l, cols as usize))
                        .collect::<Vec<_>>().join("\n");
                }
            }

            let title = (!no_title).then(|| Header {
                every: format!("Every {:.1}s: ", interval_secs),
                command: cmd_str.clone(),
                host_time: format!("{}: {}", hostname, Local::now().format("%a %b %e %H:%M:%S %Y")),
                result: run_result(took, status_code),
            });
            let mut frame = String::new();

            if perm_flag && base.is_none() {
                base = Some(stdout_str.clone());
            }

            if diff_flag && !diff_lines {
                // Like watch: nothing is highlighted on the first run.
                match prev.as_deref() {
                    Some(old) => frame.push_str(&highlight_changes(
                        old, &stdout_str, perm_flag.then_some(&mut changed_cells))),
                    None => frame.push_str(&stdout_str),
                }
            } else if diff_flag {
                let base_str = base.as_deref().unwrap_or("");
                let ref_text = if perm_flag { base_str } else { prev.as_deref().unwrap_or("") };
                let changes = Changeset::new(ref_text, &stdout_str, "\n");
                for diff in changes.diffs {
                    match diff {
                        difference::Difference::Same(ref x) => for line in x.lines() { frame.push_str(&format!(" {}\n", line)); },
                        difference::Difference::Add(ref x) => for line in x.lines() { frame.push_str(&format!("+{}\n", line)); },
                        difference::Difference::Rem(ref x) => for line in x.lines() { frame.push_str(&format!("-{}\n", line)); },
                    }
                }
            } else if follow {
                // Each run continues where the last one's output ended, like watch -f.
                follow_buf.push_str(&stdout_str);
                trim_to_last_lines(&mut follow_buf, FOLLOW_KEEP_LINES);
                frame.push_str(&follow_buf);
            } else {
                frame.push_str(&stdout_str);
            }

            if follow && !is_tty {
                // Piped: the header once, then just each run's output.
                let mut out = if prev.is_none() { compose_frame(title.as_ref(), "", no_wrap, is_tty, follow) } else { String::new() };
                out.push_str(&stdout_str);
                show_frame(&out, is_tty)?;
            } else {
                show_frame(&compose_frame(title.as_ref(), &frame, no_wrap, is_tty, follow), is_tty)?;
            }
            last_title = title;
            last_body = frame;
            // The size when this run started: a resize since then, even during
            // the run, makes it out of date.
            drawn_size = run_size;

            if let Some(cycles) = equexit {
                if prev.as_deref() == Some(stdout_str.as_str()) {
                    equal_count += 1;
                    if equal_count >= cycles { break; }
                } else { equal_count = 0; }
            }
            if chgexit && prev.as_deref().is_some_and(|p| p != stdout_str) { break; }
            if errexit && failed {
                exit_code = status_code;
                // Freeze the last output and wait for a key, like watch -e.
                // Without a terminal there's no one to press a key: just exit.
                if is_tty && stdin().is_terminal() {
                    let mut out = stdout();
                    if let Ok((_, rows)) = crossterm::terminal::size() {
                        queue!(out, MoveTo(0, rows.saturating_sub(1)), Clear(ClearType::CurrentLine))?;
                    }
                    // Reverse video so the prompt stands out from the output.
                    write!(out, "\x1b[7mCommand exited with status {}. Press any key to exit.\x1b[0m", status_code)?;
                    out.flush()?;
                    wait_for_key()?;
                } else {
                    writeln!(stdout(), "\nCommand error: exited with status {}.", status_code)?;
                    stdout().flush()?;
                }
                break;
            }
            prev = Some(stdout_str);

            // Sleep for the interval; wake early if Ctrl+C arrives.
            let sleep_dur = if precise {
                next.saturating_duration_since(Instant::now())
            } else {
                interval
            };
            let deadline = Instant::now() + sleep_dur;
            let mut shot_taken = false;
            loop {
                match wait_until(deadline, &ctrlc_rx, keys, drawn_size)? {
                    Wake::Timeout => {}
                    // Space, or a resize (like watch, unless -r): run again now.
                    // With -p, the schedule restarts from here.
                    Wake::RunNow => next = Instant::now(),
                    Wake::Resized if !no_rerun => next = Instant::now(),
                    // -r: just lay the last output out again at the new size.
                    Wake::Resized => {
                        show_frame(&compose_frame(last_title.as_ref(), &last_body, no_wrap, is_tty, follow), is_tty)?;
                        drawn_size = crossterm::terminal::size().ok();
                        continue;
                    }
                    // Like watch, at most one screenshot per wait.
                    Wake::Screenshot if !shot_taken => {
                        shot_taken = true;
                        if let Ok((cols, rows)) = crossterm::terminal::size() {
                            let header_rows = if last_title.is_some() { 2 } else { 0 };
                            let body = screen_body(&last_body, header_rows, no_wrap, follow,
                                Some((cols as usize, rows as usize)));
                            let text = screenshot_text(&body, cols as usize, (rows as usize).saturating_sub(header_rows));
                            let dir = shotsdir.as_deref().unwrap_or(Path::new(""));
                            save_screenshot(dir, &text, Local::now())
                                .map_err(|e| anyhow::anyhow!("screenshot in '{}': {}", dir.display(), e))?;
                        }
                        continue;
                    }
                    Wake::Screenshot => continue,
                    Wake::Quit => break 'watch,
                }
                break;
            }
        }
        Ok(())
    })();

    // Always restore the terminal, even if the loop returned an error.
    if entered_alt {
        let _ = execute!(stdout(), LeaveAlternateScreen, Show);
    }

    // Whoever was reading our output (e.g. `rwatch ... | head`) has gone away:
    // that's a normal way to stop, not an error, so exit quietly.
    if let Err(e) = &loop_result {
        if e.downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
        {
            return Ok(());
        }
    }
    if let Err(e) = &loop_result {
        // Like watch: problems running the command (not its exit status) exit 2.
        if let Some(ExecError(msg)) = e.downcast_ref::<ExecError>() {
            eprintln!("rwatch: unable to run the command: {}", msg);
            std::process::exit(2);
        }
    }
    loop_result?;

    if exit_code != 0 {
        std::process::exit(exit_code);
    }
    Ok(())
}

/// A failure to run the command at all (e.g. creating the pipe), as opposed
/// to the command itself failing.
#[derive(Debug)]
struct ExecError(String);

impl std::fmt::Display for ExecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}

impl std::error::Error for ExecError {}

/// The exit status to report for the command, like a shell would: its exit
/// code, or 128 + the signal number if a signal killed it.
fn status_code(status: ExitStatus) -> i32 {
    if let Some(code) = status.code() { return code; }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() { return 128 + sig; }
    }
    1
}

/// Blocks until a key is pressed. Raw mode is on while waiting, so any key
/// counts (not just Enter), and resize, mouse and focus events are ignored.
/// Keys typed earlier, while rwatch was still refreshing, are discarded first.
fn wait_for_key() -> std::io::Result<()> {
    crossterm::terminal::enable_raw_mode()?;
    let result = (|| {
        while event::poll(Duration::ZERO)? {
            event::read()?;
        }
        loop {
            // Windows reports key releases too; only a press should count.
            if let Event::Key(k) = event::read()? {
                if k.kind != KeyEventKind::Release {
                    return Ok(());
                }
            }
        }
    })();
    // Always leave raw mode, even if reading failed.
    let _ = crossterm::terminal::disable_raw_mode();
    result
}

/// What ended the wait between runs.
#[derive(Debug, PartialEq)]
enum Wake {
    /// The interval passed.
    Timeout,
    /// Space was pressed: run the command again right away.
    RunNow,
    /// q or Ctrl+C: stop watching.
    Quit,
    /// The terminal was resized.
    Resized,
    /// s was pressed: save a screenshot.
    Screenshot,
}

/// The action for a key pressed between runs, like watch: Space runs the
/// command now, q quits, s saves a screenshot. Ctrl+C quits too, since raw
/// mode turns it into a key.
fn key_action(k: &KeyEvent) -> Option<Wake> {
    // Windows reports key releases too; only a press should count.
    if k.kind == KeyEventKind::Release { return None; }
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    match k.code {
        KeyCode::Char('c') | KeyCode::Char('C') if ctrl => Some(Wake::Quit),
        KeyCode::Char('q') | KeyCode::Char('Q') if !ctrl => Some(Wake::Quit),
        KeyCode::Char(' ') => Some(Wake::RunNow),
        KeyCode::Char('s') if !ctrl => Some(Wake::Screenshot),
        _ => None,
    }
}

/// Waits until `deadline` before the next run, ending early on Ctrl+C or, when
/// `keys` is set, on Space, q or a terminal resize. Raw mode is only on during
/// this wait, so Ctrl+C still interrupts a running command the usual way.
///
/// A resize is detected by comparing the terminal size with `drawn`, the size
/// the screen is laid out for, rather than from resize events: that also
/// catches resizes while the command ran (the Windows console only reports
/// them in raw mode), and ignores the event Windows sends at startup.
fn wait_until(deadline: Instant, ctrlc_rx: &mpsc::Receiver<()>, keys: bool, drawn: Option<(u16, u16)>) -> std::io::Result<Wake> {
    if !keys {
        let dur = deadline.saturating_duration_since(Instant::now());
        return Ok(match ctrlc_rx.recv_timeout(dur) {
            Err(mpsc::RecvTimeoutError::Timeout) => Wake::Timeout,
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => Wake::Quit,
        });
    }
    // Dragging a window edge changes the size many times: report a new size
    // only once it has held for a moment.
    const RESIZE_SETTLE: Duration = Duration::from_millis(100);
    let mut pending: Option<((u16, u16), Instant)> = None;
    crossterm::terminal::enable_raw_mode()?;
    let result: std::io::Result<Wake> = (|| loop {
        match ctrlc_rx.try_recv() {
            Ok(()) | Err(mpsc::TryRecvError::Disconnected) => return Ok(Wake::Quit),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if let (Some(drawn), Ok(size)) = (drawn, crossterm::terminal::size()) {
            match pending {
                _ if size == drawn => pending = None,
                Some((s, since)) if s == size => {
                    if since.elapsed() >= RESIZE_SETTLE { return Ok(Wake::Resized); }
                }
                _ => pending = Some((size, Instant::now())),
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() { return Ok(Wake::Timeout); }
        // Wake at least every 100 ms to notice a Ctrl+C signal.
        if event::poll(left.min(Duration::from_millis(100)))? {
            if let Event::Key(k) = event::read()? {
                if let Some(w) = key_action(&k) { return Ok(w); }
            }
        }
    })();
    // Always leave raw mode, even if reading failed.
    let _ = crossterm::terminal::disable_raw_mode();
    result
}

/// Runs `cmd` in `cwd` with its stdout and stderr sent to the same pipe, so
/// error messages show up interleaved with normal output in the order they were
/// written, like watch. Stdin is closed so the command can't block on input.
///
/// Returns the exit status (see `status_code`) and the output. If the program
/// can't be started (e.g. `-x` with a missing program), that counts as the
/// command failing with status 127 and the reason as its output, like watch.
fn run_combined(mut cmd: ProcCommand, cwd: &Path) -> std::io::Result<(i32, Vec<u8>)> {
    let (mut reader, writer) = std::io::pipe()?;
    let writer_err = writer.try_clone()?;
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(writer_err);
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            let msg = format!("{}: {}\n", cmd.get_program().to_string_lossy(), e);
            return Ok((127, msg.into_bytes()));
        }
    };
    // `cmd` still holds the write ends; drop them so reading stops at EOF
    // once the child (and anything it started) closes its copies.
    drop(cmd);
    let mut buf = Vec::new();
    reader.read_to_end(&mut buf)?;
    let status = child.wait()?;
    Ok((status_code(status), buf))
}

/// Splits a line into pieces: ANSI CSI escape sequences (which take no screen
/// space) and single characters. Yields `(piece, is_escape)`.
fn pieces(line: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut rest = line;
    std::iter::from_fn(move || {
        let c = rest.chars().next()?;
        let is_escape = rest.starts_with("\x1b[");
        let len = if is_escape {
            // ESC [ then parameter/intermediate bytes, then a final byte in '@'..='~'.
            rest[2..]
                .find(|ch: char| ('@'..='~').contains(&ch))
                .map_or(rest.len(), |i| 2 + i + 1)
        } else {
            c.len_utf8()
        };
        let (piece, tail) = rest.split_at(len);
        rest = tail;
        Some((piece, is_escape))
    })
}

/// Columns a character takes when it starts at column `col`: tabs advance to
/// the next multiple of 8, wide characters (e.g. CJK) take 2, and control or
/// zero-width characters take 0.
fn char_width(c: char, col: usize) -> usize {
    if c == '\t' { 8 - col % 8 } else { UnicodeWidthChar::width(c).unwrap_or(0) }
}

/// Number of screen columns `line` takes, ignoring ANSI escape sequences.
fn visible_width(line: &str) -> usize {
    pieces(line)
        .filter(|(_, esc)| !esc)
        .fold(0, |col, (p, _)| col + char_width(p.chars().next().unwrap(), col))
}

/// Cut `line` to at most `width` screen columns. ANSI CSI escape sequences
/// (e.g. colors kept by `--color`) are copied through without counting toward
/// the width, and a reset is appended if the line was cut mid-color.
fn truncate_visible(line: &str, width: usize) -> String {
    let mut out = String::with_capacity(line.len());
    let mut col = 0usize;
    let mut saw_escape = false;
    for (p, is_escape) in pieces(line) {
        if is_escape {
            saw_escape = true;
            out.push_str(p);
            continue;
        }
        let w = char_width(p.chars().next().unwrap(), col);
        if col + w > width {
            if saw_escape { out.push_str("\x1b[0m"); }
            return out;
        }
        out.push_str(p);
        col += w;
    }
    out
}

/// Reverse video on / off, which watch uses to mark changes.
const HL_ON: &str = "\x1b[7m";
const HL_OFF: &str = "\x1b[27m";

/// Highlights, in reverse video, each character of `new` that differs from the
/// character at the same line and position in `old`, like watch -d. Escape
/// sequences (kept by --color) don't count as positions and are copied through.
///
/// With `sticky` (-d=permanent), every position that has ever changed is
/// recorded there and stays highlighted, even if it later changes back.
fn highlight_changes(old: &str, new: &str, mut sticky: Option<&mut Vec<Vec<bool>>>) -> String {
    let old_lines: Vec<Vec<char>> = old.lines()
        .map(|l| pieces(l).filter(|(_, esc)| !esc).filter_map(|(p, _)| p.chars().next()).collect())
        .collect();
    let mut out = String::with_capacity(new.len() + 32);
    for (i, seg) in new.split_inclusive('\n').enumerate() {
        let (line, ending) = if let Some(l) = seg.strip_suffix("\r\n") {
            (l, "\r\n")
        } else if let Some(l) = seg.strip_suffix('\n') {
            (l, "\n")
        } else {
            (seg, "")
        };
        let old_line = old_lines.get(i).map_or(&[][..], |v| v.as_slice());
        let mut col = 0usize;
        let mut on = false;
        for (p, is_escape) in pieces(line) {
            if is_escape {
                out.push_str(p);
                // The command's own codes (e.g. a reset) may turn reverse off.
                if on { out.push_str(HL_ON); }
                continue;
            }
            let c = p.chars().next().unwrap();
            let mut hl = old_line.get(col) != Some(&c);
            if let Some(cells) = sticky.as_deref_mut() {
                if cells.len() <= i { cells.resize(i + 1, Vec::new()); }
                let row = &mut cells[i];
                if row.len() <= col { row.resize(col + 1, false); }
                row[col] |= hl;
                hl = row[col];
            }
            if hl != on {
                out.push_str(if hl { HL_ON } else { HL_OFF });
                on = hl;
            }
            out.push_str(p);
            col += 1;
        }
        if on { out.push_str(HL_OFF); }
        out.push_str(ending);
    }
    out
}

/// Parses an interval in seconds like watch: either '.' or ',' works as the
/// decimal point, and values are kept between 0.1 s and 31 days.
fn parse_interval(s: &str) -> Option<f64> {
    const MAX: f64 = 31.0 * 24.0 * 60.0 * 60.0;
    let v: f64 = s.trim().replace(',', ".").parse().ok()?;
    if v.is_nan() { return None; }
    Some(v.clamp(0.1, MAX))
}

/// The two header lines, like watch's:
///
/// ```text
/// Every 2.0s: make test                    host: Tue Dec 22 14:03:00 2026
///                                                          in 1.234s (0)
/// ```
struct Header {
    /// "Every 2.0s: "
    every: String,
    command: String,
    /// "host: date"
    host_time: String,
    /// "in 1.234s (0)": how long the run took, and its exit status.
    result: String,
}

/// The full screen: the two header lines (if any), then `body` as it fits
/// below them (see `screen_body`). On a terminal, the header is fitted to the
/// current width.
fn compose_frame(title: Option<&Header>, body: &str, no_wrap: bool, is_tty: bool, follow: bool) -> String {
    let size = if is_tty {
        crossterm::terminal::size().ok().map(|(c, r)| (c as usize, r as usize))
    } else {
        None
    };
    let cols = size.map(|(c, _)| c);
    let mut frame = String::new();
    if let Some(h) = title {
        frame.push_str(&title_line(&h.every, &h.command, &h.host_time, cols));
        frame.push('\n');
        frame.push_str(&right_align(&h.result, cols));
        frame.push('\n');
    }
    let header_rows = if title.is_some() { 2 } else { 0 };
    frame.push_str(&screen_body(body, header_rows, no_wrap, follow, size));
    frame
}

/// How many lines of output -f keeps; more than any screen shows.
const FOLLOW_KEEP_LINES: usize = 2000;

/// Drops lines from the start of `buf` so at most `keep` lines are left.
fn trim_to_last_lines(buf: &mut String, keep: usize) {
    let lines = buf.matches('\n').count();
    if lines > keep {
        if let Some((i, _)) = buf.match_indices('\n').nth(lines - keep - 1) {
            buf.drain(..=i);
        }
    }
}

/// `body` as it fits on a `size` = (cols, rows) screen below `header_rows`
/// header rows. With -w, long lines are cut at the edge. With -f, only the
/// last screenful is kept, so the newest output is at the bottom, like a
/// scrolling terminal. With no size (output piped), `body` is unchanged.
fn screen_body(body: &str, header_rows: usize, no_wrap: bool, follow: bool, size: Option<(usize, usize)>) -> String {
    let Some((cols, rows)) = size else { return body.to_string() };
    if follow {
        let all = screen_rows(body, cols, no_wrap);
        let keep = rows.saturating_sub(header_rows);
        return all[all.len().saturating_sub(keep)..].join("\n");
    }
    if !no_wrap {
        return body.to_string();
    }
    let mut out = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        let (text, ending) = match line.strip_suffix('\n') {
            Some(t) => (t.strip_suffix('\r').unwrap_or(t), "\n"),
            None => (line, ""),
        };
        out.push_str(&truncate_visible(text, cols));
        out.push_str(ending);
    }
    out
}

/// The screen rows `text` takes on a `cols`-wide screen: each line split where
/// the terminal would wrap it (or, with `no_wrap`, cut at the edge). Text after
/// the last newline is a row of its own, like the line a cursor waits on.
/// Colors set earlier in a line carry over to its continuation rows.
fn screen_rows(text: &str, cols: usize, no_wrap: bool) -> Vec<String> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if no_wrap {
            rows.push(truncate_visible(line, cols));
            continue;
        }
        let mut row = String::new();
        let mut col = 0usize;
        // Escape sequences in effect, to repeat at the start of each new row.
        let mut active = String::new();
        for (p, is_escape) in pieces(line) {
            if is_escape {
                row.push_str(p);
                if p == "\x1b[0m" || p == "\x1b[m" { active.clear(); } else { active.push_str(p); }
                continue;
            }
            let c = p.chars().next().unwrap();
            let mut w = char_width(c, col);
            if col + w > cols && col > 0 {
                rows.push(std::mem::take(&mut row));
                row.push_str(&active);
                col = 0;
                w = char_width(c, 0);
            }
            row.push_str(p);
            col += w;
        }
        rows.push(row);
    }
    rows
}

/// Shows `frame`: on a terminal, redrawn in place rather than blanking the
/// whole screen first, which causes a visible flash; otherwise printed.
fn show_frame(frame: &str, is_tty: bool) -> std::io::Result<()> {
    let mut out = stdout();
    if is_tty {
        match crossterm::terminal::size() {
            Ok((cols, rows)) if cols > 0 && rows > 0 => draw_frame(&mut out, frame, cols, rows)?,
            _ => {
                // Size unknown: best effort.
                queue!(out, MoveTo(0, 0))?;
                write!(out, "{}", frame)?;
                queue!(out, Clear(ClearType::FromCursorDown))?;
            }
        }
    } else {
        write!(out, "{}", frame)?;
    }
    out.flush()
}

/// The text of a screenshot, like watch's: the output area of a `cols` x
/// `rows` screen, one line per screen row (long lines split where the terminal
/// wraps them), without colors or highlighting.
fn screenshot_text(body: &str, cols: usize, rows: usize) -> String {
    let mut out = String::new();
    let mut used = 0;
    for (line, _) in fit_to_screen(body, cols.max(1), rows) {
        let mut row = String::new();
        let mut col = 0;
        for (p, is_escape) in pieces(&line) {
            if is_escape { continue; }
            let c = p.chars().next().unwrap();
            let w = char_width(c, col);
            if col + w > cols && col > 0 {
                out.push_str(row.trim_end());
                out.push('\n');
                used += 1;
                row.clear();
                col = 0;
            }
            if c == '\t' {
                row.push_str(&" ".repeat(char_width(c, col)));
            } else {
                row.push(c);
            }
            col += char_width(c, col);
        }
        if used >= rows { break; }
        out.push_str(row.trim_end());
        out.push('\n');
        used += 1;
    }
    out
}

/// Saves `text` as `watch_YYYYmmdd-HHMMSS` in `dir` (empty: the current
/// directory), like watch. Another screenshot in the same second gets a
/// `-000`, `-001`, ... suffix. Never overwrites an existing file.
fn save_screenshot(dir: &Path, text: &str, now: chrono::DateTime<Local>) -> std::io::Result<std::path::PathBuf> {
    let base = format!("watch_{}", now.format("%Y%m%d-%H%M%S"));
    let names = std::iter::once(base.clone()).chain((0..1000).map(|n| format!("{}-{:03}", base, n)));
    for name in names {
        let path = dir.join(&name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(text.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "too many screenshots this second"))
}

/// The first header line, laid out by watch's rules on a `cols`-wide screen:
/// `right` ("host: date") against the right edge, and `every` ("Every 2.0s: ")
/// then `command` on the left. The command is cut and ends in an ellipsis
/// if it doesn't fit with a space before `right`, and left out if not even
/// that fits; `every` is left out if it doesn't fit either. If `right`
/// doesn't fit, the line is empty. With no screen width (output piped),
/// the parts are just separated by spaces.
fn title_line(every: &str, command: &str, right: &str, cols: Option<usize>) -> String {
    let Some(cols) = cols else { return format!("{}{}    {}", every, command, right) };
    let rw = visible_width(right);
    if cols < rw { return String::new(); }
    let ew = visible_width(every);
    let mut left = String::new();
    if cols >= ew + rw {
        let avail = cols - ew - rw;
        left.push_str(every);
        if avail > visible_width(command) {
            left.push_str(command);
        } else if avail > 1 {
            // Leave room for the ellipsis and the space before `right`.
            left.push_str(&truncate_visible(command, avail - 2));
            left.push('\u{2026}');
        }
    }
    let pad = cols - visible_width(&left) - rw;
    format!("{}{}{}", left, " ".repeat(pad), right)
}

/// `s` against the right edge of a `cols`-wide screen, or nothing if it
/// doesn't fit, like watch's second header line. Unaligned when piped.
fn right_align(s: &str, cols: Option<usize>) -> String {
    let w = visible_width(s);
    match cols {
        None => s.to_string(),
        Some(cols) if cols >= w => format!("{}{}", " ".repeat(cols - w), s),
        Some(_) => String::new(),
    }
}

/// watch's summary of a run for the second header line: "in 1.234s (0)",
/// with "<0.001s" and ">1 day" at the extremes.
fn run_result(took: Duration, code: i32) -> String {
    if took > Duration::from_secs(24 * 60 * 60) {
        format!("in >1 day ({})", code)
    } else if took < Duration::from_millis(1) {
        format!("in <0.001s ({})", code)
    } else {
        format!("in {:.3}s ({})", took.as_secs_f64(), code)
    }
}

/// Lays out `frame` on a `cols` x `rows` screen. Returns the lines that fit,
/// each with the number of screen rows it takes once the terminal wraps it.
/// Lines past the bottom are dropped, and a line that only partly fits is cut
/// so the screen never scrolls.
fn fit_to_screen(frame: &str, cols: usize, rows: usize) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut used = 0usize;
    for line in frame.lines() {
        if used >= rows { break; }
        let w = visible_width(line);
        let h = if w == 0 { 1 } else { w.div_ceil(cols) };
        let left = rows - used;
        if h <= left {
            out.push((line.to_string(), h));
            used += h;
        } else {
            out.push((truncate_visible(line, left * cols), left));
            used = rows;
        }
    }
    out
}

/// Draws `frame` over the previous one without blanking the screen first.
/// Each row is cleared just before it is written, so a shorter line never
/// leaves the end of a longer old one behind. Clearing before writing (not
/// after) matters: erasing after a line that fills the full width would wipe
/// its last character on terminals that defer the wrap.
fn draw_frame<W: Write>(out: &mut W, frame: &str, cols: u16, rows: u16) -> std::io::Result<()> {
    let mut row: u16 = 0;
    for (line, h) in fit_to_screen(frame, cols as usize, rows as usize) {
        let h = h as u16;
        for r in row..row + h {
            queue!(out, MoveTo(0, r), Clear(ClearType::CurrentLine))?;
        }
        queue!(out, MoveTo(0, row))?;
        out.write_all(line.as_bytes())?;
        // Don't let an unterminated color bleed into the next line's clear.
        if line.contains('\x1b') { out.write_all(b"\x1b[0m")?; }
        row += h;
    }
    if row < rows {
        queue!(out, MoveTo(0, row), Clear(ClearType::FromCursorDown))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{fit_to_screen, parse_interval, right_align, run_result, screen_body, screen_rows, trim_to_last_lines, highlight_changes, key_action, save_screenshot, screenshot_text, title_line, truncate_visible, visible_width, Wake};
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use std::time::Duration;

    fn press(code: KeyCode, mods: KeyModifiers) -> KeyEvent { KeyEvent::new(code, mods) }

    #[test]
    fn keys_space_runs_now_q_quits() {
        assert_eq!(key_action(&press(KeyCode::Char(' '), KeyModifiers::NONE)), Some(Wake::RunNow));
        assert_eq!(key_action(&press(KeyCode::Char('q'), KeyModifiers::NONE)), Some(Wake::Quit));
        assert_eq!(key_action(&press(KeyCode::Char('Q'), KeyModifiers::SHIFT)), Some(Wake::Quit));
        assert_eq!(key_action(&press(KeyCode::Char('c'), KeyModifiers::CONTROL)), Some(Wake::Quit));
    }

    #[test]
    fn follow_keeps_the_last_screenful() {
        // 2 header rows on a 10x5 screen: room for 3 rows, the last being
        // where the next output continues.
        let body = "one\ntwo\nthree\nfour\n";
        assert_eq!(screen_body(body, 2, false, true, Some((10, 5))), "three\nfour\n");
        // Fewer lines than rows: all of them, from the top.
        assert_eq!(screen_body("one\n", 2, false, true, Some((10, 5))), "one\n");
    }

    #[test]
    fn follow_wraps_long_lines_into_rows() {
        assert_eq!(screen_rows("abcdefgh\nxy", 3, false), vec!["abc", "def", "gh", "xy"]);
        assert_eq!(screen_rows("abcdefgh\n", 3, true), vec!["abc", ""]);
        // A color set before the wrap continues on the next row.
        assert_eq!(screen_rows("\x1b[31mabcd", 2, false), vec!["\x1b[31mab", "\x1b[31mcd"]);
    }

    #[test]
    fn follow_buffer_keeps_last_lines() {
        let mut buf = String::from("1\n2\n3\n4\npartial");
        trim_to_last_lines(&mut buf, 2);
        assert_eq!(buf, "3\n4\npartial");
        let mut short = String::from("1\n2\n");
        trim_to_last_lines(&mut short, 5);
        assert_eq!(short, "1\n2\n");
    }

    #[test]
    fn interval_parsing_like_watch() {
        assert_eq!(parse_interval("1.5"), Some(1.5));
        assert_eq!(parse_interval("1,5"), Some(1.5));
        assert_eq!(parse_interval(" 2 "), Some(2.0));
        assert_eq!(parse_interval("0"), Some(0.1));
        assert_eq!(parse_interval("-3"), Some(0.1));
        assert_eq!(parse_interval("99999999"), Some(2678400.0));
        assert_eq!(parse_interval("inf"), Some(2678400.0));
        assert_eq!(parse_interval("NaN"), None);
        assert_eq!(parse_interval("abc"), None);
        assert_eq!(parse_interval(""), None);
    }

    #[test]
    fn keys_s_takes_screenshot() {
        assert_eq!(key_action(&press(KeyCode::Char('s'), KeyModifiers::NONE)), Some(Wake::Screenshot));
        assert_eq!(key_action(&press(KeyCode::Char('s'), KeyModifiers::CONTROL)), None);
    }

    #[test]
    fn screenshot_text_is_plain_screen_rows() {
        // Highlighting is dropped; a long line becomes one row per screen row.
        let body = "a\x1b[7mb\x1b[27mc\n0123456789AB\n";
        assert_eq!(screenshot_text(body, 10, 24), "abc\n0123456789\nAB\n");
    }

    #[test]
    fn screenshot_text_only_what_fits() {
        let body: String = (1..=10).map(|i| format!("line{}\n", i)).collect();
        assert_eq!(screenshot_text(&body, 80, 3), "line1\nline2\nline3\n");
    }

    #[test]
    fn screenshot_files_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("rwatch_shots_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let now = chrono::Local::now();
        let a = save_screenshot(&dir, "one\n", now).unwrap();
        let b = save_screenshot(&dir, "two\n", now).unwrap();
        let c = save_screenshot(&dir, "three\n", now).unwrap();
        let name = |p: &std::path::Path| p.file_name().unwrap().to_string_lossy().into_owned();
        let base = format!("watch_{}", now.format("%Y%m%d-%H%M%S"));
        assert_eq!(name(&a), base);
        assert_eq!(name(&b), format!("{}-000", base));
        assert_eq!(name(&c), format!("{}-001", base));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keys_others_ignored() {
        assert_eq!(key_action(&press(KeyCode::Char('x'), KeyModifiers::NONE)), None);
        assert_eq!(key_action(&press(KeyCode::Char('c'), KeyModifiers::NONE)), None);
        assert_eq!(key_action(&press(KeyCode::Char('q'), KeyModifiers::CONTROL)), None);
        assert_eq!(key_action(&press(KeyCode::Enter, KeyModifiers::NONE)), None);
        let mut release = press(KeyCode::Char('q'), KeyModifiers::NONE);
        release.kind = KeyEventKind::Release;
        assert_eq!(key_action(&release), None, "key releases must not count");
    }

    #[test]
    fn highlight_unchanged_output_has_no_codes() {
        assert_eq!(highlight_changes("abc\ndef\n", "abc\ndef\n", None), "abc\ndef\n");
    }

    #[test]
    fn highlight_marks_changed_chars_only() {
        assert_eq!(highlight_changes("12:00:05\n", "12:00:17\n", None),
            "12:00:\x1b[7m17\x1b[27m\n");
    }

    #[test]
    fn highlight_marks_new_lines_and_longer_lines() {
        assert_eq!(highlight_changes("ab\n", "abc\nx\n", None),
            "ab\x1b[7mc\x1b[27m\n\x1b[7mx\x1b[27m\n");
    }

    #[test]
    fn highlight_keeps_crlf() {
        assert_eq!(highlight_changes("a\r\n", "b\r\n", None), "\x1b[7mb\x1b[27m\r\n");
    }

    #[test]
    fn highlight_ignores_color_codes_when_comparing() {
        let old = "\x1b[31mred\x1b[0m";
        let new = "\x1b[31mrex\x1b[0m";
        assert_eq!(highlight_changes(old, new, None),
            "\x1b[31mre\x1b[7mx\x1b[0m\x1b[7m\x1b[27m");
    }

    #[test]
    fn permanent_highlight_sticks_after_change_reverts() {
        let mut cells = Vec::new();
        assert_eq!(highlight_changes("aaa", "aba", Some(&mut cells)), "a\x1b[7mb\x1b[27ma");
        // Back to the original text: watch -d=permanent keeps the mark.
        assert_eq!(highlight_changes("aba", "aaa", Some(&mut cells)), "a\x1b[7ma\x1b[27ma");
        // Without permanent, a revert is just another change; a steady run clears it.
        assert_eq!(highlight_changes("aaa", "aaa", None), "aaa");
    }

    const HT: &str = "host: Tue Dec 22 14:03:00 2026"; // 30 columns

    #[test]
    fn title_right_part_against_right_edge() {
        let t = title_line("Every 2.0s: ", "ls", HT, Some(60));
        assert_eq!(visible_width(&t), 60);
        assert!(t.starts_with("Every 2.0s: ls "));
        assert!(t.ends_with(HT));
    }

    #[test]
    fn title_long_command_ends_in_ellipsis() {
        let t = title_line("Every 2.0s: ", &"x".repeat(100), HT, Some(60));
        // 60 - 12 - 30 = 18 columns: 16 of the command, the ellipsis, a space.
        assert_eq!(t, format!("Every 2.0s: {}\u{2026} {}", "x".repeat(16), HT));
    }

    #[test]
    fn title_command_needs_a_space_before_right_part() {
        // Exactly as wide as the room left: no space, so it's cut instead.
        let t = title_line("Every 2.0s: ", "abcdef", HT, Some(12 + 6 + 30));
        assert_eq!(t, format!("Every 2.0s: abcd\u{2026} {}", HT));
        let t = title_line("Every 2.0s: ", "abcdef", HT, Some(12 + 7 + 30));
        assert_eq!(t, format!("Every 2.0s: abcdef {}", HT));
    }

    #[test]
    fn title_narrow_screens() {
        // Room for "Every" but not for any of the command.
        assert_eq!(title_line("Every 2.0s: ", "ls", HT, Some(43)), format!("Every 2.0s:  {}", HT));
        // No room for "Every": just the right part.
        assert_eq!(title_line("Every 2.0s: ", "ls", HT, Some(35)), format!("{}{}", " ".repeat(5), HT));
        // Not even the right part fits: nothing.
        assert_eq!(title_line("Every 2.0s: ", "ls", HT, Some(20)), "");
    }

    #[test]
    fn title_without_width_uses_spaces() {
        assert_eq!(title_line("Every 2.0s: ", "ls", "host: now", None), "Every 2.0s: ls    host: now");
    }

    #[test]
    fn second_header_line() {
        assert_eq!(run_result(Duration::from_millis(1234), 0), "in 1.234s (0)");
        assert_eq!(run_result(Duration::from_micros(10), 3), "in <0.001s (3)");
        assert_eq!(run_result(Duration::from_secs(90_000), 1), "in >1 day (1)");
        assert_eq!(right_align("in 1.234s (0)", Some(20)), "       in 1.234s (0)");
        assert_eq!(right_align("in 1.234s (0)", Some(5)), "");
        assert_eq!(right_align("in 1.234s (0)", None), "in 1.234s (0)");
    }

    #[test]
    fn short_line_unchanged() {
        assert_eq!(truncate_visible("hello", 10), "hello");
        assert_eq!(truncate_visible("hello", 5), "hello");
        assert_eq!(truncate_visible("", 5), "");
    }

    #[test]
    fn long_line_cut_at_width() {
        assert_eq!(truncate_visible("abcdefgh", 3), "abc");
        assert_eq!(truncate_visible("abc", 0), "");
    }

    #[test]
    fn multibyte_chars_counted_as_one() {
        assert_eq!(truncate_visible(&"é".repeat(10), 4), "éééé");
    }

    #[test]
    fn wide_chars_counted_as_two() {
        assert_eq!(visible_width("日本語"), 6);
        assert_eq!(truncate_visible("日本語", 4), "日本");
        // A wide char that would straddle the edge is dropped, not split.
        assert_eq!(truncate_visible("日本語", 5), "日本");
    }

    #[test]
    fn tabs_advance_to_next_stop() {
        assert_eq!(visible_width("\tx"), 9);
        assert_eq!(visible_width("abc\tx"), 9);
    }

    #[test]
    fn escapes_do_not_count_toward_width() {
        // 3 visible chars fit exactly; the color codes must not push it over.
        let s = "\x1b[31mred\x1b[0m";
        assert_eq!(visible_width(s), 3);
        assert_eq!(truncate_visible(s, 3), s);
    }

    #[test]
    fn cut_inside_color_appends_reset() {
        assert_eq!(truncate_visible("\x1b[31mredder", 3), "\x1b[31mred\x1b[0m");
    }

    #[test]
    fn plain_cut_has_no_reset() {
        assert!(!truncate_visible("abcdef", 2).contains('\x1b'));
    }

    fn heights(v: &[(String, usize)]) -> Vec<usize> { v.iter().map(|(_, h)| *h).collect() }

    #[test]
    fn fit_counts_wrapped_rows() {
        let frame = format!("{}\n\n{}\nshort\n", "a".repeat(10), "b".repeat(25));
        let fit = fit_to_screen(&frame, 10, 24);
        // exactly 10 cols = 1 row; empty = 1 row; 25 cols = 3 rows.
        assert_eq!(heights(&fit), vec![1, 1, 3, 1]);
    }

    #[test]
    fn fit_drops_lines_past_bottom() {
        let frame: String = (1..=50).map(|i| format!("line{}\n", i)).collect();
        let fit = fit_to_screen(&frame, 80, 10);
        assert_eq!(fit.len(), 10);
        assert_eq!(fit.last().unwrap().0, "line10");
    }

    #[test]
    fn fit_cuts_line_that_partly_fits() {
        let frame = format!("one\ntwo\n{}\n", "c".repeat(30));
        let fit = fit_to_screen(&frame, 10, 4);
        // 2 rows left for a 3-row line: cut to 20 columns.
        assert_eq!(heights(&fit), vec![1, 1, 2]);
        assert_eq!(fit[2].0, "c".repeat(20));
    }

    #[test]
    fn fit_strips_crlf() {
        let fit = fit_to_screen("a\r\nb\r\n", 10, 5);
        assert_eq!(fit[0].0, "a");
        assert_eq!(fit[1].0, "b");
    }
}
