# Quality benchmarks

"Measure twice, cut once." FlatCraft measures every cut before the blade
touches the material: the knife simulator follows the blade tip along the
planned path and checks how far it strays. This page holds those numbers for
a fixed set of jobs, so a change that makes the cuts worse shows up before
it ships.

This page is written by `cargo xtask bench-quality --write`. Do not edit it
by hand.

## The jobs

Every job is cut by a Silhouette Cameo 2 (File Output) with a 0.3 mm blade
and host compensation (FlatCraft steers the blade around every corner), on
the 12 x 12 inch mat, and simulated on the plotter's own grid of 20 steps
per mm, so the numbers include the rounding the plotter really gets.

- **test-sheet**: the built-in test pattern with every test switched on except the force ladder (it is cut in runs of its own), 280 mm wide.
- **small-text**: block letters 4.8 mm high, drawn as filled shapes.
- **stickers-with-holes**: six stickers with windows; the donut has an
  island in its hole.
- **tiny-dots**: 96 dots with a radius of 0.1 to 0.6 mm. Most of them are
  smaller than the blade can turn around, so their numbers are a report, not
  a limit.
- **long-thin**: strips, a wave, a frame and a needle, up to 250 mm long.
- **round-holes**: a plate with 27 round holes of 1 to 10 mm, and three
  washers.
- **dense-trace**: a picture of 196 small shapes, some with holes, traced
  into cut lines with the default trace settings.
- **offset-trace**: the dense-trace picture with a 3 mm round outline
  outside it, cut instead of the picture.

The files are in `tests/fixtures/bench`. They were drawn for FlatCraft.

## The variants

- **quality**, **fast**, **outlines_last**: the three cut strategies, as you
  pick them in the job settings.
- **baseline**: the cut order without the newer tricks (nearest neighbour
  plus 2-opt only). It shows what the better order buys.
- **passes_chained** and **passes_separate**: two passes, once as one
  ring that goes round twice without lifting the blade (the default), once
  as two separate laps with a lift between them.

The short warm-up cut that turns the blade before a real job is left out
here: it is the same for every variant.

## What the columns mean

- **score** and **grade**: the quality report's summary (100 is perfect).
  The score is the share of the line on target, less up to 2 points for
  how far the blade tip runs off the line on average, so rows that are
  all on target still score apart: the closer the tip follows the line,
  the higher. The grade looks at the share on target, the worst stray,
  pushes and cuts into kept material.
- **deviation**: how far the blade tip strays from the planned line at its
  worst, mm.
- **start**: the worst stray where a cut begins, mm.
- **closure gap**: the worst gap where a ring should meet its start, mm.
- **into kept**: how deep a waste move cuts into material you keep, mm.
- **uncut**: line length the blade never cuts through, mm.
- **pushed**: how often the blade is pushed from behind.
- **travel mm** and **crossings**: blade-up moves, and how often they cross
  a line that is cut already. One kind of crossing does not count. When
  the point where a cut stops lies on another cut (a tick that ends in a
  line, or a ring whose start lies on another cut), the knife lifts out of
  that junction, and the move away passes over the other cut right there.
  That is the slit at the lift, not a snag, so a crossing of that other
  cut within the blade offset plus the keep-off of the lift is left out.
- **entry turn deg**: how far the blade has to turn at the starts of all
  cuts together, in degrees. The quality strategy spends some travel to
  keep this low.
- **segments** and **lifts**: straight moves with the blade down, and
  how often it goes up.
- **time s**: the time estimate in seconds.

## The rule

Every strategy row must stay as good as its row in
`tests/fixtures/bench/baseline.json`:

- the score drops by at most 0.1,
- each mm number grows by at most 5 % plus 0.002 mm,
- travel grows by at most 5 %,
- segments grow by at most 10 %,
- crossings grow by at most 1,
- the turn at the starts grows by at most 5 % plus 1 degree,
- lifts grow by at most 5 %,
- what the order aims for (travel plus the price of turns and crossings,
  see below) grows by at most 5 %,
- pushes and the cut into kept material never grow, not even a little.

The strategy rows (except tiny-dots) also stay within the device limit of
0.075 mm. The baseline and passes rows are for comparison only.
A change that makes the numbers better writes the new baseline in the same
commit, with the difference in the commit message.

Two more checks keep the cut order honest:

- **fast** has no more travel than **baseline** on every job, except
  what it spends to remove crossings or starts that turn too far for the
  blade to swivel in place: the newer order tricks never cost travel
  otherwise.
