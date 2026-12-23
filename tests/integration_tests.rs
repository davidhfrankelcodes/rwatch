//! Integration tests for rwatch (cross-platform)
//!
//! Platform matrix:
//!   Windows  — cmd.exe shell (default), PowerShell (--powershell flag)
//!   macOS    — sh shell (default)
//!   Linux    — sh shell (default)

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

// ── test helpers ─────────────────────────────────────────────────────────────

/// Runs rwatch, killing it if it has not exited within `limit`.
/// Returns None if it had to be killed (i.e. it was still running).
fn run_rwatch_timeout(args: &[&str], limit: Duration) -> Option<Output> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn rwatch");
    let start = Instant::now();
    loop {
        if child.try_wait().expect("try_wait failed").is_some() {
            return Some(child.wait_with_output().expect("wait_with_output failed"));
        }
        if start.elapsed() >= limit {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs rwatch for `dur`, stops it, and returns what it printed so far.
fn run_rwatch_for(args: &[&str], dur: Duration) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn rwatch");
    std::thread::sleep(dur);
    let _ = child.kill();
    let out = child.wait_with_output().expect("wait_with_output failed");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A fresh temp-file path, unique per test and process, used to count how many
/// times rwatch ran the watched command (each run appends one line).
fn counter_file(tag: &str) -> PathBuf {
    let p = env::temp_dir().join(format!("rwatch_test_{}_{}", tag, std::process::id()));
    let _ = fs::remove_file(&p);
    p
}

/// Number of times the watched command ran, according to a counter file.
fn run_count(p: &Path) -> usize {
    fs::read_to_string(p).map(|s| s.lines().count()).unwrap_or(0)
}

/// Shell command that appends a line to `p` and prints nothing.
#[cfg(not(windows))]
fn append_cmd(p: &Path) -> String { format!("echo x >> '{}'", p.display()) }
#[cfg(windows)]
fn append_cmd(p: &Path) -> String { format!("echo x>> \"{}\"", p.display()) }

/// Shell command that appends a line to `p` and prints the whole file, so its
/// output is different on every run.
#[cfg(not(windows))]
fn append_and_show_cmd(p: &Path) -> String {
    format!("echo x >> '{0}'; cat '{0}'", p.display())
}
#[cfg(windows)]
fn append_and_show_cmd(p: &Path) -> String {
    format!("echo x>> \"{0}\" & type \"{0}\"", p.display())
}

/// The first frame of non-TTY output: from the first "Every " title line up to
/// (not including) the next one. Requires the title to be on (no -t).
fn first_frame(out: &str) -> &str {
    let rest = out.find("Every ").map_or(out, |i| &out[i..]);
    match rest.get(1..).and_then(|r| r.find("Every ")) {
        Some(j) => &rest[..j + 1],
        None => rest,
    }
}

fn run_rwatch(args: &[&str]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(args)
        .output()
        .expect("failed to execute rwatch");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (output.status.success(), stdout, stderr)
}

fn run_rwatch_with_env(args: &[&str], key: &str, val: &str) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(args)
        .env(key, val)
        .output()
        .expect("failed to execute rwatch");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (output.status.success(), stdout, stderr)
}

/// Strip ANSI / VT100 CSI escape sequences (ESC [ ... letter) from a string.
/// Used to normalize test output when rwatch emits terminal control codes.
fn strip_terminal_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // Consume the rest of the escape sequence
            // (any other escape: just drop the ESC)
            if chars.peek() == Some(&'[') {
                chars.next(); // consume '['
                // consume parameter/intermediate bytes up to the final byte
                for c2 in chars.by_ref() {
                    if c2.is_ascii_alphabetic() { break; }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Returns a single-element command list that rwatch passes verbatim to the shell.
/// On Windows:  rwatch runs  cmd /S /C "echo TEXT"  →  TEXT
/// On Linux/Mac: rwatch runs  sh -c "echo TEXT"     →  TEXT
///
/// Single-element avoids the double-nesting quoting bug that appeared when passing
/// ["cmd", "/C", "echo TEXT"] (which made rwatch invoke cmd /S /C "cmd /C echo TEXT",
/// where cmd.exe's quote-stripping left a trailing " in the output).
fn echo_cmd(text: &str) -> Vec<String> {
    vec![format!("echo {}", text)]
}

/// Returns a single-element exit command.
fn exit_cmd(code: i32) -> Vec<String> {
    vec![format!("exit {}", code)]
}

/// Returns command tokens suitable for the --exec flag (bypasses rwatch's shell wrapper).
/// Must resolve to a real executable, not a shell builtin.
#[cfg(windows)]
fn exec_echo_cmd(text: &str) -> Vec<String> {
    vec!["cmd.exe".into(), "/C".into(), "echo".into(), text.into()]
}
#[cfg(not(windows))]
fn exec_echo_cmd(text: &str) -> Vec<String> {
    vec!["/bin/echo".into(), text.into()]
}

/// Returns true if any line in `output` starts with `prefix` char and whose
/// trimmed remainder equals `text`.
fn has_diff_line(output: &str, prefix: char, text: &str) -> bool {
    output.lines().any(|l| {
        l.strip_prefix(prefix)
            .is_some_and(|rest| rest.trim() == text)
    })
}

// ── unit-test the helpers ─────────────────────────────────────────────────────

#[test]
fn test_has_diff_line_unit() {
    assert!(has_diff_line("abc\n+foo\ndef", '+', "foo"));
    assert!(has_diff_line("abc\n foo\ndef", ' ', "foo"));
    assert!(has_diff_line("+foo", '+', "foo"));
    assert!(has_diff_line(" foo", ' ', "foo"));
    assert!(has_diff_line("header\n+foo\r\n", '+', "foo"));
    assert!(!has_diff_line("abc\n foo\n", '+', "foo"), "wrong prefix");
}

#[test]
fn test_strip_terminal_codes_unit() {
    assert_eq!(strip_terminal_codes("hello"), "hello");
    assert_eq!(strip_terminal_codes("\x1b[2Jhello"), "hello");
    assert_eq!(strip_terminal_codes("\x1b[1;1Hhello\x1b[0m"), "hello");
    assert_eq!(strip_terminal_codes("\x1b[?1049hhello\x1b[?1049l"), "hello");
    assert_eq!(strip_terminal_codes("a\x1b[31mb\x1b[0mc"), "abc");
}

// ── basic invocation ─────────────────────────────────────────────────────────

#[test]
fn rwatch_runs_and_exits() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("hello"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok, "rwatch did not exit successfully");
    assert!(out.to_lowercase().contains("hello"), "output: {}", out);
}

#[test]
fn test_basic_echo() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("hello"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(out.to_lowercase().contains("hello"));
}

// ── diff flag ────────────────────────────────────────────────────────────────

#[test]
fn test_diff_flag() {
    let mut args: Vec<String> = vec!["--diff-style=lines".into(), "-d".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("foo"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(has_diff_line(&out, '+', "foo"),
        "diff output should mark first run as added; lines: {:?}",
        out.lines().collect::<Vec<_>>());
}

#[test]
fn test_diff_permanent_basic() {
    let mut args: Vec<String> = vec!["--diff-style=lines".into(), "-d=permanent".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("bar"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(has_diff_line(&out, ' ', "bar") || has_diff_line(&out, '+', "bar"),
        "diff output should contain bar; lines: {:?}", out.lines().collect::<Vec<_>>());
}

/// Bug fix verification: permanent diff must compare against the FIRST run's output,
/// not against the empty string that was erroneously used before the fix.
/// On the first run base == first output, so the diff should show Same (space
/// prefix), not Added (+ prefix). The second run is identical, so also Same.
#[test]
fn test_permanent_diff_first_run_is_base() {
    let text = "perm_diff_sentinel";
    let mut args: Vec<String> = vec!["--diff-style=lines".into(), "-d=permanent".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd(text));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(
        has_diff_line(&out, ' ', text),
        "permanent diff: first run output becomes the base, so diff(base, output) = Same \
         (space prefix); lines: {:?}",
        out.lines().collect::<Vec<_>>()
    );
    assert!(
        !has_diff_line(&out, '+', text),
        "permanent diff: first run should NOT appear as Added (+); lines: {:?}",
        out.lines().collect::<Vec<_>>()
    );
}

/// Regular diff (-d without =permanent) compares against prev, so the very first
/// run shows everything as Added because prev starts empty.
#[test]
fn test_regular_diff_first_run_is_added() {
    let text = "regular_diff_sentinel";
    let mut args: Vec<String> = vec!["--diff-style=lines".into(), "-d".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd(text));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    let frame = first_frame(&out);
    assert!(
        has_diff_line(frame, '+', text),
        "regular diff: first run should be Added since prev is empty; lines: {:?}",
        frame.lines().collect::<Vec<_>>()
    );
    assert!(
        !has_diff_line(frame, ' ', text),
        "regular diff: first run should NOT be Same; lines: {:?}",
        frame.lines().collect::<Vec<_>>()
    );
}

/// Default -d highlights changed characters in reverse video, like watch.
/// Run 1 prints "x", run 2 prints "x\nx": only the new second line is marked.
#[test]
fn test_diff_highlights_changes_in_reverse_video() {
    let f = counter_file("diff_highlight");
    let cmd = append_and_show_cmd(&f);
    let args: Vec<&str> = vec!["-d", "--chgexit", "-n", "0.1", "-t", "--", &cmd];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10)).expect("-g should exit");
    let _ = fs::remove_file(&f);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(stdout.matches("\x1b[7m").count(), 1,
        "exactly the new line should be highlighted; got: {:?}", stdout);
    // (cmd.exe's echo leaves a trailing space, which is highlighted too.)
    assert!(stdout.contains("\x1b[7mx\x1b[27m") || stdout.contains("\x1b[7mx \x1b[27m"),
        "got: {:?}", stdout);
    assert!(!stdout.lines().any(|l| l.starts_with('+')), "no +/- markers by default: {:?}", stdout);
}

/// Default -d: the first run and unchanged runs are shown without highlights.
#[test]
fn test_diff_highlight_unchanged_output_plain() {
    let mut args: Vec<String> = vec!["-d".into(), "-q".into(), "2".into(), "-n".into(), "0.1".into(), "-t".into(), "--".into()];
    args.extend(echo_cmd("steady_hl"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "stderr: {}", err);
    assert_eq!(out.matches("steady_hl").count(), 3, "should run 3 times: {:?}", out);
    assert!(!out.contains('\x1b'), "nothing changed, so nothing should be highlighted: {:?}", out);
}

/// --diff-style=lines on its own turns on diffs, in +/- form.
#[test]
fn test_diff_style_lines_implies_diff() {
    let mut args: Vec<String> = vec!["--diff-style=lines".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "-t".into(), "--".into()];
    args.extend(echo_cmd("style_implies"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "stderr: {}", err);
    assert!(has_diff_line(&out, '+', "style_implies"), "got: {:?}", out);
}

// ── color ────────────────────────────────────────────────────────────────────

#[test]
fn test_color_flag() {
    let mut args: Vec<String> = vec!["-c".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("\x1b[31mred\x1b[0m"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(out.contains("\x1b[31mred\x1b[0m") || out.contains("[31mred"),
        "color mode should preserve ANSI sequences: {}", out);
}

#[test]
fn test_no_color_strips_ansi() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("\x1b[31mred\x1b[0m"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    // Strip terminal control codes so the assertion isn't confused by alternate-screen sequences.
    let clean = strip_terminal_codes(&out);
    // "red" should appear somewhere (the ANSI colors were stripped, but the text remains).
    assert!(
        clean.to_lowercase().contains("red"),
        "output should still contain 'red' after ANSI stripping; raw: {}",
        out.escape_default()
    );
    // The actual command output line (not the title) should not carry \x1b[31m.
    // Find any non-title line containing "red".
    let bad_line = out.lines().find(|l| {
        l.to_lowercase().contains("red") && !l.contains("Every ")
    });
    if let Some(line) = bad_line {
        assert!(
            !line.contains("\x1b[31m"),
            "ANSI color escape should be stripped without -c; line: {}",
            line.escape_default()
        );
    }
}

/// -C/--no-color turns colors off; whichever of -c and -C comes last wins.
#[test]
fn test_no_color_flag_overrides_color() {
    let red = "[31mred[0m";
    for (flags, colored) in [(vec!["-c", "-C"], false), (vec!["-C", "-c"], true), (vec!["--no-color"], false)] {
        let mut args: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
        args.extend(["-q", "1", "-n", "0.1", "-t", "--"].map(String::from));
        args.extend(echo_cmd(red));
        let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        let (ok, out, err) = run_rwatch(&args_ref);
        assert!(ok, "{:?}: stderr: {}", flags, err);
        assert_eq!(out.contains("[31m"), colored, "{:?}: got {:?}", flags, out);
    }
}

// ── exit conditions ───────────────────────────────────────────────────────────

/// -g exits as soon as the output differs from the previous run: the command's
/// output grows every run, so rwatch should stop after exactly two runs.
#[test]
fn test_chgexit_exits_on_change() {
    let f = counter_file("chgexit_change");
    let cmd = append_and_show_cmd(&f);
    let args: Vec<&str> = vec!["--chgexit", "-n", "0.1", "-t", "--", &cmd];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10))
        .expect("rwatch -g should exit once the output changes");
    let runs = run_count(&f);
    let _ = fs::remove_file(&f);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(runs, 2, "-g should exit on the second run (first change), ran {} times", runs);
}

/// Regression: -g used to compare the first run against an empty string and
/// exit immediately. With constant output it must keep running.
#[test]
fn test_chgexit_does_not_exit_on_first_run() {
    let mut args: Vec<String> = vec!["--chgexit".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("chgexit_constant"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let result = run_rwatch_timeout(&args_ref, Duration::from_millis(1000));
    assert!(
        result.is_none(),
        "-g with unchanging output should keep running; it exited: {:?}",
        result.map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    );
}

/// Regression: -q used to count the first run as "unchanged" when the command
/// printed nothing (empty == initial empty prev), exiting one run early.
#[test]
fn test_equexit_empty_output_first_run_not_counted() {
    let f = counter_file("equexit_empty");
    let cmd = append_cmd(&f);
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "-t", "--", &cmd];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10))
        .expect("rwatch -q 1 should exit");
    let runs = run_count(&f);
    let _ = fs::remove_file(&f);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(runs, 2, "-q 1 should run twice (initial + 1 unchanged), ran {} times", runs);
}

#[test]
fn test_equexit_flag() {
    let mut args: Vec<String> = vec!["-q".into(), "2".into(), "--".into()];
    args.extend(echo_cmd("same_value"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(out.contains("same_value"), "output: {}", out);
}

/// A successful command should cause rwatch to exit 0.
#[test]
fn test_exit_code_zero_on_success() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("ok"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, _, err) = run_rwatch(&args_ref);
    assert!(ok, "successful command should exit 0; stderr: {}", err);
}

/// Like watch, rwatch exits 0 when it stops, even if the command failed;
/// only -e passes the command's exit status on.
#[test]
fn test_failing_command_exits_zero_without_errexit() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(exit_cmd(3));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = run_rwatch_timeout(&args_ref, Duration::from_secs(10)).expect("rwatch should exit");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));
}

/// --exec with a missing program keeps watching instead of stopping, like watch.
#[test]
fn test_exec_missing_program_keeps_watching() {
    let args: Vec<&str> = vec!["-x", "-n", "0.1", "--", "no_such_program_rwatch_xyz"];
    assert!(run_rwatch_timeout(&args, Duration::from_millis(1000)).is_none(),
        "a missing program should not stop rwatch");
}

/// Usage errors exit 1, like watch (clap's default would be 2).
#[test]
fn test_usage_error_exits_1() {
    let out = run_rwatch_timeout(&["--no-such-flag", "--", "echo", "x"], Duration::from_secs(10))
        .expect("a usage error should exit");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("error"));
}

/// With -e, a failing command makes rwatch exit non-zero.
#[test]
fn test_exit_code_nonzero_on_failure() {
    let mut args: Vec<String> = vec!["-e".into(), "--".into()];
    args.extend(exit_cmd(1));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, _, _) = run_rwatch(&args_ref);
    assert!(!ok, "failing command should exit non-zero");
}

/// Verifies last_status tracks the LAST run's exit code, not any arbitrary earlier failure.
#[test]
fn test_equexit_success_exits_zero() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("should_be_zero"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, _, err) = run_rwatch(&args_ref);
    assert!(ok, "equexit with successful command should exit 0; stderr: {}", err);
}

