# Changelog

All notable changes to rwatch are listed here.

## [0.3.0] - 2026-12-22

rwatch now does everything procps `watch` does: `-f/--follow`, the Space,
`q` and `s` keys, re-running on resize (`-r`), screenshots (`-s`) and
`-C`. `-d`, the header and the exit status also work like `watch` now.
Some of these change existing behavior, so check **Changed** before
upgrading.

### Changed
- **Exit status matches `watch`.** rwatch exits `0` however it stops, even if
  the last run failed. Only `-e/--errexit` exits with the command's status.
  Usage errors exit `1` (was `2`). Scripts that relied on rwatch passing on the
  command's status should add `-e`.
- **`-d/--differences` now highlights changes like `watch`.** Characters that
  differ from the previous run are shown in reverse video, and nothing is
  highlighted on the first run. With `-d=permanent`, every position that has
  changed since the first run stays highlighted. The previous `+`/`-` line
  markers are still available with `--diff-style=lines`.
- **The header matches `watch`.** It now shows the hostname and date, as
  `hostname: Tue Dec 22 14:03:00 2026`, against the right edge of the screen.
  A long command is cut to make room for it, ending in `…`. The date was
  `2026-12-22 14:03:00`. A second line, as in current `watch`, shows how long
  the last run took and its exit status, e.g. `in 0.012s (0)`.
- **Intervals are parsed like `watch`.** `-n` and `WATCH_INTERVAL` accept
  `,` as well as `.` as the decimal point, and are capped at 31 days. An
  invalid `WATCH_INTERVAL` is now an error; it used to be ignored.
- **`-x` with a program that can't be started keeps watching**, showing the
  reason as the output with status 127, like `watch`. It used to stop rwatch.

### Added
- **`-f/--follow`, like `watch`.** Each run's output scrolls in below the
  last, like `tail -f`, under a header that keeps updating. It can't be
  combined with `-d`, `-g` or `-q`. When piped, the header is printed once,
  then each run's output.
- **Space and `q` keys, like `watch`.** While waiting for the next run, press
  Space to run the command again right away, or `q` to quit.
- **Screenshots with the `s` key and `-s/--shotsdir`, like `watch`.** The
  visible output is saved as plain text to `watch_YYYYmmdd-HHMMSS` in the
  current directory, or the `-s` directory.
- **`-C/--no-color`, like `watch`**, to turn colors off again after `-c`
  (e.g. in an alias).
- **`COLUMNS` and `LINES` are set for the command** to the terminal's size,
  like `watch`, so programs such as `ls` fit their output to the screen.
- **Re-run on resize, and `-r/--no-rerun`, like `watch`.** Resizing the
  terminal runs the command again so its output fits. With `-r`, the last
  output is redrawn at the new size instead.
- **`-v` prints the version**, like `watch` (`-V` still works).

## [0.2.0] - 2026-12-16

This release makes rwatch behave much more like `watch`. Several defaults
changed, so check **Changed** before upgrading.

### Changed
- **Long lines now wrap by default.** Before, they were cut off with `…`,
  which is what `watch -w` does. `-w/--no-wrap` now cuts lines at the screen
  width (it previously did nothing).
- **stderr is shown.** The command's stdout and stderr are displayed together,
  in the order they were written, like `watch`. Before, stderr was dropped, so
  error messages (compiler errors, "command not found") never appeared.
- **`-x/--exec` passes each argument as-is.** Arguments containing spaces,
  quotes or backslashes are no longer split or altered. A single argument
  (`rwatch -x -- "ls -l"`) is still split into words, as before.
- **`-e/--errexit` waits for any key**, not just Enter, and shows the exit
  status in a prompt on the bottom row. Without a terminal (e.g. in a script)
  it reports the error and exits with the command's status instead of waiting.
- **`-q/--equexit` must be a whole number of 1 or more.** Invalid values are
  now an error; they used to be treated as 0.
- Requires Rust 1.87 or newer to build.

### Fixed
- `-g/--chgexit` exited right after the first run. It now exits only when the
  output differs from the previous run.
- `-q/--equexit` exited one run early when the command printed nothing.
- Shorter output left the ends of longer previous lines on screen.
- Output taller than the terminal scrolled the screen and pushed the title off.
  Output is now cut at the bottom of the screen, and the title stays on one row.
- `-e/--errexit` exited when the terminal was resized.
- On Windows, commands containing double quotes failed
  (e.g. `rwatch -- findstr "two words" file.txt`).
- Piping rwatch's output into a command that exits early (`rwatch ... | head`)
  crashed with a "Broken pipe" panic. rwatch now exits quietly.
- Wide characters (e.g. CJK), tabs and color codes are measured correctly when
  wrapping and cutting lines.

### Added
- Continuous integration on Linux, macOS and Windows.

## [0.1.4] and earlier

See the [git history](https://github.com/davidhfrankelcodes/rwatch/commits/main).

[0.2.0]: https://github.com/davidhfrankelcodes/rwatch/compare/94bb397...v0.2.0
[0.1.4]: https://crates.io/crates/rwatch/0.1.4
