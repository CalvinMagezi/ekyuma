//! What a page's CSS object model hands to the document, so that rules written by script style the
//! page. The rules themselves are read and kept by `cssom.js`.

use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsNativeError, JsResult, JsValue};
use ekyuma_dom::NodeId;

use crate::STATE;

/// The most style text a page may hold from its scripts. Far past any real sheet, and it stops a
/// loop of inserts from filling the worker.
const MAX_HELD: usize = 16 << 20;

fn fault(message: &str) -> boa_engine::JsError {
    JsNativeError::error()
        .with_message(message.to_owned())
        .into()
}

fn string(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<String> {
    let v = args.get(i).cloned().unwrap_or_default();
    Ok(v.to_string(ctx)?.to_std_string_escaped())
}

fn strings(args: &[JsValue], i: usize, ctx: &mut Context) -> JsResult<Vec<String>> {
    let Some(object) = args.get(i).and_then(JsValue::as_object) else {
        return Ok(Vec::new());
    };
    let array = JsArray::from_object(object.clone())?;
    let mut all = Vec::new();
    for at in 0..array.length(ctx)? {
        all.push(array.get(at, ctx)?.to_string(ctx)?.to_std_string_escaped());
    }
    Ok(all)
}

/// `sheetset`, `sheetinsert`, `sheetdelete` and `adopted`.
pub(crate) fn op(op: &str, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    // Everything is converted before the state is borrowed: converting may run page code.
    let node = args
        .get(if op == "adopted" { 2 } else { 1 })
        .and_then(JsValue::as_number);
    let index = args.get(2).and_then(JsValue::as_number).unwrap_or(0.0) as usize;
    let rules = match op {
        "sheetset" => strings(args, 2, ctx)?,
        "adopted" => strings(args, 1, ctx)?,
        "sheetinsert" => vec![string(args, 3, ctx)?],
        _ => Vec::new(),
    };
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let st = guard.as_mut().ok_or_else(|| fault("no page"))?;
        let coming: usize = rules.iter().map(String::len).sum();
        let held = st.doc.scripted_style_bytes();
        if coming > MAX_HELD || (op == "sheetinsert" && held + coming > MAX_HELD) {
            return Err(fault("the page wrote too much style text"));
        }
        if op == "adopted" {
            // The document's own list, or a shadow root's.
            let owner = node
                .filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n < st.doc.len() as f64)
                .map_or(st.doc.root(), |n| NodeId(n as u32));
            if held + coming <= 2 * MAX_HELD {
                st.doc.set_adopted_sheets(owner, rules);
            }
            return Ok(JsValue::undefined());
        }
        let node = node
            .filter(|n| *n >= 0.0 && n.fract() == 0.0 && *n < st.doc.len() as f64)
            .map(|n| NodeId(n as u32))
            .ok_or_else(|| fault("no such node"))?;
        match op {
            "sheetset" if held + coming <= 2 * MAX_HELD => st.doc.set_sheet(node, rules),
            "sheetset" => return Err(fault("the page wrote too much style text")),
            "sheetinsert" => {
                for rule in rules {
                    st.doc.insert_sheet_rule(node, index, rule);
                }
            }
            _ => st.doc.delete_sheet_rule(node, index),
        }
        Ok(JsValue::undefined())
    })
}