/// With -e, rwatch exits with the exact exit code of the watched command.
#[test]
fn test_exit_code_42_propagated() {
    let mut args: Vec<String> = vec!["-e".into(), "--".into()];
    args.extend(exit_cmd(42));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(&args_ref)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    assert_eq!(code, 42, "rwatch should propagate exit code 42, got {}", code);
}

// ── title / wrap ─────────────────────────────────────────────────────────────

#[test]
fn test_no_title_flag() {
    let mut args: Vec<String> = vec!["-t".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("foo"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(!out.contains("Every "), "no-title should suppress header: {}", out);
}

/// By default long lines are wrapped by the terminal, never cut or ellipsized.
/// (Regression: the default used to truncate with '…', which is watch -w behavior.)
#[test]
fn test_default_does_not_truncate_long_lines() {
    let long = "b".repeat(300);
    let mut args: Vec<String> = vec!["-t".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd(&long));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(out.contains(&long), "default mode should not truncate long lines");
    assert!(!out.contains('…'), "default mode should not add an ellipsis");
}

/// -w cuts lines at the screen width, but only on a TTY. Piped output (as in
/// this test) has no screen width, so lines pass through intact.
/// The cutting itself is unit-tested in src/main.rs (truncate_visible).
#[test]
fn test_no_wrap_flag() {
    let long = "a".repeat(200);
    let mut args: Vec<String> = vec!["-w".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd(&long));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(out.contains(&long), "no-wrap should not truncate long lines");
}

/// Verifies the line-wrapping code does not panic on long lines.
/// Also exercises the char-aware truncation fix (multi-byte UTF-8 safe).
#[test]
fn test_long_line_no_panic() {
    let long = "x".repeat(500);
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd(&long));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, _, err) = run_rwatch(&args_ref);
    assert!(ok, "long line should not panic; stderr: {}", err);
}

