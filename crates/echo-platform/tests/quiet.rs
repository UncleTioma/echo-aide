//! The library is built without `cfg(test)` here, so only the exe path can say this is a test.

#[test]
fn an_integration_test_binary_is_recognised() {
    assert!(echo_platform::quiet::in_test(), "{:?}", std::env::current_exe());
}
