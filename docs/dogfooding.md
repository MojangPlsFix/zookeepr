# Dogfooding: developing zookeepr inside zookeepr

## Setup

- **Daily driver**: the released alpha, installed with `dist/install.sh` (Linux) or `dist/install.ps1` (Windows). Your
  terminals and agents run here.
- **Dev builds**: `just dev` (Linux, WSLg) or `ci/win.sh launch` (Windows from WSL). Each runs with its own
  `ZOOKEEPR_HOME` (`.dev-home`, `%LOCALAPPDATA%\zookeepr-dev-home`), so its cores, holders, terminals and state are
  separate from the daily driver's.
- Never install a dev build over the daily driver. Test an installer against a throwaway `HOME` or
  `LOCALAPPDATA` (`just installers-check` does).
- Updating the daily driver, by hand (the install command again) or with **Update now**, replaces the program files and
  restarts the app. Cores, PTY holders and terminals keep running; the app then offers `Restart core`, which keeps them too.
- A dev instance never looks for updates. To try the update itself, install a build into a throwaway folder and start it
  with its own `ZOOKEEPR_HOME` and `ZOOKEEPR_UPDATE_URL=http://127.0.0.1:<port>`: a server with the release list at
  `/releases` (GitHub's JSON) and the files at `/download/v<version>/<file>`. `just e2e E2E-36` does this on Linux.
- Keep Orca (or your previous terminal) installed for the first weeks, so you can recover if an alpha breaks.

## Isolation rules

- Every `just` recipe and `ci/win.sh launch` drop the variables of the zookeepr terminal you run them in
  (`ZOOKEEPR_SOCKET`, `ZOOKEEPR_TERMINAL_ID`, `ZOOKEEPR_ENV`, `ZOOKEEPR_BIN_DIR`) and remove its bin dir from `PATH`, so
  a dev build never talks to the core hosting your terminal. If you run a dev `zookeepr` without `just`, clear them
  first: an explicit `ZOOKEEPR_SOCKET` wins over `ZOOKEEPR_HOME`.
- Tests use their own homes under `target/zk/` (or `/tmp/zk`, `C:\zkt`) and never the daily driver's.
- `just dogfood-check` proves this. It starts a canary instance, runs the dev workflows with the canary terminal's
  variables, then checks that the canary saw no connection, lost no process and had no file changed.

- `zookeepr` is on every terminal's `PATH` as the daily driver's command: in a distro and on Linux the link `~/.local/bin/zookeepr`, on
  Windows the install folder in the user's `Path`. Name a dev build by its path (`target/debug/zookeepr`) or use `just`: the bare name is never the one you built.

## Safe inside a zookeepr terminal

- Builds, `just test-unit`, `just test-int`, `just e2e`, `just ui-test`, `just dev`, `ci/win.sh …`.
- `zookeepr core restart`: the PTY holder keeps every terminal running while the core is replaced.
- `[resume] harness_hooks = false` in a dev instance: a session hook that the dev instance set up stays while another zookeepr instance
  on the machine still keeps it, so the daily driver's terminals keep reporting their agents' sessions.

## Not safe

- `zookeepr core stop` against the instance hosting your terminal ends every terminal of that instance, the one you
  typed it in too. They come back at the next start, but programs and turns under way are lost, and with `--no-resume` nothing
  comes back. Inside such a terminal it is refused unless you add `--force`. `Quit zookeepr` in the tray does the same.
- `install.sh --uninstall --purge` inside a terminal of that install: refused unless you add `--force`, for the same
  reason. On Windows, uninstalling refuses while the app runs.
- Killing processes by name (`pkill zookeepr`): that kills the daily driver too. Stop only process IDs you started.