- **quality** does better than **baseline** at what it aims for, on every
  job: travel, plus a price for every turn of the blade at a start, plus
  a price for every crossing, added up. And it never has more crossings.
  On one job it may travel or turn a little more, when that removes
  crossings. The table below shows the three parts.

The test `cargo test -p flatcraft-engine --test benchmarks` checks all of
this in CI. `cargo xtask bench-quality` prints the tables with the time each
run took on your machine.

## Results

### test-sheet

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.72 | good | 0.0398 | 0.0362 | 0.0236 | 0.0000 | 0.0000 | 0 | 1353.1 | 30 | 3137 | 7674 | 108 | 107.4 |
| fast | 99.72 | good | 0.0429 | 0.0428 | 0.0244 | 0.0000 | 0.0000 | 0 | 1214.1 | 19 | 5880 | 8042 | 108 | 104.6 |
| outlines_last | 99.72 | good | 0.0475 | 0.0475 | 0.0495 | 0.0000 | 0.0000 | 0 | 1861.8 | 32 | 3700 | 7684 | 108 | 117.3 |
| baseline | 99.72 | good | 0.0398 | 0.0335 | 0.0190 | 0.0000 | 0.0000 | 0 | 1441.6 | 46 | 6572 | 8020 | 108 | 109.0 |
| passes_chained | 99.72 | good | 0.0398 | 0.0362 | 0.0236 | 0.0000 | 0.0000 | 0 | 1739.3 | 31 | 3137 | 14807 | 133 | 183.9 |
| passes_separate | 99.72 | good | 0.0417 | 0.0417 | 0.0278 | 0.0000 | 0.0000 | 0 | 1784.1 | 32 | 4219 | 15112 | 216 | 198.3 |

### small-text

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.90 | good | 0.0350 | 0.0350 | 0.0190 | 0.0000 | 0.0000 | 0 | 199.6 | 16 | 846 | 3803 | 36 | 23.7 |
| fast | 99.89 | good | 0.0350 | 0.0350 | 0.0138 | 0.0000 | 0.0000 | 0 | 221.9 | 13 | 2015 | 3934 | 36 | 24.2 |
| outlines_last | 99.90 | good | 0.0351 | 0.0351 | 0.0187 | 0.0000 | 0.0000 | 0 | 319.8 | 18 | 1184 | 3870 | 36 | 26.1 |
| baseline | 99.90 | good | 0.0342 | 0.0342 | 0.0174 | 0.0000 | 0.0000 | 0 | 216.8 | 24 | 2819 | 3992 | 36 | 24.1 |
| passes_chained | 99.90 | good | 0.0350 | 0.0350 | 0.0190 | 0.0000 | 0.0000 | 0 | 199.6 | 16 | 846 | 7477 | 36 | 38.0 |
| passes_separate | 99.90 | good | 0.0350 | 0.0350 | 0.0190 | 0.0000 | 0.0000 | 0 | 218.7 | 16 | 882 | 7522 | 72 | 44.1 |

### stickers-with-holes

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.77 | good | 0.0402 | 0.0361 | 0.0167 | 0.0000 | 0.0000 | 0 | 299.6 | 0 | 863 | 2014 | 15 | 27.2 |
| fast | 99.77 | good | 0.0402 | 0.0325 | 0.0218 | 0.0000 | 0.0000 | 0 | 301.2 | 2 | 1165 | 2024 | 15 | 27.2 |
| outlines_last | 99.77 | good | 0.0402 | 0.0340 | 0.0220 | 0.0000 | 0.0000 | 0 | 421.8 | 6 | 755 | 2006 | 15 | 30.0 |
| baseline | 99.77 | good | 0.0402 | 0.0300 | 0.0186 | 0.0000 | 0.0000 | 0 | 350.2 | 6 | 1021 | 1986 | 15 | 28.4 |
| passes_chained | 99.77 | good | 0.0402 | 0.0361 | 0.0167 | 0.0000 | 0.0000 | 0 | 299.6 | 0 | 863 | 3774 | 15 | 46.9 |
| passes_separate | 99.77 | good | 0.0402 | 0.0361 | 0.0224 | 0.0000 | 0.0000 | 0 | 310.8 | 0 | 895 | 3926 | 30 | 49.6 |

