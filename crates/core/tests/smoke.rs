#[test]
fn core_links() {
    assert_eq!(roligmail_core::VERSION, env!("CARGO_PKG_VERSION"));
}
