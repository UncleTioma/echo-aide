//! Thin lenient wrapper over quick-xml: local names, decoded text, stops at the first error.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

pub(crate) enum Ev<'a> {
    Start(&'a BytesStart<'a>),
    /// Local name of the closing tag.
    End(&'a str),
    Text(&'a str),
}

/// Calls `f` for every start/end/text event. Empty elements yield Start+End.
/// Returns `Err` with a message if the XML turned out malformed; events before the error were delivered.
pub(crate) fn scan(data: &[u8], mut f: impl FnMut(Ev<'_>)) -> Result<(), String> {
    let text = String::from_utf8_lossy(data);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut reader = Reader::from_str(text);
    let cfg = reader.config_mut();
    cfg.check_end_names = false;
    cfg.expand_empty_elements = true;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => f(Ev::Start(&e)),
            Ok(Event::End(e)) => {
                let name = e.local_name();
                f(Ev::End(name.as_ref()));
            }
            Ok(Event::Text(t)) => f(Ev::Text(&t)),
            Ok(Event::CData(t)) => {
                f(Ev::Text(&t));
            }
            Ok(Event::GeneralRef(r)) => {
                let mut buf = [0u8; 4];
                let s: &str = match r.resolve_char_ref() {
                    Ok(Some(c)) => c.encode_utf8(&mut buf),
                    _ => match &*r {
                        "lt" => "<",
                        "gt" => ">",
                        "amp" => "&",
                        "apos" => "'",
                        "quot" => "\"",
                        _ => "",
                    },
                };
                if !s.is_empty() {
                    f(Ev::Text(s));
                }
            }
            Ok(Event::Eof) => return Ok(()),
            Ok(_) => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

pub(crate) fn local(e: &BytesStart<'_>) -> String {
    e.local_name().as_ref().to_owned()
}

/// Attribute value by *local* key name (`r:id` is found as `id`).
pub(crate) fn attr(e: &BytesStart<'_>, key: &str) -> Option<String> {
    for a in e.attributes().with_checks(false).flatten() {
        if a.key.local_name().as_ref() == key {
            return a.normalized_value(Default::default()).ok().map(|v| v.into_owned());
        }
    }
    None
}