### tiny-dots

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.84 | good | 0.0426 | 0.0426 | 0.2248 | 0.0000 | 0.0000 | 0 | 328.0 | 10 | 471 | 6465 | 86 | 28.1 |
| fast | 99.85 | good | 0.0347 | 0.0347 | 0.2228 | 0.0000 | 0.0000 | 0 | 188.1 | 3 | 6150 | 6506 | 86 | 27.1 |
| outlines_last | 99.84 | good | 0.0426 | 0.0426 | 0.2248 | 0.0000 | 0.0000 | 0 | 328.0 | 10 | 471 | 6465 | 86 | 28.1 |
| baseline | 99.85 | good | 0.0347 | 0.0347 | 0.2228 | 0.0000 | 0.0000 | 0 | 281.3 | 25 | 6605 | 6631 | 86 | 28.8 |
| passes_chained | 99.85 | good | 0.0426 | 0.0426 | 0.2247 | 0.0000 | 0.0000 | 0 | 328.0 | 10 | 471 | 11701 | 86 | 35.2 |
| passes_separate | 99.85 | good | 0.0425 | 0.0425 | 0.2248 | 0.0000 | 0.0000 | 0 | 478.3 | 66 | 7294 | 13064 | 172 | 54.7 |

### long-thin

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.89 | good | 0.0310 | 0.0204 | 0.0053 | 0.0000 | 0.0000 | 0 | 88.1 | 1 | 90 | 1197 | 9 | 98.0 |
| fast | 99.89 | good | 0.0310 | 0.0214 | 0.0048 | 0.0000 | 0.0000 | 0 | 85.9 | 6 | 90 | 1197 | 9 | 98.0 |
| outlines_last | 99.89 | good | 0.0310 | 0.0204 | 0.0027 | 0.0000 | 0.0000 | 0 | 133.1 | 6 | 180 | 1206 | 9 | 99.0 |
| baseline | 99.89 | good | 0.0310 | 0.0214 | 0.0048 | 0.0000 | 0.0000 | 0 | 85.9 | 6 | 90 | 1197 | 9 | 98.0 |
| passes_chained | 99.89 | good | 0.0310 | 0.0204 | 0.0053 | 0.0000 | 0.0000 | 0 | 88.1 | 1 | 90 | 2376 | 9 | 192.9 |
| passes_separate | 99.89 | good | 0.0310 | 0.0204 | 0.0053 | 0.0000 | 0.0000 | 0 | 92.6 | 1 | 90 | 2385 | 18 | 194.4 |

### round-holes

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.88 | good | 0.0419 | 0.0419 | 0.0136 | 0.0000 | 0.0000 | 0 | 371.1 | 1 | 671 | 3919 | 34 | 33.0 |
| fast | 99.88 | good | 0.0326 | 0.0302 | 0.0061 | 0.0000 | 0.0000 | 0 | 394.7 | 4 | 1502 | 4003 | 34 | 33.4 |
| outlines_last | 99.88 | good | 0.0392 | 0.0392 | 0.0070 | 0.0000 | 0.0000 | 0 | 435.8 | 6 | 806 | 3910 | 34 | 34.3 |
| baseline | 99.88 | good | 0.0326 | 0.0325 | 0.0081 | 0.0000 | 0.0000 | 0 | 416.7 | 26 | 1291 | 3968 | 34 | 33.8 |
| passes_chained | 99.88 | good | 0.0419 | 0.0419 | 0.0136 | 0.0000 | 0.0000 | 0 | 371.1 | 1 | 671 | 7187 | 34 | 52.9 |
| passes_separate | 99.88 | good | 0.0419 | 0.0419 | 0.0151 | 0.0000 | 0.0000 | 0 | 400.0 | 1 | 1121 | 7778 | 68 | 59.5 |

### dense-trace

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.71 | good | 0.0489 | 0.0489 | 0.0240 | 0.0000 | 0.0000 | 0 | 952.8 | 65 | 4140 | 16466 | 251 | 115.8 |
| fast | 99.71 | good | 0.0459 | 0.0459 | 0.0212 | 0.0000 | 0.0000 | 0 | 744.6 | 70 | 14455 | 17296 | 251 | 113.6 |
| outlines_last | 99.71 | good | 0.0444 | 0.0444 | 0.0191 | 0.0000 | 0.0000 | 0 | 1219.8 | 102 | 4795 | 16495 | 251 | 120.9 |
| baseline | 99.71 | good | 0.0459 | 0.0459 | 0.0181 | 0.0000 | 0.0000 | 0 | 811.0 | 111 | 17086 | 17334 | 251 | 115.5 |
| passes_chained | 99.71 | good | 0.0489 | 0.0489 | 0.0240 | 0.0000 | 0.0000 | 0 | 952.8 | 65 | 4140 | 32032 | 251 | 173.2 |
| passes_separate | 99.71 | good | 0.0518 | 0.0518 | 0.0240 | 0.0000 | 0.0000 | 0 | 1131.8 | 67 | 5322 | 32645 | 502 | 217.7 |

