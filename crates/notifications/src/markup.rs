//! Plain text from notification bodies: strips the simple markup subset (`<b>`, `<a href>`, ...)
//! and decodes XML entities. Text renders without styling.

const MAX_TEXT_CHARS: usize = 2000;

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = entity.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

/// A `<` only opens a tag when a `>` follows; otherwise it is literal text.
pub fn to_plain(markup: &str) -> String {
    let mut plain = String::with_capacity(markup.len());
    let mut rest = markup;
    while let Some(ch) = rest.chars().next() {
        if ch == '<' {
            if let Some(end) = rest.find('>') {
                if rest[..end].contains("br") {
                    plain.push('\n');
                }
                rest = &rest[end + 1..];
                continue;
            }
        }
        if ch == '&' {
            let entity = rest[1..].find(';').map(|end| (&rest[1..end + 1], end + 1));
            if let Some((name, end)) = entity.filter(|(name, _)| name.len() <= 8) {
                if let Some(decoded) = decode_entity(name) {
                    plain.push(decoded);
                    rest = &rest[end + 1..];
                    continue;
                }
            }
        }
        plain.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    plain.trim().chars().take(MAX_TEXT_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::to_plain;

    #[test]
    fn strips_tags_and_decodes_entities() {
        assert_eq!(to_plain("<b>Hi</b> &amp; <a href=\"x\">bye</a>&#33;"), "Hi & bye!");
    }

    #[test]
    fn keeps_literal_angle_brackets() {
        assert_eq!(to_plain("a < b"), "a < b");
        assert_eq!(to_plain("fish & chips"), "fish & chips");
    }

    #[test]
    fn line_breaks() {
        assert_eq!(to_plain("one<br/>two"), "one\ntwo");
    }
}
