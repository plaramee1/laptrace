# Packaging (#256)

`.github/workflows/release.yml` builds two packages on a `v*` tag (or by hand,
Actions → Release packages → Run workflow) and uploads them as the run's
artifacts. It publishes nothing and uses no secret, so it is safe on forks.

| package | contents |
|---|---|
| `laptrace-<ver>-windows-x64.zip` | `laptrace-server.exe`, `laptrace-bridge.exe`, `web/`, `ml/`, `voice/`, `csp-app-laptrace/`, `install.ps1`, `start-laptrace.cmd/.ps1`, `setup-venv.ps1`, `uninstall.ps1`, `README.txt` |
| `laptrace-<ver>-linux-x64.tar.gz` | `laptrace-server`, `laptrace-bridge.exe` (for the Proton session), `web/`, `ml/`, `voice/`, `csp-app-laptrace/`, `README.txt` |

The server serves `web/` beside its exe when it is there (`firstrun::packaged_web_dir`),
so the packages need no `--web-dir`.

Build locally: `packaging/windows/package.ps1 -Version v0.2.0` (on Windows, after the
release builds) or `packaging/linux/package.sh v0.2.0` (needs the windows-gnu bridge).

Publish (by hand, after checking the artifacts):

```sh
gh run download <run-id> -D /tmp/laptrace-release
gh release create v0.2.0 /tmp/laptrace-release/*/*
```

## Windows install

`install.ps1` (no admin): Start menu entry, a Startup-folder shortcut that runs
`start-laptrace.cmd -NoBrowser` at logon, then starts laptrace. `start-laptrace.ps1`
runs the server (`--web-dir` the package's `web/`, `LAPTRACE_ML_DIR` its `ml/`),
the voice sidecar when `%LOCALAPPDATA%\laptrace\venv-voice` is installed, and a
bridge for each game as it starts (`--wait-for`, so each exits 10 s after its
game). The first visit lands on `#/firstrun` (`crates/server/src/firstrun.rs`,
`web/src/firstrun.ts`): detected games and Steam libraries, folder overrides saved
to `setup.json` and applied as `LAPTRACE_*` variables at the next start, and the
one-click venv installs (`venv-voice`, `venv-ml`).

Not done: a signed installer (MSI/Inno). The zip plus `install.ps1` is the installer for now.
