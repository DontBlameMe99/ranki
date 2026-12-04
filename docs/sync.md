# AnkiWeb sync

Sync is off by default. Turn it on in Settings, or in `config.toml`:

```toml
[sync]
enabled = true
auto_sync = true
username = "alice"
key_file = "/home/alice/.config/ranki/host-key"
```

The key file holds one host key on one line, and on Unix it must not be readable
by group or others. Credentials can also come from `RANKI_SYNC_HKEY`, or from
`RANKI_SYNC_USERNAME` and `RANKI_SYNC_PASSWORD`.

The global flags `--sync`, `--no-sync`, `--sync-auto`, and `--no-sync-auto`
override the config for one command, and `--sync-username` and `--sync-hkey-file`
override the credentials. `--no-sync` is refused by `ranki sync`.

Auto sync runs at the start and end of commands that can change the collection,
and the window syncs when it opens and when it comes back to the foreground. It
can upload local changes or download remote ones.

```bash
ranki sync --status
ranki sync
ranki sync --full-upload --yes
ranki sync --full-download --yes
```

A full upload or full download replaces one side with the other, so both need
`--yes`. Conflicts and failed retries exit nonzero.
