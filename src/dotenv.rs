use crate::Res;
use std::ops::Range;
use zeroize::Zeroizing;

// Refuse ambiguous/multi-line syntax instead of damaging unrelated values.
pub fn assignment(text: &str, name: &str) -> Res<Option<Range<usize>>> {
    let mut found = None;
    let mut offset = 0;
    for raw in text.split_inclusive('\n') {
        let line = raw.trim_end_matches(['\r', '\n']);
        if line.contains('\r') {
            return Err("unsupported_dotenv");
        }
        let s = line.trim_start_matches('\u{feff}').trim_start();
        let end = offset + line.len();
        offset += raw.len();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        let (key, rhs) = s.split_once('=').ok_or("unsupported_dotenv")?;
        let k = key.trim_end();
        let k = k
            .strip_prefix("export")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .unwrap_or(k)
            .trim_start();
        if k.is_empty()
            || !k
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return Err("unsupported_dotenv");
        }
        let val = rhs.trim_start();
        let start = end - val.len();
        let len = match val.as_bytes().first() {
            Some(&quote @ (b'"' | b'\'' | 96)) => {
                let mut escape = false;
                let mut close = None;
                for (i, b) in val.bytes().enumerate().skip(1) {
                    if escape {
                        escape = false;
                        continue;
                    }
                    if b == quote {
                        close = Some(i + 1);
                        break;
                    }
                    escape = b == b'\\';
                }
                let n = close.ok_or("unsupported_dotenv")?;
                let rest = val[n..].trim_start();
                if !rest.is_empty() && !rest.starts_with('#') {
                    return Err("unsupported_dotenv");
                }
                n
            }
            _ => val.split('#').next().unwrap_or("").trim_end().len(),
        };
        if k == name && found.replace(start..start + len).is_some() {
            return Err("duplicate_key");
        }
    }
    Ok(found)
}

pub fn edit(text: &str, name: &str, value: &str, confirmed: bool) -> Res<Zeroizing<String>> {
    let range = assignment(text, name)?;
    if range.is_some() && !confirmed {
        return Err("overwrite_required");
    }
    if value.contains(['\'', '\\', '$', '\r', '\n']) {
        return Err("unsupported_dotenv_value");
    }
    let mut out = Zeroizing::new(String::with_capacity(
        text.len() + name.len() + value.len() + 10,
    ));
    let nl = if (cfg!(unix) || text.contains('\n')) && !text.contains("\r\n") {
        "\n"
    } else {
        "\r\n"
    };
    if let Some(r) = &range {
        out.push_str(&text[..r.start]);
    } else {
        out.push_str(text);
        if !text.trim_start_matches('\u{feff}').is_empty() && !text.ends_with('\n') {
            out.push_str(nl)
        }
        out.push_str(name);
        out.push('=');
    }
    let quote = value.contains(char::is_whitespace) || value.contains(['#', '"', '\u{60}']);
    if quote {
        out.push('\'')
    }
    out.push_str(value);
    if quote {
        out.push('\'')
    }
    if let Some(r) = range {
        if text[r.end..].starts_with('#') {
            out.push(' ')
        }
        out.push_str(&text[r.end..]);
    } else {
        out.push_str(nl)
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn env_edits() {
        let s = "\u{feff}# hi\r\n export A = \"old #1\"  # keep\r\nABC=x";
        assert_eq!(edit(s, "A", "v", false).unwrap_err(), "overwrite_required");
        assert_eq!(
            *edit(s, "A", "a # b", true).unwrap(),
            s.replace("\"old #1\"", "'a # b'")
        );
        assert_eq!(
            *edit(s, "B", "v", false).unwrap(),
            format!("{s}\r\nB=v\r\n")
        );
        assert!(edit("A=1\nA=2", "A", "v", true).is_err());
        assert!(edit("X='abc\nA=1\n'", "A", "v", true).is_err());
    }
    #[test]
    fn protect_ambiguous_input() {
        assert!(edit("OTHER=1\rA=2", "A", "v", true).is_err());
        assert!(edit("", "A", "a$b", false).is_err());
        assert_eq!(
            *edit("A= # blank\n", "A", "v", true).unwrap(),
            "A= v # blank\n"
        );
        assert_eq!(*edit("A=1\n", "B", "x=y", false).unwrap(), "A=1\nB=x=y\n");
    }
}