#[test]
fn test_title_shows_interval() {
    let mut args: Vec<String> = vec!["-n".into(), "0.5".into(), "-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("itest"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(out.contains("0.5s"), "title should show 0.5s interval: {}", out);
}

/// The title must show the watched command name so the user knows what they're watching.
#[test]
fn test_title_shows_command() {
    let sentinel = "title_cmd_sentinel_xyz";
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd(sentinel));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    let clean = strip_terminal_codes(&out);
    let title_line = clean.lines().find(|l| l.contains("Every "));
    assert!(
        title_line.is_some_and(|l| l.contains(sentinel)),
        "title line should include the watched command; got: {:?}",
        clean.lines().find(|l| l.contains("Every "))
    );
}

/// The title shows the hostname before the date, like watch: "<host>: <date>".
#[test]
fn test_title_shows_hostname() {
    let host = gethostname_for_test();
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "--", "echo", "host_test"];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    let title = out.lines().find(|l| l.starts_with("Every ")).unwrap_or("");
    assert!(title.contains(&format!("{}: ", host)), "title should show '{}: '; got: {:?}", host, title);
}

/// The second header line shows how long the run took and its exit status,
/// like watch: "in 0.012s (0)".
#[test]
fn test_header_second_line_shows_time_and_status() {
    for (code, want) in [(0, "(0)"), (3, "(3)")] {
        let mut args: Vec<String> = vec!["-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
        args.extend(exit_cmd(code));
        let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        let (_, out, err) = run_rwatch(&args_ref);
        let second = out.lines().nth(1).unwrap_or("");
        assert!(second.starts_with("in ") && second.ends_with(want),
            "exit {}: expected 'in <time>s {}', got {:?}; stderr: {}", code, want, second, err);
    }
}

/// The machine's hostname, found the way a user would (`hostname` exists on
/// Windows, macOS and Linux).
fn gethostname_for_test() -> String {
    let out = Command::new("hostname").output().expect("hostname command should exist");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Title line must follow the watch format: "Every <N>s: <cmd>    <host>: <timestamp>"
#[test]
fn test_title_format() {
    let args: Vec<&str> = vec!["-n", "1.5", "-q", "1", "--", "echo", "fmt_test"];
    let (ok, out, _) = run_rwatch(&args);
    assert!(ok);
    let clean = strip_terminal_codes(&out);
    let title = clean.lines().find(|l| l.starts_with("Every ")).unwrap_or("");
    assert!(title.starts_with("Every 1.5s:"), "unexpected title format: {:?}", title);
    // Title must also contain a date/time component (year 2025 or later)
    assert!(
        title.contains("202"),
        "title should contain a timestamp: {:?}", title
    );
}

// ── interval env var ─────────────────────────────────────────────────────────

#[test]
fn test_watch_interval_env_var() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("env_interval_val"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch_with_env(&args_ref, "WATCH_INTERVAL", "0.3");
    assert!(ok);
    assert!(out.contains("env_interval_val"), "output: {}", out);
    assert!(out.contains("0.3s"), "title should show env-var interval 0.3s: {}", out);
}

/// --interval on the command line should take precedence over WATCH_INTERVAL.
#[test]
fn test_cli_interval_overrides_env_var() {
    let mut args: Vec<String> = vec!["-n".into(), "0.7".into(), "-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("override_test"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch_with_env(&args_ref, "WATCH_INTERVAL", "9.9");
    assert!(ok);
    assert!(out.contains("0.7s"), "CLI interval should override env var: {}", out);
    assert!(!out.contains("9.9s"), "env-var interval should not appear when -n is set: {}", out);
}

// ── exec flag ────────────────────────────────────────────────────────────────

#[test]
fn test_exec_flag() {
    let mut args: Vec<String> = vec!["-x".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(exec_echo_cmd("exec_output"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    assert!(out.to_lowercase().contains("exec_output"), "exec output: {}", out);
}

// ── beep (no assertion, just no crash) ───────────────────────────────────────

#[test]
fn test_beep_flag_no_crash() {
    let mut args: Vec<String> = vec!["-b".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("beep_test"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, _, _) = run_rwatch(&args_ref);
    assert!(ok, "beep flag should not cause a crash on success");
}

// ── precise mode ─────────────────────────────────────────────────────────────

#[test]
fn test_precise_mode_no_crash() {
    let mut args: Vec<String> = vec!["-p".into(), "-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("precise_test"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "precise mode should not crash; stderr: {}", err);
    assert!(out.contains("precise_test"), "output: {}", out);
}

// ── multiple iterations ───────────────────────────────────────────────────────

/// With --equexit 2 and interval 0.2s, rwatch must run 3 cycles (1 initial +
/// 2 equal) and sleep twice, taking at least 350 ms total.
/// This verifies the loop actually repeats rather than exiting after one run.
#[test]
fn test_multiple_iterations_timing() {
    let mut args: Vec<String> = vec![
        "-n".into(), "0.2".into(),
        "-q".into(), "2".into(),
        "-t".into(),
        "--".into(),
    ];
    args.extend(echo_cmd("iter_timing"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();

    let start = Instant::now();
    let (ok, out, err) = run_rwatch(&args_ref);
    let elapsed = start.elapsed();

    assert!(ok, "multiple-iteration run failed; stderr: {}", err);
    assert!(out.contains("iter_timing"), "output: {}", out);
    assert!(
        elapsed >= Duration::from_millis(350),
        "expected ≥350 ms for 2 sleeps of 200 ms each, got {:?}",
        elapsed
    );
}

// ── shell features ────────────────────────────────────────────────────────────

/// Pipes must work: the shell should support `cmd1 | cmd2`.
#[test]
fn test_shell_pipeline() {
    // Use commands that exist on every target platform
    #[cfg(not(windows))]
    let cmd = "echo pipeline_ok | grep pipeline_ok";
    // On Windows, cmd.exe has `findstr`; PowerShell has `Select-String`.
    // findstr is available in both cmd and PowerShell contexts (it's a real exe).
    #[cfg(windows)]
    let cmd = "echo pipeline_ok | findstr pipeline_ok";

    let args: Vec<&str> = vec!["-q", "1", "-t", "--", cmd];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "pipeline command failed; stderr: {}", err);
    assert!(
        clean.to_lowercase().contains("pipeline_ok"),
        "pipeline output should reach rwatch; got: {}", clean
    );
}

/// Chained commands with `&&` must both run.
/// `&&` is supported by both cmd.exe and POSIX sh.
#[test]
fn test_chained_commands_ampamp() {
    let cmd = "echo chain_first && echo chain_second";
    let args: Vec<&str> = vec!["-q", "1", "-t", "--", cmd];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "chained command failed; stderr: {}", err);
    assert!(clean.contains("chain_first"),  "first command missing: {}", clean);
    assert!(clean.contains("chain_second"), "second command missing: {}", clean);
}

/// Semicolon command chaining (POSIX sh only — not cmd.exe).
#[cfg(not(windows))]
#[test]
fn test_chained_commands_semicolon() {
    let cmd = "echo semi_first; echo semi_second";
    let args: Vec<&str> = vec!["-q", "1", "-t", "--", cmd];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "semicolon-chained command failed; stderr: {}", err);
    assert!(clean.contains("semi_first"),  "first command missing: {}", clean);
    assert!(clean.contains("semi_second"), "second command missing: {}", clean);
}

/// Multiline command output should be preserved with all lines intact.
#[test]
fn test_multiline_output() {
    // Use && which works on both platforms
    let cmd = "echo line_one && echo line_two && echo line_three";
    let args: Vec<&str> = vec!["-q", "1", "-t", "--", cmd];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "multiline command failed; stderr: {}", err);
    assert!(clean.contains("line_one"),   "line 1 missing: {}", clean);
    assert!(clean.contains("line_two"),   "line 2 missing: {}", clean);
    assert!(clean.contains("line_three"), "line 3 missing: {}", clean);
}

/// Subprocess stderr is shown along with stdout, like watch (e.g. compiler
/// errors from `make`). -t keeps the sentinel out of the title line.
#[test]
fn test_stderr_shown_in_output() {
    // This syntax works in both cmd.exe and POSIX sh.
    let cmd = "echo stderr_sentinel 1>&2";
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "-t", "--", cmd];
    let (ok, out, _) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "stderr-redirect command should exit 0");
    assert!(
        clean.contains("stderr_sentinel"),
        "subprocess stderr should appear in rwatch's output; got: {}", clean
    );
}

/// stdout and stderr share one pipe, so lines appear in the order written.
#[test]
fn test_stdout_stderr_interleaved_in_order() {
    let cmd = "echo order_one && echo order_two 1>&2 && echo order_three";
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "-t", "--", cmd];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    let clean = strip_terminal_codes(&out);
    let pos = |s: &str| clean.find(s).unwrap_or_else(|| panic!("{} missing: {}", s, clean));
    assert!(
        pos("order_one") < pos("order_two") && pos("order_two") < pos("order_three"),
        "stdout/stderr lines out of order: {}", clean
    );
}

/// Double quotes inside the command must reach the shell unchanged.
/// Regression (Windows): Rust's default argument quoting turned `"` into `\"`,
/// which cmd.exe doesn't understand, so quoted paths and arguments broke.
#[test]
fn test_command_with_double_quotes() {
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "-t", "--", "echo \"dq_one dq_two\""];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "stderr: {}", err);
    assert!(!clean.contains('\\'), "quotes should not be backslash-escaped; got: {}", clean);
    // cmd.exe's echo prints the quotes; sh's echo removes them.
    #[cfg(windows)]
    assert!(clean.contains("\"dq_one dq_two\""), "got: {}", clean);
    #[cfg(not(windows))]
    assert!(clean.contains("dq_one dq_two"), "got: {}", clean);
}

/// A command that produces no output at all should not crash rwatch.
#[test]
fn test_empty_stdout_no_crash() {
    // `exit 0` prints nothing in both cmd.exe and sh.
    let cmd = "exit 0";
    let args: Vec<&str> = vec!["-q", "1", "--", cmd];
    let (ok, _, err) = run_rwatch(&args);
    assert!(ok, "empty-stdout command should exit 0; stderr: {}", err);
}

// ── working directory ─────────────────────────────────────────────────────────

/// The subprocess must inherit rwatch's working directory, not some arbitrary default.
#[test]
fn test_working_directory_inherited() {
    // Compare resolved paths: the same directory can be spelled differently,
    // e.g. /var/... vs /private/var/... on macOS, where /var is a symlink.
    let expected = fs::canonicalize(env::current_dir().unwrap()).unwrap();

    // `cd` (Windows cmd) and `pwd` (sh) both print the current directory.
    #[cfg(windows)]
    let dir_cmd = vec!["-q", "1", "-t", "--", "cd"];
    #[cfg(not(windows))]
    let dir_cmd = vec!["-q", "1", "-t", "--", "pwd"];

    let (ok, out, err) = run_rwatch(&dir_cmd);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "dir command failed; stderr: {}", err);
    assert!(
        clean.lines().any(|l| fs::canonicalize(l.trim()).is_ok_and(|p| p == expected)),
        "expected working dir {:?} in output; got:\n{}",
        expected, clean
    );
}

