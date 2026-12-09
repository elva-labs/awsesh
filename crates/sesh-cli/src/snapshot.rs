pub fn display(value: &str) -> String {
    value
        .chars()
        .filter(|character| !character.is_control())
        .collect()
}
