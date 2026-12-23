# rwatch

A modern, cross-platform Rust alternative to `watch`, with color, diff, and more.

## Features
- Periodically runs a command and displays its output fullscreen (stdout and stderr together, like `watch`)
- Highlights what changed between runs in reverse video, like `watch` (`-d`/`--differences`), or marks changed lines with `+`/`-` (`--diff-style=lines`)
- Optionally keeps highlighting everything that has changed since the first run (`-d=permanent`)
- Supports ANSI color output (`-c`/`--color`)
- Beeps on command failure (`-b`/`--beep`)
- Exits on error, output change, or unchanged output for N cycles
- Customizable interval (via `-n`, `--interval`, or `WATCH_INTERVAL` env)
- No-title, no-wrap, follow (`-f`, like `tail -f`), and direct exec modes
- Re-runs the command when the terminal is resized (`-r` to turn off)
- Press Space to run the command right away, `q` to quit, or `s` to save a screenshot

## Usage

```sh
rwatch [OPTIONS] -- command [args...]
```

### Common Options
- `-n, --interval <seconds>`: Set update interval (default: 2, or `$WATCH_INTERVAL`). Kept between 0.1 seconds and 31 days; `.` or `,` works as the decimal point
- `-p, --precise`: Keep a steady interval between run starts, even when the command takes a while
- `-d, --differences[=permanent]`: Highlight characters that changed since the previous run in reverse video, like `watch`; with `=permanent`, anything that has changed since the first run stays highlighted
- `--diff-style <highlight|lines>`: How `-d` shows changes. `lines` marks added (`+`) and removed (`-`) lines instead (with `=permanent`, compared against the first run). Implies `-d`
- `-c, --color`: Show ANSI color sequences
- `-C, --no-color`: Don't show ANSI color sequences (the default); overrides an earlier `-c`
- `-b, --beep`: Beep if command exits non-zero
- `-e, --errexit`: Freeze on error and exit after key press, with the command's exit status
- `-f, --follow`: Scroll each run's output below the last one, like `tail -f`, instead of redrawing the screen (can't be combined with `-d`, `-g` or `-q`)
- `-g, --chgexit`: Exit when output changes from the previous run
- `-q, --equexit <cycles>`: Exit when output does not change for N cycles (N ≥ 1)
- `-t, --no-title`: Hide header
- `-s, --shotsdir <dir>`: Where the `s` key saves screenshots (default: the current directory)
- `-r, --no-rerun`: Don't run the command again when the terminal is resized; just redraw its last output
- `-w, --no-wrap`: Disable line wrapping (long lines are cut at the screen width)
- `-x, --exec`: Run the command directly instead of through a shell (each argument is passed as-is)
- `--powershell`: On Windows, run the command with PowerShell instead of `cmd.exe`
- `-v, --version`: Print the version (`-V` also works)

### Keys

While rwatch is waiting for the next run:

- `Space`: run the command again right away
- `q`: quit (Ctrl+C also works)
- `s`: save a screenshot of the output as plain text, named `watch_YYYYmmdd-HHMMSS`, in the current directory or the `-s` directory

When the terminal is resized, the command runs again so its output fits the new size, like `watch` (`-r` turns this off).

### Environment

- `WATCH_INTERVAL`: the default update interval, following the same rules as `-n`
- `COLUMNS` and `LINES` are set for the command to the terminal's size, like `watch`, so programs that fit their output to the screen (e.g. `ls`) do so

### Exit status

Like `watch`, rwatch exits with `0` however it stops (`q`, Ctrl+C, `-g`, `-q`), even if the command failed. With `-e`, it exits with the failing command's status. Usage errors exit `1`, and failures to run the command at all exit `2`.

### Examples

- Watch a directory listing, highlighting changes:
  ```sh
  rwatch -d -- ls -l
  ```
- Run a command every 5 seconds:
  ```sh
  rwatch -n 5 -- date
  ```
- Watch a command, beep on error:
  ```sh
  rwatch -b -- make test
  ```
- Use a custom interval from the environment:
  ```sh
  WATCH_INTERVAL=10 rwatch -- git status
  ```

## Compared to `watch`

rwatch supports all of procps `watch`'s options, keys and environment variables, and behaves the same way: the reverse-video `-d`, the header, the exit status, `-f`, screenshots and so on. On top of that, it:

- runs natively on Windows, with `cmd.exe` or PowerShell (`--powershell`)
- works when its output is piped or redirected, printing each update in turn
- can mark changed lines with `+`/`-` instead of highlighting (`--diff-style=lines`)
- with `-r`, redraws the last output at the new size when the terminal is resized, instead of leaving the screen blank until the next run

## Installation

### Install from crates.io

If you have Rust and Cargo installed, you can install the latest published version directly:

```sh
cargo install rwatch
```

### Build from source

Clone the repository and install using Cargo:

```sh
git clone https://github.com/davidhfrankelcodes/rwatch.git
cd rwatch
cargo install --path .
```

## License
MIT
