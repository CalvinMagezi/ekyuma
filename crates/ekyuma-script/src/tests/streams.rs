//! Web streams and a response's body, as page frameworks use them.

use super::{no_net, start, text_of};

/// The page writes what it found into `#o`; a script error fails the test.
fn says(script: &str) -> String {
    let mut rt = start(&format!(
        "<body><pre id=o></pre><script>\
         const say = (...a) => {{ document.getElementById('o').textContent += a.join(' ') + ';'; }};{script}</script></body>"
    ));
    let mut net = no_net();
    let r = rt.run_page_scripts(&mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    let r = rt.settle(100, &mut net);
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    text_of(&rt, "o")
}

#[test]
fn a_stream_is_written_piped_and_read() {
    let said = says(
        "let c; const source = new ReadableStream({ start(x) { c = x; } });\
         const shout = new TransformStream({ transform(t, out) { out.enqueue(t.toUpperCase()); }, flush(out) { out.enqueue('end'); } });\
         const [one, two] = source.pipeThrough(shout).tee();\
         (async () => { for await (const piece of one) say('one', piece); say('done'); })();\
         (async () => { const r = two.getReader(); let all = ''; for (;;) { const { value, done } = await r.read(); if (done) break; all += value; } say('two', all); })();\
         c.enqueue('a'); c.enqueue('b'); c.close();\
         say(source.locked);",
    );
    // Which of the two readers hears of the end first is not something a page may count on.
    let mut said: Vec<&str> = said.split_terminator(';').collect();
    said.sort_unstable();
    assert_eq!(
        said,
        ["done", "one A", "one B", "one end", "true", "two ABend"]
    );
}

#[test]
fn a_body_reads_as_a_stream_and_a_stream_makes_a_body() {
    let said = says(
        "const bytes = new TextEncoder().encode('h\u{e9}!');\
         const cut = new ReadableStream({ start(c) { c.enqueue(bytes.slice(0, 2)); c.enqueue(bytes.slice(2)); c.close(); } });\
         const r = new Response(cut); const copy = r.clone();\
         r.text().then((t) => say('text', t)); copy.text().then((t) => say('copy', t));\
         const plain = new Response('xy');\
         plain.body.pipeThrough(new TextDecoderStream()).getReader().read().then((p) => say('plain', p.value, plain.bodyUsed));",
    );
    let mut said: Vec<&str> = said.split_terminator(';').collect();
    said.sort_unstable();
    assert_eq!(said, ["copy h\u{e9}!", "plain xy true", "text h\u{e9}!"]);
}
