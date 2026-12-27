# Documents made beside the page

`DOMParser`, `createHTMLDocument` and `createDocument` make documents in the page's own arena. What is
left out:

- There is no XML parser. The XML types are read as HTML and the first element made the root, so a
  self-closing tag nests what follows it, and names are lowercased outside SVG and MathML.
- Each call keeps its nodes until the page is left, as `innerHTML` does, within the node limit. A
  sanitizer that copies what it walks (DOMPurify before 3.5) can use the limit up on input made for
  it, and the page can then make no more nodes.
- Deep nesting is refused at 2,000 elements, and a sanitizer that recurses into each nested
  template stops at the engine's recursion limit. Both end with nothing let through.
- `isConnected` is false in them, where a browser says true.
- `childNodes` is the list as it was when read, not a live one. A form's is the same object each
  time and is refreshed when read again.
- A copy of a whole document is a fragment, and a malformed XML type gives no `parsererror`. There
  is no `XMLSerializer`.
- Attribute prefixes are dropped when markup is parsed (`xlink:href` reads as `href`), in every
  document. A sanitizer's output differs from Chromium's in that only.
- A form has no named access to its controls, so a sanitizer keeps a form that Chromium would take
  out as clobbered. The names that would clobber are still removed.
- A script in a template of a parsed document does not run when it is moved into the page, where a
  browser runs it. A template in the page is read with scripting on, so a `noscript` in it holds
  text where a browser gives it elements.
