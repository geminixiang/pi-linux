fn answer() -> u32 {
    [19, 23].into_iter().sum()
}

fn main() {
    println!("rust: {}", answer());
}

#[test]
fn adds_inputs() {
    assert_eq!(answer(), 42);
}
