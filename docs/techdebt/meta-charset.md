# `<meta charset>` is not read

`ekyuma_dom::decode` takes the character set from the `Content-Type` header, then a byte order mark,
then assumes UTF-8. A page that declares its set only in a `<meta>` tag and is not UTF-8 will show wrong
characters. The standard's prescan of the first 1,024 bytes is the fix. It matters for old non-UTF-8
sites, so do it when a target needs it or before `v0.1.0` is announced as general-purpose.
