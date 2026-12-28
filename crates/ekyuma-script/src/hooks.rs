//! Unhandled promise rejections, which a browser prints to its console and a script author reads.
//! Without this a page whose startup promise rejects looks like a page that did nothing.

use std::cell::RefCell;

use boa_engine::Context;
use boa_engine::builtins::promise::Promise;
use boa_engine::builtins::promise::{OperationType, PromiseState};
use boa_engine::context::HostHooks;
use boa_engine::object::JsObject;
use boa_engine::object::builtins::JsPromise;
use jiff::tz::TimeZone;

pub(crate) struct RejectionTracker {
    open: RefCell<Vec<JsObject<Promise>>>,
    zone: TimeZone,
}

impl HostHooks for RejectionTracker {
    /// The run's own zone, never the machine's.
    fn local_timezone_offset_seconds(&self, unix_time_seconds: i64) -> i32 {
        crate::zone::offset_seconds(&self.zone, unix_time_seconds)
    }

    fn local_to_utc_offset_seconds(&self, local_seconds: i64) -> i32 {
        crate::zone::offset_of_local(&self.zone, local_seconds)
    }

    fn promise_rejection_tracker(
        &self,
        promise: &JsObject<Promise>,
        operation: OperationType,
        _context: &mut Context,
    ) {
        let mut open = self.open.borrow_mut();
        match operation {
            OperationType::Reject => {
                if open.len() < 100 {
                    open.push(promise.clone());
                }
            }
            OperationType::Handle => open.retain(|p| !JsObject::equals(p, promise)),
        }
    }
}

impl RejectionTracker {
    pub(crate) fn in_zone(zone: TimeZone) -> Self {
        Self {
            open: RefCell::default(),
            zone,
        }
    }

    /// The reasons of rejections still unhandled, as text. The list is cleared.
    pub(crate) fn drain(&self, ctx: &mut Context) -> Vec<String> {
        let open = std::mem::take(&mut *self.open.borrow_mut());
        open.into_iter()
            .filter_map(|p| {
                let promise = JsPromise::from_object(p.upcast()).ok()?;
                match promise.state() {
                    PromiseState::Rejected(v) => {
                        let mut text = v
                            .to_string(ctx)
                            .map(|s| s.to_std_string_escaped())
                            .unwrap_or_else(|_| "a rejection".to_owned());
                        if let Some(o) = v.as_object()
                            && let Ok(st) = o.get(boa_engine::js_string!("stack"), ctx)
                            && let Ok(st) = st.to_string(ctx)
                        {
                            let st = st.to_std_string_escaped();
                            let st = if st == "undefined" { String::new() } else { st };
                            let first: Vec<&str> = st.lines().take(6).collect();
                            if !first.is_empty() {
                                text.push_str(" | ");
                                text.push_str(&first.join(" / "));
                            }
                        }
                        Some(text)
                    }
                    _ => None,
                }
            })
            .collect()
    }
}
