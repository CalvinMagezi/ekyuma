# Documents made beside the page

`DOMParser`, `createHTMLDocument` and `createDocument` make documents in the page's own arena. What is
left out:

- There is no XML parser. The XML types are read as HTML and the first element made the root, so a
  self-closing tag nests what follows it, and names are lowercased outside SVG and MathML.
- Each call keeps its nodes until the page is left, as `innerHTML` does, within the node limit.
- `isConnected` is false in them, where a browser says true.
- Only the newest 64 node iterators are moved off a node before it leaves.
- Attribute prefixes are dropped when markup is parsed (`xlink:href` reads as `href`), in every
  document. A sanitizer's output differs from Chromium's in that only.
- A form has no named access to its controls, so a sanitizer keeps a form that Chromium would take
  out as clobbered. The names that would clobber are still removed.
