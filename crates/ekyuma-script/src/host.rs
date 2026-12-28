//! The one native function the shim calls: `__ek(op, ...args)`. Each op is a small, checked
//! operation on the document in [`STATE`].

use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsError, JsNativeError, JsResult, JsString, JsValue, Source};
use ekyuma_dom::{EditError, FieldState, Namespace, NodeId, NodeKind, Selector};

use url::Url;

use crate::worker::PageCall;

use crate::{
    FetchRequest, FormPart, HistoryOp, MAX_CONSOLE, MAX_DIALOG_TEXT, MAX_DIALOGS, MAX_ERRORS,
    STATE, State, Units, clip, clip_error,
};

fn throw(msg: impl Into<String>) -> JsError {
    JsNativeError::typ().with_message(msg.into()).into()
}

fn text(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<String> {
    let v = args.get(i).cloned().unwrap_or(JsValue::undefined());
    Ok(v.to_string(ctx)?.to_std_string_escaped())
}

/// A string argument that was already converted by `call`'s pre-pass or is a plain string: no page
/// code can run here, because strings and numbers convert without calling anything.
fn text_clone(args: &[JsValue], i: usize) -> String {
    args.get(i)
        .and_then(JsValue::as_string)
        .map(|s| s.to_std_string_escaped())
        .unwrap_or_default()
}

fn num(args: &[JsValue], i: usize) -> JsResult<f64> {
    args.get(i)
        .and_then(JsValue::as_number)
        .ok_or_else(|| throw("expected a number"))
}

fn node(args: &[JsValue], i: usize, st: &State) -> JsResult<NodeId> {
    let n = num(args, i)?;
    if n < 0.0 || n >= st.doc.len() as f64 || n.fract() != 0.0 {
        return Err(throw("no such node"));
    }
    Ok(NodeId(n as u32))
}

fn opt(n: Option<NodeId>) -> JsValue {
    JsValue::from(n.map_or(-1.0, |n| f64::from(n.0)))
}

fn selector(text: &str) -> JsResult<Selector> {
    Selector::parse(text).map_err(|e| throw(format!("SyntaxError: {e}")))
}

impl FieldState for State {
    fn checked(&self, id: NodeId) -> Option<bool> {
        self.checked.get(&id.0).copied()
    }

    fn value(&self, id: NodeId) -> Option<&str> {
        // All a selector can learn of a secret field is that something is in it.
        if self.secret_fields.contains_key(&id.0) {
            return Some("*");
        }
        self.values.get(&id.0).map(String::as_str)
    }
}

fn edit_err(e: EditError) -> JsError {
    JsNativeError::error()
        .with_message(format!("HierarchyRequestError: {e}"))
        .into()
}

fn string(s: &str) -> JsValue {
    JsValue::from(JsString::from(s))
}

fn ids(list: Vec<NodeId>, ctx: &mut Context) -> JsResult<JsValue> {
    let arr = JsArray::from_iter(list.into_iter().map(|n| JsValue::from(f64::from(n.0))), ctx);
    Ok(arr.into())
}

fn strings<const N: usize>(parts: [String; N], ctx: &mut Context) -> JsValue {
    JsArray::from_iter(parts.iter().map(|p| string(p)), ctx).into()
}

pub(crate) fn call(_this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let op = text(args, 0, ctx)?;
    // Workers and caches read their own arguments and borrow the state themselves.
    if let Some(answer) = service(&op, args, ctx) {
        return answer;
    }
    // Strings are converted before the state is borrowed: converting may run page code.
    let s1 = if args.len() > 2
        && !matches!(
            op.as_str(),
            "insert"
                | "createns"
                | "append"
                | "clone"
                | "qs"
                | "setchecked"
                | "modal"
                | "keep"
                | "nav"
                | "pushstate"
                | "replacestate"
        ) {
        Some(text(args, 2, ctx)?)
    } else {
        None
    };
    let s0 = match op.as_str() {
        "create" | "createns" | "textnode" | "commentnode" | "byid" | "log" | "error" | "nav"
        | "parsedoc" | "urlpart" | "storedkey" | "storedvalue" | "pushstate" | "replacestate"
        | "dialog" => text(args, 1, ctx).ok(),
        _ => None,
    };
    let sel = if op == "qs" || op == "matches" || op == "closest" {
        Some(text(args, 2, ctx)?)
    } else {
        None
    };
    // `fetch` carries its headers as a flat [name, value, ...] array in slot 3.
    let headers = if op == "fetch" {
        flat_pairs(args.get(3), ctx)?
    } else {
        Vec::new()
    };
    let body = if op == "fetch" {
        match args.get(4) {
            Some(v) if !v.is_null() && !v.is_undefined() => Some(text(args, 4, ctx)?),
            _ => None,
        }
    } else {
        None
    };
    // `log` carries its text in slot 2 and `setattr` its value in slot 3.
    let log_text = match op.as_str() {
        "log" | "dialog" => Some(text(args, 2, ctx)?),
        "setattr" => Some(text(args, 3, ctx)?),
        _ => None,
    };
    // A `FormData` body comes apart in slot 8.
    let form = if op == "fetch" {
        form_parts(args.get(9), ctx)?
    } else {
        None
    };
    // `keep` takes a key and a value as they are.
    let pair = if op == "keep" {
        Some((units(args, 1, ctx)?, units(args, 2, ctx)?))
    } else {
        None
    };
    // A state object, as the page's own JSON text of it.
    let state = match args.get(2) {
        Some(v) if matches!(op.as_str(), "pushstate" | "replacestate") && !v.is_null() => {
            Some(text(args, 2, ctx)?)
        }
        _ => None,
    };
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let st = guard.as_mut().ok_or_else(|| throw("no page"))?;
        dispatch(
            &op,
            args,
            st,
            Pre {
                s0,
                s1,
                sel,
                log_text,
                headers,
                body,
                form,
                pair,
                state,
            },
            ctx,
        )
    })
}