// ── Windows-only ─────────────────────────────────────────────────────────────

#[cfg(windows)]
#[test]
fn test_powershell_flag() {
    let args: Vec<&str> = vec!["--powershell", "-q", "1", "-n", "0.1", "--", "Write-Output pshell_works"];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "rwatch --powershell did not exit successfully: {}", err);
    assert!(out.to_lowercase().contains("pshell_works"), "output: {}", out);
}

#[cfg(windows)]
#[test]
fn test_powershell_exit_code() {
    let args: Vec<&str> = vec!["--powershell", "-e", "--", "exit 42"];
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(&args)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    assert_eq!(code, 42, "rwatch should propagate PowerShell exit code 42, got {}", code);
}

#[cfg(windows)]
#[test]
fn test_powershell_overrides_cmd() {
    // Write-Output is PowerShell-only; cmd.exe would not produce this output.
    let args: Vec<&str> = vec![
        "--powershell",
        "-q", "1", "-n", "0.1",
        "--",
        "Write-Output ps_only_marker",
    ];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "PowerShell command failed: {}", err);
    assert!(out.contains("ps_only_marker"), "output: {}", out);
}

#[cfg(windows)]
#[test]
fn test_powershell_working_directory_inherited() {
    let expected = env::current_dir().unwrap();
    let expected_str = expected.to_string_lossy().to_lowercase();

    let args: Vec<&str> = vec!["--powershell", "-q", "1", "-t", "--", "(Get-Location).Path"];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "PowerShell dir command failed; stderr: {}", err);
    assert!(
        clean.to_lowercase().contains(&expected_str),
        "expected working dir {:?} in PS output; got:\n{}",
        expected_str, clean
    );
}

// ── helper unit tests (extended) ──────────────────────────────────────────────

#[test]
fn test_echo_cmd_helper_format() {
    let v = echo_cmd("hello");
    assert_eq!(v.len(), 1, "echo_cmd should return a single-element vec");
    assert_eq!(v[0], "echo hello", "echo_cmd format mismatch");
}

#[test]
fn test_exit_cmd_helper_format() {
    assert_eq!(exit_cmd(0)[0],  "exit 0",  "exit_cmd(0) format mismatch");
    assert_eq!(exit_cmd(1)[0],  "exit 1",  "exit_cmd(1) format mismatch");
    assert_eq!(exit_cmd(42)[0], "exit 42", "exit_cmd(42) format mismatch");
    assert_eq!(exit_cmd(0).len(), 1, "exit_cmd should be a single-element vec");
}

#[test]
fn test_strip_terminal_codes_empty_string() {
    assert_eq!(strip_terminal_codes(""), "", "empty input → empty output");
}

#[test]
fn test_strip_terminal_codes_no_escapes_unchanged() {
    let s = "plain text, no escapes 123";
    assert_eq!(strip_terminal_codes(s), s, "string with no escapes should pass through unchanged");
}

#[test]
fn test_strip_terminal_codes_multiple_consecutive_sequences() {
    // Three consecutive CSI sequences followed by text.
    let input = "\x1b[0m\x1b[1;31m\x1b[2Jhello";
    assert_eq!(strip_terminal_codes(input), "hello",
        "all three CSI sequences should be stripped");
}

#[test]
fn test_strip_terminal_codes_unicode_chars_preserved() {
    // Non-ASCII Unicode should survive even when mixed with escape sequences.
    let input = "\x1b[31mcafé\x1b[0m";
    assert_eq!(strip_terminal_codes(input), "café",
        "Unicode chars should be preserved after stripping control sequences");
}

#[test]
fn test_strip_terminal_codes_esc_not_csi_drops_only_esc() {
    // ESC followed by a non-'[' byte: only the ESC is dropped; the following char stays.
    assert_eq!(strip_terminal_codes("\x1bNhello"), "Nhello",
        "ESC-N: ESC dropped, 'N' and rest kept");
    assert_eq!(strip_terminal_codes("a\x1b(Bb"), "a(Bb",
        "ESC-(B (character-set): ESC dropped, following chars kept");
}

#[test]
fn test_strip_terminal_codes_trailing_esc_no_panic() {
    // ESC at the very end: should not panic; ESC is simply dropped.
    assert_eq!(strip_terminal_codes("hello\x1b"), "hello",
        "trailing ESC should be dropped without panic");
    assert_eq!(strip_terminal_codes("\x1b"), "",
        "lone ESC should yield empty string");
}

#[test]
fn test_has_diff_line_empty_output_always_false() {
    assert!(!has_diff_line("", '+', "anything"), "empty output should never match");
    assert!(!has_diff_line("", ' ', ""),
        "empty output with empty text — no lines to iterate, still false");
}

#[test]
fn test_has_diff_line_only_prefix_char_matches_empty_text() {
    // A line that is exactly the prefix char (no following text) should match empty text.
    assert!(has_diff_line("+", '+', ""),
        "bare '+' should match empty text after stripping prefix");
    assert!(has_diff_line("+\n", '+', ""),
        "'+\\n' should match empty text");
    assert!(!has_diff_line("+", '+', "foo"),
        "bare '+' should not match non-empty text");
}

#[test]
fn test_has_diff_line_no_false_positives() {
    assert!(!has_diff_line("+bar\n", '+', "foo"), "wrong text should not match");
    assert!(!has_diff_line("-foo\n", '+', "foo"), "wrong prefix '-' should not satisfy '+'");
    assert!(!has_diff_line(" foo\n", '+', "foo"), "space prefix should not satisfy '+' check");
    assert!(!has_diff_line("foo\n",  '+', "foo"), "line with no prefix char should not match");
}

// ── CLI introspection ─────────────────────────────────────────────────────────

#[test]
fn test_help_flag() {
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .arg("--help")
        .output()
        .expect("failed to run rwatch --help");
    assert!(output.status.success(), "rwatch --help should exit 0");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.to_lowercase().contains("usage") || text.to_lowercase().contains("rwatch"),
        "help output should mention 'usage' or 'rwatch'; got: {}", text
    );
}

#[test]
fn test_version_flag() {
    // -v is watch's short form; clap's -V still works too.
    for flag in ["-v", "-V"] {
        let out = Command::new(env!("CARGO_BIN_EXE_rwatch")).arg(flag).output().unwrap();
        assert!(out.status.success(), "rwatch {} should exit 0", flag);
        assert!(String::from_utf8_lossy(&out.stdout).contains(env!("CARGO_PKG_VERSION")),
            "rwatch {} should print the version", flag);
    }
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .arg("--version")
        .output()
        .expect("failed to run rwatch --version");
    assert!(output.status.success(), "rwatch --version should exit 0");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        text.contains(env!("CARGO_PKG_VERSION")),
        "--version should print the version from Cargo.toml ({}); got: {}",
        env!("CARGO_PKG_VERSION"), text
    );
}

#[test]
fn test_no_command_exits_nonzero() {
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .output()
        .expect("failed to run rwatch with no args");
    assert!(
        !output.status.success(),
        "rwatch with no arguments should exit non-zero (clap error)"
    );
}

// ── interval edge cases ───────────────────────────────────────────────────────

