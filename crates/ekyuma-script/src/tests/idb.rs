use super::*;
use crate::Storage;

/// Run `script` in a page given `storage`; `log(...)` lines are what it saw.
fn page(storage: Storage, script: &str) -> (ScriptRuntime, Vec<String>) {
    let html = format!(
        "<pre id=out></pre><script>
        const out = [];
        const log = (...a) => {{ out.push(a.join(' ')); document.getElementById('out').textContent = out.join('\\n'); }};
        const ask = (r) => new Promise((yes, no) => {{ r.oncomplete = r.onsuccess = () => yes(r.result); r.onabort = r.onerror = () => no(r.error); }});
        const done = (tx) => new Promise((yes, no) => {{ tx.oncomplete = () => yes(); tx.onabort = () => no(tx.error); }});
        const open = (name, version, upgrade) => {{ const r = indexedDB.open(name, version); r.onupgradeneeded = (e) => upgrade && upgrade(r.result, e, r.transaction); return ask(r); }};
        (async () => {{ {script} }})().then(() => log('end'), (e) => log('failed', e && e.name, e && e.message));
        </script>"
    );
    let mut rt = ScriptRuntime::new(
        parse_html(&html).unwrap(),
        Url::parse("https://app.example.com/").unwrap(),
        Config {
            storage,
            ..Config::default()
        },
    )
    .unwrap();
    let report = rt.run_page_scripts(&mut no_net());
    let text = text_of(&rt, "out");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    lines.extend(report.errors.iter().map(|e| format!("error: {e}")));
    (rt, lines)
}

fn said(script: &str) -> Vec<String> {
    page(Storage::default(), script).1
}

#[test]
fn a_key_value_store_is_carried_to_the_next_page() {
    let (mut rt, lines) = page(
        Storage::default(),
        "const db = await open('kv', undefined, (db) => db.createObjectStore('s'));
         const tx = db.transaction('s', 'readwrite');
         tx.objectStore('s').put({ at: new Date(0), tags: new Set(['a']) }, 'note');
         tx.objectStore('s').put('plain \\u{1F600} \\uD800', 'text');
         await done(tx);
         log(db.version, [...db.objectStoreNames].join(), indexedDB.cmp(1, 'a'));",
    );
    assert_eq!(lines, ["1 s -1", "end"]);
    let carried = rt.storage();
    assert_eq!(carried.idb.len(), 3);
    assert!(carried.local.is_empty());
    let debug = format!("{carried:?}");
    assert!(!debug.contains("plain"), "{debug}");
    drop(rt); // one runtime to a thread

    // A page that never opens the database still hands it on.
    let (mut rt, _) = page(carried, "log('nothing');");
    let carried = rt.storage();
    assert_eq!(carried.idb.len(), 3);
    drop(rt);

    let (_, lines) = page(
        carried,
        "const db = await open('kv');
         const s = db.transaction('s').objectStore('s');
         const note = await ask(s.get('note'));
         log(note.at.getTime(), note.tags.has('a'), (await ask(db.transaction('s').objectStore('s').get('text'))).length);
         log((await indexedDB.databases()).map((d) => d.name + '@' + d.version).join());",
    );
    assert_eq!(lines, ["0 true 10", "kv@1", "end"]);
}

