//! A small reader and writer for the ASN.1 of CMS. Mail programs send BER
//! (indefinite lengths, strings in pieces), so [`to_der`] comes first.

/// Deeper than any real message; ends a hostile one.
const MAX_DEPTH: usize = 40;

pub const INTEGER: u8 = 0x02;
pub const OCTETS: u8 = 0x04;
pub const NULL: u8 = 0x05;
pub const OID: u8 = 0x06;
pub const SEQUENCE: u8 = 0x30;
pub const SET: u8 = 0x31;
/// `[0]`, constructed.
pub const CTX0: u8 = 0xa0;
/// `[1]`, constructed.
pub const CTX1: u8 = 0xa1;

/// One value: its tag, its content and all its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Value<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    pub raw: &'a [u8],
}

impl<'a> Value<'a> {
    pub fn read(self) -> Reader<'a> {
        Reader(self.body)
    }
}

/// The values of a constructed value, one after the other.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn next(&mut self) -> Option<Value<'a>> {
        let head = head(self.0)?;
        let end = head.start.checked_add(head.len?)?;
        let raw = self.0.get(..end)?;
        self.0 = &self.0[end..];
        Some(Value {
            tag: raw[0],
            body: &raw[head.start..],
            raw,
        })
    }

    /// The next value, which has to have this tag.
    pub fn take(&mut self, tag: u8) -> Option<Value<'a>> {
        self.next().filter(|v| v.tag == tag)
    }

    /// The next value if it has this tag; else it stays.
    pub fn maybe(&mut self, tag: u8) -> Option<Value<'a>> {
        if self.0.first() != Some(&tag) {
            return None;
        }
        self.next()
    }

    pub fn all(mut self) -> impl Iterator<Item = Value<'a>> {
        std::iter::from_fn(move || self.next())
    }
}

struct Head {
    /// Where the content starts.
    start: usize,
    /// `None`: indefinite.
    len: Option<usize>,
}

/// Tags above 30 do not occur in CMS or in certificates.
fn head(b: &[u8]) -> Option<Head> {
    if b.first()? & 0x1f == 0x1f {
        return None;
    }
    let (start, len) = match *b.get(1)? {
        0x80 => (2, None),
        n if n < 0x80 => (2, Some(n as usize)),
        n => {
            let n = (n & 0x7f) as usize;
            if n > 8 {
                return None;
            }
            let bytes = b.get(2..2 + n)?;
            let len = bytes.iter().fold(0u64, |a, x| (a << 8) | u64::from(*x));
            (2 + n, Some(usize::try_from(len).ok()?))
        }
    };
    Some(Head { start, len })
}

/// The first value in `ber` with definite lengths, and with every string in
/// one piece. Values that are that way already keep their bytes, so that
/// signatures over them stay good.
pub fn to_der(ber: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(ber.len());
    convert(ber, 0, &mut out)?;
    Some(out)
}

/// Writes the first value of `b` to `out`, and returns how long it was in `b`.
fn convert(b: &[u8], depth: usize, out: &mut Vec<u8>) -> Option<usize> {
    if depth > MAX_DEPTH {
        return None;
    }
    let tag = *b.first()?;
    let Head { start, len } = head(b)?;
    let constructed = tag & 0x20 != 0;
    if let Some(len) = len {
        let end = start.checked_add(len)?;
        let raw = b.get(..end)?;
        if !constructed {
            out.extend_from_slice(raw);
            return Some(end);
        }
    } else if !constructed {
        return None;
    }
    let mut inner = Vec::new();
    let mut at = start;
    let end = loop {
        match len {
            Some(len) if at == start + len => break at,
            Some(len) if at > start + len => return None,
            None if b.get(at..at + 2)? == [0, 0] => break at + 2,
            _ => {}
        }
        let rest = match len {
            Some(len) => &b[at..start + len],
            None => &b[at..],
        };
        at += convert(rest, depth + 1, &mut inner)?;
    };
    if tag == OCTETS | 0x20 {
        write(out, OCTETS, &pieces(&inner)?);
    } else if len == Some(inner.len()) {
        out.extend_from_slice(&b[..start]);
        out.extend_from_slice(&inner);
    } else {
        write(out, tag, &inner);
    }
    Some(end)
}

/// The octet strings in `b`, joined.
pub fn pieces(b: &[u8]) -> Option<Vec<u8>> {
    let mut r = Reader(b);
    let mut out = Vec::with_capacity(b.len());
    while !r.0.is_empty() {
        out.extend_from_slice(r.take(OCTETS)?.body);
    }
    Some(out)
}

pub fn write(out: &mut Vec<u8>, tag: u8, body: &[u8]) {
    out.push(tag);
    let len = body.len();
    if len < 0x80 {
        out.push(len as u8);
    } else {
        let bytes = (len as u64).to_be_bytes();
        let skip = bytes.iter().take_while(|b| **b == 0).count();
        out.push(0x80 | (8 - skip) as u8);
        out.extend_from_slice(&bytes[skip..]);
    }
    out.extend_from_slice(body);
}

/// A value of `parts`, one after the other.
pub fn value(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let mut out = Vec::with_capacity(body.len() + 6);
    write(&mut out, tag, &body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indefinite_lengths_and_strings_in_pieces_become_der() {
        // SEQUENCE (indefinite) { OCTET STRING (indefinite) { 01 02, 03 }, INTEGER 5 }
        let ber = [
            0x30, 0x80, 0x24, 0x80, 4, 2, 1, 2, 4, 1, 3, 0, 0, 2, 1, 5, 0, 0, 0xff,
        ];
        assert_eq!(to_der(&ber).unwrap(), [0x30, 8, 4, 3, 1, 2, 3, 2, 1, 5]);
    }

    #[test]
    fn der_stays_as_it_is_also_with_a_length_that_could_be_shorter() {
        let der = [0x30, 0x81, 3, 2, 1, 5];
        assert_eq!(to_der(&der).unwrap(), der);
    }

    #[test]
    fn broken_input_gives_nothing() {
        for b in [
            &[][..],
            &[0x30],
            &[0x30, 0x80],
            &[0x30, 0x80, 2, 1, 5],
            &[4, 0x80, 0, 0],
            &[0x30, 2, 2, 1, 5],
            &[0x30, 5, 2, 1, 5],
            &[0x30, 0x88, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
            &[0x1f, 0x81, 1, 0],
        ] {
            assert_eq!(to_der(b), None, "{b:x?}");
        }
        let deep: Vec<u8> = [0x30, 0x80].repeat(100_000);
        assert_eq!(to_der(&deep), None);
    }

    #[test]
    fn long_values_are_written_with_long_lengths() {
        let v = value(OCTETS, &[&[7; 300]]);
        assert_eq!(v[..4], [4, 0x82, 1, 44]);
        assert_eq!(Reader(&v).take(OCTETS).unwrap().body.len(), 300);
    }
}