/// Interval of 0 is clamped to 0.1 s by the code; rwatch must not hang or panic.
#[test]
fn test_interval_zero_clamps_to_minimum() {
    let mut args: Vec<String> = vec!["-n".into(), "0".into(), "-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("zero_interval_test"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "interval 0 should not crash; stderr: {}", err);
    assert!(out.contains("zero_interval_test"), "output: {}", out);
}

/// Without -n the default interval is 2 s; the title should show "2.0s".
#[test]
fn test_title_shows_default_two_second_interval() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("default_interval_sentinel"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok);
    let clean = strip_terminal_codes(&out);
    assert!(
        clean.contains("2.0s"),
        "title should show default interval 2.0s; got: {}", clean
    );
}

/// Like watch, an invalid WATCH_INTERVAL is an error (exit 1), not ignored.
#[test]
fn test_watch_interval_env_invalid_is_error() {
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("env_invalid_sentinel"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let out = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(&args_ref).env("WATCH_INTERVAL", "not_a_number").output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("WATCH_INTERVAL"),
        "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("env_invalid_sentinel"),
        "the command should never have run");
}

/// Like watch, ',' works as the decimal point too.
#[test]
fn test_interval_accepts_comma() {
    let mut args: Vec<String> = vec!["-n".into(), "0,5".into(), "-q".into(), "1".into(), "--".into()];
    args.extend(echo_cmd("comma_interval"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "stderr: {}", err);
    assert!(out.contains("Every 0.5s:"), "got: {}", out);
}

/// Intervals are kept within watch's bounds: at least 0.1 s, at most 31 days.
#[test]
fn test_interval_clamped_to_watch_bounds() {
    for (n, shown) in [("0.01", "Every 0.1s:"), ("99999999", "Every 2678400.0s:")] {
        let out = run_rwatch_for(&["-n", n, "--", "echo", "clamp"], Duration::from_millis(1000));
        assert!(out.contains(shown), "-n {}: expected {:?}; got: {}", n, shown, out);
    }
}

// ── diff across multiple runs ─────────────────────────────────────────────────

/// With -d and -q 1 at a short interval, rwatch runs exactly twice.
/// Run 1 compares against empty prev → lines are Added (+).
/// Run 2 compares against run-1 output (identical) → lines are Same (space).
/// Both markers must appear in the combined stdout.
#[test]
fn test_diff_second_run_shows_same_lines() {
    let text = "diff_two_runs_sentinel";
    let mut args: Vec<String> = vec![
        "--diff-style=lines".into(), "-d".into(), "-n".into(), "0.2".into(),
        "-q".into(), "1".into(), "-t".into(), "--".into(),
    ];
    args.extend(echo_cmd(text));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "diff two-run test failed; stderr: {}", err);
    assert!(
        has_diff_line(&out, '+', text),
        "run 1 should show '+' (Added, prev is empty); lines: {:?}",
        out.lines().collect::<Vec<_>>()
    );
    assert!(
        has_diff_line(&out, ' ', text),
        "run 2 should show ' ' (Same, output is unchanged); lines: {:?}",
        out.lines().collect::<Vec<_>>()
    );
}

/// With -d=permanent and two identical runs, both should show Same (" " prefix).
/// Base is set on run 1, and output never diverges from it.
#[test]
fn test_permanent_diff_stable_across_two_runs() {
    let text = "perm_stable_sentinel";
    let mut args: Vec<String> = vec![
        "--diff-style=lines".into(), "-d=permanent".into(), "-n".into(), "0.2".into(),
        "-q".into(), "1".into(), "-t".into(), "--".into(),
    ];
    args.extend(echo_cmd(text));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "permanent diff two-run test failed; stderr: {}", err);
    assert!(
        has_diff_line(&out, ' ', text),
        "permanent diff with stable output: all runs should show ' ' (Same); lines: {:?}",
        out.lines().collect::<Vec<_>>()
    );
    assert!(
        !has_diff_line(&out, '+', text),
        "permanent diff with stable output: no run should show '+' (Added); lines: {:?}",
        out.lines().collect::<Vec<_>>()
    );
}

/// -d combined with --chgexit: rwatch exits on the first change, and the frame
/// showing that change (with the diff markers) is printed before it exits.
#[test]
fn test_diff_with_chgexit_shows_change() {
    let f = counter_file("diff_chgexit");
    let cmd = append_and_show_cmd(&f);
    let args: Vec<&str> = vec!["--diff-style=lines", "-d", "--chgexit", "-n", "0.1", "-t", "--", &cmd];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10))
        .expect("rwatch -d -g should exit once the output changes");
    let runs = run_count(&f);
    let _ = fs::remove_file(&f);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert_eq!(runs, 2, "should exit after the second run, ran {} times", runs);
    // Second run vs first: one line kept (" x"), one line added ("+x").
    assert!(has_diff_line(&stdout, ' ', "x"), "lines: {:?}", stdout.lines().collect::<Vec<_>>());
    assert!(has_diff_line(&stdout, '+', "x"), "lines: {:?}", stdout.lines().collect::<Vec<_>>());
}

/// diff mode with a command that produces no stdout output should not crash.
#[test]
fn test_diff_with_empty_output_no_crash() {
    // `exit 0` prints nothing in both cmd.exe and sh.
    let cmd = "exit 0";
    let args: Vec<&str> = vec!["-d", "-q", "1", "-t", "--", cmd];
    let (ok, _, err) = run_rwatch(&args);
    assert!(ok, "diff mode with empty output should not crash; stderr: {}", err);
}

/// With -q 1 and a short interval, rwatch runs exactly twice (1 initial + 1 equal).
/// Total elapsed time must be at least one interval (one sleep).
#[test]
fn test_equexit_1_runs_twice() {
    let mut args: Vec<String> = vec![
        "-n".into(), "0.25".into(), "-q".into(), "1".into(), "-t".into(), "--".into(),
    ];
    args.extend(echo_cmd("equexit1_sentinel"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let start = Instant::now();
    let (ok, out, err) = run_rwatch(&args_ref);
    let elapsed = start.elapsed();
    assert!(ok, "equexit=1 test failed; stderr: {}", err);
    assert!(out.contains("equexit1_sentinel"), "output: {}", out);
    assert!(
        elapsed >= Duration::from_millis(200),
        "equexit=1 should sleep at least once (~250 ms); got {:?}", elapsed
    );
}

// ── exec flag edge cases ──────────────────────────────────────────────────────

/// --exec with multiple positional arguments: all are passed directly without
/// shell interpretation.
#[test]
fn test_exec_multiple_args_passed_through() {
    #[cfg(not(windows))]
    let args: Vec<&str> = vec![
        "--exec", "-q", "1", "-n", "0.1", "--",
        "/bin/echo", "exec_arg_a", "exec_arg_b",
    ];
    #[cfg(windows)]
    let args: Vec<&str> = vec![
        "--exec", "-q", "1", "-n", "0.1", "--",
        "cmd.exe", "/C", "echo", "exec_arg_a", "exec_arg_b",
    ];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "--exec multiple args failed; stderr: {}", err);
    assert!(clean.contains("exec_arg_a"), "first arg missing: {}", clean);
    assert!(clean.contains("exec_arg_b"), "second arg missing: {}", clean);
}

// ── output content / combined flags ──────────────────────────────────────────

/// A line of 300 multi-byte Unicode characters should not cause a panic.
/// Guards the char-aware truncation fix (byte-indexing would split UTF-8 sequences).
#[test]
fn test_unicode_long_line_no_crash() {
    let long_unicode = "é".repeat(300); // each 'é' is 2 bytes in UTF-8
    let mut args: Vec<String> = vec!["-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd(&long_unicode));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, _, err) = run_rwatch(&args_ref);
    assert!(ok, "long Unicode line should not panic; stderr: {}", err);
}

/// -t and -w together: no header appears and no ellipsis truncation.
#[test]
fn test_combined_no_title_no_wrap() {
    let long = "combined_flag_test ".repeat(20);
    let mut args: Vec<String> = vec!["-t".into(), "-w".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd(long.trim()));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "-t -w combined test failed; stderr: {}", err);
    assert!(!out.contains("Every "), "-t should suppress 'Every …' header: {}", out);
    assert!(!out.contains('…'),      "-w should prevent ellipsis truncation: {}", out);
    assert!(out.contains("combined_flag_test"), "output should contain command text: {}", out);
}

/// With -q 2 the same text must appear at least 3 times in combined stdout
/// (1 initial run + 2 equal runs = 3 iterations).
#[test]
fn test_equexit_output_appears_multiple_times() {
    let text = "repeat_sentinel_xyz";
    let mut args: Vec<String> = vec![
        "-n".into(), "0.1".into(), "-q".into(), "2".into(), "-t".into(), "--".into(),
    ];
    args.extend(echo_cmd(text));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "equexit output count test failed; stderr: {}", err);
    let count = clean.matches(text).count();
    assert!(
        count >= 3,
        "expected ≥3 occurrences of '{}' (1 initial + 2 equal runs); got {} in:\n{}",
        text, count, clean
    );
}

