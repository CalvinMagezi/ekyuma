//! Time zones: the run's own, which `Date` answers in, and any a page names to `Intl`. The rules are
//! compiled in (`jiff`), so neither the machine's zone nor its files are read.

use boa_engine::object::builtins::JsArray;
use boa_engine::{Context, JsResult, JsString, JsValue};
use jiff::Timestamp;
use jiff::tz::{Offset, TimeZone};

use crate::STATE;

/// The zone called `name`: an IANA name in any case, or a fixed offset such as `+03:00`.
pub(crate) fn named(name: &str) -> Option<(String, TimeZone)> {
    if name.starts_with(['+', '-']) {
        let digits: String = name[1..].chars().filter(|c| *c != ':').collect();
        if !matches!(digits.len(), 2 | 4) || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let hours: i32 = digits[..2].parse().ok()?;
        let minutes: i32 = digits
            .get(2..)
            .filter(|m| !m.is_empty())
            .map_or(Some(0), |m| m.parse().ok())?;
        if hours > 23 || minutes > 59 {
            return None;
        }
        let sign = if name.starts_with('-') { -1 } else { 1 };
        let offset = Offset::from_seconds(sign * (hours * 3600 + minutes * 60)).ok()?;
        return Some((
            format!("{}{hours:02}:{minutes:02}", &name[..1]),
            TimeZone::fixed(offset),
        ));
    }
    if name.eq_ignore_ascii_case("utc") || name.eq_ignore_ascii_case("etc/utc") {
        return Some(("UTC".to_owned(), TimeZone::UTC));
    }
    let zone = TimeZone::get(name).ok()?;
    let canonical = zone.iana_name()?.to_owned();
    Some((canonical, zone))
}

/// Whether a run can be given this as its time zone.
pub fn known_time_zone(name: &str) -> bool {
    named(name).is_some()
}

/// The moment, held inside what the rules cover.
fn moment(seconds: i64) -> Timestamp {
    let held = seconds.clamp(Timestamp::MIN.as_second(), Timestamp::MAX.as_second());
    Timestamp::from_second(held).unwrap_or(Timestamp::UNIX_EPOCH)
}

pub(crate) fn offset_seconds(zone: &TimeZone, seconds: i64) -> i32 {
    zone.to_offset(moment(seconds)).seconds()
}

/// The offset in force at a time of day in `zone`, given in seconds as if it were UTC. A time the
/// clocks skip is read as after the change, and one they pass twice as the first, as browsers do.
pub(crate) fn offset_of_local(zone: &TimeZone, local_seconds: i64) -> i32 {
    let digits = Offset::UTC.to_datetime(moment(local_seconds));
    match zone.to_ambiguous_timestamp(digits).compatible() {
        Ok(at) => (moment(local_seconds).as_second() - at.as_second()) as i32,
        Err(_) => offset_seconds(zone, local_seconds),
    }
}

/// `args` are `"zone"`, a name (empty for the run's own) and a moment in seconds. Answers
/// `[name, offset in seconds, abbreviation]`, or `null` for a name there is no zone of.
pub(crate) fn op(args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let mut name = args
        .get(1)
        .and_then(JsValue::as_string)
        .map(|s| s.to_std_string_escaped())
        .unwrap_or_default();
    if name.is_empty() {
        name = STATE.with(|s| {
            s.borrow()
                .as_ref()
                .map_or_else(String::new, |st| st.cfg.time_zone.clone())
        });
    }
    let seconds = args.get(2).and_then(JsValue::as_number).unwrap_or(0.0);
    let Some((canonical, zone)) = named(&name) else {
        return Ok(JsValue::null());
    };
    // The cast saturates, and `moment` holds what it makes.
    let info = zone.to_offset_info(moment(seconds as i64));
    let parts = [
        JsValue::from(JsString::from(canonical.as_str())),
        JsValue::from(info.offset().seconds()),
        JsValue::from(JsString::from(info.abbreviation())),
    ];
    Ok(JsArray::from_iter(parts, ctx).into())
}
