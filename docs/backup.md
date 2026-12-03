# Database backup (#203)

All lap history is one SQLite file, `~/.local/share/laptrace/laptrace.db` on the
game PC (on a RAID 0 array in the setup this was written for). A nightly backup
copies it, and a copy goes off the PC.

## What runs

`laptrace-backup.timer` (04:30, catches up after the PC was off) starts
`laptrace-backup.service`, which runs `laptrace-server backup`:

1. SQLite's online-backup API copies the database, opened read-only. The copy
   is consistent while the server writes.
2. `PRAGMA quick_check` on the copy, then gzip to
   `~/.local/share/laptrace/backups/laptrace-YYYYMMDD-HHMMSS.db.gz`
   (written as a hidden `.part` file, then renamed).
3. Rotation: the newest backup of each of the last 14 days, plus the newest of
   each of the last 8 weeks. Only `laptrace-YYYYMMDD-HHMMSS.db[.gz]` files are
   ever removed (the old uncompressed `.db` ones roll off the same way).
4. Remote copy, if a target is set: `rsync -a --delete` of the kept `.db.gz`
   files to it. On the far side only `laptrace-*.db.gz` files are added or
   removed; anything else in that folder is left alone.
5. `backups/status.json` records the run; the Health page reads it.

The deploy installs the units and enables the timer. Run one now:
`systemctl --user start laptrace-backup.service`, or **Back up now** on the
Health page. Log: `journalctl --user -u laptrace-backup -n 20`.

## Remote copy target

Set on the Health page (Backups → Remote copy), stored as the `backup_remote`
setting. Empty = local only, and the Health card says so (yellow).

- `host:folder` — rsync over ssh, e.g. `laptop:laptrace-backups` (a folder in the
  other computer's home, created on the first run). `host` is anything `ssh` on
  the game PC accepts: an alias from its `~/.ssh/config`, `user@name.local`, or an IP.
- `/absolute/folder` — a local or mounted folder (a NAS mount, another disk).

ssh runs from a systemd user service: no agent and no password prompts
(`BatchMode=yes`), so it needs a key without a passphrase. Unknown host keys are
accepted on first use. To send backups to another computer (here a laptop at
`you@laptop.local`):

1. On the other computer, allow ssh logins. If it runs macOS: System Settings →
   General → Sharing → Remote Login on.
2. On the game PC: `ssh-copy-id you@laptop.local` (the key is
   `~/.ssh/id_ed25519`), then check `ssh -o BatchMode=yes you@laptop.local true`
   prints nothing.
3. On the Health page, set `you@laptop.local:laptrace-backups` and press
   **Back up now**. The card turns green with "copied to …".

The other computer must be awake at 04:30 for the nightly copy; if it is not,
that night's copy fails (yellow card, the error shown), and the next run sends
every kept backup it is missing.

## Restore

`laptrace-server restore BACKUP NEW.db` unpacks a backup (`.db.gz` or `.db`)
into a **new** file, runs `PRAGMA integrity_check` and prints the lap count. It
refuses to write over an existing file (or one with a `-wal`/`-journal` beside
it), so it cannot touch the live database.

Check a backup without touching anything (`~/laptrace` is the default install
folder, `LAPTRACE_DIR` in `deploy/deploy.sh`):

```sh
~/laptrace/target/release/laptrace-server restore \
  ~/.local/share/laptrace/backups/laptrace-20261202-043038.db.gz /tmp/check.db
```

Put a backup in place of the live database:

```sh
systemctl --user stop laptrace.service
cd ~/.local/share/laptrace
mkdir -p broken && mv laptrace.db laptrace.db-wal laptrace.db-shm broken/ 2>/dev/null
~/laptrace/target/release/laptrace-server restore backups/<file>.db.gz laptrace.db
systemctl --user start laptrace.service
```

From the copy on the other computer (the PC rebuilt): `scp laptop:laptrace-backups/<file>.db.gz`
to the PC first, then the same steps. Without the server binary, `gunzip -c <file>.db.gz >
laptrace.db` gives the same file.
