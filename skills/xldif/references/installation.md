# Installing xldif

`xldif` is a single executable with no runtime dependencies; it does not need
Excel.

## From a release

A release carries one archive, for Windows x64. Download it from the
[latest release](https://github.com/cpaikr/xldif/releases/latest), extract
`xldif.exe`, and put it on `PATH`. Check with `xldif --version`. On other
platforms, build from source.

## From source

With a Rust toolchain (1.89 or later):

```bash
cargo install --locked --git https://github.com/cpaikr/xldif xldif-cli
```

or, in a checkout:

```bash
cargo build --release
```

and use `target/release/xldif` (`xldif.exe` on Windows).

## Updating

A release build adds an `advisories` entry with code `update_available` to
a successful command's JSON when a newer release is published; its message
says how to update this build. `xldif version --check` checks on request. In
its result, `installation` says how xldif was installed, `release.comparison`
is `newer` when there is a newer release, and `release.problems` says why a
check failed.

- From a release archive (`installation: release_archive`): run
  `xldif upgrade`. It downloads the newer archive, verifies its SHA-256
  and version, and replaces `xldif.exe` in place; `xldif upgrade --check`
  only reports what it would do. v0.1.0 has no `upgrade` command: download
  the archive and replace `xldif.exe` once by hand.
- From source (`installation: source`): rerun the `cargo install` command
  above with `--force --tag v<version>`. `xldif upgrade` refuses with
  `unmanaged_installation`.

xldif never updates itself without `xldif upgrade`. If an upgrade fails,
its `error.message` says whether the installation was left unchanged, and
`upgrade_recovery_required` names the one rename that restores it. If an
upgrade was killed and `xldif.exe` is missing, rename the
`.xldif-old-<pid>.exe` beside it back to `xldif.exe`.
`XLDIF_NO_UPDATE_CHECK=1` turns checks off; it does not affect
`xldif upgrade`, which asks GitHub only when run.

## After installing

Run `xldif --version`, then resume the task. A comparison failure with an
`error.code` (for example `unsupported_format` for an `.xlsb` file on a
machine without Excel) is not an installation problem; read its `hint`.
