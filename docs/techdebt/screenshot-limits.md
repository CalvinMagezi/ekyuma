# Screenshots are approximate

`screenshot` draws with Blitz, which is beta. What that costs today:

- **Blitz is pinned to `0.3.0-beta.6`.** Beta.8 needs `icu_normalizer` 2.4 and Boa 0.22 pins 2.3, so
  the two cannot be linked into one program. Move up when a Boa release allows it.
- **Fields.** A `placeholder` is drawn by putting it in the field as grey text, and a closed `select`
  by showing only its chosen option, without the arrow. Checkboxes and radios look unlike a browser's.
- **Fonts.** Only DejaVu Sans, Sans Mono and Serif. A page that names another font gets one of these
  unless it serves the font itself, and scripts DejaVu lacks (Chinese, emoji) draw as boxes.
- **What scripts paint** (`canvas`, sizes read from layout) is not there, and `video`, `iframe` and
  WebGL draw as nothing.
- **Scroll.** The picture is taken from the top; a page's own scrolled containers are not scrolled.
- **Secrets drawn as pixels** by a server (inside an image, or written by CSS `content`) are not
  detected. Text and attributes are replaced, and a value split across elements refuses the picture.
- **Cost.** The worker grows by about the size of a style and layout engine. A host that cannot pay
  that builds `ekyuma-tool` without the `screenshot` feature.
- **Time.** Drawing is bounded by the lane's CPU cap only, and images are decoded without a size
  limit of our own: a hostile image can use the lane's memory up to its cap (Linux only, see
  `lane-limits.md`).
