---
title: Logs and crash reports
description: Find HEXE's log files, log more detail with --debug, and read a crash report.
sidebar:
  order: 95
---

You will find HEXE's log files, turn on more detail when something misbehaves, and find the crash report HEXE writes if it ever fails.

![Settings, Logging section, marked restart: Log level with the choices error, warn, info (selected), debug and trace; the footer says "Default info · not in config.toml · restart · HEXE_LOG and --debug win over this".](../../assets/shots/cfg-logging.svg)

## Where the logs are

HEXE never writes diagnostics to the terminal while it runs. It writes them to a daily log file instead:

| System | Log files |
|---|---|
| Linux | `~/.local/state/hexe/logs/hexe.YYYY-MM-DD.log` |
| macOS and Windows | `logs/` in HEXE's local data directory |

A new file starts each day and HEXE keeps the last seven. The log and crash directories are private to your user (mode 0700, crash reports 0600). Logs live in the data directory, not the config directory, and `--data-dir` does not move them: only `--log-dir` does.

If the log directory cannot be used, HEXE prints a warning before the interface starts and runs without a log file.

## Steps: log more detail

1. Choose how much to log. Any one of these works; the first one present wins:
   - The `HEXE_LOG` environment variable, a filter for full control:

     ```sh
     HEXE_LOG=hexe=trace,info hexe
     ```

     An invalid value is ignored, with a warning in the log.
   - `--debug`, which logs HEXE's own modules at debug level:

     ```sh
     hexe --debug
     ```

   - `[logging] level` in `config.toml`, or Settings › Logging (<kbd>Ctrl</kbd>+<kbd>G</kbd>, <kbd>e</kbd>, then <kbd>n</kbd>): `error`, `warn`, `info` (the default), `debug` or `trace`. It is read at startup, so restart HEXE after changing it.

     ```toml
     [logging]
     level = "debug"
     ```

2. To keep the files somewhere easy to find, add `--log-dir`:

   ```sh
   hexe --debug --log-dir ./hexe-logs
   ```

   The log files go into that directory and crash reports into its `crash/` folder.

3. Reproduce the problem, quit HEXE, and open the newest `hexe.*.log` file.

## Crash reports

If HEXE ever fails, it first restores your terminal (raw mode, alternate screen, mouse capture and the window title, the same as on a normal exit), then writes a report and prints its path on stderr:

```text
hexe: crash report written to /home/you/.local/state/hexe/crash/crash-<UTC timestamp>.txt
```

Reports go to `crash/` in the data directory (`~/.local/state/hexe/crash/` on Linux), or to `<log dir>/crash/` with `--log-dir`. Each one holds the error message, where it happened, the thread, a backtrace, the HEXE version, the operating system and the last 50 lines of the log. HEXE writes at most eight reports per run, so a chain of failures cannot fill the folder.

Check a report before you share it: the log lines can name hosts and paths from your project.

## Result

You know where to look: the daily log for what HEXE did, and a crash report with the log's last lines if it failed.

## Next

- [Configuration files](/docs/guides/workspace/config-files)
- [Command-line options](/docs/reference/cli)

<!-- covers: logging.* -->
