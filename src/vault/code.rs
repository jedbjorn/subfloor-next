//! The recovery code, shared with the command line. The server never makes
//! one: the Vault page and `sf vault reset` do, and show it to the person,
//! so that no answer of the server carries one.
use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

/// `SFK1-` and nine groups of four characters: 160 random bits and, in the
/// last group, their remainder by `CHECK`.
pub(crate) struct Code(Zeroizing<[u8; 20]>);

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The largest prime below 2^20.
const CHECK: u32 = 1_048_573;

impl Code {
    /// Forgiving: case, dashes and spaces, O for 0, I and L for 1.
    pub(crate) fn read(raw: &str) -> Option<Self> {
        let mut digits = Zeroizing::new(Vec::with_capacity(40));
        for c in raw
            .chars()
            .filter(|c| !c.is_whitespace() && !"-‐‑–—".contains(*c))
        {
            let c = match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            };
            digits.push(u8::try_from(c).ok()?);
            if digits.len() > 40 {
                return None;
            }
        }
        // `SFK1` itself reads the same way: no O, I or L in it.
        let body = match digits.strip_prefix(b"SFK1") {
            Some(body) if digits.len() == 40 => body,
            _ => &digits[..],
        };
        if body.len() != 36 {
            return None;
        }
        let mut values = Zeroizing::new([0u8; 36]);
        for (value, digit) in values.iter_mut().zip(body) {
            *value = ALPHABET.iter().position(|a| a == digit)? as u8;
        }
        let mut code = Zeroizing::new([0u8; 20]);
        for (bytes, group) in code.chunks_mut(5).zip(values.chunks(8)) {
            let word = group.iter().fold(0u64, |n, v| n << 5 | u64::from(*v));
            bytes.copy_from_slice(&word.to_be_bytes()[3..]);
        }
        let check = values[32..]
            .iter()
            .fold(0u32, |n, v| n << 5 | u32::from(*v));
        (check == remainder(&code)).then_some(Self(code))
    }

    pub(crate) fn bytes(&self) -> &[u8; 20] {
        &self.0
    }

    pub(crate) fn random() -> Option<Self> {
        let mut code = Zeroizing::new([0; 20]);
        SystemRandom::new().fill(&mut code[..]).ok()?;
        Some(Self(code))
    }

    /// As it is written down: `SFK1-` and groups of four.
    pub(crate) fn text(&self) -> Zeroizing<String> {
        let mut out = Zeroizing::new(String::with_capacity(64));
        out.push_str("SFK1");
        let mut push = |mut word: u64, count: u32| {
            word <<= 64 - count * 5;
            for i in 0..count {
                if i % 4 == 0 {
                    out.push('-');
                }
                out.push(ALPHABET[(word >> 59) as usize] as char);
                word <<= 5;
            }
        };
        for group in self.0.chunks(5) {
            push(group.iter().fold(0, |n, b| n << 8 | u64::from(*b)), 8);
        }
        push(remainder(&self.0).into(), 4);
        out
    }
}

fn remainder(code: &[u8; 20]) -> u32 {
    code.iter()
        .fold(0, |n, b| ((n << 8) | u32::from(*b)) % CHECK)
}

#[cfg(test)]
pub(crate) const CODE: &str = "SFK1-000G-40R4-0M30-E209-185G-R38E-1W81-24GK-4GYN";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_reads_forgivingly_and_catches_a_slip() {
        let code = Code::read(CODE).unwrap();
        assert_eq!(code.text().as_str(), CODE);
        assert_eq!(*code.0, std::array::from_fn(|i| i as u8));
        for same in [
            CODE.to_lowercase(),
            CODE.replace('-', " "),
            CODE.replace('-', ""),
            CODE.replace('0', "O").replace('1', "l"),
            CODE.replace("SFK1-", ""),
            format!("  {} \n", CODE.replace('-', " - ")),
        ] {
            assert!(Code::read(&same).is_some_and(|c| c.0 == code.0), "{same}");
        }
        // Every single wrong character, and every two swapped neighbours.
        let plain = CODE.replace("SFK1-", "").replace('-', "");
        for at in 0..plain.len() {
            for c in ALPHABET {
                let mut slip = plain.clone().into_bytes();
                if slip[at] == *c {
                    continue;
                }
                slip[at] = *c;
                assert!(Code::read(std::str::from_utf8(&slip).unwrap()).is_none());
            }
            let mut slip = plain.clone().into_bytes();
            if at + 1 < slip.len() && slip[at] != slip[at + 1] {
                slip.swap(at, at + 1);
                assert!(Code::read(std::str::from_utf8(&slip).unwrap()).is_none());
            }
        }
        for bad in [
            "",
            "SFK1-",
            "U",
            &CODE[..CODE.len() - 1],
            &format!("{CODE}0"),
            "é",
        ] {
            assert!(Code::read(bad).is_none(), "{bad}");
        }
    }
}
