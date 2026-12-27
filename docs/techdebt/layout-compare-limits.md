# What `layout` and `layout_diff` do not see

The looks are Ekyuma's own layout, compared with Ekyuma's own earlier layout. Where Ekyuma draws
differently from a browser (`screenshot-limits.md`), both sides differ the same way, so it is not
reported as a change. It can also mean a fault only a real browser shows is missed.

- **A phone is a width and a height.** There is no touch, `pointer: coarse` or `hover: none`, the
  pixel ratio is 1, and the user agent stays Ekyuma's own. A page that picks its phone layout by any
  of those shows its desktop one. A phone test that needs them still runs on Chromium.
- **Sideways scroll and clipping** follow `overflow` and `transform`. `clip-path`, `clip`, `mask`
  and stacking order are not read, so something hidden under another box, or only by those, is
  listed as seen. An overlap under a menu or dialog the page opened on purpose may be reported.
- **Bars stuck to the window.** On a page longer than the window, a `fixed` or `sticky` box over
  other content is not reported: it can be scrolled out from under. A bar that covers the last line
  of a long page is missed.
- **Words that do not fit** are checked in buttons and links only.
- **Very large pages.** Only 1200 things and 100 faults of each kind are kept, and the look says so.
  `looks` handed back as `before` must still fit in one request line (1 MiB).
- **Colour, fonts, spacing inside a box and pictures' content** are not compared. A page whose
  colours broke "looks the same". Use `screenshot` to see.
- **Text in scripts with no compiled-in face** (Ethiopic, South and East Asian) is boxes, so its
  width is a guess. Overlaps there are less trustworthy.
- **Matching** is by kind, name and place. A list that was reordered and reworded at once is told as
  things gone and new.
- **A page's own answer to resizing is real.** Looking at two widths tells the page twice, and it
  may load more or keep a menu open afterwards, as a browser window that was dragged would.

Fix when a phone test in HQ needs one of these: touch and pixel ratio first.
