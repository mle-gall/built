// SPDX-License-Identifier: GPL-3.0-or-later
//! Counted nouns: the one place a count picks its singular or plural, so
//! no label reads "1 copies" or "2 copy".

/// `n` and the noun in the number it takes: `count(1, "copy", "copies")`
/// is "1 copy", `count(3, "copy", "copies")` is "3 copies".
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", noun(n, one, many))
}

/// The noun alone, in the number `n` takes.
pub fn noun<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

/// `count` for nouns whose plural adds an "s" (part, type, row, item).
pub fn counted(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_is_singular_and_every_other_count_plural() {
        assert_eq!(count(1, "copy", "copies"), "1 copy");
        assert_eq!(count(0, "copy", "copies"), "0 copies");
        assert_eq!(count(2, "copy", "copies"), "2 copies");
        assert_eq!(counted(1, "part"), "1 part");
        assert_eq!(counted(12, "part"), "12 parts");
        assert_eq!(noun(1, "copy", "copies"), "copy");
    }
}
