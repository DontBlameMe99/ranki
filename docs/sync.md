# AnkiWeb sync

Sync is off by default. Turn it on in Settings, or in `config.toml`:

```toml
[sync]
enabled = true
auto_sync = true
username = "alice"
key_file = "/home/alice/.config/ranki/host-key"
endpoint = "https://sync.ankiweb.net/"
```

The key file holds one host key on one line, and on Unix it must not be readable
by group or others. Credentials can also come from `RANKI_SYNC_HKEY`, or from
`RANKI_SYNC_USERNAME` and `RANKI_SYNC_PASSWORD`.

The global flags `--sync`, `--no-sync`, `--sync-auto`, and `--no-sync-auto`
override the config for one command, and `--sync-username` and `--sync-hkey-file`
override the credentials. `--no-sync` is refused by `ranki sync`.

The `endpoint` key points sync at a self-hosted AnkiWeb-compatible server
instead of the default. `--sync-endpoint` overrides it for one command the
same way the credential flags do. Plain HTTP is accepted only for a loopback
host or for an endpoint set this way. Any other plain HTTP address is refused.

Auto sync runs at the start and end of commands that can change the collection,
and the window syncs when it opens and when it comes back to the foreground. It
can upload local changes, download remote ones, or combine both: when the two
copies changed, the rows this one changed since the last sync are replayed onto
the downloaded copy and uploaded.

A row both copies changed keeps the later modification time, and a tie keeps the
local row. A row only one copy changed is taken as it is. Deletion comes first: a
note deleted on one copy stays deleted even when the other copy edited it later.

If another device replaces this copy's last upload before the next sync, that
sync combines the two copies the same way instead of taking the other one as a
whole, so neither device's changes are lost.

A merge needs the two copies to agree on the collection's structure, which decks,
note types, and presets make up. When their structure stamps differ, sync asks
which copy to keep instead.

```bash
ranki sync --status
ranki sync
ranki sync --full-upload --yes
ranki sync --full-download --yes
```

A full upload or full download replaces one side with the other, so both need
`--yes`. Both are how a conflict is settled from the command line, since
`ranki sync` exits nonzero rather than asking. Conflicts and failed retries exit
nonzero.
