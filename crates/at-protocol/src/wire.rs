use crate::{text_length, MAX_BODY, MAX_FRAME, MAX_TEXT};
use aigis_native::{ENC_CIPHERTEXT, ENC_PUBLIC, SIGNATURE, SIG_PUBLIC};

pub type HandshakeId = [u8; 16];
pub type SessionId = [u8; 16];
pub type Digest = [u8; 32];
pub type Nonce = [u8; 24];

pub const INIT_LEN: usize = 4782;
pub const RESP_LEN: usize = 4894;
pub const DIRECT_HEADER: usize = 46;
pub const TAG_LEN: usize = 16;
const TEXT_PREFIX: &str = "AT2.";
const MAX_RAW_TEXT: usize = 2048;
const BASE64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Length,
    Encoding,
    Version,
    Type,
    Direction,
    Carrier,
}

pub struct Invite<'a> {
    pub h: HandshakeId,
    pub identity: &'a [u8; SIG_PUBLIC],
    pub ephemeral: &'a [u8; ENC_PUBLIC],
    pub signed: &'a [u8],
    pub signature: &'a [u8; SIGNATURE],
}

pub struct Response<'a> {
    pub h: HandshakeId,
    pub init_hash: Digest,
    pub identity: &'a [u8; SIG_PUBLIC],
    pub ciphertext: &'a [u8; ENC_CIPHERTEXT],
    pub signed: &'a [u8],
    pub signature: &'a [u8; SIGNATURE],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    AToB,
    BToA,
}

impl Direction {
    pub const fn byte(self) -> u8 {
        match self {
            Self::AToB => 0,
            Self::BToA => 1,
        }
    }
}

pub struct Direct<'a> {
    pub sid: SessionId,
    pub direction: Direction,
    pub nonce: &'a Nonce,
    pub header: &'a [u8],
    pub ciphertext: &'a [u8],
}

pub enum Packet<'a> {
    Init(Invite<'a>),
    Resp(Response<'a>),
    Direct(Direct<'a>),
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (part, rest) = self.0.split_at_checked(n).ok_or(Error::Length)?;
        self.0 = rest;
        Ok(part)
    }

    fn array<const N: usize>(&mut self) -> Result<&'a [u8; N], Error> {
        self.bytes(N)?.try_into().map_err(|_| Error::Length)
    }

    fn fixed_field<const N: usize>(&mut self) -> Result<&'a [u8; N], Error> {
        if u32::from_be_bytes(*self.array()?) as usize != N {
            return Err(Error::Length);
        }
        self.array()
    }

    fn end(self) -> Result<(), Error> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Length)
        }
    }
}

pub const fn prefix(kind: u8) -> [u8; 5] {
    [b'A', b'T', 2, 1, kind]
}

