# Import and export

```bash
ranki import shared.apkg
ranki export notes.apkg
ranki import backup.colpkg --yes
ranki export-colpkg backup.colpkg
```

An `.apkg` import merges notes, cards, and media into the collection.
`--update-notes` and `--update-notetypes` accept `if-newer` (the default),
`always`, or `never`. `--no-scheduling`, `--no-deck-configs`, `--no-media`, and
`--merge-notetypes` change what comes along.

Ranki marks the packages it writes, so renaming one does not turn a merge into
a restore. A package with no mark is judged by its extension. A restore replaces
the collection and needs `--yes`. It validates the package, keeps existing media
files, and saves the previous collection as
`collection.pre-restore.anki2`, or a numbered variant, beside it.

Export refuses to overwrite an existing file unless you pass `--force`.
`--no-scheduling`, `--no-deck-configs`, `--no-media`, and `--legacy` control what
goes in.

In the window, Export data in Settings writes the collection and its media to a
`.colpkg` you choose: the desktop save dialog, or the system file picker on
Android. Export .apkg in a deck's menu asks for the file the same way. The
launch backup and its "Back up now" button are a desktop feature, since they
rotate copies inside Ranki's data directory, which a phone keeps private.

Import deck on the Decks screen merges `.apkg` files and adds `.csv` notes. The
package dialog chooses whether the package's scheduling and media come along,
then the import runs. It refuses a `.colpkg`, since replacing the collection is
the command's job. A CSV import previews its first rows and maps each column
onto a note type field.

## Shared decks that update

Ranki records the file every `.apkg` import read in `ranki-shared.json`, so a
newer copy of the same package updates those notes in place. Cards you have
studied keep their scheduling. Ranki never downloads anything: you save the
package, and the file is the source.

```bash
ranki shared
ranki shared --update
ranki shared --forget
```

`ranki shared` lists the linked packages and marks one whose file changed as
`newer file waiting`. Commands that can change the collection apply those copies
first, and so does opening the window. `ranki import` is the exception, because
its flags decide what happens to note text. `--forget` stops watching a package,
and a `.colpkg` is never applied as an update.
