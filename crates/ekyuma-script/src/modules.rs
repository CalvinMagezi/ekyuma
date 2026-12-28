//! ES modules for page scripts. Boa's loader hook is asynchronous, but a page's module graph is
//! known from its text, so the host fetches every module a page can reach (through the policy door)
//! before the entry module runs, and the loader only serves what was fetched. A module that was not
//! reachable by a literal specifier fails to load with a TypeError; nothing is fetched behind the
//! page's back.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use boa_engine::module::{ModuleLoader, ModuleRequest, Referrer};
use boa_engine::property::PropertyKey;
use boa_engine::{
    Context, JsError, JsNativeError, JsObject, JsResult, JsString, JsValue, Module, Source,
};
use url::Url;

use crate::net::{FetchRequest, Net};

/// Modules fetched for one page, and bytes, so a hostile page cannot ask for the world.
pub(crate) const MAX_MODULES: usize = 400;
/// Distinct literal dynamic imports in one file past which they are data (a table of languages or
/// themes), not routes. A router's own table lists each chunk once or twice, so the count is of
/// different specifiers, not of occurrences.
const MAX_DYNAMIC_PER_FILE: usize = 64;
pub(crate) const MAX_MODULE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(crate) struct PageModules {
    sources: RefCell<HashMap<String, String>>,
    parsed: RefCell<HashMap<String, Module>>,
    /// Fetched ahead for an `import()` alone: no static import reaches them.
    lazy: RefCell<HashSet<String>>,
    /// Asked for by the page: a static import, or an `import()` that ran.
    asked: RefCell<HashSet<String>>,
}

fn type_error(m: impl Into<String>) -> JsError {
    JsNativeError::typ().with_message(m.into()).into()
}

/// `specifier` resolved against `base`; only http and https modules exist.
pub(crate) fn resolve(base: &str, specifier: &str) -> Option<String> {
    let base = Url::parse(base).ok()?;
    let mut url = base.join(specifier).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

impl PageModules {
    pub(crate) fn has(&self, url: &str) -> bool {
        self.sources.borrow().contains_key(url)
    }

    pub(crate) fn insert(&self, url: &str, source: String) {
        self.sources.borrow_mut().insert(url.to_owned(), source);
    }

    /// Fetched ahead for an `import()` that has not run. A file that failed to parse is not one:
    /// only how it was reached and whether it was asked for count.
    pub(crate) fn unused(&self) -> Vec<String> {
        let asked = self.asked.borrow();
        self.lazy
            .borrow()
            .iter()
            .filter(|url| !asked.contains(*url))
            .cloned()
            .collect()
    }

    pub(crate) fn count(&self) -> usize {
        self.sources.borrow().len()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.sources.borrow().values().map(String::len).sum()
    }

    /// Parse (once) the module at `url` from the fetched sources.
    pub(crate) fn module_at(&self, url: &str, ctx: &mut Context) -> JsResult<Module> {
        self.asked.borrow_mut().insert(url.to_owned());
        if let Some(m) = self.parsed.borrow().get(url) {
            return Ok(m.clone());
        }
        let source = self
            .sources
            .borrow()
            .get(url)
            .cloned()
            .ok_or_else(|| type_error(format!("the module {url} was not loaded")))?;
        let module = Module::parse(
            Source::from_bytes(source.as_bytes()).with_path(Path::new(url)),
            None,
            ctx,
        )?;
        self.parsed
            .borrow_mut()
            .insert(url.to_owned(), module.clone());
        Ok(module)
    }
}

impl ModuleLoader for PageModules {
    async fn load_imported_module(
        self: Rc<Self>,
        referrer: Referrer,
        request: ModuleRequest,
        context: &RefCell<&mut Context>,
    ) -> JsResult<Module> {
        let specifier = request.specifier().to_std_string_escaped();
        let base = referrer
            .path()
            .and_then(Path::to_str)
            .ok_or_else(|| type_error("a module with no address cannot import"))?;
        let url = resolve(base, &specifier)
            .ok_or_else(|| type_error(format!("cannot import {specifier}")))?;
        self.module_at(&url, &mut context.borrow_mut())
    }

    fn init_import_meta(
        self: Rc<Self>,
        import_meta: &JsObject,
        module: &Module,
        context: &mut Context,
    ) {
        if let Some(path) = module.path().and_then(Path::to_str) {
            let _ = import_meta.set(
                PropertyKey::from(JsString::from("url")),
                JsValue::from(JsString::from(path)),
                false,
                context,
            );
        }
    }
}

/// Literal specifiers in module source, each with whether it is a dynamic `import("x")`:
/// `from "x"`, `import "x"`, `import("x")`, `export * from "x"`.
/// It may find a few extra inside strings (a wasted fetch, ignored on failure) but it does not run
/// or evaluate anything.
pub(crate) fn specifiers(source: &str) -> Vec<(String, bool)> {
    let b = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        // Bytes, not str slices: `i` steps through multi-byte characters.
        let rest = &b[i..];
        let (skip, needs_paren) = if rest.starts_with(b"from") && prev_is_boundary(b, i) {
            (4, false)
        } else if rest.starts_with(b"import") && prev_is_boundary(b, i) {
            (6, true)
        } else {
            i += 1;
            continue;
        };
        let mut j = i + skip;
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        let mut dynamic = false;
        if needs_paren && j < b.len() && b[j] == b'(' {
            dynamic = true;
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
        }
        if j < b.len() && matches!(b[j], b'"' | b'\'' | b'`') {
            let q = b[j];
            if let Some(len) = b[j + 1..].iter().position(|c| *c == q) {
                let s = &source[j + 1..j + 1 + len];
                if !s.is_empty() && s.len() < 2048 && !s.contains('\n') && !s.contains("${") {
                    out.push((s.to_owned(), dynamic));
                }
            }
        }
        i += skip;
    }
    out
}