pub fn parse(bytes: &[u8]) -> Result<Packet<'_>, Error> {
    if !(5..=MAX_FRAME).contains(&bytes.len()) {
        return Err(Error::Length);
    }
    let mut reader = Reader(bytes);
    let [a, t, version, suite, kind] = *reader.array()?;
    if (a, t) != (b'A', b'T') || (version, suite) != (2, 1) {
        return Err(Error::Version);
    }
    match kind {
        0x01 => {
            if bytes.len() != INIT_LEN {
                return Err(Error::Length);
            }
            let h = *reader.array()?;
            let identity = reader.fixed_field()?;
            let ephemeral = reader.fixed_field()?;
            let signed = &bytes[..bytes.len() - reader.0.len()];
            let signature = reader.fixed_field()?;
            reader.end()?;
            Ok(Packet::Init(Invite {
                h,
                identity,
                ephemeral,
                signed,
                signature,
            }))
        }
        0x02 => {
            if bytes.len() != RESP_LEN {
                return Err(Error::Length);
            }
            let h = *reader.array()?;
            let init_hash = *reader.array()?;
            reader.bytes(16)?; // b stays covered by the signed bytes and transcript
            let identity = reader.fixed_field()?;
            let ciphertext = reader.fixed_field()?;
            let signed = &bytes[..bytes.len() - reader.0.len()];
            let signature = reader.fixed_field()?;
            reader.end()?;
            Ok(Packet::Resp(Response {
                h,
                init_hash,
                identity,
                ciphertext,
                signed,
                signature,
            }))
        }
        0x10 => {
            if !(DIRECT_HEADER + TAG_LEN + 1..=DIRECT_HEADER + TAG_LEN + MAX_BODY)
                .contains(&bytes.len())
            {
                return Err(Error::Length);
            }
            let sid = *reader.array()?;
            let direction = match reader.bytes(1)?[0] {
                0 => Direction::AToB,
                1 => Direction::BToA,
                _ => return Err(Error::Direction),
            };
            let nonce = reader.array()?;
            Ok(Packet::Direct(Direct {
                sid,
                direction,
                nonce,
                header: &bytes[..DIRECT_HEADER],
                ciphertext: reader.0,
            }))
        }
        // Group support starts in P4. 03 and 04 are reserved and rejected.
        _ => Err(Error::Type),
    }
}

pub fn encode_text(bytes: &[u8]) -> Result<String, Error> {
    if !matches!(parse(bytes)?, Packet::Direct(_)) {
        return Err(Error::Carrier);
    }
    let len = text_length(bytes.len()).ok_or(Error::Length)?;
    if len > MAX_TEXT {
        return Err(Error::Length);
    }
    let mut text = String::with_capacity(len);
    text.push_str(TEXT_PREFIX);
    for chunk in bytes.chunks(3) {
        let first = chunk[0];
        let second = chunk.get(1).copied().unwrap_or(0);
        let third = chunk.get(2).copied().unwrap_or(0);
        text.push(BASE64URL[usize::from(first >> 2)] as char);
        text.push(BASE64URL[usize::from(((first & 3) << 4) | (second >> 4))] as char);
        if chunk.len() > 1 {
            text.push(BASE64URL[usize::from(((second & 15) << 2) | (third >> 6))] as char);
        }
        if chunk.len() > 2 {
            text.push(BASE64URL[usize::from(third & 63)] as char);
        }
    }
    Ok(text)
}

