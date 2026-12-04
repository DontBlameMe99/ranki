# AnkiConnect

`ranki connect` serves AnkiConnect on `127.0.0.1:8765`. For a free port, run
`ranki connect --port 0` and use the address printed on stderr.

```bash
curl -s http://127.0.0.1:8765/ -H 'Content-Type: application/json' \
  -d '{"action":"version","version":6}'
```

Actions include `deckNames`, `modelNames`, `modelFieldNames`, `addNote`,
`findCards`, `cardsInfo`, `answerCards`, `createDeck`, `renameDeck`,
`deleteDeck`, `getDeckConfig`, `saveDeckConfig`, `suspend`, `unsuspend`, and
`changeDeck`.

`getDeckConfig` takes a deck id or a `deck` name and returns that deck's config.
`saveDeckConfig` writes `new.perDay` and `rev.perDay`, which is what every deck
using that config starts from, and a deck with its own limit keeps it.
AnkiConnect has no collection config action, so the rollover hour is not
available here. The server has no authentication, so keep it on loopback.
