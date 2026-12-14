# Protocol vectors

Test vectors that pin a rule of the protocol layer to exact bytes. They are plain JSON, so any program can run them.

Both FlatCraft and the Maker Uplink box run these files against their own code. A rule change is a vector change first: change or add the vector, see the runners fail, then change the code.

## Folders

- `safety/` - the structural safety check. One file per GPGL dialect (`cameo12.json`, `cameo3plus.json`, `cameo4plus.json`). The runner checks the exact number of cases in each file, so a case that goes missing is noticed: a new case also changes that number. The runner is `crates/flatcraft-device/tests/safety_vectors.rs`.

## File shape

```json
{
  "dialect": "Cameo12",
  "cases": [
    { "name": "what the case shows", "bytes": "\u001b\u0004H\u0003", "result": "ok" }
  ]
}
```

- `dialect` is the name of a `GpglDialect`: `Cameo12`, `Cameo3Plus` or `Cameo4Plus`.
- `bytes` is text. Each character is one byte, code 0 to 255. ESC (0x1b) is written `\u001b` and ETX (0x03) is written `\u0003`.
- `result` is one of `ok`, `forbidden`, `unrecognised` or `not_terminated`. These are the outcomes of the safety check for a complete job.
