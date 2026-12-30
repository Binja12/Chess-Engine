//! The limits per move, which an engine and a match type can both set.

use engine_api::SearchLimits;

use super::error::{ConfigError, wrong};
use super::match_type::seconds;

/// The limits of the settings `depth`, `nodes` and `move_seconds` of `at`, once each one that is
/// set is above zero. A setting that is not in the file gives no limit.
pub(super) fn checked_limits(
    depth: Option<i64>,
    nodes: Option<i64>,
    move_seconds: Option<f64>,
    at: &str,
) -> Result<SearchLimits, ConfigError> {
    let time = move_seconds
        .map(|number| seconds(number, at, "move_seconds"))
        .transpose()?;
    if time.is_some_and(|time| time.is_zero()) {
        return Err(wrong(at, "move_seconds", "must be above 0"));
    }
    Ok(SearchLimits {
        depth: depth.map(|number| count(number, at, "depth")).transpose()?,
        nodes: nodes.map(|number| count(number, at, "nodes")).transpose()?,
        time,
    })
}

/// `number` in the type of its limit. An error for a number below 1 or too big for the type.
fn count<T: TryFrom<i64>>(number: i64, at: &str, key: &str) -> Result<T, ConfigError> {
    if number < 1 {
        return Err(wrong(at, key, "must be 1 or more"));
    }
    T::try_from(number).map_err(|_| wrong(at, key, "is too big"))
}
