// What you type in a text box, where the cursor is, and what you've selected.
//
// This knows nothing about the keyboard or the screen. panel.rs tells it which
// keys you press, and playlists_paint.rs draws it.

use std::ops::Range;

/// The most letters that fit in one.
const LONGEST: usize = 60;

/// A way for the cursor to go.
#[derive(Clone, Copy, PartialEq)]
pub enum Step {
    Left,
    Right,
    WordLeft,
    WordRight,
    Start,
    End,
}

#[derive(Clone, Default, PartialEq)]
pub struct TextBox {
    letters: Vec<char>,
    // How many letters are to the left of the cursor.
    cursor: usize,
    // Where the selection began. It runs from here to the cursor, so nothing is
    // selected while they're the same.
    anchor: usize,
}

impl TextBox {
    /// Starts with this text, and the cursor behind it.
    pub fn new(text: &str) -> Self {
        let letters: Vec<char> = text.chars().collect();
        let end = letters.len();
        Self {
            letters,
            cursor: end,
            anchor: end,
        }
    }

    pub fn text(&self) -> String {
        self.letters.iter().collect()
    }

    pub fn is_empty(&self) -> bool {
        self.letters.is_empty()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Which letters are selected.
    pub fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn selected_text(&self) -> String {
        self.letters[self.selection()].iter().collect()
    }

    /// Puts text at the cursor, in place of what's selected.
    pub fn insert(&mut self, text: &str) {
        self.delete_selection();
        // Pasted text can have new lines and tabs in it, but we only have one line.
        let one_line = text.trim_end_matches(['\r', '\n']).replace("\r\n", " ");
        let mut new: Vec<char> = one_line
            .chars()
            .map(|letter| if letter.is_control() { ' ' } else { letter })
            .collect();
        if self.cursor == 0 {
            // A space at the start wouldn't show, and does nothing useful.
            let spaces = new.iter().take_while(|letter| letter.is_whitespace());
            new.drain(..spaces.count());
        }
        new.truncate(LONGEST.saturating_sub(self.letters.len()));
        let end = self.cursor + new.len();
        self.letters.splice(self.cursor..self.cursor, new);
        self.go_to(end, false);
    }

    /// Deletes what's selected, or else everything from the cursor to this step.
    pub fn delete(&mut self, step: Step) {
        if self.selection().is_empty() {
            self.cursor = self.after(step);
        }
        self.delete_selection();
    }

    fn delete_selection(&mut self) {
        let selection = self.selection();
        self.letters.drain(selection.clone());
        self.go_to(selection.start, false);
    }

    /// Moves the cursor. With `selects`, it takes the selection along.
    pub fn step(&mut self, step: Step, selects: bool) {
        let selection = self.selection();
        let place = match step {
            // Without Shift, these only go to that end of the selection.
            Step::Left if !selects && !selection.is_empty() => selection.start,
            Step::Right if !selects && !selection.is_empty() => selection.end,
            _ => self.after(step),
        };
        self.go_to(place, selects);
    }

    /// Puts the cursor at a place, such as where you clicked.
    pub fn go_to(&mut self, place: usize, selects: bool) {
        self.cursor = place.min(self.letters.len());
        while !self.is_between(self.cursor) {
            self.cursor -= 1;
        }
        if !selects {
            self.anchor = self.cursor;
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.letters.len();
    }

    /// Selects the word at a place.
    pub fn select_word(&mut self, place: usize) {
        let place = place.min(self.letters.len());
        let is_space = |letter: &char| letter.is_whitespace();
        let before = self.letters[..place].iter().rposition(is_space);
        let after = self.letters[place..].iter().position(is_space);
        self.anchor = before.map_or(0, |space| space + 1);
        self.cursor = after.map_or(self.letters.len(), |space| place + space);
    }

    /// Where the cursor ends up after a step.
    fn after(&self, step: Step) -> usize {
        let end = self.letters.len();
        let mut place = self.cursor;
        match step {
            Step::Start => return 0,
            Step::End => return end,
            Step::Left | Step::Right => {
                // Go on until we're not in the middle of an emoji.
                while place != if step == Step::Left { 0 } else { end } {
                    place = if step == Step::Left {
                        place - 1
                    } else {
                        place + 1
                    };
                    if self.is_between(place) {
                        break;
                    }
                }
            }
            Step::WordLeft => {
                // First past the spaces, and then past the word.
                while place > 0 && self.letters[place - 1].is_whitespace() {
                    place -= 1;
                }
                while place > 0 && !self.letters[place - 1].is_whitespace() {
                    place -= 1;
                }
            }
            Step::WordRight => {
                while place < end && !self.letters[place].is_whitespace() {
                    place += 1;
                }
                while place < end && self.letters[place].is_whitespace() {
                    place += 1;
                }
            }
        }
        place
    }

    /// Whether the cursor can go here. Some emoji and accents are made of several
    /// letters that belong together, and it can't go in the middle of those.
    fn is_between(&self, place: usize) -> bool {
        if place == 0 || place == self.letters.len() {
            return true;
        }
        let joiner = '\u{200d}';
        let belongs_to_last = matches!(
            self.letters[place],
            '\u{200d}' | '\u{fe0f}' | '\u{20e3}' | '\u{300}'..='\u{36f}' | '\u{1f3fb}'..='\u{1f3ff}'
        );
        !belongs_to_last && self.letters[place - 1] != joiner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows the cursor as |, and the start of a selection as [.
    fn show(text: &TextBox) -> String {
        let mut letters = text.letters.clone();
        letters.insert(text.cursor, '|');
        if text.anchor != text.cursor {
            let place = text.anchor + (text.anchor > text.cursor) as usize;
            letters.insert(place, '[');
        }
        letters.iter().collect()
    }

    #[test]
    fn types_and_deletes_at_the_cursor() {
        let mut text = TextBox::new("Rap");
        text.step(Step::Left, false);
        text.insert("m");
        assert_eq!(show(&text), "Ram|p");
        text.delete(Step::Left);
        text.delete(Step::Right);
        assert_eq!(show(&text), "Ra|");
        text.delete(Step::Right); // nothing there
        text.step(Step::Start, false);
        text.delete(Step::Left);
        text.step(Step::Left, false);
        text.insert(" "); // a space at the start does nothing
        assert_eq!(show(&text), "|Ra");
    }

    #[test]
    fn selects_with_shift() {
        let mut text = TextBox::new("late night drive");
        text.step(Step::WordLeft, true);
        assert_eq!(show(&text), "late night |drive[");
        assert_eq!(text.selected_text(), "drive");
        text.step(Step::Left, false);
        assert_eq!(show(&text), "late night |drive");
        text.step(Step::Start, true);
        text.step(Step::Right, false);
        assert_eq!(show(&text), "late night |drive");
        text.step(Step::WordRight, true);
        text.insert("walk");
        assert_eq!(show(&text), "late night walk|");
        text.delete(Step::WordLeft);
        assert_eq!(show(&text), "late night |");

        // With the mouse: a click, a drag, and a double click.
        text.go_to(2, false);
        text.go_to(99, true);
        assert_eq!(show(&text), "la[te night |");
        text.select_word(1);
        assert_eq!(text.selected_text(), "late");
        text.select_all();
        text.delete(Step::Left);
        assert!(text.is_empty() && show(&text) == "|");
    }

    #[test]
    fn pastes_one_short_line() {
        let mut text = TextBox::default();
        text.insert("  one\r\ntwo\tthree\r\n");
        assert_eq!(text.text(), "one two three");
        text.step(Step::Start, false);
        text.insert(&"a".repeat(500));
        assert_eq!(text.letters.len(), LONGEST);
        assert!(text.text().ends_with("aone two three"));
        // Replacing makes room first.
        text.select_all();
        text.insert("ok");
        assert_eq!(show(&text), "ok|");
    }

    #[test]
    fn never_splits_an_emoji() {
        // A family is three people with joiners between them, and this thumb has
        // a skin colour.
        let family = "👨\u{200d}👩\u{200d}👧";
        let mut text = TextBox::new(&format!("a{family}👍🏽"));
        text.step(Step::Left, false);
        assert_eq!(show(&text), format!("a{family}|👍🏽"));
        text.go_to(3, false);
        assert_eq!(show(&text), format!("a|{family}👍🏽"));
        text.delete(Step::Right);
        assert_eq!(show(&text), "a|👍🏽");
    }
}