#[test]
fn a_transaction_stays_usable_across_awaits_and_ends_when_left_alone() {
    let lines = said(
        "const db = await open('a', 1, (db) => db.createObjectStore('s'));
         const tx = db.transaction('s', 'readwrite');
         const s = tx.objectStore('s');
         await ask(s.put(1, 'n'));
         const n = await ask(s.get('n'));
         await null; await null; await Promise.resolve().then(() => {});
         await ask(s.put(n + 1, 'n'));
         log('same transaction', await ask(s.get('n')));
         await new Promise((r) => setTimeout(r, 0));
         try { s.get('n'); log('still open'); } catch (e) { log(e.name); }
         const ro = db.transaction('s').objectStore('s');
         try { ro.put(1, 'n'); } catch (e) { log(e.name); }
         try { db.transaction('missing'); } catch (e) { log(e.name); }",
    );
    // The timer runs when the session lets the virtual clock move.
    assert_eq!(lines, ["same transaction 2"]);
    let (mut rt, _) = page(
        Storage::default(),
        "const db = await open('a', 1, (db) => db.createObjectStore('s'));
         const s = db.transaction('s', 'readwrite').objectStore('s');
         await ask(s.put(1, 'n'));
         await new Promise((r) => setTimeout(r, 0));
         try { s.get('n'); log('still open'); } catch (e) { log(e.name); }
         const ro = db.transaction('s').objectStore('s');
         try { ro.put(1, 'n'); } catch (e) { log(e.name); }
         try { db.transaction('missing'); } catch (e) { log(e.name); }",
    );
    rt.settle(100, &mut no_net());
    assert_eq!(
        text_of(&rt, "out"),
        "TransactionInactiveError\nReadOnlyError\nNotFoundError\nend"
    );
}

#[test]
fn a_failed_request_or_an_abort_leaves_nothing_behind() {
    let lines = said(
        "const db = await open('a', 1, (db) => db.createObjectStore('s', { keyPath: 'id' }));
         const write = () => db.transaction('s', 'readwrite');
         const all = () => ask(db.transaction('s').objectStore('s').getAllKeys());
         let tx = write();
         tx.objectStore('s').add({ id: 1 });
         tx.objectStore('s').add({ id: 1 });
         await done(tx).catch((e) => log('aborted', e.name));
         log('kept', (await all()).length);
         tx = write();
         tx.objectStore('s').add({ id: 1 });
         tx.objectStore('s').add({ id: 1 }).onerror = (e) => { e.preventDefault(); log('handled'); };
         await done(tx);
         log('kept', (await all()).length);
         tx = write();
         tx.objectStore('s').put({ id: 2 }).onsuccess = () => tx.abort();
         tx.oncomplete = () => log('completed');
         await new Promise((r) => { tx.onabort = r; });
         log('kept', (await all()).join());
         tx = write();
         tx.objectStore('s').put({ id: 3 }).onsuccess = () => { throw new Error('boom'); };
         await done(tx).catch(() => {});
         log('kept', (await all()).join(), tx.error.name);
         try { write().objectStore('s').put({ id: 4, f() {} }); } catch (e) { log(e.name); }
         try { write().objectStore('s').put({}); } catch (e) { log(e.name); }",
    );
    assert_eq!(
        lines,
        [
            "aborted ConstraintError",
            "kept 0",
            "handled",
            "kept 1",
            "kept 1",
            "kept 1 AbortError",
            "DataCloneError",
            "DataError",
            "end",
            "error: boom",
        ]
    );
}

