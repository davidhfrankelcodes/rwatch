# rwatch

A modern, cross-platform Rust alternative to `watch`, with color, diff, and more.

## Features
- Periodically runs a command and displays its output fullscreen (stdout and stderr together, like `watch`)
- Marks differences between runs with `+`/`-` (with `-d`/`--differences`)
- Optionally keeps all changes since first run (`-d=permanent`)
- Supports ANSI color output (`-c`/`--color`)
- Beeps on command failure (`-b`/`--beep`)
- Exits on error, output change, or unchanged output for N cycles
- Customizable interval (via `-n`, `--interval`, or `WATCH_INTERVAL` env)
- No-title, no-wrap, and direct exec modes

## Usage

```sh
rwatch [OPTIONS] -- command [args...]
```

### Common Options
- `-n, --interval <seconds>`: Set update interval (default: 2, or `$WATCH_INTERVAL`)
- `-p, --precise`: Keep a steady interval between run starts, even when the command takes a while
- `-d, --differences[=permanent]`: Mark lines added (`+`) or removed (`-`) since the previous run; with `=permanent`, compare against the first run instead
- `-c, --color`: Show ANSI color sequences
- `-b, --beep`: Beep if command exits non-zero
- `-e, --errexit`: Freeze on error and exit after key press
- `-g, --chgexit`: Exit when output changes from the previous run
- `-q, --equexit <cycles>`: Exit when output does not change for N cycles (N ≥ 1)
- `-t, --no-title`: Hide header
- `-w, --no-wrap`: Disable line wrapping (long lines are cut at the screen width)
- `-x, --exec`: Run the command directly instead of through a shell (each argument is passed as-is)
- `--powershell`: On Windows, run the command with PowerShell instead of `cmd.exe`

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
