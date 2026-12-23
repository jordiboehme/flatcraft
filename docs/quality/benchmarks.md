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

The test `cargo test -p flatcraft-engine --test all benchmarks::` checks all of
this in CI. `cargo xtask bench-quality` prints the tables with the time each
run took on your machine.

## Results

### test-sheet

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.70 | good | 0.0382 | 0.0331 | 0.0244 | 0.0000 | 0.0000 | 0 | 937.3 | 9 | 2910 | 4140 | 86 | 149.4 |
| fast | 99.70 | good | 0.0382 | 0.0330 | 0.0244 | 0.0000 | 0.0000 | 0 | 998.7 | 10 | 4418 | 4374 | 86 | 151.2 |
| outlines_last | 99.70 | good | 0.0382 | 0.0329 | 0.0235 | 0.0000 | 0.0000 | 0 | 1476.4 | 26 | 3038 | 4148 | 86 | 159.1 |
| baseline | 99.71 | good | 0.0382 | 0.0331 | 0.0422 | 0.0000 | 0.0000 | 0 | 1272.6 | 37 | 4964 | 4335 | 86 | 156.1 |
| passes_chained | 99.70 | good | 0.0382 | 0.0331 | 0.0244 | 0.0000 | 0.0000 | 0 | 1323.4 | 12 | 2910 | 7884 | 111 | 278.3 |
| passes_separate | 99.70 | good | 0.0382 | 0.0331 | 0.0244 | 0.0000 | 0.0000 | 0 | 1358.2 | 13 | 3455 | 8077 | 172 | 288.7 |

### small-text

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.88 | good | 0.0317 | 0.0317 | 0.0182 | 0.0000 | 0.0000 | 0 | 199.6 | 16 | 846 | 2259 | 36 | 64.2 |
| fast | 99.88 | good | 0.0317 | 0.0317 | 0.0161 | 0.0000 | 0.0000 | 0 | 221.9 | 13 | 2015 | 2389 | 36 | 64.9 |
| outlines_last | 99.88 | good | 0.0314 | 0.0314 | 0.0133 | 0.0000 | 0.0000 | 0 | 319.8 | 18 | 1184 | 2325 | 36 | 66.8 |
| baseline | 99.88 | good | 0.0315 | 0.0315 | 0.0163 | 0.0000 | 0.0000 | 0 | 216.8 | 24 | 2819 | 2449 | 36 | 65.3 |
| passes_chained | 99.88 | good | 0.0317 | 0.0317 | 0.0182 | 0.0000 | 0.0000 | 0 | 199.6 | 16 | 846 | 4372 | 36 | 118.2 |
| passes_separate | 99.88 | good | 0.0317 | 0.0317 | 0.0182 | 0.0000 | 0.0000 | 0 | 218.7 | 16 | 882 | 4431 | 72 | 124.8 |

### stickers-with-holes

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.75 | good | 0.0404 | 0.0288 | 0.0167 | 0.0000 | 0.0000 | 0 | 299.6 | 0 | 863 | 1646 | 15 | 37.5 |
| fast | 99.75 | good | 0.0404 | 0.0281 | 0.0167 | 0.0000 | 0.0000 | 0 | 301.1 | 2 | 1165 | 1658 | 15 | 37.3 |
| outlines_last | 99.75 | good | 0.0404 | 0.0343 | 0.0159 | 0.0000 | 0.0000 | 0 | 421.3 | 6 | 755 | 1615 | 15 | 40.1 |
| baseline | 99.75 | good | 0.0404 | 0.0343 | 0.0186 | 0.0000 | 0.0000 | 0 | 350.2 | 6 | 1021 | 1618 | 15 | 38.7 |
| passes_chained | 99.75 | good | 0.0404 | 0.0288 | 0.0167 | 0.0000 | 0.0000 | 0 | 299.6 | 0 | 863 | 3042 | 15 | 67.5 |
| passes_separate | 99.75 | good | 0.0404 | 0.0288 | 0.0197 | 0.0000 | 0.0000 | 0 | 311.4 | 0 | 895 | 3209 | 30 | 70.0 |

### tiny-dots

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.76 | good | 0.0333 | 0.0333 | 0.0124 | 0.0000 | 0.0000 | 0 | 327.9 | 11 | 471 | 2581 | 86 | 54.2 |
| fast | 99.76 | good | 0.0330 | 0.0330 | 0.0223 | 0.0000 | 0.0000 | 0 | 187.9 | 3 | 6150 | 2594 | 86 | 57.6 |
| outlines_last | 99.76 | good | 0.0333 | 0.0333 | 0.0124 | 0.0000 | 0.0000 | 0 | 327.9 | 11 | 471 | 2581 | 86 | 54.2 |
| baseline | 99.76 | good | 0.0333 | 0.0333 | 0.0168 | 0.0000 | 0.0000 | 0 | 282.6 | 26 | 6605 | 2703 | 86 | 60.3 |
| passes_chained | 99.76 | good | 0.0337 | 0.0337 | 0.0125 | 0.0000 | 0.0000 | 0 | 327.9 | 11 | 471 | 4473 | 86 | 77.8 |
| passes_separate | 99.76 | good | 0.0333 | 0.0333 | 0.0191 | 0.0000 | 0.0000 | 0 | 479.5 | 70 | 7294 | 5259 | 172 | 111.5 |