#[test]
fn indexes_ranges_and_cursors_walk_in_key_order() {
    let lines = said(
        "const db = await open('a', 1, (db) => {
             const s = db.createObjectStore('p', { keyPath: 'id', autoIncrement: true });
             s.createIndex('age', 'age');
             s.createIndex('tag', 'tags', { multiEntry: true });
             s.createIndex('mail', 'mail', { unique: true });
         });
         const tx = db.transaction('p', 'readwrite');
         const p = tx.objectStore('p');
         for (const [age, mail, tags] of [[30, 'a', ['x', 'y']], [20, 'b', ['y']], [30, 'c', []], [40, 'd', ['x', 'x']]]) p.put({ age, mail, tags });
         await done(tx);
         const read = () => db.transaction('p').objectStore('p');
         log((await ask(read().getAllKeys())).join());
         log((await ask(read().index('age').getAll(IDBKeyRange.lowerBound(30)))).map((r) => r.id).join());
         log(await ask(read().index('tag').count('x')), await ask(read().count(IDBKeyRange.bound(2, 3))), (await ask(read().index('mail').get('c'))).id);
         const walk = (source, range, dir) => new Promise((done) => {
             const seen = [];
             source.openCursor(range, dir).onsuccess = (e) => {
                 const c = e.target.result;
                 if (!c) return done(seen.join(' '));
                 seen.push(c.key + ':' + c.primaryKey);
                 c.continue();
             };
         });
         log(await walk(read().index('age'), null, 'next'));
         log(await walk(read().index('age'), null, 'prev'));
         log(await walk(read().index('age'), null, 'nextunique'));
         log(await walk(read().index('age'), null, 'prevunique'));
         log(await walk(read(), IDBKeyRange.upperBound(3, true), 'prev'));
         const up = db.transaction('p', 'readwrite');
         up.objectStore('p').index('age').openCursor().onsuccess = (e) => {
             const c = e.target.result;
             if (!c) return;
             if (c.value.age === 20) c.delete(); else c.update({ ...c.value, seen: true });
             c.continue();
         };
         await done(up);
         log((await ask(read().getAll())).map((r) => r.id + (r.seen ? '+' : '-')).join(), await ask(read().index('tag').count('y')));
         const twice = db.transaction('p', 'readwrite');
         twice.objectStore('p').add({ mail: 'a' });
         await done(twice).catch((e) => log(e.name));
         const next = db.transaction('p', 'readwrite').objectStore('p');
         log(await ask(next.add({ mail: 'z' })), (await ask(next.get(5))).mail);",
    );
    assert_eq!(
        lines,
        [
            "1,2,3,4",
            "1,3,4",
            "2 2 3",
            "20:2 30:1 30:3 40:4",
            "40:4 30:3 30:1 20:2",
            "20:2 30:1 40:4",
            "40:4 30:1 20:2",
            "2:2 1:1",
            "1+,3+,4+ 1",
            "ConstraintError",
            "5 z",
            "end",
        ]
    );
}

#[test]
fn a_newer_version_asks_the_old_connection_to_close() {
    let lines = said(
        "const old = await open('a', 1, (db) => db.createObjectStore('s'));
         const r = indexedDB.open('a', 2);
         r.onblocked = () => { log('blocked'); old.close(); };
         r.onupgradeneeded = (e) => { log('upgrade', e.oldVersion, e.newVersion); r.result.createObjectStore('t'); };
         old.onversionchange = (e) => log('versionchange', e.oldVersion, e.newVersion);
         const db = await ask(r);
         log([...db.objectStoreNames].join());
         db.onversionchange = () => db.close();
         await open('a', 1).catch((e) => log(e.name));
         const bad = indexedDB.open('a', 3);
         bad.onupgradeneeded = () => { bad.result.createObjectStore('u'); bad.transaction.abort(); };
         await ask(bad).catch((e) => log(e.name));
         const same = await open('a');
         log(same.version, [...same.objectStoreNames].join());
         same.close();
         await ask(indexedDB.deleteDatabase('a'));
         log((await indexedDB.databases()).length);",
    );
    assert_eq!(
        lines,
        [
            "versionchange 1 2",
            "blocked",
            "upgrade 1 2",
            "s,t",
            "VersionError",
            "AbortError",
            "2 s,t",
            "0",
            "end",
        ]
    );
}

#[test]
fn a_copy_keeps_its_shape_and_a_full_database_refuses() {
    let lines = said(
        "const a = { list: [1, , -0, NaN], map: new Map([[{ k: 1 }, 2n]]), bytes: new Uint16Array([1, 65535]) };
         a.self = a;
         a['__proto__x'] = 1;
         const b = structuredClone(a);
         log(b !== a, b.self === b, 1 in b.list, Object.is(b.list[2], -0), b.list[3], [...b.map.values()][0] === 2n, b.bytes[1]);
         const db = await open('a', 1, (db) => db.createObjectStore('s'));
         const big = 'x'.repeat(3 * 1024 * 1024);
         for (const k of [1, 2, 3]) {
             const tx = db.transaction('s', 'readwrite');
             tx.objectStore('s').put(big, k);
             await done(tx).then(() => log('kept', k), (e) => log(e.name));
         }",
    );
    assert_eq!(
        lines,
        [
            "true true false true NaN true 65535",
            "kept 1",
            "kept 2",
            "QuotaExceededError",
            "end"
        ]
    );
}

