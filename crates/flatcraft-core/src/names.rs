//! Names spelled with plain letters, for files and ids.

use unicode_normalization::UnicodeNormalization as _;

/// `text` with every Latin letter that has a mark spelled in plain ones:
/// ä ae, ö oe, ü ue, ß ss, é e, ñ n, ł l, ø o. A letter and its mark in two
/// characters, as a Mac stores file names, count as one letter. Everything
/// else stays as it is. The one place for every name of a file, an id or a
/// layer that takes only plain letters.
pub fn plain_letters(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.nfc() {
        let plain = match c {
            'ä' | 'æ' => "ae",
            'ö' | 'œ' => "oe",
            'ü' => "ue",
            'Ä' | 'Æ' => "Ae",
            'Ö' | 'Œ' => "Oe",
            'Ü' => "Ue",
            'ß' | 'ẞ' => "ss",
            'þ' => "th",
            'Þ' => "Th",
            // These have no letter and mark apart in Unicode.
            'ł' => "l",
            'Ł' => "L",
            'ø' => "o",
            'Ø' => "O",
            'đ' | 'ð' => "d",
            'Đ' | 'Ð' => "D",
            'ħ' => "h",
            'Ħ' => "H",
            'ŧ' => "t",
            'Ŧ' => "T",
            'ı' => "i",
            _ => {
                let base = std::iter::once(c).nfd().next();
                out.push(base.filter(char::is_ascii_alphabetic).unwrap_or(c));
                continue;
            }
        };
        out.push_str(plain);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::plain_letters;

    #[test]
    fn letters_with_marks_become_plain() {
        for (text, plain) in [
            (
                "Gewürzgläser Etiketten Küche",
                "Gewuerzglaeser Etiketten Kueche",
            ),
            ("Ärger Öl Übung Größe ẞ", "Aerger Oel Uebung Groesse ss"),
            (
                "Café Señor façade Čaj Łódź Smørrebrød",
                "Cafe Senor facade Caj Lodz Smorrebrod",
            ),
            (
                "æ Æ œ Œ þ Þ ð Ð đ Đ ħ Ħ ŧ Ŧ ı",
                "ae Ae oe Oe th Th d D d D h H t T i",
            ),
            // The letter and its mark apart.
            (
                "Ku\u{308}che A\u{308} e\u{301} n\u{303} c\u{327}",
                "Kueche Ae e n c",
            ),
            // Not Latin, or no letter: as it is.
            ("日本 Дом 1.2_a-b ≠", "日本 Дом 1.2_a-b ≠"),
        ] {
            assert_eq!(plain_letters(text), plain);
        }
    }
}
