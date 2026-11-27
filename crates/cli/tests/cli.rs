#[test]
fn golden() {
    trycmd::TestCases::new().case("tests/cmd/*.toml");
}
