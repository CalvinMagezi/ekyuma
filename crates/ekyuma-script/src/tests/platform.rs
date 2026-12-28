//! Web Crypto, broadcast channels, locks and `self.origin`.

use super::{no_net, run, text_of};

/// Run `body` as an async function and answer what it said.
fn says(body: &str) -> String {
    let (mut rt, r) = run(&format!(
        "<body><pre id=o></pre><script>const say = (...a) => {{ document.getElementById('o').textContent += a.join(' ') + ';'; }};\
         const hex = (b) => Array.from(new Uint8Array(b), (x) => x.toString(16).padStart(2, '0')).join('');\
         const utf = (s) => new TextEncoder().encode(s);\
         (async () => {{ {body} }})().catch((e) => say('FAILED', e.name, e.message));</script>"
    ));
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    rt.settle(1000, &mut no_net());
    text_of(&rt, "o")
}

#[test]
fn digests_and_hmac_match_the_published_answers() {
    let said = says(
        "say(hex(await crypto.subtle.digest('SHA-256', utf('abc'))));\
         say(hex(await crypto.subtle.digest({name:'sha-1'}, utf('abc'))));\
         const key = await crypto.subtle.importKey('raw', utf('Jefe'), {name:'HMAC', hash:'SHA-256'}, false, ['sign','verify']);\
         const data = utf('what do ya want for nothing?');\
         const mac = await crypto.subtle.sign('HMAC', key, data);\
         say(hex(mac)); say(await crypto.subtle.verify('HMAC', key, mac, data), await crypto.subtle.verify('HMAC', key, mac, utf('other')));\
         await crypto.subtle.exportKey('raw', key).catch((e) => say(e.name));",
    );
    assert_eq!(
        said,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad;\
         a9993e364706816aba3e25717850c26c9cd0d89d;\
         5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843;\
         true false;InvalidAccessError;"
    );
}

#[test]
fn a_password_is_stretched_and_a_json_web_key_goes_round() {
    let said = says(
        "const p = await crypto.subtle.importKey('raw', utf('password'), 'PBKDF2', false, ['deriveBits']);\
         say(hex(await crypto.subtle.deriveBits({name:'PBKDF2', hash:'SHA-256', salt: utf('salt'), iterations: 2}, p, 256)));\
         const key = await crypto.subtle.generateKey({name:'HMAC', hash:'SHA-256'}, true, ['sign']);\
         const jwk = await crypto.subtle.exportKey('jwk', key); say(jwk.kty, jwk.alg, jwk.k.length);\
         await crypto.subtle.deriveBits({name:'PBKDF2', hash:'SHA-256', salt: utf('salt'), iterations: 1e9}, p, 256).catch((e) => say(e.name));\
         await crypto.subtle.encrypt({name:'AES-GCM'}, key, utf('x')).catch((e) => say(e.name));",
    );
    assert_eq!(
        said,
        "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43;oct HS256 86;OperationError;NotSupportedError;"
    );
}

#[test]
fn random_values_fill_whole_number_arrays_only() {
    let said = says(
        "const a = crypto.getRandomValues(new Uint32Array(8)); say(new Set(a).size > 1);\
         say(crypto.getRandomValues(new BigUint64Array(1)).length);\
         say(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(crypto.randomUUID()));\
         try { crypto.getRandomValues(new Float64Array(1)) } catch (e) { say(e.name) }",
    );
    assert_eq!(said, "true;1;true;TypeMismatchError;");
}

#[test]
fn another_channel_of_the_same_name_hears_a_message() {
    let said = says(
        "const a = new BroadcastChannel('auth'), b = new BroadcastChannel('auth'), c = new BroadcastChannel('other');\
         a.onmessage = () => say('itself'); c.onmessage = () => say('wrong name');\
         b.addEventListener('message', (e) => say(e.data.event, self.origin, e instanceof MessageEvent, e.target === b));\
         const sent = {event: 'SIGNED_IN'}; a.postMessage(sent); sent.event = 'changed'; say('posted');",
    );
    assert_eq!(said, "posted;SIGNED_IN https://app.example.com true true;");
}

#[test]
fn a_lock_is_held_by_one_at_a_time() {
    let said = says(
        "const locks = navigator.locks;\
         const wait = () => new Promise((r) => setTimeout(r, 5));\
         const first = locks.request('token', async () => { say('one in'); await wait(); say('one out'); return 1; });\
         const second = locks.request('token', async () => { say('two in'); return 2; });\
         locks.request('token', {ifAvailable: true}, (lock) => say('busy', lock === null));\
         say((await locks.query()).pending.length);\
         say(await first, await second);",
    );
    assert_eq!(said, "one in;busy true;1;one out;two in;1 2;");
}

#[test]
fn a_signed_token_is_checked_against_a_public_key() {
    let said = says(include_str!("platform_signed.js"));
    assert_eq!(said, "true false;true false;");
}

#[test]
fn a_page_cannot_ask_for_work_without_end() {
    let said = says(
        "const p = await crypto.subtle.importKey('raw', utf('pw'), 'PBKDF2', false, ['deriveBits']);\
         let done = 0;\
         try { for (; done < 100; done++) await crypto.subtle.deriveBits({name:'PBKDF2', hash:'SHA-256', salt: new Uint8Array(1 << 20), iterations: 1}, p, 8192); }\
         catch (e) { say(e.name, done < 40) }\
         await crypto.subtle.digest('SHA-256', utf('x')).catch((e) => say(e.name));",
    );
    assert_eq!(said, "OperationError true;OperationError;");
}

#[test]
fn a_key_stays_what_it_was_made_and_cannot_be_copied() {
    let said = says(
        "const raw = utf('secret'); const key = await crypto.subtle.importKey('raw', raw, {name:'HMAC', hash:'SHA-256'}, false, ['verify']);\
         key.usages.push('sign'); await crypto.subtle.sign('HMAC', key, raw).catch((e) => say(e.name));\
         let seen = 0; const get = WeakMap.prototype.get; WeakMap.prototype.get = function (k) { seen++; return get.call(this, k); };\
         await crypto.subtle.verify('HMAC', key, raw, raw); WeakMap.prototype.get = get; say(seen);\
         try { structuredClone(key) } catch (e) { say(e.name) }\
         try { new BroadcastChannel('x').postMessage(() => 1) } catch (e) { say(e.name) }",
    );
    assert_eq!(said, "InvalidAccessError;0;DataCloneError;DataCloneError;");
}