pub fn decode_text(text: &str) -> Result<Vec<u8>, Error> {
    if text.len() > MAX_RAW_TEXT || !text.is_ascii() {
        return Err(Error::Length);
    }
    let text = text.trim_matches([' ', '\t', '\r', '\n']);
    if text.len() > MAX_TEXT {
        return Err(Error::Length);
    }
    let encoded = text.strip_prefix(TEXT_PREFIX).ok_or(Error::Version)?;
    let mut bytes = Vec::with_capacity(encoded.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u16, 0u32);
    for char in encoded.bytes() {
        let value = match char {
            b'A'..=b'Z' => char - b'A',
            b'a'..=b'z' => char - b'a' + 26,
            b'0'..=b'9' => char - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return Err(Error::Encoding),
        };
        buffer = (buffer << 6) | u16::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    if bits == 6 || buffer != 0 {
        return Err(Error::Encoding);
    }
    if !matches!(parse(&bytes)?, Packet::Direct(_)) {
        return Err(Error::Carrier);
    }
    Ok(bytes)
}

#[cfg(feature = "native")]
pub(crate) fn push_field(output: &mut Vec<u8>, value: &[u8]) {
    // All v2 domain and wire fields come from bounded packets or fixed-size values.
    let len: u32 = value.len().try_into().expect("bounded AT2 field");
    output.extend(len.to_be_bytes());
    output.extend(value);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(body_len: usize) -> Vec<u8> {
        let mut packet = prefix(0x10).to_vec();
        packet.resize(DIRECT_HEADER + TAG_LEN + body_len, 0);
        packet
    }

    #[test]
    fn canonical_text_and_thresholds() {
        assert_eq!(prefix(0x10), [0x41, 0x54, 2, 1, 0x10]);
        for len in [1, 2, 3, 30, 1059, 1060] {
            let mut packet = direct(len);
            for (index, byte) in packet[DIRECT_HEADER..].iter_mut().enumerate() {
                *byte = index as u8;
            }
            let text = encode_text(&packet).unwrap();
            assert_eq!(text.len(), text_length(packet.len()).unwrap());
            assert_eq!(decode_text(&format!(" \t{text}\r\n")), Ok(packet));
            assert_eq!(
                decode_text(&format!("{text}=")),
                Err(if text.len() == MAX_TEXT {
                    Error::Length
                } else {
                    Error::Encoding
                })
            );
        }
        assert!(matches!(parse(&direct(0)), Err(Error::Length)));
        assert!(matches!(parse(&direct(32769)), Err(Error::Length)));
        assert_eq!(encode_text(&direct(1061)), Err(Error::Length));
        assert_eq!(
            decode_text(&format!(
                "{}{}",
                " ".repeat(2049),
                encode_text(&direct(1)).unwrap()
            )),
            Err(Error::Length)
        );
        let mut noncanonical = encode_text(&direct(2)).unwrap();
        assert_eq!(noncanonical.pop(), Some('A'));
        noncanonical.push('B');
        assert_eq!(decode_text(&noncanonical), Err(Error::Encoding));
    }

    #[test]
    fn rejects_untrusted_framing() {
        let mut init = prefix(1).to_vec();
        init.extend([0; 16]);
        for field in [SIG_PUBLIC, ENC_PUBLIC, SIGNATURE] {
            init.extend((field as u32).to_be_bytes());
            init.resize(init.len() + field, 0);
        }
        assert_eq!(init.len(), INIT_LEN);
        assert!(matches!(parse(&init), Ok(Packet::Init(_))));
        for n in 0..init.len() {
            assert!(parse(&init[..n]).is_err());
        }
        assert_eq!(encode_text(&init), Err(Error::Carrier));
        let mut tail = init.clone();
        tail.push(0);
        assert!(parse(&tail).is_err());
        for offset in [21, 25 + SIG_PUBLIC, 29 + SIG_PUBLIC + ENC_PUBLIC] {
            let mut large = init.clone();
            large[offset..offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());
            assert!(parse(&large).is_err());
        }
        for (offset, value) in [(0, 0), (2, 1), (3, 2), (4, 3), (4, 4), (4, 255), (21, 2)] {
            let mut packet = direct(30);
            packet[offset] = value;
            assert!(parse(&packet).is_err());
        }
        assert!(parse(&vec![0; MAX_FRAME + 1]).is_err());
        let text = encode_text(&direct(10)).unwrap();
        assert_eq!(
            decode_text(&text.replace("AT2.", "AT1.")),
            Err(Error::Version)
        );
        let wrapped_at1 = text.replacen("QVQC", "QVQB", 1);
        assert_eq!(decode_text(&wrapped_at1), Err(Error::Version));
        assert!(decode_text(&format!("{text}{text}")).is_err());
    }

    #[test]
    fn parser_handles_varied_malformed_packets() {
        let mut bytes = [0u8; RESP_LEN + 1];
        let mut rng = 1u32;
        for kind in [1, 2, 3, 4, 0x10, 0x20, 0x21, 0xff] {
            for len in [0, 4, 5, 62, 63, 192, INIT_LEN, RESP_LEN, RESP_LEN + 1] {
                for _ in 0..32 {
                    for byte in &mut bytes[..len] {
                        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                        *byte = (rng >> 24) as u8;
                    }
                    bytes[..5].copy_from_slice(&prefix(kind));
                    let _ = parse(&bytes[..len]);
                }
            }
        }
    }
}
