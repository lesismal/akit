//! Topic names, filters and their matching (fit's `topic.go`); the checks are akit-config's, so
//! that the params and the wire read them alike.

use akit_config::sync::{mqtt_topic_filter_error, mqtt_topic_name_error};

use super::Error;

/// Whether `name` is a topic a message may be published to: a string MQTT takes, of a byte at
/// least, without the wildcards `+` and `#`.
///
/// # Errors
///
/// Why it is not.
pub fn valid_topic_name(name: &str) -> Result<(), Error> {
    match mqtt_topic_name_error(name) {
        Some(e) => Err(Error::other(format!("mqtt: {e}"))),
        None => Ok(()),
    }
}

/// Whether `filter` is one a client may subscribe to: `+` standing for a whole level, `#` for
/// the last level and those under it; a shared subscription's `$share/group/filter` too.
///
/// # Errors
///
/// Why it is not.
pub fn valid_topic_filter(filter: &str) -> Result<(), Error> {
    match mqtt_topic_filter_error(filter) {
        Some(e) => Err(Error::other(format!("mqtt: {e}"))),
        None => Ok(()),
    }
}

/// Whether the topic name matches the filter, as a server matches them: a filter starting with
/// a wildcard does not match a topic starting with `$` (`$SYS/...`). A shared subscription's
/// filter is matched without its `$share/group/`.
#[must_use]
pub fn match_topic(filter: &str, topic: &str) -> bool {
    let mut filter = filter;
    if let Some(rest) = filter.strip_prefix("$share/") {
        if let Some((_, f)) = rest.split_once('/') {
            filter = f;
        }
    }
    if topic.starts_with('$') && (filter.starts_with('+') || filter.starts_with('#')) {
        return false;
    }
    let fs: Vec<&str> = filter.split('/').collect();
    let ts: Vec<&str> = topic.split('/').collect();
    for (i, f) in fs.iter().enumerate() {
        if *f == "#" {
            return true;
        }
        match ts.get(i) {
            Some(t) if *f == "+" || f == t => {}
            _ => return false,
        }
    }
    fs.len() == ts.len()
}
