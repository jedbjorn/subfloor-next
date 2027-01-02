pub fn count_example_words(text: &str) -> usize {
    text.split_whitespace().count()
}

#[test]
fn counts_words_across_spaces() {
    assert_eq!(count_example_words("one  example   word"), 3);
}
