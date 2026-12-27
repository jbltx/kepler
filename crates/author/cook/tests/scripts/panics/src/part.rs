pub fn length(text: &str) -> f64 {
    let end = text.find(".rs").expect("a Rust file");
    f64::from(u32::try_from(end).expect("a short path"))
}
