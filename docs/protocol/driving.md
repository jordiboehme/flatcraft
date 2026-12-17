# Driving a GPGL plotter (the driver contract)

This document says how FlatCraft hands a checked GPGL job to a plotter over a connection that moves bytes:
when it asks the status, how it cuts the job into writes, how long it waits, and when it stops for good.
It is written from `gpgl.md` (sections 1, 4, 7, 9 and 10) and the research notes
`research/silhouette-gpgl.md` (sections 2.2 and 5), in our own words. No code of other projects was read
or copied to write it.

It is a contract. FlatCraft's Rust driver (`crates/flatcraft-device/src/driver/`) is written from it, and
the Maker Uplink box's own driver (C++) is written from it too. Both run the same test vectors
(`vectors/driving/`, described in `vectors/README.md`). A change to a rule here is a change to this
document and to the vectors first. If code and this document disagree, this document wins: the implementer
stops and reports.

Status: provisional. Nothing here was checked on a real plotter yet.

## 0. How to read this document

Confidence marks are the ones of `gpgl.md` section 0: `[M]` several sources agree, `[1]` one source only,
`[I]` an inference of the research, "FlatCraft choice (provisional)" and "FlatCraft rule".

Source keys:

- `gpgl §n`: section n of `gpgl.md`, which carries its own sources.
- `S n`: section n of `research/silhouette-gpgl.md`. `IS-G` there is the inkscape-silhouette sender.
- `D`: the USB cutting design (2026-12-14) and Jordi's rulings on it. These are FlatCraft rules and
  choices, not device facts.
- `B`: the bench check on Jordi's Cameo 2, as in `gpgl.md` section 0.

Notation is that of `gpgl.md`: bytes as hex-escaped ASCII, `ETX` = `0x03`, `ESC` = `0x1b`.

## 1. The layers

| Layer | Job | Conf. | Source |
|---|---|---|---|
| Checked job | The bytes of one job, already through the safety check of its dialect (`gpgl §10`, safety allowlist). It starts with `ESC 0x04` and ends with `H` `ETX`. Every byte after the first two belongs to a command that ends with `ETX`. | FlatCraft rule | gpgl §6, §9, §10 |
| Driver | A state machine with no I/O and no clock. It is asked for the next step, and is told what came back. One driver per job. | FlatCraft choice (provisional) | D |
| Loop | Asks the driver for steps and does them on the link (section 3). | FlatCraft choice (provisional) | D |
| Link | Moves bytes: `write` all of them or fail, `read` what is there. Knows `can_read` and `max_write`. | FlatCraft choice (provisional) | D |

The driver is built from the job and two facts of the link:

| Setting | Meaning |
|---|---|
| `can_read` | The link can read the plotter's replies. `false` means send-only (section 10). |
| `max_write` | The most bytes one write may carry on this link: the size of the link's transfer buffer for one write, not the USB packet size (the link splits a write into packets itself; a Cameo 3 has 64-byte packets, research S 2.1). A link offers at least 256 bytes (section 5). A computer's USB link offers 4096. |

## 2. Steps, results and calls

The driver hands out one step at a time:

| Step | What the loop does |
|---|---|
| `Write(bytes)` | Writes these bytes as one write. |
| `AskStatus` | Asks the plotter for its status (section 3). |
| `Wait(d)` | Lets the time `d` pass, then asks for the next step. |
| `Done` | The job is complete. The loop ends. |
| `Refused(why)` | Nothing (more) may be sent. The loop ends. |

`why` is one of:

| Refusal | When | Bytes of the job sent |
|---|---|---|
| `NoMedia` | The pre-send status was `2`. | none |
| `NotReady(text)` | The pre-send status was anything but `0` or `2`. | none |
| `NoAnswer` | The pre-send status question got no answer in time. | none |
| `Stopped` | The person pressed Stop before the write with `H` went out (sections 7 and 8). | any |
| `Failed(text)` | Anything else: a link error, no ready within the limit, a job this link cannot carry. | any |

`needs_reset()` says whether a `Stopped` or `Failed` leaves the machine in need of a reset (section 8).

The loop tells the driver what happened with these calls:

| Call | Meaning |
|---|---|
| `reply(text)` | The answer to the open status question, the text before `ETX`, spaces kept. |
| `link_failed(error)` | The last write or status question failed with this link error. |
| `stop()` | The person pressed Stop. |

