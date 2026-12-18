# Driving an HPGL cutter over USB (the send-only driver contract)

This document says how FlatCraft hands a checked HPGL job to a cutter over USB printer class: how it cuts
the job into writes, how long it pauses between them, and when it stops for good. It is written from
`hpgl.md` (sections 8 and 10), `driving.md` (sections 2, 3 and 8) and the research notes
`research/hpgl.md` and `research/jinka.md`, in our own words. No code of other projects was read or copied
to write it.

It is a contract. FlatCraft's HPGL driver (`crates/flatcraft-device/src/driver/hpgl.rs`) is written only
from it. Its test vectors are `vectors/driving-hpgl/` (described in `vectors/README.md`, section "HPGL
driving vectors"). A change to a rule here is a change to this document and to the vectors first. If code
and this document disagree, this document wins: the implementer stops and reports.

Why a file of its own and not a section of `driving.md`: `driving.md` is the GPGL contract that the Maker
Uplink box shares, with contract versions and a vector folder whose file count the box's runner pins. The
box never runs HPGL. A separate file and folder keep the box's contract and counts untouched.

Status: provisional. Nothing here was checked on a real cutter yet.

## 0. How to read this document

Confidence marks are the ones of `hpgl.md` section 0: `[M]` several sources agree, `[1]` one source only,
`[I]` an inference of the research, "FlatCraft choice (provisional)" and "FlatCraft rule".

Source keys:

- `hpgl §n`: section n of `hpgl.md`, which carries its own sources.
- `driving §n`: section n of `driving.md`.
- `H`: the research notes `research/hpgl.md`. Its keys (for example `TRF`, `MCM`) are cited alone where one
  source carries the fact; its key table gives the URL.

There are no contract versions here: this is version 1 of its own contract, and its vectors carry no
`contract` field.

## 1. The layers

| Layer | Job | Conf. | Source |
|---|---|---|---|
| Checked job | The bytes of one HPGL job, already through the safety check of its form (`hpgl §8`) with the result `ok`. | FlatCraft rule | hpgl §8 |
| Driver | A state machine with no I/O and no clock. It is asked for the next step, and is told what came back. One driver per job. | FlatCraft choice (provisional) | driving §1 |
| Loop | The reference loop of `driving §3`, reused as is. It never sees `AskStatus` here, so it never reads. | FlatCraft rule | driving §3 |
| Link | Moves bytes: `write` all of them or fail. Knows `can_read` and `max_write`. | FlatCraft choice (provisional) | driving §1 |

The driver is built from the job, the preset's pacing (`pacing { max_write, pause_ms }`, section 3) and
the link's `max_write`. It ignores the link's `can_read`: even a link that can read is never read from.
FlatCraft rule.

## 2. Steps

The driver hands out only these steps. FlatCraft rule.

| Step | What the loop does |
|---|---|
| `Write(bytes)` | Writes these bytes as one write. |
| `Wait(d)` | Lets the time `d` pass, then asks for the next step. |
| `Done` | The job is complete. The loop ends. |
| `Refused(Stopped)` | The person pressed Stop before the last write went out. Nothing more is sent. |
| `Refused(Failed(text))` | A write failed. Nothing more is sent. |

- Never `AskStatus`, also when the link has `can_read` true. The driver ignores `can_read`, and the loop
  never reads. This is what `hpgl::send_only` means: an HPGL cutter over USB is send-only, as a
  send-only link in `driving §10`, whatever the link could do. FlatCraft rule (hpgl §10).
- Never `CancelledAtPlotter`, `NoMedia`, `NotReady` or `NoAnswer`: they all need an answer from the
  cutter.
- The calls of `driving §2` keep their meaning: `link_failed(error)` after a failed write, `stop()` at any
  time. `reply(text)` never comes, because no question is ever asked; if it comes, it is ignored.
- The queries keep their meaning: `bytes_out()`, `progress()`, `end_confirmed()`, `needs_reset()`,
  `needs_eject()` and `end_watch()` (sections 4 and 5).
- A `stop()` that arrives while a write is not finished waits until that write is finished, and only then
  takes effect, as in `driving §3`. So a write that fails after a Stop was pressed is a failure, not a
  stop.

## 3. Pacing: how the job is cut into writes

| Rule | Conf. | Source |
|---|---|---|
| `limit = min(pacing.max_write, link max_write)`. | FlatCraft rule | - |
| The job is cut into chunks of exactly `limit` bytes, in order; the last chunk is shorter when the job length is not a multiple of `limit`. No chunk is empty. Each chunk is one `Write`. | FlatCraft rule | - |
| Commands may be split across writes. Printer-class USB carries a byte stream: one tool that cuts on a Vevor SK-720T writes raw 16-byte chunks with no regard to commands. A split command matters only after a stop or a failure, and then the cutter needs a power cycle anyway (section 5). | [1] for the raw chunks; the rest FlatCraft rule | TRF (H 1.8, H 5) |
| After every write except the last: `Wait(pause_ms)`. When `pause_ms` is 0 there is no `Wait` step at all. After the last write there is never a `Wait`. | FlatCraft rule | - |

Example: the CR LF golden of `hpgl §7` is 127 bytes. With the SK-720T pacing (16 bytes, 10 ms) it goes out
in 8 writes (7 of 16 bytes and one of 15) with 7 waits of 10 ms in between: `waited_ms` 70.

The limit is inclusive: a chunk of exactly `limit` bytes is allowed, and a job of exactly `n x limit`
bytes goes out in `n` writes, with no empty write after them.

## 4. The end

| Rule | Conf. | Source |
|---|---|---|
| Once the write that carries the last byte of the job went out whole, the outcome is `Done`, whatever happens next. The write went out whole when the loop asks for the next step and has not reported it as failed (`driving §3`). | FlatCraft rule | driving §7 |
| `end_confirmed()` is always `false`: the driver is send-only, so FlatCraft never knows when the cut ends. | FlatCraft rule | hpgl §10 |
| `needs_eject()` is always `false`, and `end_watch()` is always `None`. HPGL has no Eject mark and no watch after the end. | FlatCraft rule | - |
| From the first end on, every `next()` returns that same end, `Done` or `Refused`, many times over. A later `stop()` or `link_failed` changes nothing. | FlatCraft rule | driving §8 |

## 5. Stop and failure

These follow the version 1 rules of `driving §8` (section "When the machine needs a reset (version 1, and
Cameo3+ and Cameo4+ in version 2)") exactly, without its status-question rules and without the Eject
mark of version 2. FlatCraft rule.

| Event | Then | `needs_reset()` |
|---|---|---|
| `stop()` before the first byte (before the first `Write` was handed out) | `Refused(Stopped)`, nothing is sent. | `false` |
| `stop()` after job bytes and before the last write | `Refused(Stopped)`, nothing more is sent. The cutter may hold half a job or half a command. HPGL has no Eject, so a power cycle empties it. | `true` |
| `stop()` after the last write went out whole | `Done` (section 4). | `false` |
| `link_failed(error)` after a `Write` | `Refused(Failed(text))`, nothing more is sent: no retry, no rest of the job. | see below |

After `Refused(Failed)`, `needs_reset()` is `true` when one of these holds:

1. The write failed with an error that may have sent bytes: anything other than `NothingSent`, `Busy` or
   `Denied`. `MaybePartial`, `Timeout` and `Gone` count.
2. `bytes_out()` is above 0: an earlier write went out.

`bytes_out()` counts the job bytes handed out in `Write` steps. A write that failed with `NothingSent`,
`Busy` or `Denied` is taken back: no byte of it left (`driving §2`). So:

- `NothingSent`, `Busy` or `Denied` on the first write: a plain refusal, `needs_reset()` false.
- `NothingSent` on a later write: `needs_reset()` true, because the earlier writes are in the cutter.
- An unplugged cutter (`Gone` on the first write): `needs_reset()` true. `Gone` may have sent bytes, so
  this is the safe side.

FlatCraft maps `needs_reset()` to the power-cycle mark ("switch it off and on"). Ruling for 0.3.0: no Eject
mark for HPGL, ever. FlatCraft rule.

## 6. Values

| Name | Value | Conf. | Source |
|---|---|---|---|
| `HPGL_MAX_WRITE_DEFAULT` | 64 bytes | FlatCraft choice (provisional); 64 bytes [1] | hpgl §10, MCM |
| `HPGL_PAUSE_DEFAULT_MS` | 0 ms | FlatCraft choice (provisional) | hpgl §10 |
| SK-720T pacing | 16 bytes, 10 ms | [1] | hpgl §10, TRF |
| Allowed `pacing.max_write` | 1 to 4096 bytes | FlatCraft rule | - |
| Allowed `pacing.pause_ms` | 0 to 1000 ms | FlatCraft rule | - |

## 7. Texts FlatCraft shows

| Case | Text |
|---|---|
| `Stopped` before any byte was sent (a plain stop) | Stopped before anything was sent, so the cutter has nothing of this job. |
| `Stopped` after job bytes | Stopped. The cutter may hold part of the job, so switch it off and on before the next job. |
| `Failed` | The text of the link error. |

## 8. Test vectors

`vectors/driving-hpgl/` holds one JSON file per case, 16 files. `vectors/README.md` (section "HPGL driving
vectors") describes the shape. The runner is `crates/flatcraft-device/tests/hpgl_driving_vectors.rs`; it
uses the loop of `driving §3` over a scripted cutter, never sleeps, and checks that the cutter saw no read.
