//! A compressed body, back to what the server meant. Only gzip is asked for, so only gzip is taken.

use std::io::Read;

use ekyuma_net::{Door, Resolve};
use flate2::bufread::GzDecoder;

use crate::connector::{FetchError, Response};

/// The first bytes of every gzip member.
const MAGIC: &[u8] = &[0x1f, 0x8b];

/// Unpack `resp` in place. The bytes on the wire were counted as they arrived; what they unpack to is
/// held to the run's byte budget too, and no more than that is ever built. Says how many bytes that
/// was, none for a body that was not compressed.
pub(crate) fn unpack<R: Resolve>(
    door: &mut Door<R>,
    resp: &mut Response,
) -> Result<u64, FetchError> {
    // A redirect, a 204 or a 304 may name any encoding and send nothing.
    if resp.body.is_empty() {
        return Ok(0);
    }
    // Every header line of the name counts, so a second one cannot slip compressed bytes through.
    let mut codings = resp
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-encoding"))
        .flat_map(|(_, value)| value.split(','))
        .map(str::trim)
        .filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("identity"));
    let Some(coding) = codings.next() else {
        return Ok(0);
    };
    let gzip = coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip");
    if !gzip || codings.next().is_some() {
        return Err(FetchError::Protocol(
            "the server compressed a response in a way we did not ask for",
        ));
    }
    let limit = door.budget().unpacked_room().saturating_add(1);
    let mut out = Vec::new();
    let read = members(&resp.body, limit, &mut out);
    // Charged whether or not it ends well: the work was done either way.
    door.add_unpacked(out.len() as u64)?;
    read.map_err(|_| FetchError::Protocol("a broken gzip body"))?;
    let unpacked = out.len() as u64;
    resp.body = out;
    Ok(unpacked)
}

/// Unpack one gzip member after another into `out`, up to `limit` bytes. Anything after the last
/// member that does not start another is ignored, as browsers do: some servers pad or add a newline.
fn members(mut rest: &[u8], limit: u64, out: &mut Vec<u8>) -> std::io::Result<()> {
    loop {
        let mut member = GzDecoder::new(rest);
        let room = limit.saturating_sub(out.len() as u64);
        (&mut member).take(room).read_to_end(out)?;
        rest = member.into_inner();
        if out.len() as u64 >= limit || !rest.starts_with(MAGIC) {
            return Ok(());
        }
    }
}
