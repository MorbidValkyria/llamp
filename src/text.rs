//! Text drawn with the skin's own tiny font (`text.bmp`, 5x6 pixels a letter).

use crate::skin::{Picture, sprite};

pub const LETTER_WIDTH: i32 = 5;
const LETTER_HEIGHT: i32 = 6;

/// Draws as many letters as fit in `width` pixels, starting `skip` letters in.
pub fn draw_text(
    canvas: &mut Picture,
    font: &Picture,
    text: &str,
    skip: usize,
    (x, y): (i32, i32),
    width: i32,
) {
    // Spaces fill the rest of the line, so old text is always covered.
    let letters = text.chars().skip(skip).chain(std::iter::repeat(' '));
    for (i, letter) in letters.take((width / LETTER_WIDTH) as usize).enumerate() {
        let (row, col) = position_in_font(letter);
        canvas.draw(
            font,
            sprite(
                col * LETTER_WIDTH,
                row * LETTER_HEIGHT,
                LETTER_WIDTH,
                LETTER_HEIGHT,
            ),
            x + i as i32 * LETTER_WIDTH,
            y,
        );
    }
}

/// Finds a letter in the font sheet, as (row, column).
fn position_in_font(letter: char) -> (i32, i32) {
    const SECOND_ROW: &str = "0123456789….:()-'!_+\\/[]^&%,=$#";

    let letter = simplify(letter);
    if letter.is_ascii_uppercase() {
        return (0, letter as i32 - 'A' as i32);
    }
    if let Some(col) = SECOND_ROW.chars().position(|c| c == letter) {
        return (1, col as i32);
    }
    match letter {
        '"' => (0, 26),
        '@' => (0, 27),
        'Å' => (2, 0),
        'Ö' => (2, 1),
        'Ä' => (2, 2),
        '?' => (2, 3),
        '*' => (2, 4),
        ' ' => (0, 30),
        _ => (2, 3),
    }
}

/// The font only has capitals and a few symbols, so other characters are
/// swapped for the closest one that exists.
fn simplify(letter: char) -> char {
    match letter.to_uppercase().next().unwrap_or(letter) {
        'Á' | 'À' | 'Â' | 'Ã' => 'A',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'Í' | 'Ì' | 'Î' | 'Ï' => 'I',
        'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ø' => 'O',
        'Ú' | 'Ù' | 'Û' | 'Ü' => 'U',
        'Ñ' => 'N',
        'Ç' => 'C',
        '¿' => '?',
        '¡' => '!',
        '{' | '<' => '[',
        '}' | '>' => ']',
        '’' | '‘' | '`' | '´' => '\'',
        '“' | '”' => '"',
        '–' | '—' => '-',
        c if c.is_whitespace() => ' ',
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::position_in_font;

    #[test]
    fn letters_map_to_the_font_sheet() {
        assert_eq!(position_in_font('a'), (0, 0));
        assert_eq!(position_in_font('Z'), (0, 25));
        assert_eq!(position_in_font('0'), (1, 0));
        assert_eq!(position_in_font('#'), (1, 30));
        assert_eq!(position_in_font('ñ'), position_in_font('N'));
        assert_eq!(position_in_font('ö'), (2, 1));
    }
}
