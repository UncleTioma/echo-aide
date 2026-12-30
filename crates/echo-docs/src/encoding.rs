//! Text decoding for TXT/MD/CSV: UTF-8 (BOM or not), UTF-16 LE/BE, Windows-1251 fallback.

const CP1251_HIGH: [char; 128] = [
    'Ђ', 'Ѓ', '‚', 'ѓ', '„', '…', '†', '‡', '€', '‰', 'Љ', '‹', 'Њ', 'Ќ', 'Ћ', 'Џ', 'ђ', '‘', '’', '“', '”', '•', '–',
    '—', '\u{98}', '™', 'љ', '›', 'њ', 'ќ', 'ћ', 'џ', '\u{a0}', 'Ў', 'ў', 'Ј', '¤', 'Ґ', '¦', '§', 'Ё', '©', 'Є', '«',
    '¬', '\u{ad}', '®', 'Ї', '°', '±', 'І', 'і', 'ґ', 'µ', '¶', '·', 'ё', '№', 'є', '»', 'ј', 'Ѕ', 'ѕ', 'ї', 'А', 'Б',
    'В', 'Г', 'Д', 'Е', 'Ж', 'З', 'И', 'Й', 'К', 'Л', 'М', 'Н', 'О', 'П', 'Р', 'С', 'Т', 'У', 'Ф', 'Х', 'Ц', 'Ч', 'Ш',
    'Щ', 'Ъ', 'Ы', 'Ь', 'Э', 'Ю', 'Я', 'а', 'б', 'в', 'г', 'д', 'е', 'ж', 'з', 'и', 'й', 'к', 'л', 'м', 'н', 'о', 'п',
    'р', 'с', 'т', 'у', 'ф', 'х', 'ц', 'ч', 'ш', 'щ', 'ъ', 'ы', 'ь', 'э', 'ю', 'я',
];

pub fn decode_cp1251(data: &[u8]) -> String {
    data.iter().map(|&b| if b < 0x80 { b as char } else { CP1251_HIGH[(b - 0x80) as usize] }).collect()
}

fn decode_utf16(data: &[u8], big_endian: bool) -> String {
    let units =
        data.as_chunks::<2>().0.iter().map(|&c| if big_endian { u16::from_be_bytes(c) } else { u16::from_le_bytes(c) });
    char::decode_utf16(units).map(|r| r.unwrap_or('\u{fffd}')).collect()
}

/// BOM-less UTF-16 guess: Latin/Cyrillic text has a zero (or 0x04 for Cyrillic) high byte on one parity.
fn sniff_utf16(data: &[u8]) -> Option<bool> {
    if data.len() < 4 || data.len() % 2 != 0 {
        return None;
    }
    let sample = &data[..data.len().min(512)];
    let (mut even_zero, mut odd_zero) = (0, 0);
    for (i, &b) in sample.iter().enumerate() {
        if b == 0 {
            if i % 2 == 0 {
                even_zero += 1;
            } else {
                odd_zero += 1;
            }
        }
    }
    let pairs = sample.len() / 2;
    if odd_zero * 10 >= pairs * 4 && even_zero == 0 {
        Some(false) // LE: high byte (odd index) is zero
    } else if even_zero * 10 >= pairs * 4 && odd_zero == 0 {
        Some(true)
    } else {
        None
    }
}

/// Decodes bytes of unknown text encoding; never fails. BOM is removed.
pub fn decode_text(data: &[u8]) -> String {
    if let Some(rest) = data.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = data.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, false);
    }
    if let Some(rest) = data.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, true);
    }
    if let Some(be) = sniff_utf16(data) {
        return decode_utf16(data, be);
    }
    match std::str::from_utf8(data) {
        Ok(s) => s.to_owned(),
        Err(_) => decode_cp1251(data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_with_and_without_bom() {
        assert_eq!(decode_text("Привіт".as_bytes()), "Привіт");
        let mut v = vec![0xEF, 0xBB, 0xBF];
        v.extend("Привіт".as_bytes());
        assert_eq!(decode_text(&v), "Привіт");
    }

    #[test]
    fn utf16_both_endians() {
        let s = "Привіт, Echo";
        let mut le = vec![0xFF, 0xFE];
        let mut be = vec![0xFE, 0xFF];
        for u in s.encode_utf16() {
            le.extend(u.to_le_bytes());
            be.extend(u.to_be_bytes());
        }
        assert_eq!(decode_text(&le), s);
        assert_eq!(decode_text(&be), s);
    }

    #[test]
    fn utf16_without_bom_latin() {
        let mut le = Vec::new();
        for u in "Hello world".encode_utf16() {
            le.extend(u.to_le_bytes());
        }
        assert_eq!(decode_text(&le), "Hello world");
    }

    #[test]
    fn cp1251_fallback() {
        // "Привіт, світе" in Windows-1251
        let bytes = [0xCF, 0xF0, 0xE8, 0xE2, 0xB3, 0xF2, 0x2C, 0x20, 0xF1, 0xE2, 0xB3, 0xF2, 0xE5];
        assert_eq!(decode_text(&bytes), "Привіт, світе");
    }
}
