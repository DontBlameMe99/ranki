# MCP

`ranki mcp` serves the collection over the Model Context Protocol on stdio, so
an AI client can read and change it. It needs no port and no service. It opens
the collection Ranki already uses, and creates one when there is none.

## Setup

Claude Code:

```bash
claude mcp add --scope user ranki -- ranki mcp
```

pi:

```bash
pi mcp add ranki -- ranki mcp
```

Any client that reads an `mcpServers` block:

```json
{"mcpServers":{"ranki":{"command":"ranki","args":["mcp"]}}}
```

Flags after `mcp` work like they do elsewhere, so a client can pass
`"args":["mcp","--data-dir","/path/to/collection"]` to open another collection.
A launcher that does not see your shell `PATH` can use the path from
`which ranki`.

## Tools

Read tools take no confirmation:

| Tool | Returns |
| --- | --- |
| `list_decks` | Every deck, with ids and names. |
| `list_models` | Note types, with their fields. |
| `due_cards` | Cards due now, with their note text. |
| `find_cards` | Card ids from a [search query](search.md). |
| `get_card`, `get_cards` | One card or up to 200, with their notes. |
| `get_note` | One note by id. |
| `get_deck_config` | A deck's daily limits. |
| `get_rollover` | The hour a new Anki day starts. |
| `stats` | Card counts for a deck. |

Write tools need `confirm: true` in the call, so the client asks before anything
changes:

| Tool | Does |
| --- | --- |
| `add_note` | Adds a note and generates its cards. |
| `update_note` | Replaces fields, tags, note type, or deck. |
| `answer_card` | Records a review with `again`, `hard`, `good`, or `easy`. |
| `create_deck`, `rename_deck`, `remove_deck` | Changes decks and their subdecks. |
| `set_deck_config` | Writes a deck's daily limits. |
| `set_rollover` | Sets the hour a new Anki day starts, `0` to `23`. |
| `import_apkg`, `export_apkg` | Reads or writes an Anki package. |

Deck arguments take an id or a name, and the rating is `again`, `hard`, `good`,
or `easy`. Pass `expected_modified` to `update_note` to reject an edit when the
note changed since it was read.

`import_apkg` and `export_apkg` take a path relative to the collection
directory, and the folder part has to exist. `export_apkg` refuses to overwrite
an existing file.