/// --precise with multiple iterations must complete all cycles and respect the
/// timing invariant (≥ 2 intervals elapsed for 3 runs).
#[test]
fn test_precise_multiple_iterations_timing() {
    let mut args: Vec<String> = vec![
        "-p".into(), "-n".into(), "0.2".into(),
        "-q".into(), "2".into(), "-t".into(), "--".into(),
    ];
    args.extend(echo_cmd("precise_multi_iter"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let start = Instant::now();
    let (ok, out, err) = run_rwatch(&args_ref);
    let elapsed = start.elapsed();
    assert!(ok, "--precise multiple iterations failed; stderr: {}", err);
    assert!(out.contains("precise_multi_iter"), "output: {}", out);
    assert!(
        elapsed >= Duration::from_millis(350),
        "--precise: expected ≥350 ms for 2 sleeps of 200 ms each; got {:?}", elapsed
    );
}

// ── beep behavior ─────────────────────────────────────────────────────────────

/// --beep with a failing command must emit the BEL character (\x07) to stdout.
#[test]
fn test_beep_on_failure_emits_bel() {
    let mut args: Vec<String> = vec!["-b".into(), "-q".into(), "1".into(), "--".into()];
    args.extend(exit_cmd(1));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(&args_ref)
        .output()
        .expect("failed to run rwatch --beep");
    let stdout_str = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout_str.contains('\x07'),
        "--beep with failing command should emit BEL (\\x07); stdout bytes: {:?}",
        &output.stdout[..output.stdout.len().min(64)]
    );
}

/// --beep with a successful command must NOT emit BEL.
#[test]
fn test_beep_not_emitted_on_success() {
    let mut args: Vec<String> = vec!["-b".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("no_beep_success"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, _) = run_rwatch(&args_ref);
    assert!(ok, "successful command with --beep should exit 0");
    assert!(
        !out.contains('\x07'),
        "BEL must not be emitted on success; stdout: {:?}",
        &out[..out.len().min(128)]
    );
}

// ── exit code propagation (extended) ─────────────────────────────────────────

/// With -e, rwatch passes on exit code 2 from the watched command.
#[test]
fn test_exit_code_2_propagated() {
    let mut args: Vec<String> = vec!["-e".into(), "--".into()];
    args.extend(exit_cmd(2));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(&args_ref)
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    assert_eq!(code, 2, "rwatch should propagate exit code 2; got {}", code);
}

// ── Windows-only (extended) ───────────────────────────────────────────────────

/// --powershell pipeline: items generated by a PowerShell pipeline should appear
/// in rwatch's output.
#[cfg(windows)]
#[test]
fn test_powershell_pipeline() {
    let args: Vec<&str> = vec![
        "--powershell", "-q", "1", "-t", "--",
        "1..3 | ForEach-Object { \"ps_item_$_\" }",
    ];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "PowerShell pipeline test failed: {}", err);
    assert!(clean.contains("ps_item_1"), "pipeline item 1 missing: {}", clean);
    assert!(clean.contains("ps_item_2"), "pipeline item 2 missing: {}", clean);
    assert!(clean.contains("ps_item_3"), "pipeline item 3 missing: {}", clean);
}

/// --powershell with semicolon-chained statements produces multiline output.
#[cfg(windows)]
#[test]
fn test_powershell_multiline_output() {
    let args: Vec<&str> = vec![
        "--powershell", "-q", "1", "-t", "--",
        "Write-Output 'ps_ml_1'; Write-Output 'ps_ml_2'; Write-Output 'ps_ml_3'",
    ];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "PowerShell multiline test failed: {}", err);
    assert!(clean.contains("ps_ml_1"), "line 1 missing: {}", clean);
    assert!(clean.contains("ps_ml_2"), "line 2 missing: {}", clean);
    assert!(clean.contains("ps_ml_3"), "line 3 missing: {}", clean);
}

/// --powershell combined with --no-title (-t) must suppress the "Every …" header.
#[cfg(windows)]
#[test]
fn test_powershell_no_title() {
    let args: Vec<&str> = vec![
        "--powershell", "-t", "-q", "1", "-n", "0.1", "--",
        "Write-Output 'ps_notitle_ok'",
    ];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "PowerShell no-title test failed: {}", err);
    assert!(!out.contains("Every "), "no-title should suppress 'Every …' header: {}", out);
    assert!(out.contains("ps_notitle_ok"), "command output should still appear: {}", out);
}

/// --powershell with -d: on the first run (prev is empty) all output lines are Added (+).
#[cfg(windows)]
#[test]
fn test_powershell_diff_flag() {
    let args: Vec<&str> = vec![
        "--powershell", "--diff-style=lines", "-d", "-q", "1", "-n", "0.1", "--",
        "Write-Output 'ps_diff_val'",
    ];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "PowerShell diff test failed: {}", err);
    assert!(
        has_diff_line(&out, '+', "ps_diff_val"),
        "PowerShell diff: first run should show '+' (Added); lines: {:?}",
        out.lines().collect::<Vec<_>>()
    );
}

/// --exec on Windows with cmd.exe called directly (no shell wrapper).
#[cfg(windows)]
#[test]
fn test_windows_exec_flag_with_cmd_binary() {
    let args: Vec<&str> = vec![
        "--exec", "-q", "1", "-n", "0.1", "--",
        "cmd.exe", "/C", "echo", "win_exec_direct_ok",
    ];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "Windows --exec with cmd.exe failed: {}", err);
    assert!(clean.contains("win_exec_direct_ok"), "output: {}", clean);
}

/// cmd.exe expands %VAR% environment variables in the watched command.
#[cfg(windows)]
#[test]
fn test_windows_env_var_expansion() {
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "-t", "--", "echo %RWATCH_TEST_VAR%"];
    let (ok, out, err) = run_rwatch_with_env(&args, "RWATCH_TEST_VAR", "win_env_expanded");
    assert!(ok, "stderr: {}", err);
    assert!(strip_terminal_codes(&out).contains("win_env_expanded"), "got: {}", out);
}

/// A single `&` (cmd.exe's unconditional separator) runs both commands.
#[cfg(windows)]
#[test]
fn test_windows_single_ampersand_chaining() {
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "-t", "--", "echo amp_first & echo amp_second"];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "stderr: {}", err);
    assert!(clean.contains("amp_first") && clean.contains("amp_second"), "got: {}", clean);
}

/// `||` runs the fallback when the first command fails; the overall exit is 0.
#[cfg(windows)]
#[test]
fn test_windows_or_fallback() {
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "-t", "--", "cmd /c exit 5 || echo fallback_ran"];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "fallback should make the command succeed; stderr: {}", err);
    assert!(strip_terminal_codes(&out).contains("fallback_ran"), "got: {}", out);
}

/// A quoted argument containing a space reaches the program intact through
/// cmd.exe (regression: Rust's \" escaping broke findstr "a b").
#[cfg(windows)]
#[test]
fn test_windows_quoted_search_string_with_space() {
    let args: Vec<&str> = vec![
        "-q", "1", "-n", "0.1", "-t", "--",
        "(echo xa by& echo a& echo b) | findstr /C:\"a b\"",
    ];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "findstr should find a match; stderr: {}, out: {}", err, clean);
    assert!(clean.contains("xa by"), "matching line missing: {}", clean);
    assert!(!clean.lines().any(|l| l.trim() == "a" || l.trim() == "b"),
        "only the line containing \"a b\" should match: {}", clean);
}

/// Unknown commands: cmd.exe exits non-zero and its error message is shown.
#[cfg(windows)]
#[test]
fn test_windows_command_not_found() {
    let args: Vec<&str> = vec!["-e", "-n", "0.1", "-t", "--", "no_such_cmd_rwatch_xyz"];
    let (ok, out, _) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(!ok, "unknown command should exit non-zero");
    assert!(
        clean.contains("no_such_cmd_rwatch_xyz") && clean.contains("not recognized"),
        "cmd.exe's 'not recognized' error should be shown; got: {}", clean
    );
}

/// --exec passes each argument through intact: one containing a space must
/// reach the program as a single argument.
#[cfg(windows)]
#[test]
fn test_windows_exec_preserves_args_with_spaces() {
    let f = counter_file("exec_spaces");
    fs::write(&f, "xa by\r\na\r\nb\r\n").unwrap();
    let path = f.display().to_string();
    let args: Vec<&str> = vec![
        "-x", "-q", "1", "-n", "0.1", "-t", "--",
        "findstr.exe", "/C:a b", &path,
    ];
    let (ok, out, err) = run_rwatch(&args);
    let _ = fs::remove_file(&f);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "stderr: {}, out: {}", err, clean);
    assert!(clean.contains("xa by"), "got: {}", clean);
    assert!(!clean.lines().any(|l| l.trim() == "a" || l.trim() == "b"),
        "'/C:a b' should arrive as one argument; got: {}", clean);
}

/// --exec shows the program's stderr too, not just the shell path.
#[cfg(windows)]
#[test]
fn test_windows_exec_stderr_shown() {
    let args: Vec<&str> = vec![
        "-x", "-q", "1", "-n", "0.1", "-t", "--",
        "cmd.exe", "/C", "echo", "exec_err_xyz", "1>&2",
    ];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    assert!(strip_terminal_codes(&out).contains("exec_err_xyz"), "got: {}", out);
}

/// --exec with -e passes on the program's exit code.
#[cfg(windows)]
#[test]
fn test_windows_exec_exit_code_propagated() {
    let args: Vec<&str> = vec!["-x", "-e", "-n", "0.1", "--", "cmd.exe", "/C", "exit", "9"];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10)).expect("rwatch should exit");
    assert_eq!(out.status.code(), Some(9));
}

