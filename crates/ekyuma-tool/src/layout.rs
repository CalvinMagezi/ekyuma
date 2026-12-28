//! The `layout` and `layout_diff` requests: looks at a page, and what differs between two.

#[cfg(not(feature = "screenshot"))]
use crate::server::{Live, err};
#[cfg(not(feature = "screenshot"))]
use serde_json::Value;

#[cfg(feature = "screenshot")]
mod with_pictures {
    use ekyuma_act::compare::{self, Findings};
    use ekyuma_act::{Look, MAX_WIDTHS};
    use serde_json::{Value, json};

    use crate::server::{Live, act_error, err, ok, scrubbed};

    const USUAL_WIDTHS: [u32; 2] = [390, 1280];
    /// Findings listed under one heading in a reply. The report counts the rest.
    const LISTED: usize = 40;

    pub(crate) fn look(s: &mut Live, id: &Value, widths: Option<Vec<u32>>, data: bool) -> String {
        match s.look(widths.as_deref().unwrap_or(&USUAL_WIDTHS)) {
            Ok(looks) => {
                let found: Vec<Findings> = looks.iter().map(compare::inspect).collect();
                let reply = reply(s, id, found, false, data.then_some(looks.as_slice()));
                s.keep_looks(looks);
                reply
            }
            Err(e) => act_error(id, &e),
        }
    }

    pub(crate) fn diff(s: &mut Live, id: &Value, before: Option<Value>, data: bool) -> String {
        let mut before: Vec<Look> = match before {
            Some(given) => match serde_json::from_value(given) {
                Ok(looks) => looks,
                Err(_) => {
                    return err(
                        id,
                        "bad_request",
                        "`before` is not the `looks` of a `layout` reply",
                    );
                }
            },
            None => s.kept_looks().to_vec(),
        };
        if before.is_empty() || before.len() > MAX_WIDTHS {
            return err(
                id,
                "bad_request",
                "nothing to compare with: send `layout` first, or hand its `looks` as `before`",
            );
        }
        before.iter_mut().for_each(Look::bound);
        let widths: Vec<u32> = before.iter().map(|l| l.width).collect();
        match s.look(&widths) {
            Ok(looks) => {
                let found = before
                    .iter()
                    .zip(&looks)
                    .map(|(then, now)| compare::compare(then, now))
                    .collect();
                reply(s, id, found, true, data.then_some(looks.as_slice()))
            }
            Err(e) => act_error(id, &e),
        }
    }

    fn reply(
        s: &Live,
        id: &Value,
        mut found: Vec<Findings>,
        compared: bool,
        looks: Option<&[Look]>,
    ) -> String {
        let report = compare::report(&found, compared);
        let verdict = compare::verdict(&found);
        for f in &mut found {
            for list in [&mut f.broke, &mut f.changed, &mut f.fixed, &mut f.already] {
                list.truncate(LISTED);
            }
        }
        let mut result = json!({ "report": report, "verdict": verdict, "findings": found });
        if let Some(looks) = looks {
            result["looks"] = json!(looks);
        }
        ok(id, scrubbed(s, result))
    }
}

#[cfg(feature = "screenshot")]
pub(crate) use with_pictures::{diff, look};

#[cfg(not(feature = "screenshot"))]
pub(crate) fn look(_: &mut Live, id: &Value, _: Option<Vec<u32>>, _: bool) -> String {
    err(id, "unsupported", "this build cannot lay pages out")
}

#[cfg(not(feature = "screenshot"))]
pub(crate) fn diff(_: &mut Live, id: &Value, _: Option<Value>, _: bool) -> String {
    err(id, "unsupported", "this build cannot lay pages out")
}
