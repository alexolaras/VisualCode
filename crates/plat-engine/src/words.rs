/// The letters and digits of a name in lower case, with a space between words, and where each of
/// them ends in the name. `getURLParts`, `get_url_parts` and `GetUrlParts` are all the same.
pub(crate) fn spell(name: &str) -> Vec<(char, usize)> {
    let mut spelled: Vec<(char, usize)> = Vec::new();
    let mut before = ' ';
    let mut letters = name.char_indices().peekable();
    while let Some((at, letter)) = letters.next() {
        if letter.is_alphanumeric() {
            // The last capital in a row belongs to the next word.
            let is_last = letters.peek().is_some_and(|(_, next)| next.is_lowercase());
            let is_capital = letter.is_uppercase() && (!before.is_uppercase() || is_last);
            if is_capital || !before.is_alphanumeric() {
                let space = spelled.last().map(|&(_, end)| (' ', end));
                spelled.extend(space);
            }
            let end = at + letter.len_utf8();
            spelled.extend(letter.to_lowercase().map(|letter| (letter, end)));
        }
        before = letter;
    }
    spelled
}
