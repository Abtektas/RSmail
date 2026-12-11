#[test]
fn core_links() {
    assert_eq!(rsmail_core::VERSION, env!("CARGO_PKG_VERSION"));
}