### long-thin

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.89 | good | 0.0334 | 0.0204 | 0.0053 | 0.0000 | 0.0000 | 0 | 88.1 | 1 | 90 | 1039 | 9 | 105.3 |
| fast | 99.89 | good | 0.0334 | 0.0214 | 0.0049 | 0.0000 | 0.0000 | 0 | 85.9 | 6 | 90 | 1045 | 9 | 105.5 |
| outlines_last | 99.89 | good | 0.0334 | 0.0204 | 0.0028 | 0.0000 | 0.0000 | 0 | 133.1 | 6 | 180 | 1049 | 9 | 106.3 |
| baseline | 99.89 | good | 0.0334 | 0.0214 | 0.0049 | 0.0000 | 0.0000 | 0 | 85.9 | 6 | 90 | 1045 | 9 | 105.5 |
| passes_chained | 99.89 | good | 0.0334 | 0.0204 | 0.0053 | 0.0000 | 0.0000 | 0 | 88.1 | 1 | 90 | 2069 | 9 | 207.7 |
| passes_separate | 99.89 | good | 0.0334 | 0.0204 | 0.0053 | 0.0000 | 0.0000 | 0 | 92.6 | 1 | 90 | 2069 | 18 | 209.1 |

### round-holes

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.84 | good | 0.0343 | 0.0343 | 0.0113 | 0.0000 | 0.0000 | 0 | 371.1 | 1 | 671 | 2584 | 34 | 34.8 |
| fast | 99.84 | good | 0.0344 | 0.0344 | 0.0072 | 0.0000 | 0.0000 | 0 | 394.2 | 3 | 1502 | 2690 | 34 | 35.4 |
| outlines_last | 99.84 | good | 0.0344 | 0.0344 | 0.0083 | 0.0000 | 0.0000 | 0 | 434.3 | 6 | 806 | 2639 | 34 | 36.1 |
| baseline | 99.84 | good | 0.0362 | 0.0362 | 0.0116 | 0.0000 | 0.0000 | 0 | 416.9 | 26 | 1291 | 2630 | 34 | 35.7 |
| passes_chained | 99.84 | good | 0.0343 | 0.0343 | 0.0113 | 0.0000 | 0.0000 | 0 | 371.1 | 1 | 671 | 4532 | 34 | 55.0 |
| passes_separate | 99.84 | good | 0.0362 | 0.0362 | 0.0113 | 0.0000 | 0.0000 | 0 | 402.0 | 1 | 1121 | 5167 | 68 | 62.1 |

### dense-trace

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.69 | good | 0.0429 | 0.0394 | 0.0388 | 0.0000 | 0.0000 | 0 | 952.1 | 66 | 4140 | 13271 | 251 | 211.7 |
| fast | 99.70 | good | 0.0429 | 0.0417 | 0.0423 | 0.0000 | 0.0000 | 0 | 745.8 | 70 | 14455 | 14112 | 251 | 211.9 |
| outlines_last | 99.69 | good | 0.0429 | 0.0417 | 0.0392 | 0.0000 | 0.0000 | 0 | 1218.5 | 101 | 4795 | 13311 | 251 | 214.6 |
| baseline | 99.69 | good | 0.0429 | 0.0417 | 0.0420 | 0.0000 | 0.0000 | 0 | 809.8 | 111 | 17086 | 14177 | 251 | 213.2 |
| passes_chained | 99.69 | good | 0.0429 | 0.0394 | 0.0388 | 0.0000 | 0.0000 | 0 | 952.1 | 66 | 4140 | 25612 | 251 | 349.0 |
| passes_separate | 99.69 | good | 0.0429 | 0.0394 | 0.0388 | 0.0000 | 0.0000 | 0 | 1130.2 | 67 | 5322 | 26269 | 502 | 396.9 |

### offset-trace

| variant | score | grade | deviation | start | closure gap | into kept | uncut | pushed | travel mm | crossings | entry turn deg | segments | lifts | time s |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| quality | 99.74 | good | 0.0342 | 0.0268 | 0.0044 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 886 | 1 | 10.5 |
| fast | 99.74 | good | 0.0342 | 0.0268 | 0.0044 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 886 | 1 | 10.5 |
| outlines_last | 99.74 | good | 0.0342 | 0.0268 | 0.0044 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 886 | 1 | 10.5 |
| baseline | 99.74 | good | 0.0342 | 0.0268 | 0.0044 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 886 | 1 | 10.5 |
| passes_chained | 99.74 | good | 0.0342 | 0.0268 | 0.0044 | 0.0000 | 0.0000 | 0 | 15.8 | 0 | 123 | 1759 | 1 | 20.5 |
| passes_separate | 99.74 | good | 0.0342 | 0.0268 | 0.0044 | 0.0000 | 0.0000 | 0 | 16.3 | 0 | 123 | 1761 | 2 | 20.6 |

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
| test-sheet | quality | 937.3 | 101.6 | 45.0 | 1083.9 |
| test-sheet | baseline | 1272.6 | 173.3 | 185.0 | 1630.9 |
| small-text | quality | 199.6 | 29.5 | 80.0 | 309.1 |
| small-text | baseline | 216.8 | 98.4 | 120.0 | 435.3 |
| stickers-with-holes | quality | 299.6 | 30.1 | 0.0 | 329.8 |
| stickers-with-holes | baseline | 350.2 | 35.6 | 30.0 | 415.8 |
| tiny-dots | quality | 327.9 | 16.5 | 55.0 | 399.4 |
| tiny-dots | baseline | 282.6 | 230.6 | 130.0 | 643.2 |
| long-thin | quality | 88.1 | 3.1 | 5.0 | 96.2 |
| long-thin | baseline | 85.9 | 3.1 | 30.0 | 119.0 |
| round-holes | quality | 371.1 | 23.4 | 5.0 | 399.6 |
| round-holes | baseline | 416.9 | 45.0 | 130.0 | 591.9 |
| dense-trace | quality | 952.1 | 144.5 | 330.0 | 1426.6 |
| dense-trace | baseline | 809.8 | 596.4 | 555.0 | 1961.2 |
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