#[test]
fn a_page_that_never_stops_asking_is_stopped() {
    let (mut rt, lines) = page(
        Storage::default(),
        "const db = await open('a', 1, (db) => db.createObjectStore('s'));
         const s = db.transaction('s').objectStore('s');
         const again = () => { s.get(1).onsuccess = again; };
         again();",
    );
    assert_eq!(
        lines,
        [
            "end",
            "error: IndexedDB: the page asked for more work than a page may"
        ]
    );
    rt.settle(5_000, &mut no_net());
    assert!(!rt.timers_pending());
}

#[test]
fn large_and_deep_values_are_copied_in_reasonable_time() {
    let lines = said(
        "const db = await open('a', 1, (db) => db.createObjectStore('s').createIndex('t', '', { multiEntry: true }));
         const write = (v, k) => { const tx = db.transaction('s', 'readwrite'); tx.objectStore('s').put(v, k); return done(tx); };
         const read = (k) => ask(db.transaction('s').objectStore('s').get(k));
         await write(new Uint8Array(300000).fill(7), 'bytes');
         log((await read('bytes'))[299999]);
         await write(Array.from({ length: 5000 }, (_, i) => i % 4000), 'many');
         log(await ask(db.transaction('s').objectStore('s').index('t').count()));
         let o = { v: 1 };
         for (let i = 0; i < 500; i++) o = { n: o };
         await write(o, 'deep');
         let back = await read('deep');
         let depth = 0;
         while (back.n) { back = back.n; depth++; }
         log(depth, back.v);
         const holes = [];
         holes[3] = 'x';
         holes.tag = 'y';
         await write(holes, 'holes');
         const h = await read('holes');
         log(h.length, 0 in h, h[3], h.tag);
         try { structuredClone(new Proxy({ a: 1 }, {})); } catch (e) { log(e.name); }
         try { await write({ state: Proxy.revocable({}, {}).proxy }, 'p'); } catch (e) { log(e.name); }
         try { structuredClone(new Array(4294967295)); } catch (e) { log(e.name); }
         let a = [1];
         for (let i = 0; i < 12; i++) a = [a, a, a, a, a, a];
         try { indexedDB.cmp(a, a); } catch (e) { log(e.name); }",
    );
    assert_eq!(
        lines,
        [
            "7",
            "4001", // and the bytes, themselves a key
            "500 1",
            "4 false x y",
            "DataCloneError",
            "DataCloneError",
            "DataCloneError",
            "DataError",
            "end",
        ]
    );
}

#[test]
fn an_upgrade_waits_its_turn_and_counts_what_came_before() {
    let lines = said(
        "const old = await open('a', 1, (db) => db.createObjectStore('s', { autoIncrement: true }));
         const tx = old.transaction('s', 'readwrite');
         tx.objectStore('s').put({ k: 1 });
         tx.objectStore('s').put({ k: 1 });
         tx.oncomplete = () => log('old write complete');
         old.close();
         const r = indexedDB.open('a', 2);
         r.onupgradeneeded = () => {
             log('upgradeneeded');
             const s = r.transaction.objectStore('s');
             s.clear();
             s.createIndex('u', 'k', { unique: true });
             s.add({ k: 1 });
         };
         r.addEventListener('success', () => log('listener added first runs first'));
         r.onsuccess = () => log('handler');
         await new Promise((yes) => r.addEventListener('success', yes));
         log(await ask(r.result.transaction('s').objectStore('s').index('u').count()));
         const same = indexedDB.open('a');
         same.onsuccess = () => log('on');
         same.addEventListener('success', () => log('then the listener'));
         await new Promise((yes) => same.addEventListener('success', yes));",
    );
    assert_eq!(
        lines,
        [
            "old write complete",
            "upgradeneeded",
            "listener added first runs first",
            "handler",
            "1",
            "on",
            "then the listener",
            "end",
        ]
    );
}

