# Import test fixtures

Made once by a small generator that is not kept in the repository.

- `square_20mm.pdf`: one A4 page with a 20 x 20 mm stroked square at x = y = 30 mm, written with `pdf-writer` 0.15.0.
- `two_pages.pdf`: two A4 pages with the same square on each, written with `pdf-writer` 0.15.0.
- `not_a_pdf.pdf`: the bytes `not a pdf` and a line break.
- `dot_144dpi.png`: a 144 x 72 px black dot on white, encoded with `image`, with a pHYs chunk of 5669 px/m (144 dpi).
- `dot_no_dpi.png`: the same pixels, encoded with `image`, with no pHYs chunk.
- `dot_5dpi.png`: the same pixels, encoded with `image`, with a pHYs chunk of 197 px/m (5 dpi).
- `dot_200dpi.tif`: the same pixels as an 8-bit grey TIFF with XResolution 200/1 and ResolutionUnit 2 (inch), written with the `tiff` crate's encoder.
- `clipped_page.svg`: written by hand. A 50 x 50 mm page with a 10 mm square in a group clipped to the whole page, and a 20 mm square in a group clipped to its left half.
- `circle_clip.svg`: written by hand. A 20 mm square in a group clipped to a circle whose box holds the square, yet cuts its corners.
- `root_without_size.svg`: written by hand. A root with a viewBox but no width and height, and a 10 x 10 rect inside.
- `root_10_by_10.svg`: written by hand. The same with width="10" and height="10" on the root.
