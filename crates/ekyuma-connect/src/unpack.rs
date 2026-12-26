//! A compressed body, back to what the server meant. Only gzip is asked for, so only gzip is taken.

use std::io::Read;

use ekyuma_net::{Door, Resolve};
use flate2::read::MultiGzDecoder;

use crate::connector::{FetchError, Response};

/// Unpack `resp` in place. The bytes on the wire were counted as they arrived; what they unpack to is
/// held to the run's byte budget too, and no more than that is ever built.
pub(crate) fn unpack<R: Resolve>(
    door: &mut Door<R>,
    resp: &mut Response,
) -> Result<(), FetchError> {
    let encoding = resp.header("content-encoding").unwrap_or("");
    if encoding.is_empty() || encoding.eq_ignore_ascii_case("identity") {
        return Ok(());
    }
    if !encoding.eq_ignore_ascii_case("gzip") && !encoding.eq_ignore_ascii_case("x-gzip") {
        return Err(FetchError::Protocol(
            "the server compressed a response in a way we did not ask for",
        ));
    }
    // A redirect or a 204 may name an encoding and send nothing.
    if resp.body.is_empty() {
        return Ok(());
    }
    let room = door.budget().unpacked_room();
    let mut out = Vec::new();
    MultiGzDecoder::new(resp.body.as_slice())
        .take(room.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|_| FetchError::Protocol("a broken gzip body"))?;
    door.add_unpacked(out.len() as u64)?;
    resp.body = out;
    Ok(())
}