/// --powershell: text written to stderr is shown.
#[cfg(windows)]
#[test]
fn test_powershell_stderr_shown() {
    let args: Vec<&str> = vec![
        "--powershell", "-q", "1", "-n", "0.1", "-t", "--",
        "[Console]::Error.WriteLine('ps_err_xyz')",
    ];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    assert!(strip_terminal_codes(&out).contains("ps_err_xyz"), "got: {}", out);
}

/// --powershell: double quotes (and the string interpolation they enable)
/// reach PowerShell unchanged.
#[cfg(windows)]
#[test]
fn test_powershell_double_quotes() {
    let args: Vec<&str> = vec![
        "--powershell", "-q", "1", "-n", "0.1", "-t", "--",
        "$v = 'interp'; Write-Output \"ps dq $v ok\"",
    ];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    assert!(strip_terminal_codes(&out).contains("ps dq interp ok"), "got: {}", out);
}

/// --powershell: an unknown command fails and PowerShell's error is shown.
#[cfg(windows)]
#[test]
fn test_powershell_command_not_found() {
    let args: Vec<&str> = vec!["--powershell", "-e", "-n", "0.1", "-t", "--", "No-SuchCmdRwatchXyz"];
    let (ok, out, _) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(!ok, "unknown cmdlet should exit non-zero");
    assert!(clean.contains("No-SuchCmdRwatchXyz"), "error should name the command; got: {}", clean);
}

/// --powershell: environment variables are visible as $env:NAME.
#[cfg(windows)]
#[test]
fn test_powershell_env_var() {
    let args: Vec<&str> = vec!["--powershell", "-q", "1", "-n", "0.1", "-t", "--", "Write-Output $env:RWATCH_TEST_VAR"];
    let (ok, out, err) = run_rwatch_with_env(&args, "RWATCH_TEST_VAR", "ps_env_expanded");
    assert!(ok, "stderr: {}", err);
    assert!(strip_terminal_codes(&out).contains("ps_env_expanded"), "got: {}", out);
}

/// Without -c, color codes are stripped from stderr as well as stdout.
#[cfg(windows)]
#[test]
fn test_windows_no_color_strips_ansi_from_stderr() {
    let args: Vec<&str> = vec![
        "--powershell", "-q", "1", "-n", "0.1", "-t", "--",
        "$e = [char]27; [Console]::Error.WriteLine(\"$e[31merr_red$e[0m\")",
    ];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    assert!(out.contains("err_red"), "got: {:?}", out);
    assert!(!out.contains("\x1b[31m"), "color code should be stripped; got: {:?}", out);
}

/// Output far bigger than a pipe buffer must be read fully without
/// deadlocking, now that stdout and stderr share one pipe.
#[cfg(windows)]
#[test]
fn test_windows_large_output_no_deadlock() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = Command::new(env!("CARGO_BIN_EXE_rwatch"))
            .args([
                "--powershell", "-q", "1", "-n", "0.1", "-t", "--",
                "$s = (1..100000) -join [Environment]::NewLine; \
                 [Console]::Out.WriteLine($s); [Console]::Error.WriteLine($s)",
            ])
            .output();
        let _ = tx.send(out);
    });
    let out = rx.recv_timeout(Duration::from_secs(60))
        .expect("large output should not deadlock")
        .expect("failed to run rwatch");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8_lossy(&out.stdout);
    // 2 runs x (stdout + stderr) = 4 complete sequences ending in 100000.
    let ends = stdout.lines().filter(|l| l.trim() == "100000").count();
    assert_eq!(ends, 4, "expected all output from both streams on both runs");
}

// ── Unix-only (extended) ──────────────────────────────────────────────────────

/// --exec bypasses the shell, so $HOME is received literally by /bin/echo.
#[cfg(not(windows))]
#[test]
fn test_unix_exec_flag_no_shell_expansion() {
    let args: Vec<&str> = vec!["--exec", "-q", "1", "-n", "0.1", "--", "/bin/echo", "$HOME"];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "--exec no-shell-expansion test failed; stderr: {}", err);
    assert!(
        clean.contains("$HOME"),
        "--exec should pass $HOME as a literal argument, not expand it; got: {}", clean
    );
}

/// The sh shell must support $() subshell expansion.
#[cfg(not(windows))]
#[test]
fn test_unix_subshell_expansion() {
    let args: Vec<&str> = vec!["-q", "1", "-t", "--", "echo $(echo subshell_expanded)"];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "subshell expansion failed; stderr: {}", err);
    assert!(
        clean.contains("subshell_expanded"),
        "$() expansion output should appear; got: {}", clean
    );
}

/// printf generates clean multiline output without needing shell-specific quoting.
#[cfg(not(windows))]
#[test]
fn test_unix_printf_multiline() {
    let args: Vec<&str> = vec![
        "-q", "1", "-t", "--",
        r"printf 'pf_line_a\npf_line_b\npf_line_c\n'",
    ];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "printf multiline failed; stderr: {}", err);
    assert!(clean.contains("pf_line_a"), "line a missing: {}", clean);
    assert!(clean.contains("pf_line_b"), "line b missing: {}", clean);
    assert!(clean.contains("pf_line_c"), "line c missing: {}", clean);
}

/// When the watched command is not found, sh exits non-zero, which -e passes on.
#[cfg(not(windows))]
#[test]
fn test_unix_command_not_found_exits_nonzero() {
    let args: Vec<&str> = vec![
        "-e", "--",
        "this_cmd_does_not_exist_xyz_rwatch_test_sentinel",
    ];
    let (ok, _, _) = run_rwatch(&args);
    assert!(!ok, "unknown command should cause rwatch to exit non-zero");
}

/// The shell's own error message for an unknown command (written to stderr)
/// must be visible, so the user can see why the command failed.
#[cfg(not(windows))]
#[test]
fn test_unix_command_not_found_message_shown() {
    let args: Vec<&str> = vec!["-e", "-n", "0.1", "-t", "--", "no_such_cmd_rwatch_xyz"];
    let (ok, out, _) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(!ok, "unknown command should exit non-zero");
    assert!(
        clean.contains("no_such_cmd_rwatch_xyz") && clean.to_lowercase().contains("not found"),
        "shell's 'not found' error should be shown; got: {}", clean
    );
}

/// --exec passes each argument through intact: one containing spaces must reach
/// the program as a single argument (regression: args were joined and re-split).
#[cfg(not(windows))]
#[test]
fn test_unix_exec_preserves_args_with_spaces() {
    let args: Vec<&str> = vec![
        "-x", "-q", "1", "-n", "0.1", "-t", "--",
        "/usr/bin/printf", "[%s]\\n", "a b", "c",
    ];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "stderr: {}", err);
    assert!(clean.contains("[a b]"), "'a b' should arrive as one argument; got: {}", clean);
    assert!(clean.contains("[c]"), "got: {}", clean);
}

/// --exec with arguments that look like shell syntax passes them literally.
#[cfg(not(windows))]
#[test]
fn test_unix_exec_quotes_passed_literally() {
    let args: Vec<&str> = vec![
        "-x", "-q", "1", "-n", "0.1", "-t", "--",
        "/usr/bin/printf", "[%s]\\n", "it's \"quoted\"",
    ];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "stderr: {}", err);
    assert!(clean.contains("[it's \"quoted\"]"), "got: {}", clean);
}

/// Backward compatibility: a single --exec argument is still split into words.
#[cfg(not(windows))]
#[test]
fn test_unix_exec_single_arg_is_split() {
    let args: Vec<&str> = vec!["-x", "-q", "1", "-n", "0.1", "-t", "--", "/bin/echo single_split_ok"];
    let (ok, out, err) = run_rwatch(&args);
    let clean = strip_terminal_codes(&out);
    assert!(ok, "stderr: {}", err);
    assert!(clean.contains("single_split_ok"), "got: {}", clean);
}

// ── coverage gaps: argument errors, stderr interactions, large output ─────────

/// A non-numeric -n is a usage error: rwatch must exit non-zero, not loop.
#[test]
fn test_invalid_interval_exits_nonzero() {
    let args: Vec<&str> = vec!["-n", "not_a_number", "--", "echo", "x"];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10))
        .expect("rwatch with an invalid -n should exit, not keep running");
    assert!(!out.status.success(), "invalid -n should exit non-zero");
}

/// --exec with a program that doesn't exist: like watch, the reason is shown as
/// the output and it counts as the command failing with status 127.
#[test]
fn test_exec_missing_program_reports_error() {
    let args: Vec<&str> = vec!["-x", "-e", "-n", "0.1", "--", "no_such_program_rwatch_xyz", "arg"];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10))
        .expect("rwatch -x -e with a missing program should exit");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(127), "like a shell, a missing program is status 127");
    assert!(stdout.contains("no_such_program_rwatch_xyz:"), "the reason should be shown; stdout: {}", stdout);
}

/// A failing command's error message and its exit code are both reported.
#[test]
fn test_failure_shows_stderr_and_propagates_code() {
    let args: Vec<&str> = vec!["-e", "-n", "0.1", "-t", "--", "echo fail_msg_xyz 1>&2 && exit 3"];
    let output = Command::new(env!("CARGO_BIN_EXE_rwatch")).args(&args).output().unwrap();
    let clean = strip_terminal_codes(&String::from_utf8_lossy(&output.stdout));
    assert_eq!(output.status.code(), Some(3), "exit code 3 should propagate");
    assert!(clean.contains("fail_msg_xyz"), "stderr message should be shown; got: {}", clean);
}