The driver also reports:

| Query | Meaning |
|---|---|
| `bytes_out()` | How many bytes of the job it has handed out in `Write` steps so far. Status questions do not count. A write that `link_failed` reports with `NothingSent`, `Busy` or `Denied` is taken back: no byte of it left (section 8). |
| `progress()` | `bytes_out / job length`, from 0.0 to 1.0. |
| `end_confirmed()` | `true` only when the driver saw the ready status `0` after `H` (section 7). |
| `needs_reset()` | `true` when the plotter may hold a part of something, so the machine must be reset before anything else is sent to it (section 8). Always `false` after `Done`. |

A write that the loop does not report as failed counts as done when the loop asks for the next step.

## 3. The reference loop

This is the whole loop. Both drivers are tested with this loop over a scripted plotter, and the real
transports do the same with real waits. FlatCraft rule, D.

```text
loop:
    step = driver.next()
    Write(bytes):  link.write(bytes)
                   on error e: driver.link_failed(e)
    AskStatus:     drop the unread reply bytes the loop holds
                   read until a read finds nothing within DRAIN (20 ms); drop what came
                   on an error e other than Timeout:
                       driver.link_failed(NothingSent); continue    the question is not written
                   when the 64th read (DRAIN_READS_MAX) still brought data:
                       driver.link_failed(NothingSent); continue    the question is not written
                   link.write(ESC 0x05)                     as one write of exactly these 2 bytes
                   on error e: driver.link_failed(e'); continue
                                                            e' is MaybePartial when e is Timeout, else e
                   read one reply up to ETX, waiting at most STATUS_ANSWER (3 s)
                   on a reply: driver.reply(text)           text without ETX, spaces kept
                   on error e: driver.link_failed(e)        no reply in time is the error Timeout
    Wait(d):       let d pass (the test loop does not sleep)
    Done:          end
    Refused(why):  end
```