/// Arguments converted to Rust before the state is borrowed: converting may run page code.
struct Pre {
    s0: Option<String>,
    s1: Option<String>,
    sel: Option<String>,
    log_text: Option<String>,
    headers: Vec<(String, String)>,
    body: Option<String>,
    form: Option<Vec<FormPart>>,
    pair: Option<(Units, Units)>,
    state: Option<String>,
}

fn units(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<Units> {
    let v = args.get(i).cloned().unwrap_or(JsValue::undefined());
    Ok(v.to_string(ctx)?.to_vec())
}

/// The longest address a page may give itself. History keeps them.
const MAX_ADDRESS: usize = 64 * 1024;
/// The most service worker calls a page may have waiting.
const MAX_HOST_CALLS: usize = 100;

/// `to`, resolved against `base`, if a page at `from` may show it as its own address without
/// loading it.
fn own_address(from: &Url, base: &Url, to: &str) -> Option<Url> {
    let url = base.join(to).ok()?;
    if url.as_str().len() > MAX_ADDRESS {
        return None;
    }
    let same = url.origin() == from.origin()
        && url.username() == from.username()
        && url.password() == from.password();
    (same && matches!(url.scheme(), "http" | "https")).then_some(url)
}

fn service(op: &str, args: &[JsValue], ctx: &mut Context) -> Option<JsResult<JsValue>> {
    let with =
        |f: &dyn Fn(&mut crate::State) -> JsValue| STATE.with(|s| s.borrow_mut().as_mut().map(f));
    let answer = match op {
        // The database's source, as the function it evaluates to. Read when a page first asks for
        // its database, so a page that never does pays nothing for it. Only the shim holds this
        // native, so a page cannot ask.
        "database" => return Some(ctx.eval(Source::from_bytes(crate::IDB))),
        "cache" => {
            let store = STATE.with(|s| {
                s.borrow()
                    .as_ref()
                    .and_then(|st| st.cfg.service.caches.clone())
            });
            return Some(match store {
                Some(store) => {
                    let own = STATE.with(|s| s.borrow().as_ref().map(|st| st.url.origin()))?;
                    crate::cache::op(&store, &own, args, ctx)
                }
                None => Err(throw("SecurityError: caches are only for secure pages")),
            });
        }
        "sw" => return Some(crate::worker::op(args, ctx)),
        "cookieget" => with(&|st| {
            let now = st.cfg.epoch_ms + st.now_ms;
            st.cfg
                .cookies
                .as_ref()
                .map_or_else(|| string(""), |c| string(&(c.read)(&st.url, now)))
        }),
        "webcrypto" => return Some(crate::crypto::op(args, ctx)),
        "zone" => return Some(crate::zone::op(args, ctx)),
        "cookies" => with(&|st| JsValue::from(st.cfg.cookies.is_some())),
        "cookieset" => {
            let line = text_clone(args, 1);
            with(&|st| {
                let now = st.cfg.epoch_ms + st.now_ms;
                if let Some(c) = &st.cfg.cookies {
                    (c.write)(&st.url, &line, now);
                }
                JsValue::undefined()
            })
        }
        "sheetset" | "sheetinsert" | "sheetdelete" | "adopted" => {
            return Some(crate::cssom::op(op, args, ctx));
        }
        "secure" => with(&|st| JsValue::from(st.cfg.service.caches.is_some())),
        "controller" => with(&|st| {
            st.cfg
                .service
                .controller
                .as_deref()
                .map_or(JsValue::null(), string)
        }),
        "workers" => {
            let known = STATE.with(|s| {
                s.borrow()
                    .as_ref()
                    .map(|st| st.cfg.service.known.clone())
                    .unwrap_or_default()
            });
            let flat: Vec<JsValue> = known
                .iter()
                .flat_map(|k| {
                    let waiting = JsValue::from(k.waiting);
                    [string(&k.script), string(&k.scope), waiting]
                })
                .collect();
            Some(JsArray::from_iter(flat, ctx).into())
        }
        "hostcall" => {
            let (kind, a, b) = (
                text_clone(args, 1),
                text_clone(args, 2),
                text_clone(args, 3),
            );
            let call = match kind.as_str() {
                "register" => PageCall::Register {
                    script: a,
                    scope: b,
                },
                "unregister" => PageCall::Unregister { scope: a },
                "update" => PageCall::Update { scope: a },
                "post" => {
                    if a.len() > crate::net::MAX_BODY {
                        return Some(Err(throw("the message is larger than 1 MB")));
                    }
                    // `a7 https://...`: the active or waiting worker, the port, and the scope.
                    let (to, scope) = b.split_once(' ').unwrap_or_default();
                    let (kind, port) = to.split_at(to.len().min(1));
                    PageCall::Post {
                        scope: scope.to_owned(),
                        waiting: kind == "w",
                        port: port.parse().unwrap_or(0),
                        data: a,
                    }
                }
                _ => return Some(Err(throw("no such call"))),
            };
            let id = STATE.with(|s| {
                let mut b = s.borrow_mut();
                let st = b.as_mut()?;
                if st.host_calls.len() >= MAX_HOST_CALLS {
                    return None;
                }
                st.next_host_call += 1;
                st.host_calls.push((st.next_host_call, call));
                Some(st.next_host_call)
            });
            return Some(match id {
                Some(id) => Ok(JsValue::from(f64::from(id))),
                None => Err(throw("too many service worker calls at once")),
            });
        }
        _ => return None,
    };
    Some(answer.ok_or_else(|| throw("no page")))
}

fn flat_pairs(v: Option<&JsValue>, ctx: &mut Context) -> JsResult<Vec<(String, String)>> {
    let Some(obj) = v.and_then(JsValue::as_object) else {
        return Ok(Vec::new());
    };
    let arr = JsArray::from_object(obj.clone())?;
    let len = arr.length(ctx)?.min(200);
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < len {
        let k = arr.get(i, ctx)?.to_string(ctx)?.to_std_string_escaped();
        let v = arr.get(i + 1, ctx)?.to_string(ctx)?.to_std_string_escaped();
        out.push((k, v));
        i += 2;
    }
    Ok(out)
}

/// A `FormData` as five strings an entry: kind, name, and what the kind needs.
fn form_parts(v: Option<&JsValue>, ctx: &mut Context) -> JsResult<Option<Vec<FormPart>>> {
    const WIDTH: u64 = 5;
    let Some(obj) = v.and_then(JsValue::as_object) else {
        return Ok(None);
    };
    let arr = JsArray::from_object(obj.clone())?;
    let len = arr.length(ctx)?;
    if len > 200 * WIDTH {
        return Err(throw("a form holds at most 200 entries"));
    }
    let mut out = Vec::new();
    let mut i = 0;
    // Counted before each string is copied: one large string may be named by every entry.
    let mut total = 0;
    while i + WIDTH <= len {
        let mut s: [String; 5] = Default::default();
        for (k, slot) in s.iter_mut().enumerate() {
            let text = arr.get(i + k as u64, ctx)?.to_string(ctx)?;
            total += text.len();
            if total > crate::net::MAX_BODY {
                return Err(throw("the request body is larger than 1 MB"));
            }
            *slot = text.to_std_string_escaped();
        }
        let [kind, name, a, b, c] = s;
        out.push(match kind.as_str() {
            "t" => FormPart::Text { name, value: a },
            "b" => FormPart::Blob {
                name,
                file_name: a,
                content_type: b,
                text: c,
            },
            "f" => FormPart::Held { name, label: a },
            _ => return Err(throw("that is not a form entry")),
        });
        i += WIDTH;
    }
    Ok(Some(out))
}

fn dispatch(
    op: &str,
    args: &[JsValue],
    st: &mut State,
    pre: Pre,
    ctx: &mut Context,
) -> JsResult<JsValue> {
    let Pre {
        s0,
        s1,
        sel,
        log_text,
        headers,
        body,
        form,
        pair: kept,
        state: kept_state,
    } = pre;
    let one = || s0.clone().unwrap_or_default();
    let two = || s1.clone().unwrap_or_default();
    match op {
        "seed" => Ok(JsValue::from(f64::from(st.cfg.seed))),
        "epoch" => Ok(JsValue::from(st.cfg.epoch_ms as f64)),
        "useragent" => Ok(string(&st.cfg.user_agent)),
        "online" => Ok(JsValue::from(st.cfg.online)),
        "windowwidth" => Ok(JsValue::from(st.cfg.window.width)),
        "windowheight" => Ok(JsValue::from(st.cfg.window.height)),
        "storedkey" | "storedvalue" => {
            let store = match one().as_str() {
                "local" => &st.cfg.storage.local,
                "idb" => &st.cfg.storage.idb,
                _ => &st.cfg.storage.session,
            };
            let pair = two().parse::<usize>().ok().and_then(|i| store.get(i));
            Ok(match pair {
                Some((k, _)) if op == "storedkey" => JsValue::from(JsString::from(&k[..])),
                Some((_, v)) => JsValue::from(JsString::from(&v[..])),
                None => JsValue::null(),
            })
        }
        // The page's database has work waiting; `ScriptRuntime::run_tasks` does it.
        "due" => {
            st.tasks_due = true;
            Ok(JsValue::undefined())
        }
        // A page can call this itself, so nothing is held past the cap.
        "keep" => {
            if let Some((k, v)) = kept {
                st.kept_bytes = st.kept_bytes.saturating_add(crate::pair_size(&k, &v));
                if st.kept_bytes <= crate::MAX_KEPT {
                    st.kept.push((k, v));
                }
            }
            Ok(JsValue::undefined())
        }
        "base" => Ok(string(st.base().as_str())),
        "urlpart" => {
            let u = &st.url;
            let v = match one().as_str() {
                "href" => u.as_str().to_owned(),
                "origin" => u.origin().ascii_serialization(),
                "protocol" => format!("{}:", u.scheme()),
                "host" => match u.port() {
                    Some(p) => format!("{}:{p}", u.host_str().unwrap_or("")),
                    None => u.host_str().unwrap_or("").to_owned(),
                },
                "hostname" => u.host_str().unwrap_or("").to_owned(),
                "port" => u.port().map(|p| p.to_string()).unwrap_or_default(),
                "pathname" => u.path().to_owned(),
                "search" => u
                    .query()
                    .filter(|q| !q.is_empty())
                    .map(|q| format!("?{q}"))
                    .unwrap_or_default(),
                "hash" => u
                    .fragment()
                    .filter(|f| !f.is_empty())
                    .map(|f| format!("#{f}"))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            Ok(string(&v))
        }
        "type" => {
            let n = node(args, 1, st)?;
            Ok(JsValue::from(match st.doc.kind(n) {
                NodeKind::Element(_) => 1,
                NodeKind::Text(_) => 3,
                NodeKind::Comment(_) => 8,
                NodeKind::Document if st.doc.is_fragment(n) => 11,
                NodeKind::Document => 9,
                NodeKind::Doctype { .. } => 10,
                NodeKind::ProcessingInstruction => 7,
            }))
        }
        "tag" => {
            let n = node(args, 1, st)?;
            let tag = match st.doc.kind(n) {
                NodeKind::Doctype { name, .. } => Some(name.as_str()),
                _ => st.doc.tag(n),
            };
            Ok(string(tag.unwrap_or("")))
        }
        "parent" => Ok(opt(st.doc.parent(node(args, 1, st)?))),
        "top" => Ok(opt(Some(st.doc.top_of(node(args, 1, st)?)))),
        "first" => Ok(opt(st.doc.first_child(node(args, 1, st)?))),
        "last" => Ok(opt(st.doc.last_child(node(args, 1, st)?))),
        "next" => Ok(opt(st.doc.next_sibling(node(args, 1, st)?))),
        "prev" => Ok(opt(st.doc.previous_sibling(node(args, 1, st)?))),
        "create" => {
            let n = st.doc.create_element(&one()).map_err(edit_err)?;
            Ok(opt(Some(n)))
        }
        "createns" => {
            let ns = if num(args, 2)? == 2.0 {
                Namespace::Svg
            } else {
                Namespace::MathMl
            };
            let n = st.doc.create_element_ns(&one(), ns).map_err(edit_err)?;
            Ok(opt(Some(n)))
        }
        "ns" => {
            let n = node(args, 1, st)?;
            let ns = st.doc.element(n).map(ekyuma_dom::Element::namespace);
            Ok(JsValue::from(match ns {
                Some(Namespace::Svg) => 2,
                Some(Namespace::MathMl) => 3,
                _ => 1,
            }))
        }
        "textnode" => Ok(opt(Some(st.doc.create_text(&one()).map_err(edit_err)?))),
        "commentnode" => Ok(opt(Some(st.doc.create_comment(&one()).map_err(edit_err)?))),
        "fragment" => Ok(opt(Some(st.doc.create_fragment().map_err(edit_err)?))),
        "newdoc" => Ok(opt(Some(st.doc.create_document().map_err(edit_err)?))),
        "parsedoc" => {
            let n = st.doc.parse_document_beside(&one()).map_err(edit_err)?;
            // What a parsed document holds never runs, also once it is moved into the page.
            for d in st.doc.descendants_and_templates(n) {
                if st.doc.tag(d) == Some("script") {
                    st.no_run.insert(d.0);
                }
            }
            Ok(opt(Some(n)))
        }
        "content" => Ok(opt(st.doc.template_contents(node(args, 1, st)?))),
        "shadow" => Ok(opt(Some(
            st.doc
                .attach_shadow(node(args, 1, st)?)
                .map_err(|_| throw("NotSupportedError: a shadow root cannot be attached here"))?,
        ))),
        "append" => {
            let (p, c) = (node(args, 1, st)?, node(args, 2, st)?);
            let moved = st.moved(p, c);
            st.doc.append_child(p, c).map_err(edit_err)?;
            st.started(p, &moved);
            Ok(JsValue::undefined())
        }
        "insert" => {
            let (p, c) = (node(args, 1, st)?, node(args, 2, st)?);
            let r = num(args, 3)?;
            let reference = (r >= 0.0).then(|| node(args, 3, st)).transpose()?;
            let moved = st.moved(p, c);
            st.doc.insert_before(p, c, reference).map_err(edit_err)?;
            st.started(p, &moved);
            Ok(JsValue::undefined())
        }
        "detach" => {
            let n = node(args, 1, st)?;
            st.doc.detach(n);
            Ok(JsValue::undefined())
        }
        "attr" => {
            let n = node(args, 1, st)?;
            Ok(st.doc.attr(n, &two()).map_or(JsValue::null(), string))
        }
        "attrs" => {
            let n = node(args, 1, st)?;
            let mut flat = Vec::new();
            if let Some(e) = st.doc.element(n) {
                for (k, v) in e.attrs() {
                    flat.push(string(k));
                    flat.push(string(v));
                }
            }
            Ok(JsArray::from_iter(flat, ctx).into())
        }
        "setattr" => {
            let n = node(args, 1, st)?;
            let v = log_text.unwrap_or_default();
            st.doc.set_attr(n, &two(), &v);
            Ok(JsValue::undefined())
        }
        "rmattr" => {
            let n = node(args, 1, st)?;
            st.doc.remove_attr(n, &two());
            Ok(JsValue::undefined())
        }
        "data" => {
            let n = node(args, 1, st)?;
            Ok(string(st.doc.data(n).unwrap_or("")))
        }
        "setdata" => {
            let n = node(args, 1, st)?;
            st.doc.set_data(n, &two());
            Ok(JsValue::undefined())
        }
        "text" => Ok(string(&st.doc.text_content(node(args, 1, st)?))),
        "settext" => {
            let n = node(args, 1, st)?;
            st.doc.set_text_content(n, &two()).map_err(edit_err)?;
            if st.doc.has_beside() && st.doc.tag(n) == Some("script") {
                st.started(n, &[n]);
            }
            Ok(JsValue::undefined())
        }
        "inner" => {
            let n = node(args, 1, st)?;
            let beside = args.get(2).is_some_and(JsValue::to_boolean);
            Ok(string(&st.doc.inner_html_as(n, beside)))
        }
        "outer" => {
            let n = node(args, 1, st)?;
            let beside = args.get(2).is_some_and(JsValue::to_boolean);
            Ok(string(&st.doc.outer_html_as(n, beside)))
        }
        "setinner" => {
            let n = node(args, 1, st)?;
            let beside = args.get(3).is_some_and(JsValue::to_boolean);
            st.doc
                .set_inner_html_as(n, &two(), beside)
                .map_err(edit_err)?;
            // Scripts made by innerHTML never run, as in a browser.
            for d in st.doc.descendants_and_templates(n) {
                if st.doc.tag(d) == Some("script") {
                    st.no_run.insert(d.0);
                }
            }
            Ok(JsValue::undefined())
        }
        "qs" => {
            let n = node(args, 1, st)?;
            let first = args.get(3).is_some_and(JsValue::to_boolean);
            let sel = selector(&sel.unwrap_or_default())?;
            let mut found = st
                .doc
                .descendants(n)
                .into_iter()
                .filter(|m| sel.matches_in(&st.doc, *m, Some(n), st));
            let list = if first {
                found.next().into_iter().collect()
            } else {
                found.collect()
            };
            Ok(ids(list, ctx)?)
        }
        "matches" => {
            let n = node(args, 1, st)?;
            let sel = selector(&sel.unwrap_or_default())?;
            Ok(JsValue::from(sel.matches_in(&st.doc, n, Some(n), st)))
        }
        "closest" => {
            let n = node(args, 1, st)?;
            let sel = selector(&sel.unwrap_or_default())?;
            let near = std::iter::successors(Some(n), |m| st.doc.parent(*m))
                .find(|m| sel.matches_in(&st.doc, *m, Some(n), st));
            Ok(opt(near))
        }
        "clone" => {
            let n = node(args, 1, st)?;
            let deep = args.get(2).is_some_and(JsValue::to_boolean);
            let copy = st.doc.clone_node(n, deep).map_err(edit_err)?;
            // A copy of a script that may never run may not either.
            let under = |top| std::iter::once(top).chain(st.doc.descendants_and_templates(top));
            let inert: Vec<u32> = under(n)
                .zip(under(copy))
                .filter(|(from, _)| st.no_run.contains(&from.0))
                .map(|(_, to)| to.0)
                .collect();
            st.no_run.extend(inert);
            Ok(opt(Some(copy)))
        }
        "byid" => Ok(opt(st.doc.element_by_id(&one()))),
        "getvalue" => {
            let n = node(args, 1, st)?;
            if let Some(token) = st.secret_fields.get(&n.0) {
                return Ok(string(token));
            }
            let written = st.values.get(&n.0).filter(|v| *v != crate::UNSET);
            Ok(written.map_or(JsValue::null(), |v| string(v)))
        }
        "unsetvalue" => {
            let n = node(args, 1, st)?;
            st.values.insert(n.0, crate::UNSET.to_owned());
            st.fields += 1;
            Ok(JsValue::undefined())
        }
        "files" => {
            let n = node(args, 1, st)?;
            // A script that emptied the box sees it empty at once.
            let emptied = st.values.get(&n.0).is_some_and(String::is_empty);
            let held = st.files.get(&n.0).filter(|_| !emptied);
            let flat: Vec<JsValue> = held
                .into_iter()
                .flatten()
                .flat_map(|f| {
                    [
                        string(&f.label),
                        string(&f.name),
                        string(&f.content_type),
                        JsValue::from(f.size as f64),
                    ]
                })
                .collect();
            Ok(JsArray::from_iter(flat, ctx).into())
        }
        "setvalue" => {
            let n = node(args, 1, st)?;
            st.values.insert(n.0, two());
            st.fields += 1;
            Ok(JsValue::undefined())
        }
        "box" => {
            let n = node(args, 1, st)?;
            let Some(b) = st.element_box(n) else {
                return Ok(JsValue::null());
            };
            let numbers = b
                .rect
                .iter()
                .chain(&b.offset)
                .chain(&b.client)
                .chain(&b.scroll);
            let mut list = vec![JsValue::from(b.shown)];
            list.extend(numbers.map(|v| JsValue::from(*v)));
            list.push(string(&b.display));
            list.push(JsValue::from(b.visible));
            list.push(string(&b.position));
            Ok(boa_engine::object::builtins::JsArray::from_iter(list, ctx).into())
        }
        "faults" => {
            let n = node(args, 1, st)?;
            let held = |id: NodeId| {
                let value = st.values.get(&id.0).filter(|v| *v != crate::UNSET);
                ekyuma_dom::Held {
                    value: value.cloned(),
                    checked: st.checked.get(&id.0).copied(),
                    files: st.files.get(&id.0).map_or(0, Vec::len),
                    secret: st.secret_fields.contains_key(&id.0),
                }
            };
            Ok(match ekyuma_dom::faults(&st.doc, n, &held) {
                Some(list) => JsArray::from_iter(list.into_iter().map(string), ctx).into(),
                None => JsValue::null(),
            })
        }
        // The page says which dialog is modal, or with `false` which one closed.
        "modal" => {
            let n = node(args, 1, st)?;
            st.modals.retain(|m| *m != n.0);
            if args.get(2).is_some_and(JsValue::to_boolean) && st.modals.len() < 64 {
                st.modals.push(n.0);
            }
            Ok(JsValue::undefined())
        }
        "getchecked" => {
            let n = node(args, 1, st)?;
            Ok(st
                .checked
                .get(&n.0)
                .map_or(JsValue::null(), |b| JsValue::from(*b)))
        }
        "setchecked" => {
            let n = node(args, 1, st)?;
            let b = args.get(2).is_some_and(JsValue::to_boolean);
            st.checked.insert(n.0, b);
            st.fields += 1;
            Ok(JsValue::undefined())
        }
        "log" => {
            let level = one();
            let text = log_text.unwrap_or_default();
            // A chatty page cannot push its errors out of the report, and an error keeps the
            // lines that say where it was.
            let loud = level == "error" || level == "warn";
            let room = if level == "error" {
                MAX_CONSOLE + MAX_ERRORS
            } else {
                MAX_CONSOLE
            };
            if st.report.console.len() < room {
                let text = if loud { clip_error(&text) } else { clip(&text) };
                st.report.console.push((level, text));
            }
            Ok(JsValue::undefined())
        }
        "dialog" => {
            let kind = match one().as_str() {
                "confirm" => "confirm",
                "prompt" => "prompt",
                _ => "alert",
            };
            if st.report.dialogs.len() < MAX_DIALOGS {
                // Never cut: what is left of a secret after a cut would not be recognised when
                // the message is scrubbed.
                let mut message = log_text.unwrap_or_default();
                if message.chars().count() > MAX_DIALOG_TEXT {
                    message = "(a message too long to pass on)".to_owned();
                }
                let accepted = kind != "alert" && st.accept_dialogs;
                st.report.dialogs.push((kind, message, accepted));
            }
            Ok(JsValue::undefined())
        }
        "accepts" => Ok(JsValue::from(st.accept_dialogs)),
        "error" => {
            if st.report.errors.len() < MAX_ERRORS {
                st.report.errors.push(clip_error(&one()));
            }
            Ok(JsValue::undefined())
        }
        "nav" => {
            st.report.navigation = Some(one());
            st.report.replaces = args.get(2).and_then(JsValue::as_boolean) == Some(true);
            Ok(JsValue::undefined())
        }
        // The address changes at once, so the page reads it back. It may only move within its own
        // origin: saved logins and requests go by the address.
        "pushstate" | "replacestate" => {
            let Some(url) = own_address(&st.url, &st.base(), &one()) else {
                return Ok(JsValue::from(false));
            };
            st.url = url.clone();
            let url = url.to_string();
            let state = kept_state;
            st.report.record(if op == "pushstate" {
                HistoryOp::Push { url, state }
            } else {
                HistoryOp::Replace { url, state }
            });
            Ok(JsValue::from(true))
        }
        "go" => {
            let n = num(args, 1)?;
            st.report.record(HistoryOp::Go(n as i32));
            Ok(JsValue::undefined())
        }
        "histlength" => Ok(JsValue::from(st.cfg.history_length)),
        "histindex" => Ok(JsValue::from(st.cfg.history_index)),
        "histstate" => Ok(st
            .cfg
            .history_state
            .as_deref()
            .map_or_else(JsValue::null, string)),
        "histfrom" => Ok(string(&st.cfg.history_from)),
        "defaultclick" => {
            let n = node(args, 1, st)?;
            let form = args.get(2).and_then(JsValue::as_number);
            let form = form.is_some_and(|f| f >= 0.0).then(|| node(args, 2, st));
            st.report.clicks.push((n, form.transpose()?));
            Ok(JsValue::undefined())
        }
        "submit" => {
            let n = node(args, 1, st)?;
            st.report.submits.push(n);
            Ok(JsValue::undefined())
        }
        "tick" => Ok(JsValue::undefined()),
        // The page gave a request up: one not yet sent is not sent, and no answer is waited for.
        "abort" => {
            let id = args.get(1).and_then(JsValue::as_number).unwrap_or(-1.0);
            st.pending.retain(|(at, _)| f64::from(*at) != id);
            st.held.retain(|h| f64::from(h.id) != id);
            Ok(JsValue::undefined())
        }
        "fetch" => {
            let method = text_clone(args, 1);
            if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "PATCH" | "DELETE") {
                return Err(throw(format!("the method {method} is not supported")));
            }
            let url = st
                .base()
                .join(&text_clone(args, 2))
                .map_err(|_| throw("Invalid URL"))?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err(throw("only http and https addresses can be fetched"));
            }
            if st.pending.len() >= 100 {
                return Err(throw("too many requests at once"));
            }
            let id = st.next_fetch;
            st.next_fetch += 1;
            let mode = match text_clone(args, 5).as_str() {
                "cors" => "cors",
                "no-cors" => "no-cors",
                "same-origin" => "same-origin",
                "navigate" => "navigate",
                _ => return Err(throw("that is not a request mode")),
            };
            let credentials = match text_clone(args, 6).as_str() {
                "omit" => "omit",
                "same-origin" => "same-origin",
                "include" => "include",
                _ => return Err(throw("that is not a credentials mode")),
            };
            // Only a worker passes on a page load. No page can make one.
            if mode == "navigate" && st.worker.is_none() {
                return Err(throw("a page cannot make a navigation request"));
            }
            let redirect = match text_clone(args, 7).as_str() {
                "follow" => "follow",
                "manual" => "manual",
                "error" => "error",
                _ => return Err(throw("that is not a redirect mode")),
            };
            // `reload` asks the server and keeps what it says; here it only asks.
            let cache = match text_clone(args, 8).as_str() {
                "no-store" => "no-store",
                "no-cache" | "reload" => "no-cache",
                _ => "default",
            };
            st.pending.push((
                id,
                FetchRequest {
                    destination: "",
                    mode,
                    credentials,
                    redirect,
                    cache,
                    method,
                    url: url.to_string(),
                    headers,
                    body,
                    form,
                },
            ));
            Ok(JsValue::from(f64::from(id)))
        }
        "wsopen" => {
            let url = st
                .base()
                .join(&text_clone(args, 1))
                .map_err(|_| throw("SyntaxError: the WebSocket address is not valid"))?;
            let url = match url.scheme() {
                "ws" | "wss" => url,
                // The standard lets a page name the http address of its own socket.
                "http" | "https" => {
                    let raw = url.as_str();
                    let swapped = if url.scheme() == "http" { "ws" } else { "wss" };
                    Url::parse(&format!("{swapped}{}", &raw[url.scheme().len()..]))
                        .map_err(|_| throw("SyntaxError: the WebSocket address is not valid"))?
                }
                _ => {
                    return Err(throw(
                        "SyntaxError: a WebSocket address starts with ws: or wss:",
                    ));
                }
            };
            if url.fragment().is_some() {
                return Err(throw("SyntaxError: a WebSocket address has no fragment"));
            }
            let protocols: Vec<String> = text_clone(args, 2)
                .split(',')
                .filter(|p| !p.is_empty())
                .map(str::to_owned)
                .collect();
            if st.ws_ops.len() >= 100 {
                return Err(throw("too many socket calls at once"));
            }
            let id = st.next_ws;
            st.next_ws += 1;
            st.ws_ops.push(crate::net::WsOp::Open {
                id,
                url: url.to_string(),
                protocols,
            });
            Ok(JsValue::from(f64::from(id)))
        }
        "wssend" => {
            let id = num(args, 1)? as u32;
            let data = text_clone(args, 2);
            if data.len() > crate::net::MAX_BODY {
                return Err(throw("the message is larger than 1 MB"));
            }
            if data.contains('\u{E000}') {
                return Err(throw(
                    "a secret cannot be sent on a WebSocket; the engine only puts secrets in requests it has checked",
                ));
            }
            if st.ws_ops.len() >= 100 {
                return Err(throw("too many socket calls at once"));
            }
            st.ws_ops.push(crate::net::WsOp::Send {
                id,
                data: data.into_bytes(),
                binary: false,
            });
            Ok(JsValue::undefined())
        }
        "wsclose" => {
            let id = num(args, 1)? as u32;
            let code = num(args, 2)? as u16;
            let reason = text_clone(args, 3);
            st.ws_ops.push(crate::net::WsOp::Close { id, code, reason });
            Ok(JsValue::undefined())
        }
        "urlparse" => {
            let raw = text_clone(args, 1);
            let base = args
                .get(2)
                .filter(|v| !v.is_undefined() && !v.is_null())
                .map(|_| text_clone(args, 2));
            crate::urls::parse(&raw, base.as_deref())
                .map(|p| strings(p, ctx))
                .ok_or_else(|| throw("Invalid URL"))
        }
        "urlset" => {
            let (href, part, value) = (
                text_clone(args, 1),
                text_clone(args, 2),
                text_clone(args, 3),
            );
            crate::urls::set(&href, &part, &value)
                .map(|p| strings(p, ctx))
                .ok_or_else(|| throw("Invalid URL"))
        }
        _ => Err(throw(format!("unknown host operation {op}"))),
    }
}