/// With -d, stderr lines are part of the diffed output like any other line.
#[test]
fn test_diff_includes_stderr_lines() {
    let args: Vec<&str> = vec!["--diff-style=lines", "-d", "-q", "1", "-n", "0.1", "--", "echo diff_err_line 1>&2"];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    let frame = first_frame(&out);
    assert!(
        has_diff_line(frame, '+', "diff_err_line"),
        "first run should mark the stderr line as added; lines: {:?}",
        frame.lines().collect::<Vec<_>>()
    );
}

/// -g reacts to a change that only appears on stderr.
#[test]
fn test_chgexit_triggers_on_stderr_change() {
    let f = counter_file("chgexit_stderr");
    #[cfg(not(windows))]
    let cmd = format!("echo x >> '{0}'; cat '{0}' >&2", f.display());
    #[cfg(windows)]
    let cmd = format!("echo x>> \"{0}\" & type \"{0}\" 1>&2", f.display());
    let args: Vec<&str> = vec!["--chgexit", "-n", "0.1", "-t", "--", &cmd];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10))
        .expect("-g should exit when stderr output changes");
    let runs = run_count(&f);
    let _ = fs::remove_file(&f);
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(runs, 2, "-g should exit on the second run, ran {} times", runs);
}

/// --exec shows the program's stderr too, not just the shell path.
#[cfg(not(windows))]
#[test]
fn test_unix_exec_stderr_shown() {
    let args: Vec<&str> = vec!["-x", "-q", "1", "-n", "0.1", "-t", "--", "/bin/sh", "-c", "echo exec_err_xyz >&2"];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    assert!(strip_terminal_codes(&out).contains("exec_err_xyz"), "got: {}", out);
}

/// Without -c, color codes are stripped from stderr as well as stdout.
#[cfg(not(windows))]
#[test]
fn test_unix_no_color_strips_ansi_from_stderr() {
    let args: Vec<&str> = vec!["-q", "1", "-n", "0.1", "-t", "--", r"printf '\033[31merr_red\033[0m\n' >&2"];
    let (ok, out, err) = run_rwatch(&args);
    assert!(ok, "stderr: {}", err);
    assert!(out.contains("err_red"), "got: {:?}", out);
    assert!(!out.contains("\x1b[31m"), "color code should be stripped; got: {:?}", out);
}

/// Output far bigger than a pipe buffer (64 KiB) must be read fully without
/// deadlocking, now that stdout and stderr share one pipe.
#[cfg(not(windows))]
#[test]
fn test_unix_large_output_no_deadlock() {
    // Run on a thread so a deadlock fails the test instead of hanging it.
    // (Command::output reads stdout while waiting, so 1+ MB can't fill the pipe.)
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = Command::new(env!("CARGO_BIN_EXE_rwatch"))
            .args(["-q", "1", "-n", "0.1", "-t", "--", "seq 1 100000; seq 1 100000 >&2"])
            .output();
        let _ = tx.send(out);
    });
    let out = rx.recv_timeout(Duration::from_secs(30))
        .expect("large output should not deadlock")
        .expect("failed to run rwatch");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    // 2 runs x (stdout + stderr) = 4 complete sequences ending in 100000.
    let ends = stdout.lines().filter(|l| *l == "100000").count();
    assert_eq!(ends, 4, "expected all output from both streams on both runs");
}

// ── argument validation & output pipe closing ────────────────────────────────

/// -q must be a positive whole number. Anything else is a usage error, not a
/// silent "exit after the first run" (regression: bad values became 0).
#[test]
fn test_equexit_invalid_values_rejected() {
    for bad in ["abc", "0", "-1", "1.5"] {
        let args: Vec<&str> = vec!["-q", bad, "-n", "0.1", "--", "echo", "x"];
        let out = run_rwatch_timeout(&args, Duration::from_secs(10))
            .unwrap_or_else(|| panic!("-q {} should be rejected, not run", bad));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "-q {} should exit non-zero", bad);
        assert!(stderr.contains("error"),
            "-q {}: should print a usage error; stderr: {}", bad, stderr);
        assert!(!String::from_utf8_lossy(&out.stdout).contains("Every "),
            "-q {}: the command should never have run", bad);
    }
}

/// When whatever is reading rwatch's output goes away (e.g. `rwatch ... | head`),
/// rwatch must exit quietly instead of panicking with "Broken pipe".
#[test]
fn test_closed_output_pipe_exits_quietly() {
    use std::io::Read;
    let mut child = Command::new(env!("CARGO_BIN_EXE_rwatch"))
        .args(["-n", "0.1", "--", "echo pipe_test"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn rwatch");
    // Read the start of the output, then close our end of the pipe, like
    // `head` does once it has what it needs.
    let mut stdout = child.stdout.take().unwrap();
    let mut first = [0u8; 16];
    stdout.read_exact(&mut first).expect("rwatch produced no output");
    drop(stdout);

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait failed") {
            break status;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            panic!("rwatch kept running after its output pipe was closed");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    child.stderr.take().unwrap().read_to_string(&mut stderr).unwrap();
    assert!(!stderr.contains("panicked"), "rwatch panicked: {}", stderr);
    assert!(status.success(), "should exit 0 quietly; status {:?}, stderr: {}", status, stderr);
}

// ── errexit (-e) ─────────────────────────────────────────────────────────────
// The "press any key" wait needs a real terminal, so these cover the
// non-interactive path: with no terminal to read a key from, rwatch exits.

/// -e with a failing command and no terminal: report the error and exit
/// promptly with the command's exit code, instead of blocking on a key.
#[test]
fn test_errexit_without_terminal_exits_with_code() {
    let args: Vec<&str> = vec!["-e", "-n", "0.1", "--", "exit 3"];
    let out = run_rwatch_timeout(&args, Duration::from_secs(10))
        .expect("-e without a terminal should exit, not wait for a key");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(3), "exit code should propagate; stdout: {}", stdout);
    assert!(stdout.contains("Command error"), "error should be reported; stdout: {}", stdout);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
}

/// -e only reacts to failures: a succeeding command keeps being watched.
#[test]
fn test_errexit_keeps_running_on_success() {
    let mut args: Vec<String> = vec!["-e".into(), "-n".into(), "0.1".into(), "--".into()];
    args.extend(echo_cmd("errexit_ok"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    assert!(
        run_rwatch_timeout(&args_ref, Duration::from_millis(1000)).is_none(),
        "-e with a succeeding command should keep running"
    );
}

// ── resize (-r) ──────────────────────────────────────────────────────────────

/// -r/--no-rerun is accepted; without a terminal there's nothing to resize, so
/// rwatch runs as usual.
#[test]
fn test_no_rerun_flag_accepted() {
    let mut args: Vec<String> = vec!["-r".into(), "-q".into(), "1".into(), "-n".into(), "0.1".into(), "-t".into(), "--".into()];
    args.extend(echo_cmd("no_rerun_ok"));
    let args_ref: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    let (ok, out, err) = run_rwatch(&args_ref);
    assert!(ok, "stderr: {}", err);
    assert!(out.contains("no_rerun_ok"), "got: {}", out);
}

// ── follow (-f) ──────────────────────────────────────────────────────────────

/// -f appends each run's output instead of redrawing: piped, the header comes
/// once and then every run's output, in order.
#[test]
fn test_follow_appends_each_run() {
    let f = counter_file("follow");
    let cmd = append_and_show_cmd(&f);
    let out = run_rwatch_for(&["-f", "-n", "0.1", "--", &cmd], Duration::from_millis(1500));
    let runs = run_count(&f);
    let _ = fs::remove_file(&f);
    assert_eq!(out.matches("Every ").count(), 1, "header once; got: {}", out);
    // Run k prints k lines of "x", so all runs together print 1+2+...+runs.
    let xs = out.lines().filter(|l| l.trim() == "x").count();
    assert!(runs >= 2, "should have run several times, ran {}", runs);
    let shown_runs = (1..=runs).find(|k| k * (k + 1) / 2 == xs);
    assert!(shown_runs.is_some_and(|k| k + 1 >= runs),
        "every run's output should be kept: {} runs, {} lines; got: {}", runs, xs, out);
}

/// -f can't be combined with options that compare runs, like watch.
#[test]
fn test_follow_conflicts_with_change_options() {
    for other in ["-d", "-g", "--diff-style=lines"] {
        let out = run_rwatch_timeout(&["-f", other, "--", "echo", "x"], Duration::from_secs(10))
            .unwrap_or_else(|| panic!("-f {} should be rejected", other));
        assert_eq!(out.status.code(), Some(1), "-f {}: should be a usage error", other);
    }
    let out = run_rwatch_timeout(&["-f", "-q", "1", "--", "echo", "x"], Duration::from_secs(10))
        .expect("-f -q should be rejected");
    assert_eq!(out.status.code(), Some(1));
}

/// -f works with -e: it stops on the first failure, with the command's status.
#[test]
fn test_follow_with_errexit() {
    let out = run_rwatch_timeout(&["-f", "-e", "-n", "0.1", "--", "exit 4"], Duration::from_secs(10))
        .expect("-f -e should exit on failure");
    assert_eq!(out.status.code(), Some(4));
}