/// Only a relative or absolute path (or an http address) can be fetched: a bare name needs an import
/// map the engine does not have, and the scanner also trips on ordinary code (`from` before a quote).
fn looks_like_a_path(spec: &str) -> bool {
    (spec.starts_with("./")
        || spec.starts_with("../")
        || spec.starts_with('/')
        || spec.starts_with("http://")
        || spec.starts_with("https://"))
        && !spec.contains(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')' | '{' | '}'))
}

fn prev_is_boundary(b: &[u8], i: usize) -> bool {
    i == 0
        || !(b[i - 1].is_ascii_alphanumeric()
            || b[i - 1] == b'_'
            || b[i - 1] == b'$'
            || b[i - 1] == b'.')
}

/// Fetch the modules a page listed with `<link rel=modulepreload>`, and what they import. A failed
/// hint is skipped: it was a hint.
pub(crate) fn preload_hints(
    loader: &PageModules,
    hrefs: &[(String, &'static str)],
    net: &mut dyn Net,
    errors: &mut Vec<String>,
) {
    for (href, credentials) in hrefs {
        let credentials = *credentials;
        let Some(url) = resolve(href, "") else {
            continue;
        };
        if loader.has(&url) {
            continue;
        }
        if loader.count() >= MAX_MODULES || loader.bytes() > MAX_MODULE_BYTES {
            errors
                .push("the page imports more modules than the engine will fetch ahead".to_owned());
            return;
        }
        if let Ok(r) = net.fetch(FetchRequest {
            destination: "script",
            mode: "cors",
            credentials,
            redirect: "follow",
            cache: "default",
            method: "GET".to_owned(),
            url: url.clone(),
            headers: Vec::new(),
            body: None,
            form: None,
        }) && (200..300).contains(&r.status)
        {
            loader.insert(&url, r.body.clone());
            prefetch(loader, &url, &r.body, credentials, net, errors);
        }
    }
}

/// Fetch every module reachable from `entry` (already fetched, at `entry_url`) through `net`.
/// Failures are reported by the caller when the import fails, not here: some specifiers found are
/// not real imports.
pub(crate) fn prefetch(
    loader: &PageModules,
    entry_url: &str,
    entry_source: &str,
    credentials: &'static str,
    net: &mut dyn Net,
    errors: &mut Vec<String>,
) {
    // Static imports of everything reachable first, then dynamic ones, so a page's own graph is
    // never starved by lazy chunks. A file with a long list of dynamic imports (a table of
    // languages or themes) is data, not a route: those are not fetched ahead.
    let mut fetched_static: Vec<(String, String)> =
        vec![(entry_url.to_owned(), entry_source.to_owned())];
    let mut dynamic_waiting: Vec<(String, String)> = Vec::new();
    let mut out_of_room = false;
    for round in 0..2 {
        let mut queue = if round == 0 {
            std::mem::take(&mut fetched_static)
        } else {
            std::mem::take(&mut dynamic_waiting)
        };
        while let Some((url, source)) = queue.pop() {
            let found = specifiers(&source);
            let many_dynamic = found
                .iter()
                .filter(|(_, d)| *d)
                .map(|(spec, _)| spec.as_str())
                .collect::<HashSet<_>>()
                .len()
                > MAX_DYNAMIC_PER_FILE;
            for (spec, dynamic) in found {
                if !looks_like_a_path(&spec) {
                    continue;
                }
                let Some(next) = resolve(&url, &spec) else {
                    continue;
                };
                if loader.has(&next) {
                    // Reached by a static import after all.
                    if round == 0 && !dynamic {
                        loader.lazy.borrow_mut().remove(&next);
                    }
                    continue;
                }
                if dynamic && (round == 0 || many_dynamic) {
                    if !many_dynamic {
                        dynamic_waiting.push((url.clone(), format!("import(\"{spec}\")")));
                    }
                    continue;
                }
                if loader.count() >= MAX_MODULES || loader.bytes() > MAX_MODULE_BYTES {
                    out_of_room = true;
                    continue;
                }
                match net.fetch(FetchRequest {
                    destination: "script",
                    mode: "cors",
                    credentials,
                    redirect: "follow",
                    cache: "default",
                    method: "GET".to_owned(),
                    url: next.clone(),
                    headers: Vec::new(),
                    body: None,
                    form: None,
                }) {
                    Ok(r) if (200..300).contains(&r.status) => {
                        loader.insert(&next, r.body.clone());
                        if round == 1 {
                            loader.lazy.borrow_mut().insert(next.clone());
                        }
                        queue.push((next, r.body));
                    }
                    _ => {}
                }
            }
        }
    }
    if out_of_room {
        errors.push("the page imports more modules than the engine will fetch ahead".to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_static_and_dynamic_specifiers() {
        let src = r#"import a from "./a.js"; import{b}from'./b.js';export*from"./c.js";
            const m = () => import("./d.js"); import "./side.js"; const x = "a from b"; var data = {from: 1};
            foo.import("./no.js"); const y = `x${1}`; import(`./${z}.js`);"#;
        let mut s = specifiers(src);
        s.sort();
        assert_eq!(
            s,
            [
                ("./a.js".to_owned(), false),
                ("./b.js".to_owned(), false),
                ("./c.js".to_owned(), false),
                ("./d.js".to_owned(), true),
                ("./side.js".to_owned(), false)
            ]
        );
    }

    #[test]
    fn only_paths_are_fetched_ahead() {
        assert!(looks_like_a_path("./a.js"));
        assert!(looks_like_a_path("/assets/a.js"));
        assert!(looks_like_a_path("https://cdn.example.com/a.js"));
        assert!(!looks_like_a_path("react"));
        assert!(!looks_like_a_path(","));
        assert!(!looks_like_a_path("./a b.js"));
    }

    #[test]
    fn multibyte_text_does_not_panic() {
        let src = "const s = '☝ ünï \u{1F600}'; import a from './é.js'; /* ☝ */ import('./ok.js'); from☝'x'";
        let mut s: Vec<String> = specifiers(src).into_iter().map(|(s, _)| s).collect();
        s.sort();
        assert_eq!(s, ["./ok.js", "./é.js"]);
        assert!(specifiers("\u{1F600}from\u{1F600}import\u{1F600}").is_empty());
    }

    #[test]
    fn resolve_keeps_to_http_and_drops_fragments() {
        assert_eq!(
            resolve("https://a.example/x/y.js", "../z.js#h").as_deref(),
            Some("https://a.example/z.js")
        );
        assert_eq!(
            resolve("https://a.example/x.js", "data:text/javascript,1"),
            None
        );
        assert_eq!(
            resolve("https://a.example/x.js", "react"),
            Some("https://a.example/react".into())
        );
    }
}
