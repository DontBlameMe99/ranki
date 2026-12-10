# Search

`ranki search`, the browser query box, AnkiConnect's `findCards`, and MCP's
`find_cards` share one parser.

| Operand | Matches |
| --- | --- |
| `deck:NAME` | Cards in a deck and its children. `*` is a wildcard. |
| `tag:TAG` | Cards whose notes carry the tag. |
| `note:TYPE` | Cards of a note type. |
| `is:new`, `is:learn`, `is:review`, `is:due`, `is:suspended`, `is:buried` | Card state. |
| `is:young`, `is:mature` | Review cards by interval. Young is under 21 days, mature is 21 or more. |
| `is:leech`, `is:marked` | Notes with the `leech` or `marked` tag. |
| `prop:due<OP>N` | Days away from today. |
| `prop:ivl<OP>N` | Interval in days. |
| `prop:reps<OP>N` | Times answered. |
| `prop:lapses<OP>N` | Times forgotten. |
| `prop:secs<OP>N`, `prop:time<OP>N` | Total review time in seconds. |
| `added:N` | Notes added in the last N days, by note id time. |
| `edited:N` | Notes edited in the last N days. |
| `rated:N`, `rated:N:E` | Cards answered in the last N days, optionally button E (1 to 4). |
| `cid:ID,...`, `nid:ID,...` | Card or note ids. |
| `FIELD:text` | Notes whose field contains text, such as `Front:dog`. |
| plain text | Note fields. Quotes group words and `*` is a wildcard. |

The browser's search box also matches plain text against tags, deck names, and
note types. The other three match note fields only.

Terms join with an implicit AND. `OR` is an infix operator and binds looser
than AND, so `alpha beta OR gamma` means `(alpha beta) OR gamma`. A leading
`-` negates a term or a group, as in `-beta` and `-(alpha OR beta)`, and
parentheses group terms. Quotes keep words such as `or` literal. An unknown
operand such as `bogus:1` is an error, not a plain text search. A quoted or
escaped colon stays plain text, so `"12:30"` and `12\:30` search for a colon,
unless the quoted text names a field, as in `"Add Reverse:dog"`.
`<OP>` is one of `=`, `!=`, `<`, `<=`, `>`, `>=`. `prop:due` counts days from
today, so `0` is today and `-1` is yesterday, and it only reads cards in a
queue, so new, suspended, and buried cards never match. A field search
matches inside that one field only, so `Front:dog` never matches text that
spans the join between fields.

```bash
ranki search 'deck:Languages prop:due<=7 prop:ivl>=21'
```

## Filtered decks

A filtered deck is a saved search that borrows cards from their home decks.
Cards come back when they are studied through, or when the deck is emptied.

```bash
ranki deck-filter create --name "Exam cram" --search "tag:exam" --limit 100 --order due
ranki deck-filter show "Exam cram"
ranki deck-filter rebuild "Exam cram"
ranki deck-filter empty "Exam cram"
```

`--search` takes the same syntax as `search`, and an empty search gathers every
card. `--order` is one of `oldest-reviewed-first`, `random`,
`intervals-ascending`, `intervals-descending`, `lapses`, `added`, `due`, or
`reverse-added`. A second search is available with `--second-search`,
`--second-limit`, and `--second-order`. `create` refuses a search that matches
nothing unless `--allow-empty` is given, and `deck-remove` returns the cards of
a filtered deck instead of deleting them.

```bash
ranki deck-filter create --name "Preview" --search "deck:Spanish" --limit 20 \
  --order added --no-reschedule --preview-again 60 --preview-hard 600 --preview-good 0
```

With `--no-reschedule` answers do not change real scheduling. The `--preview-*`
delays decide when a card comes back in the session, and a zero delay returns it
home.
