# Screenshots are approximate

`screenshot` draws with Blitz, which is beta. What that costs today:

- **Blitz is pinned to `0.3.0-beta.6`.** Beta.8 needs `icu_normalizer` 2.4 and Boa 0.22 pins 2.3, so
  the two cannot be linked into one program. Move up when a Boa release allows it.
- **Said again after layout** (`ekyuma-render/src/adjust.rs`). A short inline element with space to
  its sides is drawn as an inline box, so a longer one still loses that space. Text filled with a
  gradient becomes a box too. Clamped text is cut after its lines with no ellipsis. A checkbox or
  radio the page styles with `appearance: none` gets no tick of ours. `text-overflow` cuts without
  its dots.
- **Not drawn at all yet.** CSS counters inside `content`, more than one column, vertical writing,
  `filter`, `border-image` and `accent-color`. A wide blur on a plain coloured shape is stood in for
  by a fade from its middle.
- **Measured sizes** (`getBoundingClientRect`) do not get those adjustments.
- **Fields** (`ekyuma-render/src/stand_ins.rs`). Much of a field is said again rather than drawn: a
  `placeholder` as grey text in the field, a date or time as plain text, a file field as a button
  with no file name, `range`, `progress` and `meter` as filled bars with no handle. A closed `select`
  shows only its chosen option. A page's styles for a browser's own parts of a field (slider track
  and handle, file button) are not applied.
- **Bold.** A face the page serves in one weight is not thickened when bold is asked for.
- **Icons from a sprite** are copied into each `svg` that uses them. A sprite kept in another file is
  not fetched.
- **Fonts.** Liberation stands in for Arial, Helvetica, Times and Courier, with DejaVu Sans behind
  it for symbols, Arabic and Hebrew, and Noto for Chinese, Japanese, Korean and emoji (one weight,
  so no bold, and emoji have no colour). A page that names another font gets the next one it lists,
  unless it serves the font itself. South Asian scripts, Ethiopic, rarer Chinese characters and
  emoji newer than the face draw as boxes, from a list of ranges in `prepare.rs`.
- **Animations** are looked at ten seconds in (`SETTLED` in `lib.rs`), so what fades or slides in
  is there and a cover that slides away is gone. One that lasts longer is caught part way, one that
  never ends at a fixed point of its cycle, and a message a stylesheet removes after a few seconds
  is already removed, in pictures and in snapshots.
- **Pictures** (`ekyuma-render/src/pictures.rs`). `srcset`, `<picture>` and a video's poster are
  settled before drawing, reading only width queries. AVIF and ICO cannot be decoded, so they show
  their `alt` text unless the page offers another type. `image-set()` in a stylesheet draws nothing.
- **What scripts paint** (`canvas`, sizes read from layout) is not there, and `video`, `iframe` and
  WebGL draw as nothing.
- **Scroll.** The picture is taken from the top; a page's own scrolled containers are not scrolled.
- **Disguised secrets.** A secret a page echoes is replaced in text and attributes, and one broken
  up by elements, gaps or zero-width marks refuses the picture. A server that draws it inside an
  image, writes it with CSS `content` or reorders its letters with styles is not detected.
- **Machine fonts in SVG.** Blitz's SVG path (`usvg`) loads the machine's fonts and has no way to be
  given ours, so `<text>` inside an SVG can draw differently on two machines. Everything else uses
  the compiled-in fonts. Fix upstream or vendor the one function before relying on byte-equal replay
  of pages with SVG text.
- **`noscript`** is never drawn.
- **A hostile page can still end the lane.** Absurd boxes and SVG dash patterns on inline elements
  are refused or removed, but a dash pattern inside an SVG image or a stylesheet, or a huge image,
  can exhaust memory. The process dies and the host sees the lane end; drawing in a child process
  would turn that into `render_failed`.
- **Cookies** are sent only to the page's own origin when fetching what a picture needs, so images
  behind a sign-in on another host are missing. A page keeps what its pictures were given, up to
  32 MB, so a later picture of it asks only for what it has not had. What it never had still counts
  against the lane's budget and is missing once that is spent.
- **Cost.** The worker grows by about the size of a style and layout engine. A host that cannot pay
  that builds `ekyuma-tool` without the `screenshot` feature.
- **Time.** Drawing is bounded by the lane's CPU cap only, and images are decoded without a size
  limit of our own: a hostile image can use the lane's memory up to its cap (Linux only, see
  `lane-limits.md`).
