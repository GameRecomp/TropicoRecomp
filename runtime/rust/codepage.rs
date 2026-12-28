// SPDX-License-Identifier: MIT
//! Windows-1252, the character set of the games: their texts and their file names.

/// 0x80..0x9f, where it differs from Latin-1.
const HIGH_1252: [u16; 32] = [
    0x20ac, 0x0081, 0x201a, 0x0192, 0x201e, 0x2026, 0x2020, 0x2021, 0x02c6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x008d, 0x017d, 0x008f, 0x0090, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014,
    0x02dc, 0x2122, 0x0161, 0x203a, 0x0153, 0x009d, 0x017e, 0x0178,
];

/// The letters of Windows-1250 (Central Europe) that Windows-1252 lacks, with their bytes.
const LETTERS_1250: &str = "\
    ŚŤŹśťźŁĄŞŻłąşĽľżŔĂĹĆČĘĚĎĐŃŇŐŘŮŰŢŕăĺćčęěďđńňőřůűţ";
const BYTES_1250: [u8; 48] = [
    0x8c, 0x8d, 0x8f, 0x9c, 0x9d, 0x9f, 0xa3, 0xa5, 0xaa, 0xaf, 0xb3, 0xb9, 0xba, 0xbc, 0xbe, 0xbf,
    0xc0, 0xc3, 0xc5, 0xc6, 0xc8, 0xca, 0xcc, 0xcf, 0xd0, 0xd1, 0xd2, 0xd5, 0xd8, 0xd9, 0xdb, 0xde,
    0xe0, 0xe3, 0xe5, 0xe6, 0xe8, 0xea, 0xec, 0xef, 0xf0, 0xf1, 0xf2, 0xf5, 0xf8, 0xf9, 0xfb, 0xfe,
];

pub fn to_char(b: u8) -> char {
    match b {
        0x80..=0x9f => char::from_u32(HIGH_1252[usize::from(b - 0x80)].into()).unwrap_or('?'),
        _ => char::from(b),
    }
}

pub fn from_char(c: char) -> Option<u8> {
    match u32::from(c) {
        n @ (0..=0x7f | 0xa0..=0xff) => Some(n as u8),
        n => {
            let i = HIGH_1252.iter().position(|&h| u32::from(h) == n)?;
            Some(0x80 + i as u8)
        }
    }
}

/// The byte for a letter of a file name. One that only Windows-1250 has gets its byte there:
/// GOG's French Tropico 2 was packed with that code page, and its "Pičges" is "Pièges" again.
/// Anything else becomes '_'.
pub fn name_byte(c: char) -> u8 {
    from_char(c)
        .or_else(|| {
            let i = LETTERS_1250.chars().position(|l| l == c)?;
            Some(BYTES_1250[i])
        })
        .unwrap_or(b'_')
}

/// A byte's lower case, as file names are compared.
pub fn lower(b: u8) -> u8 {
    match b {
        b'A'..=b'Z' | 0xc0..=0xd6 | 0xd8..=0xde => b + 0x20,
        0x8a | 0x8c | 0x8e => b + 0x10,
        0x9f => 0xff,
        _ => b,
    }
}

pub fn same_name(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&a, &b)| lower(a) == lower(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_there_and_back() {
        for b in 0..=255 {
            assert_eq!(from_char(to_char(b)), Some(b));
        }
        assert_eq!(LETTERS_1250.chars().count(), BYTES_1250.len());
        assert!(LETTERS_1250.chars().all(|c| from_char(c).is_none()));
    }

    #[test]
    fn names() {
        let name: Vec<u8> = "Pičges ñ 島".chars().map(name_byte).collect();
        assert_eq!(name, b"Pi\xe8ges \xf1 _");
        assert!(same_name(b"\xc4RGER \x8a", b"\xe4rger \x9a"));
        assert!(!same_name(b"\xd7", b"\xf7"));
    }
}