- A read that returns 0 bytes counts as `Timeout`. FlatCraft rule.
- The drain before each status question drops a late answer to an earlier question (one that came after
  its `STATUS_ANSWER` ran out). Without it, that late answer would be read as the answer to the new
  question: a late `0` in a ready wait would let the next chunk go before the plotter is ready. The
  bytes the loop still holds from earlier reads are dropped too. A drain error other than `Timeout` is
  reported as `NothingSent` (with the error's text), because the status question was never written: a
  read cannot leave a part of anything in the plotter. FlatCraft rule (R20); `DRAIN` = 20 ms is a
  FlatCraft choice (provisional), D.
- The drain reads at most `DRAIN_READS_MAX` = 64 times. If the 64th read still brings data, the plotter
  keeps sending, and the loop does not write the status question. It reports `NothingSent` with the text
  "The plotter keeps sending data, so FlatCraft cannot ask it for its status.", because the question
  never left. Before the start that is `Refused(Failed)` without a reset. In a ready wait between chunks
  job bytes are out, so the machine needs a reset (section 8). After `H` it is `Done` with
  `end_confirmed()` false (section 7). FlatCraft choice (provisional), D.
- `link_failed(Timeout)` always means "the answer did not come": the status question went out whole and
  nothing came back. A write of `ESC 0x05` that times out may have sent a lone `ESC` (gpgl §7, never
  resend), so the loop reports it as `MaybePartial`, and the driver ends with `Refused(Failed(text))`:
  nothing more is sent, not even another status question. FlatCraft rule.
- While the job is paused, the loop simply does not call `next()` (section 9).
- A step is finished only when its outcome was given: a `Write` is finished when the loop asks for the
  next step (the write went out whole) or calls `link_failed`; an `AskStatus` is finished when the loop
  calls `reply` or `link_failed`. FlatCraft rule.
- `stop()` may come at any time, also from another thread or while a write or a status question is still
  running. A `stop()` that arrives while a step is not finished waits until that step is finished, and
  only then takes effect. So a write that fails after a Stop was pressed is a failure (with a reset,
  section 8), not a stop. The loop either holds the Stop until the step is finished, or hands it to the
  driver at once: the driver holds it itself in the same way. Both give the same result. FlatCraft rule.

## 4. The pre-send check

When `can_read` is true, the first step is always `AskStatus`. Nothing of the job goes out before the
answer. The answer is compared as the exact string: no trimming. gpgl §4.

| Answer | Then | Conf. | Source |
|---|---|---|---|
| `0` exactly | Start the job (section 5). | FlatCraft rule; meaning [M] | gpgl §4 |
| `2` exactly | `Refused(NoMedia)`. | FlatCraft rule; meaning [M] | gpgl §4 |
| anything else: `1`, `3`, `4`, `    0` (four spaces, then `0`, the answer after a registration mark search), an empty answer, any other text | `Refused(NotReady(text))` with the text "The plotter is not ready. Check that the head is parked on the left." | FlatCraft rule; meanings [M] / [1] | gpgl §4, §7 (head parked left) |
| `link_failed(Timeout)` (the question went out whole, no answer within `STATUS_ANSWER`) | `Refused(NoAnswer)`. Only the two status bytes went out, so the machine needs no reset. | FlatCraft rule | D |
| `link_failed` with any other error, a failed write of the question included (section 3) | `Refused(Failed(text))`. No job byte went out, but a part of the question may have: `needs_reset()` says so (section 8). | FlatCraft rule | D, gpgl §7 |

## 5. Pacing: how the job is cut into writes

The job is first split into segments: each segment ends right after an `ETX`. The first segment is
`ESC 0x04` plus the first command, so the init is the first byte of the first write. A segment is never
split over two writes. Writes are filled greedily: a write takes segments in order while the total stays at
or below the limit of the dialect. FlatCraft rule (a command is never split, gpgl §7 "Failure stop"); D.

| Dialect | Limit per write | Between writes | Conf. | Source |
|---|---|---|---|---|
| Cameo12 | `min(CAMEO12_MAX, max_write)` with `CAMEO12_MAX` = 256 bytes | Nothing. The next write follows at once. Plain blocking writes are enough; the plotter holds the write back while its buffer is full. | [1] for the plain writes; the limit is a FlatCraft rule | gpgl §1 (flow control, write size), S 2.2; D |
| Cameo3+, Cameo4+ | `min(CHUNK_MAX, max_write)` with `CHUNK_MAX` = 1024 bytes | After every write except the last, wait for ready (section 6). | [1] (one sender, used on all models it lists) | S 2.2 (IS-G) |

- The limit is inclusive: a write of exactly the limit is allowed, and so is a segment of exactly the
  limit (the vectors `cameo12_write_of_exactly_max_write`, `cameo12_command_of_exactly_max_write_is_sent`
  and `cameo4plus_chunk_of_exactly_1024_bytes` pin this).
- How long a command can be. The longest command FlatCraft's emitter makes is a `D` with 16 points
  (at most 16 points per `D`, gpgl §9, FlatCraft choice (provisional)). Its coordinates are whole numbers
  from 0 to the media height (y) and width (x) in units, with no sign and no leading zeros (gpgl §2). So it
  has at most `33 + 16 x (Dy + Dx)` bytes with its `ETX`, where `Dy` and `Dx` are the digit counts of the
  media height and width in units: `D`, 16 pairs `y,x`, 15 commas between the pairs and `ETX`. Every other
  command of a job is shorter (`Z<h>,<w>` and `M<y>,<x>` have `3 + Dy + Dx` bytes, the setup commands at most 11).
  Examples: the 12x12 mat (`Z6604,6096`, 4 and 4 digits) gives 161 bytes, a 24x24 mat (5 and 5 digits)
  gives 193, a roll longer than 50 m (7 digits) on a 24 inch width gives 225.
- So a link must offer a `max_write` of at least 256 bytes. That covers any media shorter than 5000 m (8
  digits) and narrower than 5 m (5 digits): 241 bytes at most. FlatCraft rule.
- Why Cameo12 writes at most 256 bytes. A stop is seen only between two writes, and a write that the
  plotter holds back (its buffer is full) returns only after the plotter has worked through about as
  many bytes. With small writes the stop answers after at most one small write. 256 bytes is the floor
  above, so it still carries every command FlatCraft emits (241 bytes at most). Measured on the
  Cameo 2 (B): it takes one 256-byte write about every 250 ms, whatever it cuts, and buffers at least
  63 KB. So the writes are never held back long and do not bound what the plotter holds: a stop ends
  the sending, but the knife goes on with the buffer (`gpgl.md` section 7). FlatCraft rule (provisional), D. The vector `cameo12_writes_are_at_most_256_bytes` pins it.
- A segment longer than the limit makes the job impossible on this link: the driver refuses with
  `Refused(Failed(text))` as its very first step, before the status question. Nothing at all is sent.
  FlatCraft rule.
- The Cameo3+ dialect (the Cameo 3) uses the Cameo4+ pacing: the research found it working on every model,
  and the whole-job write is only known to work for Cameo12. FlatCraft choice (provisional), D; S 2.2 [I].
- Counter-evidence for the record: `gpgl §1` notes a report where 1 KB writes followed by a ready poll
  stalled (#216). The research resolves it for the later models: one sender packs up to 1 KB per write and
  waits for ready between chunks on every model it lists, the Cameo 5 Alpha included (S 2.2). For Cameo12
  FlatCraft keeps plain writes with no poll in between.

## 6. Waiting for ready

A ready wait follows each write except the last on Cameo3+ and Cameo4+ (section 5), and follows the last
write (the one with `H`) on every dialect (section 7). It runs like this:

| Rule | Value | Conf. | Source |
|---|---|---|---|
| Ask the status | `AskStatus` | [1] | S 2.2 |
| Ready | exactly `0`; nothing else counts, spaces included | [M] | gpgl §4, S 5 |
| Between two questions | `Wait(READY_POLL)`, `READY_POLL` = 50 ms | [1] | S 2.2 (IS-G) |
| How long at most | `READY_LIMIT` = 120 s for each wait, counted from the start of that wait | [1] | S 2.2 (IS-G, "up to 120 s after each chunk") |
| No answer to a question | `STATUS_ANSWER` = 3 s, the loop's read timeout | FlatCraft choice (provisional) | D |

The driver has no clock (FlatCraft rule, D). It counts the time of a wait in whole milliseconds, like this:

1. At the start of the wait the count is 0.
2. `next()` returns `AskStatus`, and 20 is added (`DRAIN`): the loop drains the input before each question
   (section 3), and a quiet drain takes at least that long. FlatCraft rule, D (R21).
3. `reply("0")`: the wait is over.
4. `reply` with any other text: nothing is added. `link_failed(Timeout)`: add 3000.
   `link_failed` with any other error: the wait is over. Between chunks that is `Refused(Failed(text))`;
   in the wait after `H` it is `Done` with `end_confirmed()` false (section 7).
5. After step 4 without ready: if the count is 120000 or more, the wait has run out. Otherwise `next()`
   returns `Wait(50 ms)`, 50 is added, and it goes on with step 2.

So a plotter that answers `1` again and again is asked 1715 times with 1714 waits in between
(1715 x 20 + 1714 x 50 = 120000 ms). A plotter that never answers is asked 40 times with 39 waits in between
(40 x 20 + 40 x 3000 + 39 x 50 = 122750 ms). Counting the drains keeps the count close to the real
time of about 120 s.
The real time may be longer (the writes themselves take time); the count is what decides.

What a run-out wait means:

| Wait | Run out means | Conf. | Source |
|---|---|---|---|
| Between chunks (Cameo3+, Cameo4+) | `Refused(Failed(text))`. Part of the job is in the plotter; the machine needs a reset. | FlatCraft rule | D |
| After `H` (the end) | `Done`, with `end_confirmed()` false (section 7). | FlatCraft rule | D |

## 7. The end

The last write ends with `H` `ETX`. Every job that is sent completely ends with `H` (FlatCraft rule,
gpgl §7).

Once that write went out whole, the outcome is `Done`, whatever happens next (FlatCraft rule, D). The
write went out whole when the loop asks for the next step and has not reported it as failed (section 3).
A `stop()` during that write waits for its outcome. If the write with `H` itself fails, that is a failure
like any other write (section 8).

After the write with `H`:

| Case | Then | Conf. | Source |
|---|---|---|---|
| `can_read` true | A ready wait (section 6). `0`: `Done` with `end_confirmed()` true. Run out: `Done` with `end_confirmed()` false. | FlatCraft rule | D |
| `can_read` false | `Done` at once, with `end_confirmed()` false. | FlatCraft rule | D |
| A link error other than `Timeout` during this wait (a failed question write included) | `Done` with `end_confirmed()` false and `needs_reset()` false. No further question is sent. | FlatCraft rule | D |
| `stop()` during this wait, or during the write with `H` when that write then goes out whole | `Done` with `end_confirmed()` false and `needs_reset()` false. No further question is sent. | FlatCraft rule | D |
| A `next()` while a question of this wait is open (a loop error) | `Done` with `end_confirmed()` false. | FlatCraft rule | D |

The status during the end wait keeps the next job's start check from coming while the knife still moves.
FlatCraft asks the person "Has the machine stopped?" before the next job when `end_confirmed()` is false.
Whether the Cameo 2 answers the status while it moves is an open hardware question (gpgl §8).

## 8. Stop and failure

| Event | Then | Conf. | Source |
|---|---|---|---|
| `stop()` | From now on `next()` returns `Refused(Stopped)`, every time. Not even `H` is written, and no status question either. After the write with `H` went out: `Done` instead (section 7). | FlatCraft rule | gpgl §7 (failure stop), D |
| `link_failed` after a `Write` | `Refused(Failed(text))` from now on. The write may have reached the plotter in part, so nothing is ever sent again: no `H`, no retry, no status question. | FlatCraft rule | gpgl §7 (never resend, failure stop) |
| `link_failed` after `AskStatus` | Pre-send: section 4. In a ready wait between chunks: `Timeout` (no answer to a question that went out whole) keeps waiting (section 6), any other error is `Refused(Failed(text))`. In the end wait: section 7. A failed write of the question is never a `Timeout` here (section 3), so after it no status question follows. | FlatCraft rule | gpgl §7, D |

Further rules, all FlatCraft rule:

- The driver has ended as soon as a call decides the end: a `reply` or `link_failed` that ends it (for
  example the `0` after `H`, or `2` before the start), a `stop()` once it takes effect (section 3), or a
  refusal at build (below). From then
  on every `next()` returns that same `Done` or `Refused`. The first end wins: a later `stop()`, `reply` or
  `link_failed` changes nothing. So a `stop()` that comes after the `0` following `H`, but before `next()`
  returned `Done`, still gives `Done` with `end_confirmed()` true. A `stop()` after the write with `H`
  went out decides `Done` too (section 7), on a send-only link as well.
- A job this link cannot carry (sections 5 and 10) is refused from the start: the driver has ended before
  its first step, so a `stop()` before that step changes nothing and the first step is still
  `Refused(Failed(text))`.
- A `reply` when no status question is open is ignored; it does not finish an open `Write`.
- A `next()` while a status question is still open (the loop called neither `reply` nor `link_failed`) is
  a loop error: `Refused(Failed(text))`. In the wait after `H` it is `Done` (section 7). A `stop()` held
  during that question wins over the loop error: `Refused(Stopped)`, or `Done` after `H`. Nothing more is
  written either way. No vector pins these loop-error rules, because the reference loop never makes a
  loop error. A driver must keep them all the same. FlatCraft's unit tests for them are
  `a_step_asked_while_a_question_is_open_is_a_loop_error`, `a_held_stop_wins_over_a_loop_error` and
  `a_loop_error_in_the_wait_after_home_is_done` in `crates/flatcraft-device/src/driver/gpgl.rs`.
- After `Stopped` or `Failed` with job bytes sent, the plotter still cuts what is in its buffer, so the knife
  may move on for a moment. FlatCraft marks the machine "needs a reset" and sends nothing more to it, not
  even `ESC 0x05`, until the person turned it off and on (D). That mark lives outside the driver; the
  driver says when it is needed with `needs_reset()`.

### When the machine needs a reset

`needs_reset()` is `true` when the driver ended with `Refused(Failed)` or `Refused(Stopped)` and one of
these is true. FlatCraft rule, D, gpgl §7 (never resend, failure stop):

1. A write the driver asked for, a job write or a status question, failed with an error other than
   `NothingSent`, `Busy` or `Denied`. Those three say that no byte left. `Timeout`, `MaybePartial`
   and `Gone` count, because a part may be in the plotter: a lone `ESC` of a status question can merge
   with the next bytes. A `link_failed` with any other error than these three counts the same way,
   except a `Timeout` that answers an open status question (no answer came, section 3).
2. `bytes_out()` is above 0: a part of the job went out. A job write that failed with `NothingSent`, `Busy` or
   `Denied` is not counted, because no byte of it left. So `Busy` on the first job write after the ready
   status gives `Refused(Failed)` with `needs_reset()` false. FlatCraft rule, D (R18).

A read error before anything at all was written on the connection (the drain before the first status
question, section 3) is a plain refusal: the loop reports it as `NothingSent`, so `needs_reset()` is false.
Once anything was written, a question or job bytes, rules 1 and 2 hold as before: a failed reply read
after a written question still counts under rule 1. FlatCraft rule, D (R20).

In every other case it is `false`: after `Done`, after `NoMedia`, `NotReady` and `NoAnswer`, after a stop
before any job byte, and after a refusal at build. So a failed pre-send question whose write may have sent
a part gives `Refused(Failed)` with `bytes_out()` 0 and `needs_reset()` true.

FlatCraft maps `Refused(Failed)` and `Refused(Stopped)` to "needs a reset" when `needs_reset()` is true.
Otherwise `Refused(Failed)` is a plain refusal and `Refused(Stopped)` a plain stop, without a reset.

## 9. Pause

Pause is not part of the driver. The loop simply does not call `next()` while the job is paused, so no new
write goes out. What is already in the plotter's buffer is still cut, and the plotter holds back its last
command until the next one comes (gpgl §7, look-ahead). So pause means "no new moves", not "the knife stops
now". FlatCraft rule, D.

## 10. Send-only links

Some links cannot read replies (for example a Windows printer driver that gives no replies). Then
`can_read` is false. FlatCraft rule, D.

| Dialect | Then |
|---|---|
| Cameo12 | No status questions at all. The writes of section 5 follow each other. The last write that went out whole is `Done` at once, with `end_confirmed()` false. The person confirms "Is the plotter ready, head on the left?" before the start instead of the pre-send check. |
| Cameo3+, Cameo4+ | `Refused(Failed(text))` as the very first step, nothing sent: their pacing needs the ready status between chunks. |

## 11. Values

| Name | Value | Conf. | Source |
|---|---|---|---|
| `STATUS_ANSWER` | 3 s | FlatCraft choice (provisional) | D ("a few seconds") |
| `DRAIN` | 20 ms per read while draining before a status question (section 3). Each question of a ready wait counts 20 ms for its drain (section 6). | FlatCraft choice (provisional) | D |
| `DRAIN_READS_MAX` | 64 reads at most in one drain (section 3) | FlatCraft choice (provisional) | D |
| `CHUNK_MAX` | 1024 bytes | [1] | S 2.2 (IS-G) |
| `CAMEO12_MAX` | 256 bytes per Cameo12 write (section 5) | FlatCraft rule (provisional) | D |
| `READY_POLL` | 50 ms | [1] | S 2.2 (IS-G) |
| `READY_LIMIT` | 120 s per wait | [1] | S 2.2 (IS-G) |
| Write timeout of the link | about 30 s. On the Cameo 2 no write came near it with jobs up to 63 KB, long strokes at speed 1 included (B). | [M]; Cameo 2: [C] | gpgl §1, B |

## 12. Texts FlatCraft shows

These are FlatCraft's texts. The vectors check the kind of result only, so the box may word its own.

| Case | Text |
|---|---|
| `NoMedia` | Load the material. |
| `NotReady` | The plotter is not ready. Check that the head is parked on the left. |
| `NoAnswer` | The plotter did not answer, so nothing was sent. Check that it is switched on and connected, then try again. |
| `Failed`, link error | The text of the link error, for example "The plotter is gone. Check the USB cable and the power switch, then connect again." |
| `Failed`, no ready between chunks | The plotter did not get ready again within 2 minutes, so FlatCraft sent nothing more. |
| `Failed`, a command too long for the link | One command of this job is longer than this connection can carry in one write, so nothing was sent. |
| `Failed`, send-only and Cameo3+ or Cameo4+ | This plotter has to answer between parts of the job, and this connection cannot read its answers, so nothing was sent. |
| `Failed`, loop error | The driver was asked for a step while it still waited for an answer. |

## 13. Test vectors

`vectors/driving/` holds one JSON file per case. `vectors/README.md` describes the shape and the runner.
FlatCraft's runner is `crates/flatcraft-device/tests/driving_vectors.rs`; it uses the loop of section 3
over a scripted plotter and never sleeps.