#[test]
fn a_long_name_does_not_lose_the_database_on_the_next_page() {
    let (mut rt, lines) = page(
        Storage::default(),
        "const name = 'n'.repeat(1000000);
         const keep = await open('keep', 1, (db) => db.createObjectStore('s'));
         const tx = keep.transaction('s', 'readwrite');
         tx.objectStore('s').put('precious', 'k');
         await done(tx);
         const big = await open('big', 1, (db) => db.createObjectStore(name));
         const w = big.transaction(name, 'readwrite');
         for (let i = 0; i < 40; i++) w.objectStore(name).put(i, i);
         await done(w);
         try { await open('full', 1, (db) => { for (let i = 0; i < 9; i++) db.createObjectStore(i + name); }); } catch (e) { log(e.name); }
         log('stored');",
    );
    assert!(lines.contains(&"stored".to_owned()), "{lines:?}");
    let carried = rt.storage();
    drop(rt);
    let (_, lines) = page(
        carried,
        "const keep = await open('keep');
         log(await ask(keep.transaction('s').objectStore('s').get('k')));
         const big = await open('big');
         const name = big.objectStoreNames[0];
         log(name.length, await ask(big.transaction(name).objectStore(name).count()));",
    );
    assert_eq!(lines, ["precious", "1000000 40", "end"]);
}

/// The database is read and run when first asked for, which may be after the page has changed what
/// it is built from. It was taken before any page script ran.
#[test]
fn the_database_asked_for_late_is_not_built_from_what_the_page_put_in_its_place() {
    let lines = said(
        "const define = Object.defineProperty;
         window.EventTarget = window.Event = window.DOMException = window.Blob = null;
         Object.defineProperty = () => { throw new Error('taken'); };
         indexedDB.cmp(1, 2);
         Object.defineProperty = define;
         const db = await open('late', 1, (db) => db.createObjectStore('s'));
         const tx = db.transaction('s', 'readwrite');
         tx.objectStore('s').put('kept', 'k');
         await done(tx);
         log(await ask(db.transaction('s').objectStore('s').get('k')));",
    );
    assert_eq!(lines, ["kept", "end"]);
}

#[test]
fn a_page_that_has_not_asked_sees_the_database_is_there() {
    let lines = said(
        "log('indexedDB' in window, 'IDBKeyRange' in window);
         log(structuredClone(new Map([[1, 2]])).get(1));
         const mine = () => 'mine';
         window.IDBKeyRange = mine;
         indexedDB = null;
         log(typeof indexedDB.open, typeof IDBTransaction);
         log(window.IDBKeyRange === mine, indexedDB === window.indexedDB);",
    );
    assert_eq!(
        lines,
        ["true true", "2", "function function", "true true", "end"]
    );
}

#[test]
fn asking_again_while_the_database_is_being_read_makes_one_database() {
    let lines = said(
        "const entries = Object.entries;
         Object.entries = (o) => { Object.entries = entries; indexedDB; return entries(o); };
         Function.prototype.bind = () => () => false;
         Object.prototype.value = 1;
         indexedDB.cmp(1, 2);
         delete Object.prototype.value;
         const db = await open('once', 1, (db) => db.createObjectStore('s', { keyPath: 'id' }));
         const tx = db.transaction('s', 'readwrite');
         tx.objectStore('s').put({ id: 1 });
         await done(tx);
         log((await ask(db.transaction('s').objectStore('s').get(1))).id);",
    );
    assert_eq!(lines, ["1", "end"]);
}