### offset-trace

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.80 | good | 0.0328 | 0.0264 | 0.0202 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 1189 | 1 | 5.8 |
| fast | 99.80 | good | 0.0328 | 0.0264 | 0.0202 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 1189 | 1 | 5.8 |
| outlines_last | 99.80 | good | 0.0328 | 0.0264 | 0.0202 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 1189 | 1 | 5.8 |
| baseline | 99.80 | good | 0.0328 | 0.0264 | 0.0202 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 1189 | 1 | 5.8 |
| passes_chained | 99.80 | good | 0.0328 | 0.0264 | 0.0202 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 2364 | 1 | 11.1 |
| passes_separate | 99.80 | good | 0.0328 | 0.0264 | 0.0361 | 0.0000 | 0.0000 | 0 | 16.3 | 0 | 123 | 2365 | 2 | 11.3 |

## What the quality order aims for

The quality strategy picks the cut order with the lowest sum of three
parts: the travel in mm, a price per turn of the blade at a start (in mm
per radian), and a price per crossing (in mm). The baseline order only
looks at travel. Lower is better.

Quality and Outlines last add one more rule. An open path whose end
touches another cut (within the join tolerance, anywhere on that cut) is
cut toward it: starting at the touching end costs 2 mm extra. A tick at
the side of a line then starts at its free end and ends in the line's slit,
so the blade never starts next to a slit and catches its free edge. The
other direction still wins when it saves more than 2 mm of travel. When
both ends touch, the path ends at the cut that was made first; when
neither touched cut is made yet, or both ends touch the same cut, travel
decides. The rule only picks directions and starts once the order is
fixed, so it never changes the order. With feed bands (monotonic feed),
only cuts in the same band count. Fast keeps pure travel. The table below
leaves this rule out, since the baseline does not have it.

| job | variant | travel mm | turn mm | crossings mm | total mm |
|---|---|---|---|---|---|
| test-sheet | quality | 1353.1 | 109.5 | 150.0 | 1612.6 |
| test-sheet | baseline | 1441.6 | 229.4 | 230.0 | 1901.0 |
| small-text | quality | 199.6 | 29.5 | 80.0 | 309.1 |
| small-text | baseline | 216.8 | 98.4 | 120.0 | 435.3 |
| stickers-with-holes | quality | 299.6 | 30.1 | 0.0 | 329.7 |
| stickers-with-holes | baseline | 350.2 | 35.6 | 30.0 | 415.9 |
| tiny-dots | quality | 328.0 | 16.5 | 50.0 | 394.4 |
| tiny-dots | baseline | 281.3 | 230.6 | 125.0 | 636.9 |
| long-thin | quality | 88.1 | 3.1 | 5.0 | 96.2 |
| long-thin | baseline | 85.9 | 3.1 | 30.0 | 119.0 |
| round-holes | quality | 371.1 | 23.4 | 5.0 | 399.6 |
| round-holes | baseline | 416.7 | 45.0 | 130.0 | 591.8 |
| dense-trace | quality | 952.8 | 144.5 | 325.0 | 1422.3 |
| dense-trace | baseline | 811.0 | 596.4 | 555.0 | 1962.4 |
| offset-trace | quality | 15.8 | 4.3 | 0.0 | 20.1 |
| offset-trace | baseline | 15.8 | 4.3 | 0.0 | 20.1 |

## Travel crossings of the order improvement

A blade-up move that crosses a finished cut can snag a loose piece. The
order improvement (2-opt, Or-opt and the entry search) avoids crossings
but does not count them exactly. This sweep plans 118 small jobs (40 or 150
squares of 0.5 to 4.5 mm in 60 x 60 mm, seeds 1 to 59) with the improvement
and with the first nearest-neighbour order alone, and counts the crossings
in the simulation. The rule: the number of jobs the improvement makes
worse never grows, and the number it makes better never drops, give or
take 2 jobs (another computer's maths library can tip one close call the
other way). The crossings left after the improvement, all jobs together,
grow by at most 5 % plus 2.

| jobs | fewer crossings | more | same | crossings, construction alone | crossings, improved |
|---|---|---|---|---|---|
| 118 | 87 | 18 | 13 | 4089 | 3713 |
