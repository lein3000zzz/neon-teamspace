# Markdown round-trip corpus

Markdown in Neon's dialect, the markdown the API, MCP and export give and take, as the
[Neon markdown](https://neon.lein3000.dev/docs/reference/markdown/) reference describes it.
Each case is a plain `.md` file, and `manifest.json` lists them:

```json
{
  "dialect": 2,
  "cases": [
    { "name": "callouts", "markdown": "callouts.md", "about": "What it covers." },
    {
      "name": "normalised",
      "input": "normalised.input.md",
      "markdown": "normalised.md",
      "about": "What it covers."
    }
  ]
}
```

- `dialect` is the dialect version the files are written in.
- `markdown` is in the dialect's own form: reading it and writing what was read gives it
  back byte for byte.
- `input`, when a case has one, is markdown written another way that reads as the same
  blocks, so writing what it reads as gives `markdown`.

Together the cases hold every block type and every style markdown keeps. The files have no
front matter, and end with a line break.

`crates/blocks/tests/corpus.rs` runs the checks against neon-blocks, and
`tools/blocknote-fixtures` checks that BlockNote loads what each case reads as. Another
project, such as a client that converts the dialect itself, can copy this directory and run
the same checks against its own reader and writer.
