# AnkiConnect

`ranki connect` serves AnkiConnect on `127.0.0.1:8765`. For a free port, run
`ranki connect --port 0` and use the address printed on stderr.

```bash
curl -s http://127.0.0.1:8765/ -H 'Content-Type: application/json' \
  -d '{"action":"version","version":6}'
```

Actions include `deckNames`, `deckNamesAndIds`, `modelNames`,
`modelFieldNames`, `addNote`, `updateNoteFields`, `findNotes`, `notesInfo`,
`deleteNotes`, `canAddNotes`, `addTags`, `removeTags`, `updateNoteTags`,
`findCards`, `cardsInfo`, `answerCards`, `buryCards`,
`getNumCardsReviewedToday`, `createDeck`, `renameDeck`, `deleteDeck`,
`getDeckConfig`, `saveDeckConfig`, `deckConfigNames`, `createDeckConfig`,
`setDeckConfigId`, `cloneDeckConfig`, `storeMediaFile`, `retrieveMediaFile`,
`getMediaFilesDirectory`, `suspend`, `unsuspend`, and `changeDeck`.

`getDeckConfig` takes a deck id or a `deck` name and returns that deck's config.
`saveDeckConfig` writes `new.perDay`, `rev.perDay`, the config name,
`desiredRetention`, and the FSRS weights (`fsrsWeights`, `fsrsParams5`,
`fsrsParams6`), which is what every deck using that config starts from, and a
deck with its own limit keeps it. Any other field sent back unchanged is
accepted as an echo of `getDeckConfig`. A changed field outside that list is
rejected by name and nothing is written. AnkiConnect has no collection config
action, so the rollover hour is not available here. The server has no
authentication, so keep it on loopback.
